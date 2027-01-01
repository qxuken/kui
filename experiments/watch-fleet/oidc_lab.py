"""External OIDC lab. The issuer, the RP and each guest are separate processes."""

import concurrent.futures
import json
import os
import queue
import re
import secrets
import shlex
import socket
import subprocess as sp
import tempfile
import threading
import time
import webbrowser
from pathlib import Path
from urllib.parse import urlsplit

from shop import View, denied

HERE = Path(__file__).parent / "oidc"


def send(proc, data):
    proc.stdin.write(json.dumps(data) + "\n")
    proc.stdin.flush()


def child(stack, name, config=None):
    proc = sp.Popen(
        ["node", HERE / (name + ".mjs")], text=True, stdin=sp.PIPE, stdout=sp.PIPE
    )

    def stop():
        proc.stdin.close()
        if config and config.get("desktop") and proc.poll() is None:
            proc.terminate()
        try:
            proc.wait(timeout=4)
        except sp.TimeoutExpired:
            proc.terminate()
            proc.wait(timeout=5)
        proc.stdout.close()

    stack.callback(stop)
    if config:
        send(proc, config)
    if proc.stdout.readline().strip() != "ready":
        raise RuntimeError(name + " failed to start")
    return proc


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def external_provider(path, keycloak=False):
    # Config is for a supervised interactive trial. Never allow the automatic
    # development login driver to operate against a real identity provider.
    if not path.is_file() or path.is_symlink() or path.stat().st_mode & 0o077:
        raise ValueError("use a private OIDC configuration file (mode 0600)")
    data = json.loads(path.read_text())
    if not isinstance(data, dict) or not all(
        isinstance(data.get(k), str) and data[k]
        for k in ("issuer", "client_id", "client_secret", "subject")
    ):
        raise ValueError("expected issuer, client_id, client_secret and subject")
    url = urlsplit(data["issuer"])
    if keycloak:
        if not re.fullmatch(
            r"http://localhost:[0-9]+/realms/kui-demo", data["issuer"]
        ) or not data.get("bob_subject"):
            raise ValueError("expected a disposable Keycloak config")
    elif (
        url.scheme != "https"
        or not url.hostname
        or url.username is not None
        or url.query
        or url.fragment
    ):
        raise ValueError("expected an HTTPS issuer URL")
    if type(data.get("port")) is not int or not 1024 <= data["port"] <= 65535:
        raise ValueError("expected a loopback callback port (1024-65535)")
    return data


class Lab:
    def __init__(
        self,
        stack,
        server,
        address,
        kui,
        actors,
        config_path,
        mixed=False,
        desktop=False,
        keycloak=False,
    ):
        self.desktop = desktop
        self.keycloak = keycloak
        self.stack = stack
        self.address = address
        self.synthetic = config_path is None
        if self.synthetic:
            self.issuer = f"http://localhost:{free_port()}"
            shared_port = free_port() if desktop else None
            self.ports = {name: shared_port or free_port() for name in actors}
            self.clients = {
                actor: {
                    "client_id": "trial-" + actor,
                    "client_secret": secrets.token_hex(32),
                    "redirect_uris": [f"http://127.0.0.1:{port}/callback"],
                    "response_types": ["code"],
                    "grant_types": ["authorization_code"],
                    "token_endpoint_auth_method": "client_secret_basic",
                }
                for actor, port in self.ports.items()
            }
            subjects = [
                {
                    "subject": ("alice" if a == "Viewer" else a.lower()) + "-demo",
                    "account": a,
                }
                for a in actors
            ]
        else:
            cfg = external_provider(config_path, keycloak)
            self.issuer = cfg["issuer"]
            self.ports = {a: cfg["port"] for a in actors}
            self.clients = {a: cfg for a in actors}
            subjects = [
                {
                    "subject": cfg["bob_subject" if a == "Bob" else "subject"],
                    "account": a,
                }
                for a in actors
            ]

        authority = Path(stack.enter_context(tempfile.TemporaryDirectory()))
        self.identity = authority / "adapter"
        sp.run(
            [kui, "session", "init", "adapter"],
            env=dict(os.environ, KUI_SESSION_DIR=str(self.identity.parent)),
            check=True,
            stdout=sp.DEVNULL,
        )
        policy = {
            "allow_device": mixed,
            "desktop": self.desktop,
            "issuer": self.issuer,
            "certificate": list((self.identity / "cert.der").read_bytes()),
            "subjects": subjects,
        }
        self.path = server.role("pipe.json")
        server.command(f"cat > {self.path}", json.dumps(policy).encode())
        self.pin = list(server.command(f"cat {server.role('shop')}/cert.der"))
        self.portals = {}
        self.bridges = {}
        if self.synthetic:
            child(
                stack,
                "issuer",
                {"issuer": self.issuer, "clients": list(self.clients.values())},
            )

    def override(self, actor, url):
        # Only the disposable session store can opt in to the local HTTP RP.
        return json.dumps({"link": url, "port": self.ports[actor]}).encode()

    def start(self, actor, url, command=None, aliases=()):
        port = self.ports[actor]
        host, number = self.address.split(":")
        client = self.clients[actor]
        config = {
            "issuer": self.issuer,
            "port": port,
            "site": " · ".join(
                dict.fromkeys(u[6:].split("#")[0] for u in (url, *aliases))
            ),
            "lab": self.synthetic or self.keycloak,
            "desktop": self.desktop,
            "client": client["client_id"],
            "secret": client["client_secret"],
            "pipe": {
                "identity": str(self.identity),
                "host": host,
                "port": int(number),
                "pin": self.pin,
            },
        }
        proc = child(self.stack, "portal", config)
        if self.desktop:
            # No ongoing communication with the test harness or viewer.
            proc.stdin.close()
            return

        ready = queue.Queue()
        self.bridges[actor] = proc, ready

        def serve():
            for line in proc.stdout:
                msg = json.loads(line)
                if "ready" in msg:
                    ready.put(msg)
                    continue
                code = msg["code"]
                if not re.fullmatch("[0-9a-f]{12}", code):
                    raise ValueError("invalid code")
                try:
                    start = time.monotonic()
                    value = command(code).decode().strip()
                    print(
                        actor,
                        "handoff ms",
                        round(1000 * (time.monotonic() - start), 2),
                        flush=True,
                    )
                except (sp.CalledProcessError, sp.TimeoutExpired):
                    value = None
                send(proc, {"id": msg["id"], "ticket": value})

        threading.Thread(target=serve, daemon=True).start()
        self.portals[actor] = f"http://127.0.0.1:{port}/"
        return self.portals[actor]

    def launch(self, actor, code):
        if not re.fullmatch("[0-9a-f]{12}", code):
            raise ValueError("invalid request")
        proc, ready = self.bridges[actor]
        handle = secrets.token_hex(32)
        send(proc, {"launch": handle, "code": code})
        deadline = time.monotonic() + 3
        while True:
            msg = ready.get(timeout=max(0, deadline - time.monotonic()))
            if msg["ready"] != handle:
                continue
            if not msg.get("accepted"):
                raise RuntimeError("portal unavailable")
            break
        return self.portals[actor] + "open/" + handle

    def supervise(self, viewer):
        for line in viewer.stdout:
            match = re.fullmatch(r'\{"browser":"([0-9a-f]{12})"\}', line.strip())
            if not match:
                continue
            try:
                opened = webbrowser.open(self.launch("Viewer", match[1]))
            except (OSError, queue.Empty, RuntimeError, webbrowser.Error):
                opened = False
            try:
                print(
                    "opened" if opened else "failed",
                    match[1],
                    file=viewer.stdin,
                    flush=True,
                )
            except BrokenPipeError:
                break
        if viewer.wait():
            raise RuntimeError("viewer exited unexpectedly")

    def trial(self, nodes, public, session, server, shutdown, serve, invite):
        if not (self.synthetic or self.keycloak):
            raise ValueError("automated login requires the disposable provider")
        links = {actor: public(actor) for actor in nodes}
        self.start("Alice", links["Alice"], aliases=links.values())
        for actor, (node, _) in nodes.items():
            node.command(
                f"umask 077 && cat > {node.role('.browser-lab.json')}",
                self.override(actor, links[actor]),
            )
        browser = child(self.stack, "browser")

        def desktop_launch(actor, code):
            node, run = nodes[actor]
            start = time.monotonic()
            link = (
                node.command(
                    f"{run} document {shlex.quote(links[actor][6:])} 2 browser:{code}"
                )
                .decode()
                .strip()
            )
            assert re.fullmatch(
                rf"http://127\.0\.0\.1:{self.ports[actor]}/open/[0-9a-f]{{64}}", link
            )
            print(
                actor,
                "launch ms",
                round((time.monotonic() - start) * 1000, 2),
                flush=True,
            )
            return link

        def web(actor, code=None, user=None, expected="Approve sign-in?"):
            start = time.monotonic()
            launch = desktop_launch(actor, code) if code else None
            identity = user or actor.lower() + "-demo"
            expected_sub = identity
            if self.keycloak:
                expected_sub = (
                    "723999c4-253f-4ee9-86d9-4c5e14876853"
                    if user == "unknown-demo"
                    else self.clients[actor][
                        "bob_subject" if actor == "Bob" else "subject"
                    ]
                )
            send(
                browser,
                {
                    "url": actor,
                    "keycloak": self.keycloak,
                    "expectedRequest": code,
                    "expectedSubject": expected_sub,
                    "expectedSite": links[actor][6:].split("#")[0],
                    "portalOrigin": f"http://127.0.0.1:{self.ports[actor]}",
                    "issuerOrigin": f"http://{urlsplit(self.issuer).netloc}",
                    "launch": launch,
                    "user": identity,
                    "approve": code is None,
                },
            )
            result = json.loads(browser.stdout.readline())
            print(
                actor,
                result,
                "ms",
                round((time.monotonic() - start) * 1000, 2),
                flush=True,
            )
            assert result.get("title") == expected, result
            if launch and expected != fail:
                import http.client

                conn = http.client.HTTPConnection(
                    "127.0.0.1", self.ports[actor], timeout=3
                )
                try:
                    conn.request("GET", urlsplit(launch).path)
                    assert conn.getresponse().status == 400
                finally:
                    conn.close()

        def view(actor):
            return View(*nodes[actor], links[actor], 2)

        def request(actor):
            with view(actor) as v:
                v.act("qty-wake", "2" if actor == "Alice" else "3")
                v.act("review")
                assert "confirm" not in v.keys
                quote = re.search(r"SERVER QUOTE\s+/\s+(\S+)", v.text)[1]
                v.act("signin")
                assert v.offers() == ["browser/2"]
                return v.code(), quote

        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            (a, quote), (b, _) = pool.map(request, nodes)
        fail = "Sign-in incomplete"
        ok = "Sign-in approved"
        denied(lambda: session("approve", "shop", a, "Alice"))
        denied(lambda: desktop_launch("Bob", a))
        node, run = nodes["Alice"]
        denied(
            lambda: node.command(
                f"{run} session handoff {shlex.quote(links['Alice'])} {a} 2"
            )
        )
        web("Alice", a)
        web("Bob", b)
        with view("Alice") as v:
            assert v.code() == a and "confirm" not in v.keys
        with view("Bob") as v:
            v.act("cancel")
        web("Bob", expected=fail)
        web("Alice", expected=ok)
        with view("Alice") as v:
            assert quote in v.text and "SIGNED IN   /   Alice" in v.text
            document = json.dumps(v.root)
            assert self.issuer not in document and "alice-demo" not in document
            if self.keycloak:
                assert self.clients["Alice"]["subject"] not in document
            assert "PR-" not in v.text
            v.act("confirm")
            assert "PR-0001" in v.text
        with view("Bob") as v:
            v.act("signin")
            b = v.code()
        web("Bob", b, "unknown-demo")
        web("Bob", expected=fail)
        with view("Bob") as v:
            assert v.code() == b and "confirm" not in v.keys
        web("Bob", b)
        web("Bob", expected=ok)
        with view("Bob") as v:
            assert "SIGNED IN   /   Bob" in v.text
            stale = v.keys["confirm"]["events"]["press"]["id"]
            session("revoke", "shop", "Bob")
            v.send()
            assert "confirm" not in v.keys
            v.send({"id": stale, "data": {}})
            assert "PR-" not in v.text
        with view("Alice") as v:
            assert "PR-0001" in v.text
            v.act("cancel")
            v.act("signin")
            code = v.code()
        web("Alice", code)
        shutdown()
        serve()
        web("Alice", expected=fail)
        with view("Alice") as v:
            assert "PR-" not in v.text
            v.act("signin")
            code = v.code()
            node, run = nodes["Alice"]
            path = node.role("device.kui-invite")
            url = shlex.quote(links["Alice"])
            node.command(f"umask 077 && cat > {path}", invite("Alice"))
            node.command(f"{run} session enroll {url} {path} 2 && rm -- {path}")
            v.send()
            assert v.code() == code and set(v.offers()) == {
                "browser/2",
                "enrolled-device/1",
            }
        denied(lambda: session("approve", "shop", code, "Alice"))
        web("Alice", code)
        node.command(f"{run} session approve {url} {code} 2")
        web("Alice", expected=fail)
        with view("Alice") as v:
            assert "PR-0001" in v.text
            v.act("cancel")
            v.act("signin")
            code = v.code()
        web("Alice", code)
        web("Alice", expected=ok)
        denied(lambda: node.command(f"{run} session approve {url} {code} 2"))
        with view("Alice") as v:
            assert "PR-0001" in v.text
            session("revoke-pipe", "shop")
            v.send()
            assert "PR-" not in v.text
            v.act("signin")
            assert v.offers() == ["enrolled-device/1"]
        query = 'import sqlite3,sys;print(sqlite3.connect(sys.argv[1]).execute("SELECT account FROM purchases").fetchall())'
        assert (
            server.command(
                f"python3 -c {shlex.quote(query)} {server.role('visitors.sqlite')}"
            ).strip()
            == b"[('Alice',)]"
        )
        print(
            "PASS no-copy browser, single-use launch, competing device, cancellation, reconnect, subject mapping, restart, revocation and one order",
            flush=True,
        )
