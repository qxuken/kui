"""External OIDC lab. The issuer, the RP and each guest are separate processes."""

import concurrent.futures
import hashlib
import ipaddress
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

from shop import View, denied, origin_trial, point, resume_trial, workspace_trial

HERE = Path(__file__).parent / "oidc"


def send(proc, data):
    proc.stdin.write(json.dumps(data) + "\n")
    proc.stdin.flush()


def child(stack, name, config=None, *, command=None, env=None):
    proc = sp.Popen(
        command or ["node", HERE / (name + ".mjs")],
        env=env,
        text=True,
        stdin=sp.PIPE,
        stdout=sp.PIPE,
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
        if data.get("gateway"):
            if not re.fullmatch(
                r"[a-z0-9-]+(?:\.[a-z0-9-]+)+", data["gateway"]
            ) or not data.get("ca_pem"):
                raise ValueError("expected a private TLS trial configuration")
            scheme = "https"
        else:
            scheme = "http"
        if not re.fullmatch(
            scheme + r"://localhost:[0-9]+/realms/kui-demo", data["issuer"]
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
        gateway=None,
    ):
        self.gateway = gateway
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
            if cfg.get("gateway") != gateway:
                raise ValueError("--gateway-host must match Keycloak provisioning")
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
        if gateway:
            self.origin = "https://" + gateway
            self.ca = authority / "ca.pem"
            self.ca.write_text(cfg["ca_pem"])
            self.ca.chmod(0o644)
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
        self.path = str(Path(server.root) / "pipe.json")
        server.command(f"cat > {shlex.quote(self.path)}", json.dumps(policy).encode())
        self.pin = list(server.command(f"cat {server.role('shop')}/cert.der"))
        self.portals = {}
        self.bridges = {}
        if self.synthetic:
            child(
                stack,
                "issuer",
                {"issuer": self.issuer, "clients": list(self.clients.values())},
            )

    def public_link(self):
        pin = hashlib.sha256(bytes(self.pin)).hexdigest()
        return f"kui://{self.gateway}:443#wss={pin}"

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
        env = None
        if self.gateway:
            config.update(origin=self.origin, gateway=True, lab=False)
            env = dict(os.environ, NODE_EXTRA_CA_CERTS=str(self.ca))
        proc = child(self.stack, "portal", config, env=env)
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

    def trial(
        self,
        nodes,
        public,
        session,
        server,
        shutdown,
        serve,
        invite,
        *,
        skip_timings=False,
        resume_samples=None,
        origin_samples=None,
        workspace_samples=None,
        adaptive=False,
        retained=False,
        split=False,
    ):
        if not (self.synthetic or self.keycloak):
            raise ValueError("automated login requires the disposable provider")
        links = {actor: public(actor) for actor in nodes}
        self.start("Alice", links["Alice"], aliases=links.values())
        if self.gateway:
            issuer_port = urlsplit(self.issuer).port
            command = [
                "docker",
                "run",
                "--rm",
                "-i",
                "--network",
                f"container:kui-demo-{issuer_port}",
                "-v",
                f"{HERE.resolve()}:/trial:ro",
                "-v",
                f"{self.ca}:/trial-ca.pem:ro",
                "kui-edge-browser",
            ]
            browser = child(self.stack, "browser", command=command)
            # Optional DNS answer for networks using synthetic proxy addresses.
            record = os.getenv("KUI_PUBLIC_RESOLVE")
            if record:
                dns, ip = record.split("=", 1)
                if dns != self.gateway or not ipaddress.IPv4Address(ip).is_global:
                    raise ValueError("expected a public address for the trial host")
                nodes = {
                    actor: (node, f"env KUI_PUBLIC_RESOLVE={shlex.quote(record)} {run}")
                    for actor, (node, run) in nodes.items()
                }
        else:
            for actor, (node, _) in nodes.items():
                node.command(
                    f"umask 077 && cat > {node.role('.browser-lab.json')}",
                    self.override(actor, links[actor]),
                )
            browser = child(self.stack, "browser")

        if workspace_samples and skip_timings:
            origin_samples = workspace_samples
        if resume_samples is not None or (
            (origin_samples or workspace_samples) and not skip_timings
        ):
            routes = {"LAN": links}
            if self.gateway:
                lan = session("link", "shop").decode().strip()
                routes = {"LAN": dict.fromkeys(nodes, lan), "WSS": links}
            if workspace_samples:
                return workspace_trial(
                    nodes, routes, workspace_samples, adaptive, retained, split
                )
            if origin_samples:
                return origin_trial(nodes, routes, origin_samples)
            return resume_trial(nodes, routes, resume_samples)

        def portal(actor):
            return (
                self.origin if self.gateway else f"http://127.0.0.1:{self.ports[actor]}"
            )

        def checked_link(origin, url):
            if not url or not re.fullmatch(
                rf"{re.escape(origin)}/open/[0-9a-f]{{64}}", url
            ):
                raise RuntimeError("unexpected browser reply")
            return url

        def web(actor, code=None, user=None, expected="Approve sign-in?", live=None):
            start = time.monotonic()
            launch = None
            if code:
                if live is None:
                    with view(actor) as temp:
                        return web(actor, code, user, expected, temp)
                assert live.code() == code and "browser-channel/1" in live.offers()
                launch, ms = live.launch(code)
                checked_link(portal(actor), launch)
                print(actor, "channel launch ms", ms, flush=True)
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
                    "portalOrigin": portal(actor),
                    "issuerOrigin": self.issuer.split("/realms/")[0],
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

                conn = (
                    http.client.HTTPSConnection(self.gateway, timeout=10)
                    if self.gateway
                    else http.client.HTTPConnection(
                        "127.0.0.1", self.ports[actor], timeout=3
                    )
                )
                try:
                    conn.request("GET", urlsplit(launch).path)
                    assert conn.getresponse().status == 400
                finally:
                    conn.close()

        def view(actor):
            return View(*nodes[actor], links[actor], 2, origin=bool(origin_samples))

        if self.gateway and not skip_timings:
            direct = session("link", "shop").decode().strip()

            def compare(actor):
                for profile in (0, 2):
                    for link, label in ((direct, "LAN"), (links[actor], "WSS")):
                        with View(*nodes[actor], link, profile) as viewer:
                            path = f"{actor} {label} {profile}"
                            print(
                                f"{path} initial {viewer.ready} {viewer.tls}",
                                flush=True,
                            )
                            assert not any(viewer.tls)
                            for cycle in range(3):
                                order = ["serial", "cold", "resume"]
                                for mode in order[cycle:] + order[:cycle]:
                                    elapsed = viewer.send({"reconnect": mode})
                                    print(
                                        f"{path} {mode} {elapsed:.2f} {viewer.tls}",
                                        flush=True,
                                    )
                                    assert viewer.tls[1] == (mode == "resume")
                                    if mode != "resume":
                                        assert not viewer.tls[0]

            with concurrent.futures.ThreadPoolExecutor(2) as pool:
                list(pool.map(compare, nodes))

        def prepare(actor, v):
            v.act("qty-wake", "2" if actor == "Alice" else "3")
            v.act("review")
            assert "confirm" not in v.keys
            quote = re.search(r"SERVER QUOTE\s+/\s+(\S+)", v.text)[1]
            v.act("signin")
            assert v.offers() == ["browser/2", "browser-channel/1"]
            return v.code(), quote

        def handoffs(v, code, origin, label):
            for i in range(3 if self.gateway else 1):
                for separate in (True, False) if i % 2 == 0 else (False, True):
                    link, elapsed = v.launch(code, separate)
                    method = "separate" if separate else "channel"
                    if not link:
                        raise RuntimeError(
                            f"{label} {method} handoff unavailable after {elapsed} ms"
                        )
                    checked_link(origin, link)
                    print(f"{label} handoff {method} {elapsed}", flush=True)

        if self.gateway and not skip_timings:
            # Separate LAN visitor stores. Never open the private comparison
            # URL in the browser. The configured callback is on the public site.
            for actor in nodes:
                with View(*nodes[actor], direct, 2) as v:
                    code, _ = prepare(actor, v)
                    origin = f"https://{urlsplit(direct).hostname}"
                    handoffs(v, code, origin, f"{actor} LAN")
                    v.act("cancel")

        def request(actor):
            with view(actor) as v:
                print(f"{actor} first frame ms {v.ready:.2f}", flush=True)
                return prepare(actor, v)

        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            (a, quote), (b, _) = pool.map(request, nodes)
        fail = "Sign-in incomplete"
        ok = "Sign-in approved"
        denied(lambda: session("approve", "shop", a, "Alice"))
        with view("Bob") as v:
            assert v.launch(a)[0] is None
            assert v.launch(a, separate=True)[0] is None
        node, run = nodes["Alice"]
        denied(
            lambda: node.command(
                f"{run} session handoff {shlex.quote(links['Alice'])} {a} 2"
            )
        )
        for actor, code in [("Alice", a), ("Bob", b)]:
            with view(actor) as v:
                if not skip_timings:
                    handoffs(v, code, portal(actor), actor)
                if origin_samples:
                    basket = v.side("doc/basket")
                    count = v.side("watch/count")
                    total = v.side("watch/total")
                    assert (count["value"] - int(count["value"] >= 3)) * 22 == total[
                        "value"
                    ] and basket["root"]
                    handoffs(v, code, portal(actor), f"{actor} multiplexed")
                web(actor, code, live=v)
                if origin_samples:
                    # Leave the browser at consent and reopen the originating
                    # document without repeating Browser or starting a dial.
                    v.send({"reconnect": "keep", "cursor": v.cursor})
                    assert v.code() == code and v.delivery == "same"
                    for sibling in ("doc/basket", "watch/count", "watch/total"):
                        v.side(sibling, "probe")
                    assert v.side("watch/count", cursor=point(count))["same"]
                    assert v.generation == 1
                v.reconnect()
                assert v.tls[1] and v.code() == code and v.delivery == "same"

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
            signed_cursor = v.cursor
            stale = v.keys["confirm"]["events"]["press"]["id"]
            session("revoke", "shop", "Bob")
            if origin_samples:
                # No credit to publish the new registry before this Invoke.
                v.send({"id": stale, "data": {}, "before_applied": True})
                assert v.rejected == 1 and "PR-" not in v.text
            else:
                v.send()
            assert "confirm" not in v.keys
            v.send({"id": stale, "data": {}})
            assert "PR-" not in v.text
            v.send({"reconnect": "resume", "cursor": signed_cursor})
            assert v.delivery == "full"
            assert v.tls[1] and "SIGNED IN   /   Bob" not in v.text
            assert "confirm" not in v.keys and "PR-" not in v.text
        with view("Alice") as v:
            assert "PR-0001" in v.text
            v.act("cancel")
            v.act("signin")
            code = v.code()
            web("Alice", code, live=v)
            shutdown()
            serve()
            web("Alice", expected=fail)
            v.reconnect()
            assert not v.tls[1], "restart must discard native TLS tickets"
            assert v.delivery == "full"
            assert "PR-" not in v.text
            v.act("signin")
            code = v.code()
            if self.gateway:
                assert v.offers() == ["browser/2", "browser-channel/1"]
        if self.gateway:
            web("Alice", code)
            web("Alice", expected=ok)
        else:
            with view("Alice") as v:
                node, run = nodes["Alice"]
                path = node.role("device.kui-invite")
                url = shlex.quote(links["Alice"])
                node.command(f"umask 077 && cat > {path}", invite("Alice"))
                node.command(f"{run} session enroll {url} {path} 2 && rm -- {path}")
                v.send()
                assert v.code() == code and set(v.offers()) == {
                    "browser/2",
                    "browser-channel/1",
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
            if self.gateway:
                assert "signin" not in v.keys
            else:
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
            "PASS",
            "public WSS + HTTPS" if self.gateway else "competing device",
            "no-copy browser, single-use launch, cancellation, reconnect, subject mapping, restart, revocation and one order",
            flush=True,
        )
