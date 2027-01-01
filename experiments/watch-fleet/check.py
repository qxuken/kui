"""Exercise the same three roles locally or across two pinned SSH guests."""

import argparse
import contextlib
import ipaddress
import os
import queue
import re
import shlex
import socket
import subprocess as sp
import tempfile
import threading
import time
from pathlib import Path

TARGET = Path(__file__).resolve().parents[2] / "target"
BIN = "kui-watch-fleet"


class Node:
    """Isolated role directories. Provisioning data depends on the experiment."""

    def __init__(self, stack, config, name):
        self.ssh = []
        self.exe = str(TARGET / "release" / BIN)
        if config:
            self.ssh = [
                "ssh",
                "-T",
                "-F",
                str(config),
                "-oBatchMode=yes",
                "-oStrictHostKeyChecking=yes",
                name,
            ]
            arch = self.command("uname -m").decode().strip()
            assert arch in ("aarch64", "x86_64")
            self.root = (
                self.command("mktemp -d /tmp/kui-watch.XXXXXXXXXX").decode().strip()
            )
            if not re.fullmatch(r"/tmp/kui-watch\.[a-zA-Z0-9]{10}", self.root):
                raise ValueError("unexpected guest directory")
            print(name, self.root, flush=True)
            stack.callback(self.command, f"rm -rf -- {self.root}")
            self.exe = self.root + "/" + BIN
            binary = TARGET / (arch + "-unknown-linux-musl") / "release" / BIN
            self.command(
                f"umask 077 && cat > {self.exe} && chmod 700 {self.exe}",
                binary.read_bytes(),
            )
        else:
            self.root = stack.enter_context(tempfile.TemporaryDirectory())
            print(name, self.root, flush=True)

    def argv(self, script):
        return self.ssh + [script] if self.ssh else ["sh", "-c", script]

    def command(self, script, data=b""):
        return sp.run(
            self.argv(script), input=data, stdout=sp.PIPE, check=True, timeout=40
        ).stdout

    def role(self, name):
        return shlex.quote(self.root + "/" + name)

    def init(self, name):
        d = self.role(name)
        return self.command(
            f"mkdir -m 700 {d} && cd {d} && {shlex.quote(self.exe)} init && cat local.der"
        )

    def pin(self, name, role, cert):
        self.command(f"umask 077 && cat > {self.role(name)}/{role}.der", cert)


class Process:
    def __init__(self, stack, node, role, args):
        self.role = role
        self.events = queue.Queue()
        self.history = []
        self.pending = []
        self.closed = False
        self.started = time.monotonic()
        script = f"cd {node.role(role)} && exec " + shlex.join([node.exe, *args])
        self.p = sp.Popen(node.argv(script), text=True, stdin=sp.PIPE, stdout=sp.PIPE)
        stack.push(self.cleanup)
        self.reader = threading.Thread(target=self.collect, daemon=True)
        self.reader.start()
        self.expiry = int(self.expect("ready")[1][-1])

    def collect(self):
        for line in self.p.stdout:
            if os.getenv("TRACE"):
                print(
                    round(time.monotonic() - self.started, 3), self.role, line.strip()
                )
            msg = time.monotonic(), line.strip()
            self.history.append(msg)
            self.events.put(msg)
        self.events.put((time.monotonic(), "EOF"))

    def expect(self, prefix, after=0, timeout=30):
        for i, (stamp, line) in enumerate(self.pending):
            if stamp >= after and line.startswith(prefix):
                self.pending.pop(i)
                return stamp, line.split()
        end = time.monotonic() + timeout
        while True:
            try:
                stamp, line = self.events.get(timeout=max(0, end - time.monotonic()))
            except queue.Empty:
                raise AssertionError((self.role, "timeout", prefix)) from None
            if line == "EOF":
                raise AssertionError(
                    (self.role, "exited", self.p.wait(timeout=5), prefix)
                )
            if stamp >= after and line.startswith(prefix):
                print(self.role, line, flush=True)
                return stamp, line.split()
            self.pending.append((stamp, line))

    def state(self, status, after=0, stream=1, beyond=-1, forbidden=False):
        until = time.monotonic() + 30
        while True:
            stamp, fields = self.expect(
                f"watch {stream} {status} ", after, until - time.monotonic()
            )
            _, _, _, elapsed, count, generation, limit, seen = fields
            if int(count) > beyond:
                break
        if forbidden:
            assert int(seen) == 0, fields
        assert (int(count) > 0) == (status == "live")
        return stamp, int(elapsed), int(generation), int(limit)

    def excluded(self):
        for stream in (1, 2):
            self.state("denied", stream=stream, forbidden=True)
        self.close()

    def send(self, command):
        t = time.monotonic()
        self.p.stdin.write(command + "\n")
        self.p.stdin.flush()
        if command not in ("quit", "crash"):
            self.ack, fields = self.expect("applied " + command, t)
            if command.startswith("renew"):
                self.expiry = int(fields[-2])
            self.watermark = int(fields[-1])
        return t

    def cleanup(self, exc_type, error, tb):
        try:
            self.close()
        except Exception as cleanup_error:
            if error is None:
                raise
            print("cleanup failed", self.role, repr(cleanup_error))
        return False

    def close(self, crash=False):
        if self.closed:
            assert not crash
            return
        self.closed = True
        try:
            assert self.p.poll() is None, (self.role, "unexpected exit")
            sent = self.send("crash" if crash else "quit")
            code = self.p.wait(35)
            assert code == (86 if crash else 0), (self.role, "exit", code)
            return sent
        finally:
            if self.p.poll() is None:
                self.p.kill()
                self.p.wait(5)
            self.reader.join(5)
            assert not self.reader.is_alive()


def check(stack, opts, addr):
    server = Node(stack, opts.ssh, "kui-server")
    bob = Node(stack, opts.ssh, "kui-bob")
    alice = Node(stack, None, "alice")
    cert = server.init("issuer")
    for node, role in [(alice, "alice"), (alice, "next"), (bob, "bob")]:
        server.pin("issuer", role, node.init(role))
        node.pin(role, "server", cert)

    ttl = 4 if opts.expiry else 60
    server.command(
        f"cd {server.role('issuer')} && {shlex.quote(server.exe)} enroll {ttl}"
    )

    def serve():
        return Process(stack, server, "issuer", ["serve", addr, opts.link])

    def read(role):
        is_bob = role == "bob"
        return Process(
            stack,
            bob if is_bob else alice,
            role,
            ["read", addr, opts.link, "-39600" if is_bob else "50400"],
        )

    s = serve()
    a, b = read("alice"), read("bob")
    _, first_a, ag, original = a.state("live")
    _, _, second_gen, _ = a.state("live", stream=2)
    _, first_b, bg, _ = b.state("live")
    b.state("denied", stream=2, forbidden=True)
    assert 0 < original < ttl * 1000
    if opts.expiry:
        silent = s.send("stall")
        _, ended, _, _ = a.state("denied", silent)
        assert original <= ended <= original + 300
        assert original <= a.state("denied", silent, 2)[1] <= original + 300
        a.close()
        b.close()
        still = [
            (t, line.split())
            for t, line in b.history
            if t > silent + 0.6 and line.startswith("watch 1 live ")
        ]
        assert still and still[-1][0] - still[0][0] > 1.5
        assert len({(fields[4], fields[5]) for _, fields in still}) == 1
        assert all(
            int(line.split()[-1]) == 0
            for _, line in b.history
            if line.startswith("watch 2 ")
        )
        s.close(crash=True)
        time.sleep(0.25)
        s = serve()
        read("alice").excluded()
        return ("silent expiry and restart", original, ended)
    dormant = read("next")
    dormant.excluded()
    dropped = s.send("drop")
    ar, _, ag2, _ = a.state("live", a.state("lost", dropped)[0])
    br, _, bg2, _ = b.state("live", b.state("lost", dropped)[0])
    assert ag2 > ag and bg2 > bg
    assert a.state("live", a.state("lost", dropped, 2)[0], 2)[2] > second_gen
    rotated = s.send("renew 120")
    renewal_ack = s.ack
    a.state("denied", rotated)
    a.state("denied", rotated, 2)
    a.close()
    a = read("next")
    _, _, nag, renewed = a.state("live")
    a.state("live", stream=2)
    assert original < renewed <= 120000
    assert b.state("live", rotated, beyond=s.watermark)[2] == bg2
    saved_expiry = s.expiry
    crash = s.close(crash=True)
    lost_a = a.state("lost", crash)[0]
    lost_b = b.state("lost", crash)[0]
    time.sleep(1.25)
    s = serve()
    _, _, nag2, cutoff = a.state("live", lost_a)
    assert nag2 > nag
    assert s.expiry == saved_expiry
    assert 0 < cutoff <= 120000
    _, _, bg3, _ = b.state("live", lost_b)
    assert bg3 > bg2
    read("alice").excluded()
    a.close()
    a = read("next")
    a.state("live")
    a.state("live", stream=2)
    revoked = s.send("revoke")
    denied = a.state("denied", revoked)[0]
    denied = max(denied, a.state("denied", revoked, 2)[0])
    durable = s.ack
    assert b.state("live", revoked, beyond=s.watermark)[2] == bg3
    a.close()
    crash = s.close(crash=True)
    lost_b = b.state("lost", crash)[0]
    s = serve()
    assert b.state("live", lost_b)[2] > bg3
    for key in ("alice", "next"):
        read(key).excluded()
    s.send("revoke")  # Operator retry after both keys were already denied.
    b.close()
    s.close()
    if os.getenv("KUI_LAB_SLOW_DISK") and not opts.ssh:
        assert (
            renewal_ack - rotated >= 2.5
            and durable - revoked >= 2.5
            and denied < durable
        )
        for start in (rotated, revoked):
            values = {
                line.split()[4]
                for t, line in b.history
                if start + 0.5 < t < start + 2.5 and line.startswith("watch 1 live ")
            }
            assert len(values) >= 2
    for _, line in b.history:
        if line.startswith("watch 2 "):
            assert int(line.split()[-1]) == 0, line
    return (
        addr,
        "profile",
        opts.link,
        "first_ms",
        first_a,
        first_b,
        "drop_to_live_ms",
        round((ar - dropped) * 1000),
        round((br - dropped) * 1000),
        "revoke_to_clear_ms",
        round((denied - revoked) * 1000),
        "durable_ms",
        round((durable - revoked) * 1000),
    )


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--ssh", type=Path, help="pinned config defining kui-server and kui-bob"
    )
    parser.add_argument("--ip", type=ipaddress.IPv4Address)
    parser.add_argument("--link", choices=["0", "1", "2"], default="2")
    parser.add_argument(
        "--expiry", action="store_true", help="local silent session expiry"
    )
    opts = parser.parse_args()
    if opts.ssh and opts.expiry:
        parser.error("short expiry test requires local setup")
    if bool(opts.ip) != bool(opts.ssh):
        parser.error("use --ip together with --ssh")
    if opts.ssh:
        addr = f"{opts.ip}:43965"
    else:
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            addr = "127.0.0.1:" + str(sock.getsockname()[1])
    with contextlib.ExitStack() as stack:
        results = check(stack, opts, addr)
    print("PASS", *results)
