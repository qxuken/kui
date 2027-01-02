"""Run an installed Lua replica on two runners and a disposable document host."""

import argparse
import contextlib
import json
import os
import re
import shlex
import socket
import subprocess as sp
import time
from pathlib import Path

from check import TARGET, Node


def main(args, stack):
    runner = TARGET / ("debug" if args.debug else "release") / "kui"
    if args.ssh_config and (args.debug or not args.ip):
        raise ValueError("remote tests require --ip and release runners")
    if args.gateway_host and not args.keycloak_config:
        raise ValueError("provide the public fixture configuration")
    with socket.socket() as reserve:
        reserve.bind(("127.0.0.1", 0))
        address = f"{args.ip or '127.0.0.1'}:{args.port or reserve.getsockname()[1]}"

    def setup(name, lib):
        node = Node(stack, args.ssh_config if name != "local" else None, name)
        directory = Path(node.root)
        app = directory / "app"
        node.command(
            f"mkdir {shlex.quote(str(app))} && touch {shlex.quote(str(app))}/.kui-app-origin"
        )
        for file in args.app.glob("*.lua"):
            node.command(
                f"cat > {shlex.quote(str(app / file.name))}", file.read_bytes()
            )
        exe = runner
        env = ["env", f"KUI_SESSION_DIR={directory}"]
        if node.ssh:
            arch = node.command("uname -m").decode().strip()
            exe = directory / "kui"
            binary = TARGET / f"{arch}-unknown-linux-gnu" / "release" / "kui"
            node.command(
                f"umask 077 && cat > {exe} && chmod 700 {exe}", binary.read_bytes()
            )
            if lib:
                env.append(f"LD_LIBRARY_PATH={lib}")
        if args.gateway_host and "KUI_PUBLIC_RESOLVE" in os.environ:
            env.append("KUI_PUBLIC_RESOLVE=" + os.environ["KUI_PUBLIC_RESOLVE"])
        return node, env, str(exe), str(app)

    server, env, exe, site = setup("kui-server", args.server_lib_dir)
    clients = [setup("local", None), setup("kui-bob", args.bob_lib_dir)]

    def session(*cmd):
        return server.command(shlex.join([*env, exe, "session", *cmd])).decode().strip()

    session("init", "shop")
    pipe = []
    if args.gateway_host:
        from oidc_lab import Lab

        lab = Lab(
            stack,
            server,
            address,
            runner,
            ["Alice", "Bob"],
            Path(args.keycloak_config),
            desktop=True,
            keycloak=True,
            gateway=args.gateway_host,
        )
        pipe = ["--pipe", lab.path]
    session("host", "shop", site, address, "--visitors", *pipe, "Alice", "Bob")
    routes = {"LAN": session("link", "shop")}
    if args.gateway_host:
        routes["WSS"] = session("link", "shop", "--wss", args.gateway_host)
        lab.start("Alice", routes["WSS"])

    members = server.role("grants.json")

    def host(route):
        cmd = shlex.join(
            [
                *env,
                exe,
                "serve",
                site,
                "--mode",
                "document",
                "--session",
                "shop",
                "--",
                "--members",
                str(Path(server.root) / "grants.json"),
                "--db",
                str(Path(server.root) / (route + ".db")),
            ]
        )
        proc = sp.Popen(
            server.argv(f"""
          {cmd} </dev/null &
          pid=$!
          trap 'kill "$pid" 2>/dev/null || true' EXIT HUP INT TERM
          sleep 1
          kill -0 "$pid" || exit 1
          echo ready
          read -r x || true
          kill "$pid" 2>/dev/null || true
          wait "$pid" || true
          trap - EXIT HUP INT TERM
        """),
            stdin=sp.PIPE,
            stdout=sp.PIPE,
        )

        def stop():
            if proc.poll() is None:
                proc.stdin.close()
                proc.wait(timeout=10)

        stack.callback(stop)
        if proc.stdout.readline() != b"ready\n":
            raise RuntimeError("host failed")
        return stop

    def trial(route, url):
        actors = []
        for node, environment, binary, _ in clients:
            actor = (
                node.command(
                    shlex.join([*environment, binary, "session", "visitor-id", url])
                )
                .decode()
                .strip()
            )
            assert re.fullmatch(r"g[\w-]{22}", actor, re.ASCII)
            actors.append(actor)
        assert len(set(actors)) == 2

        def grants(read, sync):
            entries = {actor: {"read": read, "sync": sync} for actor in actors}
            server.command(
                f"cat > {members}.tmp && mv {members}.tmp {members}",
                json.dumps(entries).encode(),
            )

        def start(i, stage):
            node, environment, binary, app = clients[i]
            cmd = shlex.join(
                [
                    *environment,
                    f"KUI_APP_ORIGIN={url}",
                    "KUI_APP_WATCH=revision",
                    "KUI_APP_CALL=sync",
                    binary,
                    "run",
                    app,
                    "--headless",
                    "--",
                    "--trial",
                    stage,
                    "--link",
                    str(args.link),
                    "--db",
                    str(Path(node.root) / (route + ".db")),
                ]
            )
            proc = sp.Popen(
                node.argv("exec " + cmd), stdout=sp.PIPE, stderr=sp.STDOUT, text=True
            )

            def stop():
                if proc.poll() is None:
                    proc.kill()
                    proc.wait()

            stack.callback(stop)
            return proc

        def finish(p, stage):
            lines = p.communicate(timeout=45)[0]
            if p.returncode or not re.search(r"PASS\s+" + stage + r"\b", lines):
                raise RuntimeError(f"{stage} failed: {lines[-700:]}")
            print(
                route,
                stage,
                " ".join(re.findall(r"(?:REPLY|TOTAL)_MS\s+[.\d]+", lines)),
                flush=True,
            )
            time.sleep(0.35)

        def check(i, stage):
            finish(start(i, stage), stage)

        grants(False, False)
        stop = host(route)
        check(1, "deny")
        grants(True, False)
        check(1, "read-only")
        grants(True, True)
        check(0, "draft")
        observer = start(1, "observe")
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            if observer.poll() is not None:
                finish(observer, "observe")
            if clients[1][0].command(
                f"if test -f {clients[1][0].role(route + '.db.ready')}; then echo yes; fi"
            ):
                break
            time.sleep(0.1)
        else:
            raise TimeoutError("observer did not attach")
        check(0, "lost")
        finish(observer, "observe")
        stop()
        stop = host(route)
        check(0, "retry")
        check(0, "resolve")
        check(1, "check")
        grants(False, False)
        check(0, "deny")
        stop()

    for route, url in routes.items():
        trial(route, url)
    print("PASS isolated replica trial", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--app", type=Path, default=TARGET.parent / "experiments/replica"
    )
    parser.add_argument("--link", type=int, choices=[0, 1, 2], default=2)
    parser.add_argument("--debug", action="store_true")
    for flag in [
        "ip",
        "ssh-config",
        "server-lib-dir",
        "bob-lib-dir",
        "gateway-host",
        "keycloak-config",
    ]:
        parser.add_argument("--" + flag)
    parser.add_argument("--port", type=int)
    if not __debug__:
        parser.error("enable assertions")
    with contextlib.ExitStack() as stack:
        main(parser.parse_args(), stack)
