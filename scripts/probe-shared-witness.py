"""Throwaway end-to-end handoffs. One independent mailbox per authority."""
import argparse
import asyncio
from contextlib import contextmanager
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
import folio
import observations


@contextmanager
def mailbox(folder, engine, key):
    children = []
    try:
        env = observations.start(engine, folder / "service", children, key)
        yield env
    finally:
        for p in children:
            p.terminate()
            p.wait()


def check_relay(folder, engine):
    def exchange(addr, point):
        with socket.create_connection(addr.split(":"), timeout=3) as s:
            s.sendall(point)
            return s.makefile("rb").read(24)
    tip = bytes([2]) + bytes(23)
    query = bytes(24)
    key = "KUI_DOC_RELAY"
    with mailbox(folder, engine, key) as env:
        addr = env[key]
        assert exchange(addr, query) == query
        assert exchange(addr, tip) == tip
    try:
        exchange(addr, query)
    except ConnectionRefusedError:
        pass
    else:
        raise AssertionError("relay still reachable")
    with mailbox(folder, engine, key) as env:
        addr = env[key]
        assert exchange(addr, query) == tip
        assert exchange(addr, bytes([1])+bytes(23)) == tip
        assert exchange(addr, tip[:-1]+b"x") == b""
        assert exchange(addr, query) == b""
    print("Mailbox restart, stale publish, same-position conflict and outage verified")


async def editor(folder, env):
    tls, ca = folio.local_tls(folder)
    book = folio.ResumeNotebook(folder / "shared.json")
    book.arm_pair(folder)
    baseline = book.point()
    frames = []
    book.trace = lambda who, up, data: frames.append((who, up, data))
    service = await asyncio.start_server(book.session, "127.0.0.1", 0, ssl=tls)
    addr = "127.0.0.1:%d" % service.sockets[0].getsockname()[1]
    packs = {u: folio.package(runtime, 3, True, True)
             for u, runtime in [("Alice", "lua"), ("Bob", "wasm")]}
    children = []

    async def start(user, **extra):
        variables = dict(os.environ, **env, KUI_DEMO_CA=str(ca), KUI_DEMO_SERVICE=addr,
                         KUI_DEMO_DRAFTS=str(folder / user), KUI_DEMO_USER=user, KUI_FOLIO_RETAIN="1",
                         KUI_BENCH_GATE=str(folder), **extra)
        child = await asyncio.create_subprocess_exec(folio.CLI, "__surface-bench", packs[user],
                                                    env=variables, stdout=asyncio.subprocess.PIPE)
        children.append(child)
        return child

    async def result(child):
        out, _ = await asyncio.wait_for(child.communicate(), 24)
        assert child.returncode == 0, (child.returncode, out)
        return out.decode().strip()

    async with service:
        try:
            bob = await start("Bob", KUI_BENCH_SYNC="witness-reader")
            for _ in range(200):
                if (folder / "draft").exists() or bob.returncode is not None:
                    break
                await asyncio.sleep(.05)
            draft = (folder / "draft").read_text()
            print(await result(await start("Alice", KUI_BENCH_SYNC="writer")))
            assert book.rev == 2 and book.point() != baseline
            (folder / "resume").touch()
            out = await result(bob)
            assert book.rev == 1 and not book.rollback and book.point() == baseline
            requests = [data for user, up, data in frames if user == "Bob" and up]
            assert len(requests) == 2 and requests[-1].startswith(b"FOLIO/06")
            stop = 9 + len("Bob")
            assert requests[-1][stop+20:stop+44] == baseline and requests[-1][stop+44:stop+45] == b"+"
            assert ("Bob", False, b"C") in frames
            assert book.db.execute("SELECT count(*) FROM operation_receipts").fetchone() == (0,)
            print(await result(await start("Bob", KUI_BENCH_RESTORE=draft)))
            # Replay Bob's exact hello against a second copy of the restored pair,
            # with only the observation that predated Alice's commit.
            control = folder / "control"
            control.mkdir()
            book.arm_pair(control)
            clone = folio.ResumeNotebook(control / "pair.json")
            try:
                assert clone.resume(requests[-1], baseline)[1][:1] == b"A"
                assert clone.body == draft
            finally:
                clone.db.close()
            print(json.dumps(dict(json.loads(out), stale_receipts=0, unpublished_receipts=1, recovered=True)))
        finally:
            for p in children:
                if p.returncode is None:
                    p.kill()
                    await p.wait()
            book.db.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fast", action="store_true", help="prefetch chat/Folio and confirm checkout on the server")
    parser.add_argument("--incremental-store", action="store_true")
    parser.add_argument("--engine", choices=observations.ENGINES, default="wal")
    parser.add_argument("apps", nargs="*", default=["chat", "shop", "folio", "relay"])
    args = parser.parse_args()
    cargo = ["--locked", "--release", "-p", "kui-cli", "--features", "surface-wasm"]
    for app in args.apps:
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            if app == "relay":
                (folder / "conflict").mkdir()
                check_relay(folder / "conflict", args.engine)
                if args.fast:
                    with mailbox(folder, args.engine, "KUI_DOC_RELAY") as env:
                        env.update(KUI_PREFETCH="1", KUI_LINK_DIR=str(folder))
                        subprocess.run(["cargo", "test", *cargo, "--test", "document",
                                        "observation_gap", "--", "--ignored", "--nocapture"],
                                       env=dict(os.environ, **env), cwd=folio.ROOT, check=True)
            elif app == "folio":
                subprocess.run(["cargo", "build", *cargo, "--target-dir", folio.TARGET], cwd=folio.ROOT, check=True)
                with mailbox(folder, args.engine, "KUI_SERVICE_RELAY") as env:
                    if args.fast:
                        env["KUI_PREFETCH"] = "1"
                    if args.incremental_store:
                        env["KUI_STORE_ENGINE"] += "-delta"
                    asyncio.run(editor(folder, env))
            elif app in ("chat", "shop"):
                with mailbox(folder, args.engine, "KUI_DOC_RELAY") as env:
                    case = "shared_witness_handoff"
                    if args.fast and app == "shop":
                        case = "confirmed_checkout"
                        env.update(KUI_CONFIRM_RELAY=env["KUI_DOC_RELAY"], KUI_CONFIRMED_ONLY="1",
                                   KUI_ACK_MARKER=str(folder / "service.relay.drop-ack"))
                    if args.fast and app == "chat":
                        env["KUI_PREFETCH"] = "1"
                    subprocess.run(["cargo", "test", *cargo, "--test", "document",
                                    case, "--", "--ignored", "--nocapture"],
                                   env=dict(os.environ, **env, KUI_PROBE_APP=app), cwd=folio.ROOT, check=True)
            else:
                parser.error("Select chat, shop, folio or relay")
