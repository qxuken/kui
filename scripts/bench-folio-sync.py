# /// script
# dependencies = ["msgpack>=1,<2"]
# ///
"""Folio prototype. Compare actual framed TLS application traffic and native delays."""
import asyncio
import contextlib
import json
import os
from pathlib import Path
import runpy
import ssl
import struct
import subprocess
import sys
import tempfile

import msgpack

sys.dont_write_bytecode = True
import folio

probe = runpy.run_path(str(Path(__file__).with_name("probe-folio.py")))
blob, response, patch = (probe[k] for k in ("blob", "response", "patch_bytes"))


def seed(folder, size, edits, resume=False, limit=None):
    path = folder / "shared.json"
    text = "alpha\n" + ("Folio field notes go here. " * size)[:size-12] + "\nomega"
    assert len(text) == size
    path.write_text(json.dumps([1, "Studio", text]))
    if resume:
        return folio.ResumeNotebook(path, limit)
    return (folio.EditNotebook if edits else folio.Notebook)(path)


async def native(folder, packs, size, edits, tls, ca, resume=False, drop=False, fault=None):
    book = seed(folder, size, edits, resume, 0 if fault=="expired" else None)
    book.fault, book.scratch = fault, folder
    if fault == "restore-pair":
        book.arm_pair(folder)
    if fault == "expired":
        book.drop_resume_ack = 1
    joins = {"Alice": 0, "Bob": 0}
    frames = []

    def trace(user, upload, data):
        tag = data[:1]
        if upload and data.startswith(b"FOLIO/"):
            joins[user] += 1
            offset = (53 if resume else 29) + data[8]
            tag = data[offset:offset+1] or b"H"
        # Cold join and clean reconnect precede the offline race.
        if joins[user] >= 3:
            frames.append((user, upload, tag.decode(), len(data)+4))

    book.trace = trace
    if drop:
        book.drop_resume_ack = 2  # Lose the rebased writer's first acknowledgement.
    service = await asyncio.start_server(book.session, "127.0.0.1", 0, ssl=tls)
    port = service.sockets[0].getsockname()[1]
    viewers = []
    async with service:
        try:
            for user, role, pack in zip(("Bob", "Alice"), ("reader", "writer"), reversed(packs)):
                env = dict(os.environ, KUI_BENCH_SYNC=role, KUI_DEMO_USER=user, KUI_FOLIO_RETAIN="1",
                           KUI_DEMO_SERVICE=f"127.0.0.1:{port}", KUI_DEMO_CA=str(ca),
                           KUI_DEMO_DRAFTS=str(folder / user))
                if "--offline" in sys.argv or "--resume" in sys.argv:
                    env["KUI_BENCH_OFFLINE"] = "1"
                if fault in ("expired","rollback","restore-pair"):
                    env["KUI_BENCH_HOLD"] = {"expired":"Receipt expired", "rollback":"Database rollback", "restore-pair":"Client saw"}[fault]
                viewers.append(await asyncio.create_subprocess_exec(
                    folio.CLI, "__surface-bench", pack, env=env, stdout=asyncio.subprocess.PIPE))
            results = await asyncio.gather(*(p.communicate() for p in viewers))
            assert all(p.returncode == 0 for p in viewers), results
            reader, writer = (json.loads(out.splitlines()[-1]) for out, _ in results)
            offline = {}
            if "--offline" in sys.argv or "--resume" in sys.argv:
                if fault in ("expired","rollback","restore-pair"):
                    assert book.rev == {"expired":3,"rollback":2,"restore-pair":1}[fault]
                    assert bool(book.rollback) == (fault=="rollback")
                    assert sum(1 for _,up,tag,_ in frames if up and tag == "+") == 2
                    assert not any(up and tag=="W" for _,up,tag,_ in frames)
                    assert sum(1 for _,up,tag,_ in frames if not up and tag=={"expired":"E","rollback":"B","restore-pair":"C"}[fault]) == 2
                    if fault=="expired":
                        assert book.db.execute("SELECT count(*) FROM operation_receipts").fetchone()[0]==0
                else:
                    assert book.rev == 4 and book.body.startswith("α") and book.body.endswith("界")
                offline["offline_ms"] = max(writer["offline_ms"], reader["offline_ms"])
            else:
                assert book.rev == 2 and len(book.body) == size + 1
            if offline and edits:
                sent = sorted(tag for _, up, tag, _ in frames if up)
                if fault=="unseen":
                    assert any(not up and tag=="N" for _,up,tag,_ in frames)
                elif resume and not fault:
                    assert sent == (["+", "+", "?"] if drop else ["+", "+"]), frames
                    assert sorted(tag for _, up, tag, _ in frames if not up) == ["A", "K", "S"]
                    assert all(sum(up and u == user and tag == "+" for u, up, tag, _ in frames) == 1
                               for user in joins)
                print("Offline race", frames, file=sys.stderr)
                offline.update(race_bytes=sum(f[3] for f in frames), requests=len(sent),
                               responses=len(frames)-len(sent))
            return {k: round(v, 1) for k, v in dict(
                cold_ms=writer["cold_ms"], input_ack_ms=writer["update_ms"],
                resume_ms=writer["resume_ms"], reader_resume_ms=reader["resume_ms"], **offline).items()}
        finally:
            for p in viewers:
                if p.returncode is None:
                    p.kill()
                    await p.wait()


class Client:
    """Drive a release worker over its retained MessagePack pipe, controlling delivery."""
    def __init__(self, stack, pack, user):
        self.stack = stack
        self.child = stack.enter_context(subprocess.Popen(
            [folio.CLI, "__surface-worker"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env={}))
        self.child.stdin.write(blob(pack.read_bytes()))
        self.user, self.seq, self.rev = user, 0, 0
        self.draft, self.value, self.writer = b"", "", None
        self.turn("I")

    def turn(self, event="T", text=None, record=b"", action=None):
        self.seq += 1
        request = "FollowSlots" if event == "I" else None
        if text is not None or action:
            data = None if action else dict(start=0, end=len(self.value.encode()), insert=text)
            request = {"Invoke": dict(id=action or 1, data=data, seq=self.seq, stamp=0)}
        turn = dict(codec=0, retain=1, seq=self.seq, base=self.seq-1, request=request,
                    event=ord(event), time=float(self.seq), flags=3 if self.writer else 1,
                    user=self.user, draft=b"", session=b"", record=record, version=self.rev)
        self.child.stdin.write(blob(b"KMB1" + msgpack.packb(turn)))
        self.child.stdin.flush()
        packet = response(self.child)
        assert packet[:4] == b"KMB1"
        reply = msgpack.unpackb(packet[4:])
        assert reply["base"] == self.seq - 1
        self.draft = patch(self.draft, reply["changes"])
        self.rev, length = struct.unpack_from("<II", self.draft)
        self.base = self.draft[8:8+length].decode()
        n, = struct.unpack_from("<I", self.draft, 8+length)
        self.value = self.draft[12+length:12+length+n].decode()
        pos = 12+length+n
        sent, = struct.unpack_from("<I", self.draft, pos)
        self.state = self.draft[pos+4+sent]
        return reply["send"]

    async def open(self, port, ctx):
        self.reader, self.writer = await asyncio.open_connection("127.0.0.1", port, ssl=ctx)
        # Ensure a failed assertion cannot leave the server waiting on a peer.
        self.stack.callback(self.writer.close)
        self.hello = self.turn("O")
        return self.send(self.hello)

    async def connect(self, port, ctx, kind=b"S"):
        hello = await self.open(port, ctx)
        return hello + await self.receive(kind)

    async def close(self, *, cut=False):
        if cut:
            # Drop an unread ACK without trying to negotiate a clean TLS close.
            self.writer.transport.abort()
        else:
            self.writer.close()
        await self.writer.wait_closed()
        self.writer = None
        assert not self.turn("C")

    def send(self, packet):
        if packet:
            self.writer.write(blob(packet))
            return 4 + len(packet)
        return 0

    async def receive(self, kind):
        packet = await asyncio.wait_for(folio.record(self.reader), timeout=3)
        assert packet[:1] == kind, (self.user, self.rev, packet[:1], kind)
        self.mode = packet[22+packet[21]:23+packet[21]] if self.edits else b"F"
        return len(packet)+4 + self.send(self.turn("D", record=packet))

    def edit(self, text):
        assert not self.turn(text=text)
        write = self.turn()
        assert bool(write) == bool(self.writer)
        return self.send(write)


async def wire(folder, packs, size, edits, tls, ca, resume=False):
    ctx = ssl.create_default_context(cafile=str(ca.with_name("cert.pem")))
    book = seed(folder, size, edits, resume)
    server = await asyncio.start_server(book.session, "127.0.0.1", 0, ssl=tls)
    async with contextlib.AsyncExitStack() as stack:
        await stack.enter_async_context(server)
        port = server.sockets[0].getsockname()[1]
        a, b = [Client(stack, pack, user) for pack, user in zip(packs, ("Alice", "Bob"))]
        a.edits = b.edits = edits

        def synced():
            for c in (a,b):
                assert c.rev == book.rev and c.base == c.value == book.body and c.state == 0

        cold = await a.connect(port, ctx)
        await b.connect(port, ctx)
        synced()
        mid = size // 2
        upload = a.edit(book.body[:mid] + "!" + book.body[mid:])
        ack, push = await a.receive(b"A"), await b.receive(b"S")
        synced()
        await b.close()
        current = await b.connect(port, ctx)
        assert not edits or b.mode == b"="
        await b.close()
        for i in range(10):
            a.edit(book.body + str(i))
            await a.receive(b"A")
        missing = await b.connect(port, ctx)
        assert not edits or b.mode == b"P"
        synced()
        report = dict(cold_bytes=cold, upload=upload, ack=ack, push=push, edit_bytes=upload+ack+push,
                      current_bytes=current, ten_missing_bytes=missing)

        # Resume disjoint drafts sequentially. With FOLIO/06 the first
        # reply to each hello already covers that user's offline change.
        await a.close()
        await b.close()
        before = book.body
        a.edit("🌿" + before)
        b.edit(before + "界")
        await a.connect(port, ctx, b"A" if resume else b"S")
        if not resume:
            await a.receive(b"A")
        catchup = await b.connect(port, ctx, b"K" if resume else b"S")
        assert not edits or b.mode == b"P"
        if not resume:
            catchup += await b.receive(b"A")
        report["rebase_bytes"] = catchup + await a.receive(b"S")
        assert book.body == "🌿" + before + "界"
        synced()

        # Both write against the same base. Hold back the first broadcast
        # until the losing peer is pending and then consume the ordered R.
        before = book.body
        a.edit("A" + before)
        await a.receive(b"A")
        b.edit(before + "B")
        await b.receive(b"S")
        await b.receive(b"R")
        await b.receive(b"A")
        await a.receive(b"S")
        assert book.body == "A" + before + "B"
        synced()

        # Same position, different text. Require a human choice.
        await a.close()
        await b.close()
        before = book.body
        a.edit("X" + before)
        b.edit("Y" + before)
        await b.connect(port, ctx, b"A" if resume else b"S")
        if not resume:
            await b.receive(b"A")
        await a.connect(port, ctx, b"R" if resume else b"S")
        assert a.state == 1 and a.value == "X"+before and a.base == "Y"+before
        assert not a.turn(action=3)
        synced()
        # Two distant changes in one submission should skip the middle.
        for sender, peer in ((a,b),(b,a)):
            before = book.body
            upload = sender.edit("+" + before + "-")
            await sender.receive(b"A")
            await peer.receive(b"S")
            assert book.body == "+" + before + "-"
            synced()
            if edits:
                assert upload < 100
            report["distant_upload"] = upload
        if edits:
            await extra_checks(a, b, book, server, ctx, tls, stack)
        await a.close()
        await b.close()
        return report


async def extra_checks(a, b, book, server, ctx, tls, stack):
    # Bob types past his in-flight write, misses the ACK, and the server
    # restarts after Alice changes the other end of the very same line.
    original = book.body
    b.edit("draft " + original)
    await a.receive(b"S")
    assert not b.turn(text="draft é" + original)
    await b.close(cut=True)
    a.edit(book.body.replace("alpha", "alpine"))
    await a.receive(b"A")
    await a.close()
    server.close()
    await server.wait_closed()
    resume = isinstance(book, folio.ResumeNotebook)
    book = type(book)(book.path)
    server = await stack.enter_async_context(await asyncio.start_server(
        book.session, "127.0.0.1", 0, ssl=tls))
    port = server.sockets[0].getsockname()[1]
    await a.connect(port, ctx)
    await b.connect(port, ctx, b"K" if resume else b"S")
    assert b.mode == b"P" and b.state == 2
    await b.receive(b"A")
    await a.receive(b"S")
    assert a.value == b.value == book.body == "draft é" + original.replace("alpha", "alpine")

    # Prefix and suffix cuts through multibyte characters, including deletion.
    for sender, peer in ((a,b),(b,a)):
        for text in ("aáb", "aéb", "aĩb", "ab", "", original):
            sender.edit(text)
            await sender.receive(b"A")
            await peer.receive(b"S")
            assert sender.value == peer.value == book.body == text

    # Exceed history retention with small edits. Recovery uses one snapshot.
    await b.close()
    b.edit("saved " + original)
    for _ in range(33):
        a.edit(book.body+"z")
        await a.receive(b"A")
    await b.connect(port, ctx, b"R" if resume else b"S")
    assert b.mode == b"F" and b.state == 2
    await b.receive(b"A")
    await a.receive(b"S")
    assert a.value == b.value == book.body == "saved " + original + "z"*33

    # Two large replacements are still in history, but exceed one record.
    await a.close()
    for text in ("q"*60000, "🌿"*15000):
        b.edit(text)
        await b.receive(b"A")
    await a.connect(port, ctx)
    assert a.mode == b"F" and a.value == b.value == book.body == "🌿"*15000

    # Matching revision numbers alone are insufficient after a restore.
    await a.close()
    await b.close()
    book.token = os.urandom(16).hex()
    book.body = "different notebook"
    book.history = []
    await a.connect(port, ctx)
    await b.connect(port, ctx)
    assert a.mode == b.mode == b"F" and a.value == b.value == book.body
    if resume:
        await receipt_checks(a, b, book, server, ctx, tls, stack)


async def receipt_checks(a, b, book, server, ctx, tls, stack):
    """Lose the ACK of a transformed proposal, then restart and replay it."""
    port = server.sockets[0].getsockname()[1]
    for client, peer in ((a, b), (b, a)):
        before, rev = book.body, book.rev
        await client.close()
        client.edit(before + "🌊")
        # Two committed patches shift the local offset by different byte counts.
        for prefix in ("🌲", "é"):
            peer.edit(prefix + book.body)
            await peer.receive(b"A")
        book.drop_resume_ack = 1
        await client.open(port, ctx)
        original = client.hello
        assert original[53+original[8]:].startswith(b"+")
        await peer.receive(b"S")
        assert await asyncio.wait_for(client.reader.read(1), 3) == b""
        await client.close()
        assert client.state == 2 and book.rev == rev + 3
        assert book.body == "é🌲" + before + "🌊"
        client.edit(client.value + "!")
        peer.edit("P" + peer.value)
        await peer.receive(b"A")
        await peer.close()
        server.close()
        await server.wait_closed()
        book = folio.ResumeNotebook(book.path)
        server = await stack.enter_async_context(await asyncio.start_server(
            book.session, "127.0.0.1", 0, ssl=tls))
        port = server.sockets[0].getsockname()[1]

        # A worker restored from a pre-send checkpoint might repeat the
        # original proposal, including its old offsets. It must be idempotent.
        reader, writer = await asyncio.open_connection("127.0.0.1", port, ssl=ctx)
        stack.callback(writer.close)
        writer.write(blob(original))
        repeated = await asyncio.wait_for(folio.record(reader), 3)
        assert repeated[:1] == b"K" and book.rev == rev + 4
        writer.close()
        await writer.wait_closed()

        reader, writer = await asyncio.open_connection("127.0.0.1", port, ssl=ctx)
        stack.callback(writer.close)
        writer.write(blob(original[:-4] + "🌱".encode()))
        mismatch = await asyncio.wait_for(folio.record(reader), 3)
        assert mismatch[:1] == b"U" and book.rev == rev + 4
        writer.close()
        await writer.wait_closed()

        await peer.connect(port, ctx)
        await client.connect(port, ctx, b"K")
        assert client.hello[53+client.hello[8]:] == b"?" + original[54+original[8]:94+original[8]]
        assert repeated[-68:-36] == original[54+original[8]:86+original[8]]
        assert struct.unpack("<I",repeated[-36:-32])[0] == rev+3
        await client.receive(b"A")
        await peer.receive(b"S")
        assert client.value == peer.value == book.body == "Pé🌲" + before + "🌊!"
        assert book.rev == rev + 5 and client.state == peer.state == 0

        # Also lose a direct receipt. Reconnecting with just the query
        # should confirm the saved submission without appending it twice.
        before, rev = book.body, book.rev
        await client.close()
        client.edit(before + "a")
        book.drop_resume_ack = 1
        await client.open(port, ctx)
        await peer.receive(b"S")
        assert await asyncio.wait_for(client.reader.read(1), 3) == b""
        await client.close()
        await client.connect(port, ctx, b"K")
        assert client.value == peer.value == book.body == before + "a" and book.rev == rev + 1

        # Input during the first round trip stays ahead of the receipt.
        before = book.body
        await client.close()
        client.edit("draft:" + before)
        await client.open(port, ctx)
        assert not client.turn(text="draft:hello" + before)
        await client.receive(b"A")
        await peer.receive(b"S")
        await client.receive(b"A")
        await peer.receive(b"S")
        assert client.value == peer.value == book.body == "draft:hello" + before
        assert book.rev == rev + 3

    # The write never reached the server. A negative lookup lets the
    # worker submit the saved draft through the normal write path.
    await b.close()
    rev = book.rev
    b.edit(book.body + "X")
    b.reader, b.writer = await asyncio.open_connection("127.0.0.1", port, ssl=ctx)
    stack.callback(b.writer.close)
    assert b.turn("O").startswith(b"FOLIO/06")
    await b.close(cut=True)
    await b.connect(port, ctx, b"N")
    await b.receive(b"A")
    await a.receive(b"S")
    assert book.rev == rev + 1 and book.body == a.value == b.value

    # A decision survives expiry of the text replay history.
    await a.close()
    a.edit("?" + book.body)
    book.drop_resume_ack = 1
    await a.open(port, ctx)
    await b.receive(b"S")
    await a.close(cut=True)
    rev = book.rev
    for _ in range(32):
        b.edit(book.body + "z")
        await b.receive(b"A")
    await a.connect(port, ctx, b"K")
    assert a.state == 0 and a.mode == b"F" and book.rev == rev + 32
    assert a.value == b.value == book.body


async def main():
    if "--drop-ack" in sys.argv and "--resume" not in sys.argv:
        raise SystemExit("use --resume --drop-ack for the lost reply trace")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        tls, ca = folio.local_tls(root)
        for protocol in ((6, 2) if "--resume" in sys.argv else (2, 1)):
            edits, resume = protocol >= 2, protocol == 6
            packs = [folio.package(runtime, 3, edits, resume) for runtime in ("lua", "wasm")]
            if "--window-faults" in sys.argv:
                assert resume
                for fault in ("restore-pair", "unseen", "expired", "rollback"):
                    with contextlib.redirect_stdout(sys.stderr), tempfile.TemporaryDirectory() as folder:
                        result = await native(Path(folder), packs, 2048, True, tls, ca, True, fault=fault)
                    print(json.dumps(dict(fault=fault, **result)), flush=True)
                return
            for size in (2048, 59000):
                report = dict(protocol=protocol, note_bytes=size)
                with contextlib.redirect_stdout(sys.stderr):
                    with tempfile.TemporaryDirectory() as folder:
                        report.update(await wire(Path(folder), packs, size, edits, tls, ca, resume))
                    if "--wire-only" not in sys.argv:
                        with tempfile.TemporaryDirectory() as folder:
                            report.update(await native(Path(folder), packs, size, edits, tls, ca, resume))
                    if resume and "--drop-ack" in sys.argv and "--wire-only" not in sys.argv:
                        with tempfile.TemporaryDirectory() as folder:
                            lost = await native(Path(folder), packs, size, edits, tls, ca, resume, True)
                            report.update(lost_ack_ms=lost["offline_ms"], lost_ack_bytes=lost["race_bytes"])
                print(json.dumps(report), flush=True)


if __name__ == "__main__":
    asyncio.run(main())
