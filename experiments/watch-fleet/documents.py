"""Exercise the real native document host and two display-free clients."""

import argparse
import concurrent.futures
import contextlib
import html
import http.server
import ipaddress
import json
import os
import re
import shlex
import socket
import statistics
import subprocess as sp
import tempfile
import time
from pathlib import Path

from check import TARGET, Node

CHAT = TARGET.parent / "addons/kit/samples/chat"


def main(stack, args):
    remote = args.ssh_config
    binaries = TARGET / ("debug" if args.debug else "release")
    runner = binaries / "kui"
    if remote:
        if not args.ip:
            raise ValueError("--ip requires the server's private IPv4 address")
        address = f"{args.ip}:{args.port}"
    else:
        with socket.socket() as reserve:
            reserve.bind(("127.0.0.1", 0))
            address = f"127.0.0.1:{reserve.getsockname()[1]}"
    root = Path(stack.enter_context(tempfile.TemporaryDirectory()))
    env = dict(os.environ, KUI_SESSION_DIR=str(root))
    server = Node(stack, remote, "kui-server")
    directory = Path(server.root)
    app = directory / "app"
    server.command(shlex.join(["mkdir", str(app)]))
    sample = CHAT.with_name("shop") if args.shop else CHAT
    for file in sample.glob("*.lua"):
        server.command(f"cat > {shlex.quote(str(app / file.name))}", file.read_bytes())
    exe = runner
    if remote:
        exe = directory / "kui"
        binary = TARGET / "x86_64-unknown-linux-gnu/release/kui"
        server.command(
            f"umask 077 && cat > {exe} && chmod 700 {exe}", binary.read_bytes()
        )
    command = ["env", "KUI_SESSION_DIR=" + server.root]
    if args.server_lib_dir:
        command.append("LD_LIBRARY_PATH=" + args.server_lib_dir)
    command.append(str(exe))

    def session(*cmd):
        return server.command(shlex.join([*command, "session", *map(str, cmd)]))

    profile_name = "shop" if args.shop else "chat"
    session("init", profile_name)
    cert = (
        None if args.direct else server.command(f"cat {server.role('chat')}/cert.der")
    )
    if args.dns and (
        not args.direct or not re.fullmatch(r"[A-Za-z0-9.-]{1,253}", args.dns)
    ):
        raise ValueError("use --direct --dns HOSTNAME")

    def endpoint(actor):
        if not args.direct:
            return "chat"
        if not args.dns or (actor == "Bob" and args.bob_ip):
            return address
        return args.dns + ":" + address.split(":")[1]

    url = "kui://" + endpoint("Viewer") if args.direct else "kui://studio"
    pins = []
    nodes = {}
    clients = (
        []
        if args.desktop
        or args.browser
        or ((args.oidc or args.workspace) and args.viewer)
        else [("Alice", None), ("Bob", "kui-bob")]
    )
    for actor, host in clients:
        node = Node(stack, remote if host else None, host or "local")
        probe = node.exe if node.ssh else binaries / "kui-watch-fleet"
        run = shlex.join(["env", "KUI_SESSION_DIR=" + node.root, str(probe)])
        nodes[actor] = node, run
        if args.direct:
            pins.append(actor)
            continue
        node.command(f"{run} session init chat")
        der = node.command(f"cat {node.role('chat')}/cert.der")
        server.pin("chat", actor, der)
        pins.append(f"{actor}={directory}/chat/{actor}.der")
        node.pin("chat", "server", cert)
        node.command(
            f"{run} session trust chat {address} {actor} {node.role('chat')}/server.der"
        )

    if args.direct and (args.viewer or args.desktop or args.browser):
        pins.append("Viewer")
    elif args.viewer or args.desktop:
        sp.check_call([runner, "session", "init", "studio"], env=env)
        server.pin("chat", "Viewer", (root / "studio/cert.der").read_bytes())
        pins.append(f"Viewer={directory}/chat/Viewer.der")
        public = root / "server.der"
        public.write_bytes(cert)
        sp.check_call(
            [runner, "session", "trust", "studio", address, "Viewer", public], env=env
        )
    if args.shop:
        pipe = []
        if args.oidc:
            from oidc_lab import Lab

            lab = Lab(
                stack,
                server,
                address,
                runner,
                pins,
                args.keycloak_config or args.oidc_config,
                desktop=not args.viewer,
                keycloak=bool(args.keycloak_config),
                mixed=not args.gateway_host and (args.demo_device or bool(nodes)),
                gateway=args.gateway_host,
            )
            pipe = ["--pipe", lab.path]
        session("host", "shop", app, address, "--visitors", *pipe, *pins)

        def public(actor):
            if args.gateway_host:
                link = (
                    session("link", "shop", "--wss", args.gateway_host).decode().strip()
                )
                assert link == lab.public_link()
                return link
            dns = [args.dns] if endpoint(actor) != address else []
            return session("link", "shop", *dns).decode().strip()

        url = public("Viewer")
    else:
        session("host", "chat", app, address, "--shared", *pins)

    def invite(name):
        path = directory / (name + ".kui-invite")
        host = ["--host", args.dns] if endpoint(name) != address else []
        printed = session("invite", profile_name, name, path, *host)
        if args.shop:
            assert printed.decode().split()[0] == public(name)
        return server.command(shlex.join(["cat", str(path)]))

    def serve():
        extra = (
            ["--", "--visitors", "--db", str(directory / "visitors.sqlite")]
            if args.shop
            else []
        )
        run = shlex.join(
            [
                "env",
                f"KUI_DEMO_HISTORY={directory}/unused",
                *(["KUI_DEMO_ORIGIN_LEASE_SECS=6"] if args.workspace else []),
                *command,
                "serve",
                str(app),
                "--mode",
                "document",
                "--session",
                profile_name,
                *extra,
            ]
        )
        # Keep the host tied to the control pipe. If the SSH transport
        # closes, cleanup does not require a second successful SSH login.
        supervisor = f"""
            {run} </dev/null &
            child=$!
            trap 'kill -TERM "$child" 2>/dev/null || true' EXIT HUP INT TERM
            sleep 1
            kill -0 "$child" || exit 1
            echo ready
            read -r ignored || true
            kill -TERM "$child" 2>/dev/null || true
            wait "$child" || true
            trap - EXIT HUP INT TERM
        """
        host = sp.Popen(server.argv(supervisor), stdin=sp.PIPE, stdout=sp.PIPE)

        def shutdown():
            if host.poll() is None:
                host.stdin.close()
                host.wait(timeout=8)

        stack.callback(shutdown)
        if host.stdout.readline().strip() != b"ready":
            raise RuntimeError("document server failed to start")
        return shutdown

    def probe(actor, profile=0, mode="watch", allow=False):
        node, run = nodes[actor]
        target = endpoint(actor)
        proc = sp.Popen(
            node.argv(f"exec {run} document {shlex.quote(target)} {profile} {mode}"),
            text=True,
            stdout=sp.PIPE,
            stderr=sp.PIPE,
        )
        stack.callback(stop, proc)
        if mode in ("hold", "silent"):
            return proc
        out, err = proc.communicate(timeout=18)
        if allow:
            assert proc.returncode and "enrollment revoked" in err, (out, err)
            return
        assert proc.returncode == 0, (actor, out, err)
        record = json.loads(out)
        assert record["actor"] == actor
        return record

    shutdown = serve()
    if args.oidc:
        if not (args.desktop or args.viewer):
            lab.trial(
                nodes,
                public,
                session,
                server,
                shutdown,
                serve,
                invite,
                skip_timings=args.skip_timings,
                origin_samples=args.samples if args.origin else None,
                workspace_samples=args.samples if args.workspace else None,
                adaptive=args.adaptive,
                retained=args.retained,
                split=args.split,
                resume_samples=args.samples if args.document_resume else None,
            )
            return

        def handoff(code):
            return sp.check_output(
                [runner, "session", "handoff", url, code, "2"], env=env, timeout=7
            )

        if args.desktop:
            (root / ".browser-lab.json").write_bytes(lab.override("Viewer", url))
            lab.start("Viewer", url)
            if lab.synthetic:
                print(
                    "Disposable sign-in only. Use alice-demo and a made-up password. Never enter real credentials.",
                    flush=True,
                )
            elif lab.keycloak:
                print(
                    "Disposable Keycloak realm. Use alice-demo and fictional-demo only.",
                    flush=True,
                )
        else:
            lab.start("Viewer", url, handoff)
    if args.shop and not (args.browser or args.desktop or args.viewer):
        import shop

        shop.trial(
            nodes, public, session, invite, shutdown, serve, args.samples, server
        )
        return
    if args.shop and not args.oidc:
        print("Public address", url, flush=True)
        print(
            "Operator on the host:",
            shlex.join([*command, "session", "approve", "shop", "CODE", "Viewer"]),
            flush=True,
        )
    if (
        args.direct
        and (args.viewer or args.desktop or args.browser)
        and (not args.shop or args.invite_out)
    ):
        path = args.invite_out or root / "Viewer.kui-invite"
        fd = os.open(path, os.O_CREAT | os.O_WRONLY | os.O_EXCL, 0o600)
        with os.fdopen(fd, "wb") as out:
            out.write(invite("Viewer"))
        if args.invite_out:
            print("Private invitation saved to", path, flush=True)
    if args.browser:
        label = "Port Roast" if args.shop else "chat"
        # Only a public link is served. Never expose the lab filesystem.
        page = (
            f"<!doctype html><title>Kui Desktop trial</title>"
            f'<main style="font:22px system-ui;margin:10%"><h1>Kui Desktop</h1>'
            f'<a href="{html.escape(url)}">Open {label} in Kui Desktop</a>'
            f"<p>{html.escape(url)}</p></main>"
        ).encode()

        class Link(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                if self.path != "/":
                    return self.send_error(404)
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Content-Length", str(len(page)))
                self.end_headers()
                self.wfile.write(page)

        with http.server.HTTPServer(("127.0.0.1", 0), Link) as httpd:
            print(
                f"Open http://127.0.0.1:{httpd.server_port}/"
                + ("" if args.shop else f" and choose invitation {path}"),
                flush=True,
            )
            try:
                httpd.serve_forever()
            except KeyboardInterrupt:
                pass
        return
    if args.demo_device:
        # Optional throwaway device in the launcher's private trial store.
        # Browsing uses an independent visitor key even on this device.
        path = root / "demo.kui-invite"
        path.write_bytes(invite("Viewer"))
        sp.check_call([runner, "session", "enroll", url, path], env=env)
        path.unlink()
        print(
            "Demo device enrolled. At checkout choose Sign in, then Use this device.",
            flush=True,
        )
    if args.workspace and args.viewer and not args.oidc:
        sp.run(
            [
                runner,
                "connect",
                url,
                "--workspace",
                "basket",
                "--stats",
                "--latency",
                "100",
                "--jitter",
                "35",
                "--kbps",
                "256",
            ],
            check=True,
            env=env,
        )
        return
    if args.viewer and args.oidc:
        viewer = sp.Popen(
            [
                runner,
                "connect",
                url,
                "--interaction-stdio",
                "demo" if lab.synthetic else lab.issuer,
                *(["--workspace", "basket"] if args.workspace else ["--binary"]),
                "--stats",
                "--latency",
                "100",
                "--jitter",
                "35",
                "--kbps",
                "256",
            ],
            env=env,
            stdin=sp.PIPE,
            stdout=sp.PIPE,
            text=True,
        )
        stack.callback(stop, viewer)
        lab.supervise(viewer)
        return
    if args.desktop_host:
        print("Session directory", root, flush=True)
        print("Public link", url, flush=True)
        print("Host ready. Press Enter to stop.", flush=True)
        input()
        return
    if args.desktop:
        print("Use", url, "in Desktop. Close Desktop to end the demo.", flush=True)
        if args.direct and not args.shop:
            print("Choose invitation", path, flush=True)
        sp.run(
            [runner, "desktop", *([url] if args.direct else [])], env=env, check=True
        )
        return
    if args.viewer:
        if args.direct:
            sp.run([runner, "session", "enroll", url, path, "2"], env=env, check=True)
        viewer = sp.Popen(
            [
                runner,
                "connect",
                url,
                "--stats",
                "--binary",
                "--latency",
                "100",
                "--jitter",
                "35",
                "--kbps",
                "256",
                "--disconnect-after",
                "1200",
                "--offline",
                "500",
            ],
            env={**env, "KUI_DOC_RELAY": "disabled"},
            stderr=sp.PIPE,
            text=True,
        )
        stack.callback(stop, viewer)

    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        if args.direct:
            for name, (node, run) in nodes.items():
                node.command(
                    f"umask 077 && cat > {node.role('device.kui-invite')}", invite(name)
                )

            def enroll(name):
                node, run = nodes[name]
                file = node.role("device.kui-invite")
                url = "kui://" + endpoint(name)
                data = node.command(
                    f"{run} session enroll {shlex.quote(url)} {file} 2 && rm -- {file}"
                )
                return name, data.decode().splitlines()[-1]

            print("Enrolled", list(pool.map(enroll, nodes)), flush=True)
        for p in (0, 1, 2):
            rows = []
            for _ in range(args.samples):
                rows.extend(pool.map(lambda a, profile=p: probe(a, profile), nodes))
                time.sleep(0.12)
            print(
                "profile",
                p,
                "samples",
                len(rows),
                "median ms",
                {
                    k: round(statistics.median(r[k] for r in rows) / 1000, 2)
                    for k in ("dial_us", "ready_us", "action_us")
                },
                flush=True,
            )
    assert probe("Alice", 2, "write")["decision"] == "accepted"
    assert probe("Bob", 2, "recover")["missing"]
    assert probe("Alice", 2, "recover")["revision"] == 1
    print("receipt isolated and recovered after reconnect", flush=True)
    if args.viewer:
        stop(viewer)
        output = viewer.stderr.read()
        assert "stream 1 document 1" in output and "stream 2 document 1" in output, (
            output
        )
        print("native viewer joined and rejoined", flush=True)
    shutdown()
    serve()
    assert probe("Alice")["clock"] == 0
    print("persistent enrollment survived host restart, volatile app reset", flush=True)
    silent = probe("Alice", 0, "silent")
    output, errors = silent.communicate(timeout=16)
    assert silent.returncode == 0 and "expired" in output, (output, errors)
    print("silent client expired", flush=True)
    a = probe("Alice", 2, "hold")
    b = probe("Bob", 2, "hold")
    for proc in (a, b):
        assert proc.stdout.readline().startswith("{")
        assert proc.stdout.readline().startswith("echo")
    start = time.monotonic()
    session("revoke", "chat", "Alice")
    assert a.wait(timeout=4) != 0
    print(
        "revoked Alice, detected within",
        round(time.monotonic() - start, 3),
        "s",
        flush=True,
    )
    probe("Alice", allow=True)
    output, errors = b.communicate(timeout=20)
    assert b.returncode == 0 and "echo 20" in output, (output, errors)
    assert probe("Bob", 2)["clock"] == 0
    print("Bob stayed connected and rejoined, Alice denied", flush=True)


def stop(proc):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=3)
        except sp.TimeoutExpired:
            proc.kill()
            proc.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--ssh-config", type=Path)
    parser.add_argument("--ip", type=ipaddress.IPv4Address)
    parser.add_argument("--port", type=int, default=43965)
    parser.add_argument(
        "--direct",
        action="store_true",
        help="enroll on first use through the document port",
    )
    parser.add_argument(
        "--invite-out",
        type=Path,
        help="save the disposable viewer invitation outside the lab",
    )
    parser.add_argument("--server-lib-dir")
    parser.add_argument(
        "--samples", type=int, help="samples per case (10 for --split, otherwise 5)"
    )
    ui = parser.add_mutually_exclusive_group()
    ui.add_argument("--viewer", action="store_true")
    ui.add_argument(
        "--desktop", action="store_true", help="interactive disposable Desktop session"
    )
    parser.add_argument("--dns", help="DNS name clients use to reach --ip")
    parser.add_argument(
        "--bob-ip",
        action="store_true",
        help="use the IP on Bob if guest DNS is isolated",
    )
    ui.add_argument(
        "--browser",
        action="store_true",
        help="serve a loopback HTML link for installed Desktop",
    )
    parser.add_argument(
        "--shop",
        action="store_true",
        help="exercise guest visits and sign-in at checkout",
    )
    parser.add_argument(
        "--demo-device",
        action="store_true",
        help="provision a disposable account for the interactive shop",
    )
    parser.add_argument(
        "--oidc", action="store_true", help="use --shop with the external OIDC lab"
    )
    parser.add_argument(
        "--oidc-config",
        type=Path,
        help="private HTTPS provider settings for interactive --shop --oidc",
    )
    ui.add_argument(
        "--desktop-host",
        action="store_true",
        help="serve the Desktop lab for a separately opened app",
    )
    parser.add_argument(
        "--keycloak-config",
        type=Path,
        help="private disposable settings from oidc/keycloak.py",
    )
    parser.add_argument(
        "--debug", action="store_true", help="use local target/debug binaries"
    )
    parser.add_argument(
        "--gateway-host",
        help="dedicated public HTTPS tunnel with disposable TLS Keycloak",
    )
    parser.add_argument(
        "--skip-timings",
        action="store_true",
        help="run checkout without document timing loops (with --origin, compare browser handoffs)",
    )
    parser.add_argument(
        "--document-resume",
        action="store_true",
        help="compare guest revision cursors with full reconnects instead of OIDC checkout",
    )
    parser.add_argument(
        "--origin",
        action="store_true",
        help="compare guest multiplexing or pair with --skip-timings to run checkout on it",
    )
    parser.add_argument(
        "--workspace",
        action="store_true",
        help="measure paired views on idle and loaded links with renewable 6-second admissions",
    )
    parser.add_argument(
        "--adaptive",
        action="store_true",
        help="compare fixed and adaptive asset scheduling on steady and changing links",
    )
    parser.add_argument(
        "--retained",
        action="store_true",
        help="prime each connection before comparing cold and retained block sizes",
    )
    parser.add_argument(
        "--split",
        action="store_true",
        help="compare shared, dedicated asset and FIFO bottlenecks (implies --retained)",
    )
    args = parser.parse_args()
    if args.samples is None:
        args.samples = 10 if args.split else 5
    if args.split:
        args.retained = True
    if args.retained:
        args.adaptive = True
    if args.adaptive and (
        not args.workspace or not args.oidc or args.viewer or args.skip_timings
    ):
        parser.error("--adaptive requires --workspace --shop --oidc with timings")
    if args.adaptive and (args.samples < 5 or not __debug__):
        parser.error("--adaptive requires 5–20 samples and Python assertions enabled")
    if args.workspace and (
        not args.shop
        or (not args.oidc and not args.viewer)
        or args.desktop
        or args.browser
        or (args.viewer and args.skip_timings)
        or args.desktop_host
        or args.origin
        or args.document_resume
        or not 1 <= args.samples <= 20
    ):
        parser.error(
            "--workspace requires --shop with --viewer or a two-client --oidc trial (1–20 samples)"
        )
    if args.origin and (
        not args.shop
        or not args.oidc
        or args.document_resume
        or args.viewer
        or args.desktop
        or args.desktop_host
        or not 1 <= args.samples <= 8
    ):
        parser.error(
            "--origin requires a two-client --shop --oidc trial with 1–8 samples"
        )
    if args.document_resume and (
        not args.oidc
        or not args.shop
        or args.viewer
        or args.desktop
        or args.desktop_host
        or args.skip_timings
        or not 1 <= args.samples <= 8
    ):
        parser.error(
            "--document-resume requires a two-client --shop --oidc trial with 1–8 samples"
        )
    if args.skip_timings and not (args.gateway_host or args.origin or args.workspace):
        parser.error("--skip-timings requires --gateway-host, --origin or --workspace")
    if args.gateway_host and (
        not args.keycloak_config
        or args.desktop
        or args.desktop_host
        or args.viewer
        or args.dns
    ):
        parser.error(
            "--gateway-host requires a two-client --keycloak-config run without --dns"
        )
    if args.debug and args.ssh_config:
        parser.error("--debug is for local runs only")
    if args.desktop_host:
        args.desktop = True
        if not args.oidc:
            parser.error("--desktop-host requires --shop --oidc")
    if args.keycloak_config and (args.oidc_config or not args.oidc or args.viewer):
        parser.error(
            "use --keycloak-config with --shop --oidc and optional --desktop or --desktop-host"
        )
    if args.oidc_config and not (args.oidc and (args.desktop or args.viewer)):
        parser.error("--oidc-config requires --oidc and --desktop or --viewer")
    if args.oidc and (not args.shop or args.browser or args.invite_out):
        parser.error("use --oidc --shop with optional --desktop or --viewer")
    if args.demo_device and (
        not args.shop or not (args.desktop or args.viewer) or args.invite_out
    ):
        parser.error("use --demo-device with interactive --shop and no --invite-out")
    if args.shop:
        args.direct = True
        if args.viewer and not (args.oidc or args.workspace):
            parser.error("use --shop --desktop or --shop --browser to try the viewer")
    if args.browser and not args.direct:
        parser.error("--browser requires --direct")
    with contextlib.ExitStack() as stack:
        main(stack, args)
