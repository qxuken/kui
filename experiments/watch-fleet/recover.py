"""Exercise a Mac witness, a separate registry, and two durable clients."""

import argparse
import contextlib
import ipaddress
import itertools
import shlex
import subprocess as sp
import time
from pathlib import Path

from check import Node, Process
from rotate import close_bob, handoff


def provision(server, alice, bob):
    writer = server.init("issuer")
    root = alice.init("witness")
    wd = alice.role("witness")
    sd = server.role("issuer")
    alice.pin("witness", "writer", writer)
    server.pin("issuer", "witness", root)
    seed = server.command(
        f"cd {sd} && {shlex.quote(server.exe)} protected-tickets && cat bootstrap.json"
    )
    alice.command(f"umask 077 && cat > {wd}/head.json", seed)
    for i, (node, role) in enumerate([(alice, "alice"), (bob, "bob")]):
        node.init(role)
        node.pin(role, "witness", root)
        ticket = server.command(f"cd {sd} && cat ticket-{i}")
        assert len(ticket) == 32
        node.command(f"umask 077 && cat > {node.role(role)}/invitation", ticket)
        server.command(f"cd {sd} && rm ticket-{i}")


def finished(p, command, exitcode):
    p.p.stdin.write(command + "\n")
    p.p.stdin.flush()
    assert p.p.wait(35) == exitcode
    p.closed = True
    p.reader.join(5)
    assert not p.reader.is_alive()


def check_reader(p, epoch):
    assert not any(
        line.startswith(("enrolled", "denied", "unexpected")) for _, line in p.history
    )
    assert all(
        int(line.split()[2]) == epoch
        for _, line in p.history
        if line.startswith(("switch ", "sample "))
    )


def progress(a, gap, elapsed):
    assert sum(line.startswith("gap ") for _, line in a.history) == 1
    assert not any(line.startswith(("denied", "unexpected")) for _, line in a.history)
    samples = [
        list(map(int, line.split()[1:]))
        for t, line in a.history
        if t < gap and line.startswith("sample ")
    ]
    intervals = []
    for i in (3, 4):
        last = 0
        advance = []
        for row in samples:
            assert row[i] >= last and row[i] > 0 and row[1] == 1
            if row[i] > last:
                advance.append(row[0])
                last = row[i]
        assert len(advance) > 10
        advance.append(elapsed)
        intervals.append(max(y - x for x, y in itertools.pairwise(advance)))
    assert max(intervals) < 1500, intervals
    for t, line in a.history:
        if line.startswith(("sample ", "switch ")):
            assert int(line.split()[2]) == (1 if t < gap else 2)
    return intervals


def run(stack, opts):
    addr = f"{opts.ip or '127.0.0.1'}:{opts.port}"
    port = opts.port + 2
    server = Node(stack, opts.ssh, "kui-server")
    bob = Node(stack, opts.ssh, "kui-bob")
    alice = Node(stack, None, "alice")
    provision(server, alice, bob)
    endpoint = f"{opts.witness_ip or '127.0.0.1'}:{port}"
    sd = server.role("issuer")
    wd = alice.role("witness")
    serve_args = ["protected-serve", addr, opts.link, endpoint]

    def witness():
        return Process(stack, alice, "witness", ["witness", endpoint, opts.link])

    def serve():
        return Process(stack, server, "issuer", serve_args)

    def read(name):
        node, offset = (bob, "-39600") if name == "bob" else (alice, "50400")
        return Process(
            stack, node, name, ["protected-read", addr, opts.link, endpoint, offset]
        )

    def refused():
        cmd = shlex.join([server.exe, *serve_args])
        refused = sp.run(
            server.argv(f"cd {sd} && exec {cmd}"),
            capture_output=True,
            check=False,
            input=b"quit\n",
            timeout=35,
        )
        assert (
            refused.returncode == 1
            and b"registry rollback" in refused.stderr
            and b"ready" not in refused.stdout
        ), refused

    w = witness()
    s = serve()
    a = read("alice")
    a.expect("enrolled")
    _, _, first = handoff(a)
    b = read("bob")
    b.expect("enrolled")
    handoff(b)
    close_bob(b)
    offline = time.monotonic()
    start = s.send("registrar")
    assert s.watermark == 2
    routine = round((s.ack - start) * 1000)
    planned, _ = a.expect("observed 4 2 1 0", start)
    _, issued = s.expect("issued 0 1 ", s.ack)
    _, switched = a.expect("switch ", planned)
    assert switched[2] == "1" and switched[3] == issued[3]
    assert not any(line.startswith(("gap ", "denied")) for _, line in a.history)
    start = s.send("recover")
    assert s.watermark == 3
    safetime = s.ack
    s.expect("fenced 1", start)
    gap, fields = a.expect("gap ", start)
    emergency, _ = a.expect("observed 5 3 2 1", start)
    _, epoch, resumed = handoff(a, 2, max(gap, emergency))
    assert epoch == 2
    a.close()
    intervals = progress(a, gap, int(fields[1]))
    if opts.faults:
        # Force the disconnected reader past the full server lease lifetime.
        time.sleep(max(0, offline + 17 - time.monotonic()))
    returned = time.monotonic()
    b = read("bob")
    observed, _ = b.expect("observed 5 3 2 1")
    _, _, resume = handoff(b, 2, observed)
    close_bob(b)
    check_reader(b, 2)
    server.command(f"cd {sd} && cp -p authority.json original")
    # Simulated process exit between witness acknowledgement and directory rename.
    finished(s, "interrupt", 86)
    w.expect("checkpoint 6")
    server.command(
        f"cd {sd} && test -f authority.next && cmp -s original authority.json && rm original"
    )
    s = serve()
    s.expect("recovered checkpoint 6")
    server.command(
        f"cd {sd} && test ! -e authority.next && cp -p authority.json before"
    )
    alice.command(f"cd {wd} && cp -p head.json before")
    s.send("revoke")
    assert s.watermark == 2
    b = read("bob")
    observed, _ = b.expect("observed 7 4 2 1")
    handoff(b, 2, observed)
    close_bob(b)
    check_reader(b, 2)
    bd = bob.role("bob")
    bob.command(f"cd {bd} && cp -p observed.json floor")
    s.close()
    server.command(f"cd {sd} && mv authority.json good && cp -p before authority.json")
    refused()
    print("registry rollback refused before ready")
    w.close()
    alice.command(f"cd {wd} && mv head.json good && cp -p before head.json")
    w = witness()
    server.command(f"cd {sd} && cp -p good authority.json")
    refused()
    print("witness rollback refused before ready")
    server.command(f"cd {sd} && mv before authority.json")
    s = serve()
    b = read("bob")
    b.expect("checkpoint rollback")
    b.expect("denied")
    b.close()
    bob.command(f"cd {bd} && cmp -s observed.json floor && rm floor")
    assert not any(line.startswith(("switch ", "sample ")) for _, line in b.history)
    s.close()
    w.close()
    alice.command(f"cd {wd} && mv good head.json && rm before")
    server.command(f"cd {sd} && mv good authority.json")
    w = witness()
    s = serve()
    a = read("alice")
    a.expect("observed 7 4 2 1")
    a.expect("denied")
    a.close()
    assert not any(
        line.startswith(("switch ", "sample ", "pin conflict")) for _, line in a.history
    )
    b = read("bob")
    handoff(b, 2)
    close_bob(b)
    check_reader(b, 2)
    if opts.faults:
        b = read("bob")
        live, _, began = handoff(b, 2)
        w.close()
        retry, _ = b.expect("retry ", live)
        sample, _ = b.expect("sample ", retry)
        lost, loss = b.expect("gap ", live)
        # Allow 250ms for processing the deadline in the reader loop.
        assert sample < lost and 0 < int(loss[1]) - began <= 16250
        time.sleep(max(1, live + 18 - time.monotonic()))
        restored = time.monotonic()
        w = witness()
        handoff(b, 2, restored)
        close_bob(b, expected_gaps=1)
        check_reader(b, 2)
        assert not any(
            lost < t < restored and line.startswith(("sample ", "switch "))
            for t, line in b.history
        )
        retries = sum(line.startswith("retry ") for _, line in b.history)
        assert 1 <= retries <= 24
        print("outage reader live ms", int(loss[1]) - began, "retries", retries)
        w.close()
        finished(s, "registrar", 1)
        server.command(f"cd {sd} && cp -p authority.next prepared")
        attempt = sp.run(
            server.argv(f"cd {sd} && exec " + shlex.join([server.exe, *serve_args])),
            input=b"quit\n",
            capture_output=True,
            check=False,
            timeout=35,
        )
        assert (
            attempt.returncode == 1
            and b"ready" not in attempt.stdout
            and b"ConnectionRefused" in attempt.stderr
        ), attempt
        server.command(f"cd {sd} && cmp -s authority.next prepared && rm prepared")
        print("witness absent, candidate retained")
        w = witness()
        assert w.expiry == 7
        s = serve()
        w.expect("checkpoint 8")
        s.expect("recovered checkpoint 8")
        s.p.stdin.write("recover\nrecover\n")
        s.p.stdin.flush()
        s.expect("fenced 2")
        s.expect("applied recover 6")
        s.expect("applied recover 7")
        b = read("bob")
        b.expect("observed 10 7 4 3")
        handoff(b, 4)
        close_bob(b)
        check_reader(b, 4)
    s.close()
    w.close()
    return {
        "mode": "lan" if opts.ssh else "local",
        "faults": opts.faults,
        "link": int(opts.link),
        "alice_first_ms": first,
        "registrar_ms": routine,
        "clear_ms": round((gap - start) * 1000),
        "recover_ms": round((safetime - start) * 1000),
        "alice_gap_ms": resumed - int(fields[1]),
        "max_interval_ms": intervals,
        "offline_ms": round((returned - offline) * 1000),
        "bob_resume_ms": resume,
    }


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    p = argparse.ArgumentParser()
    p.add_argument("--ssh", type=Path)
    p.add_argument("--ip", type=ipaddress.IPv4Address)
    p.add_argument("--link", choices=["0", "1", "2"], default="2")
    p.add_argument("--port", type=int, default=43965)
    p.add_argument("--witness-ip", type=ipaddress.IPv4Address)
    p.add_argument("--faults", action="store_true")
    opts = p.parse_args()
    if (
        bool(opts.witness_ip) != bool(opts.ssh)
        or bool(opts.ip) != bool(opts.ssh)
        or not 1024 <= opts.port <= 65531
    ):
        p.error("use --ip and --witness-ip with --ssh and choose port in 1024..65531")
    with contextlib.ExitStack() as stack:
        result = run(stack, opts)
    print("PASS", result)
