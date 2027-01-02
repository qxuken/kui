"""Exercise the documented loopback setup with an offline identity provider."""

import contextlib
import hashlib
import http.client
import json
import os
import select
import socket
import ssl
import subprocess as sp
import tempfile
import time
from pathlib import Path

oidc = Path(__file__).resolve().parent / "oidc"
host = "shop.example.org"
app = "addons/kit/samples/shop"


def stop(proc):
    proc.terminate()
    try:
        proc.communicate(timeout=5)
    except sp.TimeoutExpired:
        proc.kill()
        proc.communicate()


def bulk_contract(link):
    """Use a new disposable loopback visitor to check both negotiated roles."""

    def read(conn, n):
        data = bytearray()
        while len(data) < n:
            chunk = conn.recv(n - len(data))
            if not chunk:
                raise EOFError
            data.extend(chunk)
        return bytes(data)

    def send(conn, command):
        body = json.dumps(command).encode()
        conn.sendall(len(body).to_bytes(4, "little") + body)

    def receive(conn):
        size = int.from_bytes(read(conn, 4), "little")
        assert 0 < size <= 65536
        return read(conn, size)

    token = os.urandom(32)
    with contextlib.ExitStack() as stack:

        def dial(protocol):
            tcp = stack.enter_context(
                socket.create_connection(("127.0.0.1", 43982), timeout=3)
            )
            tcp.sendall(b"KUI-PUB1")
            cert = read(tcp, int.from_bytes(read(tcp, 2), "big"))
            assert link.endswith("#sha256=" + hashlib.sha256(cert).hexdigest())
            tls = ssl.create_default_context(cadata=cert)
            tls.set_alpn_protocols([protocol])
            conn = stack.enter_context(
                tls.wrap_socket(tcp, server_hostname="localhost")
            )
            assert (
                conn.selected_alpn_protocol() == protocol
                and conn.getpeercert(True) == cert
            )
            conn.sendall(token)
            try:
                actor = read(conn, 24)
            except (EOFError, ConnectionResetError):
                return None
            assert actor.strip(bytes(1))
            conn.sendall(b"KUI-DOC1")
            send(conn, "Origin")
            send(conn, {"Probe": 1})
            assert receive(conn) == b"KPE1" + (1).to_bytes(8, "little")
            return conn

        assert dial("kui-bulk/1") is None
        parent = dial("kui-visitor/1")
        child = dial("kui-bulk/1")
        assert dial("kui-bulk/1") is None
        for i, target in enumerate(("doc/main", "watch/count", "asset/demo"), 1):
            send(
                child,
                {
                    "Pipe": {
                        "stream": i,
                        "command": {"Open": {"target": target, "schedule": "normal"}},
                    }
                },
            )
            frame = receive(child)
            assert frame[:8] == b"KMX1" + i.to_bytes(4, "little")
            assert frame[8:12] == (b"KAT1" if i == 3 else b"KNO1")
        parent.close()
        # Already buffered blocks may still arrive. No credit or heartbeats
        # are required to notice the disappearance of the parent.
        try:
            while child.recv(65536):
                pass
        except ConnectionResetError:
            pass


def run(root, stack):
    env = dict(os.environ, KUI_SESSION_DIR=str(root), KUI_DEMO_ORIGIN_LEASE_SECS="6")
    for name in ("KUI_ORIGIN_DIR", "KUI_ORIGIN_BIND", "KUI_PUBLIC_RESOLVE"):
        env.pop(name, None)
    runner = "target/debug/kui"

    def command(*args):
        return sp.check_output(args, env=env, text=True, timeout=10).strip()

    def session(*args):
        return command(runner, "session", *args)

    def start(*args, **kw):
        proc = sp.Popen(args, env=env, text=True, **kw)
        stack.callback(stop, proc)
        return proc

    session("init", "shop")
    session("init", "adapter")
    # Reserve the issuer port without listening on it.
    while True:
        issuer = stack.enter_context(socket.socket())
        issuer.bind(("127.0.0.1", 0))
        if issuer.getsockname()[1] not in (43982, 48296):
            break
        issuer.close()
    provider = {
        "issuer": f"https://127.0.0.1:{issuer.getsockname()[1]}",
        "client_id": "local",
        "client_secret": "fixture-only",
        "subject": "test-id",
    }
    path = root / "provider.json"
    path.write_text(json.dumps(provider))
    path.chmod(0o600)
    setup = ["node", oidc / "site.mjs"]

    def reject(args, environment):
        result = sp.run(
            [*setup, *args],
            env=environment,
            text=True,
            capture_output=True,
            timeout=10,
            check=False,
        )
        assert result.returncode != 0
        assert provider["client_secret"] not in result.stderr + result.stdout
        assert not (root / "site").exists()

    reject(["setup", host], {**env, "KUI_SESSION_DIR": os.path.relpath(root)})
    reject(["setup", "0x7f.0x1"], env)
    for name in (
        "HTTPS://id.example.org",
        "https:id.example.org",
        "https://id.example.org ",
    ):
        path.write_text(json.dumps({**provider, "issuer": name}))
        reject(["setup", host], env)
    path.write_text(json.dumps(provider))
    command(*setup, "setup", host)
    command(*setup, "check", host)
    policy = root / "site/policy.json"
    assert provider["client_secret"] not in policy.read_text()
    portal = root / "site/portal.json"
    assert portal.stat().st_mode & 0o077 == 0
    session(
        "host", "shop", app, "127.0.0.1:43982", "--visitors", "--pipe", policy, "Viewer"
    )
    assert session("link", "shop", "--wss", host).startswith(f"kui://{host}:443#wss=")
    link = session("link", "shop", "localhost")
    server = start(
        runner,
        "serve",
        app,
        "--mode",
        "document",
        "--session",
        "shop",
        "--",
        "--visitors",
        "--db",
        root / "data.sqlite",
    )
    with portal.open() as config:
        adapter = start("node", oidc / "portal.mjs", stdin=config, stdout=sp.PIPE)
    assert select.select([adapter.stdout], [], [], 10)[0]
    assert adapter.stdout.readline().strip() == "ready"
    conn = http.client.HTTPConnection("127.0.0.1", 48296, timeout=10)
    try:
        conn.request(
            "GET",
            "/open/" + "a" * 64,
            headers={"Host": host, "X-Forwarded-Proto": "https"},
        )
        response = conn.getresponse()
        assert response.status == 503 and response.getheader("Retry-After")
        response.read()
    finally:
        conn.close()
    for i in range(10):
        assert server.poll() is None and adapter.poll() is None
        try:
            command(*setup, "probe", host)
            break
        except sp.CalledProcessError:
            if i == 9:
                raise
            time.sleep(0.2)
    bulk_contract(link)
    for mode in ("adaptive", "split"):
        commands = [
            {"side": "doc/basket", "action": "open"},
            {"transfer": mode, "prime": True},
            {"transfer": "finish"},
        ]
        out = sp.check_output(
            ["target/debug/kui-watch-fleet", "document", link[6:], "0", "origin"],
            input="".join(json.dumps(c) + "\n" for c in commands),
            text=True,
            timeout=35,
            env=env,
        )
        replies = list(map(json.loads, out.splitlines()))
        assert replies[-2]["primer_us"] > 0 and replies[-1]["bytes"] == 1 << 20
        assert replies[-1]["renewals"] >= 2
        assert replies[-1]["bulk_dials"] == int(mode == "split")
        time.sleep(0.35)
    print(
        "PASS site setup, provider outage, WebSocket preface, repeat shared and split downloads and live renewal"
    )


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as root, contextlib.ExitStack() as stack:
        run(Path(root), stack)
