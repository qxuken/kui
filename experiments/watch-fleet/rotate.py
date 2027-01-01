"""Exercise automatic issuance with a live reader and an offline reader."""

import argparse
import contextlib
import ipaddress
import itertools
import os
import shlex
import time
from pathlib import Path

from check import Node, Process


def provision(server, alice, bob):
    # The only bootstrap material delivered out of band is a scoped
    # invitation and the public registrar leaf. Never log the former.
    registrar = server.init("issuer")
    d = server.role("issuer")
    server.command(f"cd {d} && {shlex.quote(server.exe)} tickets")
    for i, (node, role) in enumerate(((alice, "alice"), (bob, "bob"))):
        home = node.role(role)
        node.command(
            f"mkdir -m 700 {home} && cd {home} && {shlex.quote(node.exe)} init"
        )
        node.pin(role, "registrar", registrar)
        ticket = server.command(f"cd {d} && cat ticket-{i}")
        assert len(ticket) == 32
        node.command(f"umask 077 && cat > {home}/invitation", ticket)
        server.command(f"cd {d} && rm ticket-{i}")


def handoff(p, minimum=1, after=0):
    end = time.monotonic() + 35
    while True:
        stamp, fields = p.expect("switch ", after, end - time.monotonic())
        _, elapsed, epoch, _serial, _x, _y = fields
        if int(epoch) >= minimum:
            return stamp, int(epoch), int(elapsed)


def close_bob(p, expected_gaps=0):
    p.close()
    for marker in ("sample ", "switch "):
        values = [line.split() for _, line in p.history if line.startswith(marker)]
        assert values and all(int(v[4]) > 0 and int(v[5]) == 0 for v in values)
    assert sum(line.startswith("gap ") for _, line in p.history) == expected_gaps
    assert not any(line.startswith(("denied", "unexpected")) for _, line in p.history)


def close_denied(p):
    p.close()
    assert not any(line.startswith("pin conflict") for _, line in p.history), (
        "local pin rejection is not issuer denial"
    )


def continuity(p, until):
    events = [line for stamp, line in p.history if stamp <= until]
    assert not any(s.startswith(("gap", "denied", "unexpected")) for s in events)
    switches = [
        tuple(map(int, s.split()[1:])) for s in events if s.startswith("switch ")
    ]
    assert len(switches) >= 3 and all(
        b[1] >= a[1] and b[2] > a[2] for a, b in itertools.pairwise(switches)
    )
    assert any(s.startswith("retry ") for s in events)
    samples = [
        tuple(map(int, s.split()[1:])) for s in events if s.startswith("sample ")
    ]
    cleared = int(
        next(line.split()[1] for _, line in p.history if line.startswith("gap "))
    )
    gaps = []
    for idx in [3, 4]:
        last = 0
        times = []
        for row in samples:
            assert row[idx] >= last and row[idx] > 0
            if row[idx] > last:
                times.append(row[0])
                last = row[idx]
        assert len(times) > 10
        times.append(cleared)
        gaps.append(max(b - a for a, b in itertools.pairwise(times)))
    assert max(gaps) < 1500, gaps
    return len(switches), gaps


def run(stack, opts, addr):
    server = Node(stack, opts.ssh, "kui-server")
    bob = Node(stack, opts.ssh, "kui-bob")
    alice = Node(stack, None, "alice")
    provision(server, alice, bob)

    def serve():
        return Process(
            stack,
            server,
            "issuer",
            ["auto-serve", addr, opts.link, "120" if opts.restart else "9"],
        )

    def read(name):
        node, offset = (bob, "-39600") if name == "bob" else (alice, "50400")
        return Process(stack, node, name, ["auto-read", addr, opts.link, offset])

    s = serve()
    a = read("alice")
    a.expect("enrolled")
    _, _, first = handoff(a)
    b = read("bob")
    b.expect("enrolled")
    _, prior, _ = handoff(b)
    if opts.restart:
        # A server crash is an actual gap. Keep both client processes alive.
        crash = s.close(crash=True)
        a.expect("gap ", crash)
        b.expect("gap ", crash)
        restarted = time.monotonic()
        s = serve()
        recovered = handoff(a, prior, restarted)[0]
        handoff(b, prior, restarted)
        sent = time.monotonic()
        s.p.stdin.write("rotate\nrevoke\n")
        s.p.stdin.flush()
        cleared = a.expect("gap ", sent)[0]
        rotated, rot = s.expect("applied rotate ", sent)
        durable, rev = s.expect("applied revoke ", sent)
        assert int(rot[-1]) == prior + 1 == int(rev[-1])
        assert cleared < rotated and rotated - sent >= 2.5 and durable - rotated >= 2.5
        a.expect("denied", sent)
        close_denied(a)
        assert not any(
            line.startswith(("sample", "switch"))
            for t, line in a.history
            if t >= cleared
        )
        handoff(b, prior + 1, durable)
        close_bob(b, expected_gaps=1)
        s.close(crash=True)
        s = serve()
        assert int(s.expect("authority ")[1][-1]) == prior + 1
        a = read("alice")
        a.expect("denied")
        close_denied(a)
        assert not any(line.startswith(("sample", "switch")) for _, line in a.history)
        b = read("bob")
        handoff(b, prior + 1)
        close_bob(b)
        s.close()
        return {
            "recovered_ms": round((recovered - crash) * 1000),
            "suspended_ms": round((cleared - sent) * 1000),
            "queued_ack_ms": round((durable - sent) * 1000),
        }
    close_bob(b)
    offline = time.monotonic()
    lost = s.send("lose")
    s.expect("dropped issuance reply")
    retry = a.expect("retry UnexpectedEof", lost)[0]
    # Two timer-driven rotations. No pin, key or ticket files copied here.
    _, one = s.expect("applied rotate ", offline)
    _, two = s.expect("applied rotate ", offline)
    target = int(two[-1])
    assert target == int(one[-1]) + 1 and target >= prior + 2
    handoff(a, target, retry)
    time.sleep(max(0, offline + 17 - time.monotonic()))
    returned = time.monotonic()
    b = read("bob")
    _, caught_up, resume = handoff(b, target)
    assert not any("enrolled" in line for _, line in b.history)
    assert caught_up > prior
    # Wait for a full fresh sample after Bob rejoins.
    _, baseline = a.expect("sample ", time.monotonic())
    deadline = time.monotonic() + 5
    while True:
        _, latest = a.expect("sample ", time.monotonic(), deadline - time.monotonic())
        if all(int(latest[i]) > int(baseline[i]) for i in (4, 5)):
            break
    revoked = s.send("revoke")
    cleared = a.expect("gap", revoked)[0]
    a.expect("denied", revoked)
    close_denied(a)
    assert not any(
        line.startswith(("switch ", "sample ")) for t, line in a.history if t >= cleared
    )
    switches, gaps = continuity(a, revoked)
    committed = s.watermark
    durable = s.ack
    assert committed >= caught_up
    if os.getenv("KUI_LAB_SLOW_DISK"):
        assert durable - revoked >= 2.5 and cleared < durable
    handoff(b, committed, durable)
    close_bob(b)
    s.close(crash=True)
    s = serve()
    _, authority = s.expect("authority ")
    assert int(authority[-1]) >= committed
    a = read("alice")
    a.expect("denied")
    close_denied(a)
    assert not any(line.startswith(("switch ", "sample ")) for _, line in a.history)
    b = read("bob")
    handoff(b, committed)
    close_bob(b)
    s.close()
    return {
        "link": int(opts.link),
        "first_ms": first,
        "alice_pools": switches,
        "max_gaps_ms": gaps,
        "offline_ms": round((returned - offline) * 1000),
        "bob_epochs": [prior, caught_up],
        "resume_ms": resume,
        "revoke_ms": round((cleared - revoked) * 1000),
        "durable_ms": round((durable - revoked) * 1000),
    }


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    parser = argparse.ArgumentParser()
    parser.add_argument("--ssh", type=Path)
    parser.add_argument("--ip", type=ipaddress.IPv4Address)
    parser.add_argument("--link", choices=["0", "1", "2"], default="2")
    parser.add_argument("--port", type=int, default=43965)
    parser.add_argument(
        "--restart",
        action="store_true",
        help="local live-client crash recovery & overlapping writes",
    )
    opts = parser.parse_args()
    if opts.restart and not os.getenv("KUI_LAB_SLOW_DISK"):
        parser.error("--restart needs KUI_LAB_SLOW_DISK=1")
    if opts.ssh and os.getenv("KUI_LAB_SLOW_DISK"):
        parser.error("run slow storage injection locally")
    if bool(opts.ip) != bool(opts.ssh) or not 1024 <= opts.port <= 65533:
        parser.error("use --ip with --ssh and choose a base port in 1024..65533")
    with contextlib.ExitStack() as stack:
        result = run(stack, opts, f"{opts.ip or '127.0.0.1'}:{opts.port}")
    print("PASS", result)
