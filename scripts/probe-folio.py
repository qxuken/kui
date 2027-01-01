# /// script
# dependencies = ["msgpack>=1,<2"]
# ///
"""Replay identical app events through both production-shaped child pipes."""
from contextlib import ExitStack
import struct
import json
import subprocess
import sys

sys.dont_write_bytecode = True
import folio


def blob(b):
    return struct.pack("<I", len(b)) + b


def string(b):
    return bytes([len(b)]) + b


def snapshot(rev, body, who=b"Bob", kind=b"S"):
    return kind + struct.pack("<I", rev) + string(who) + blob(body)


def response(child):
    prefix = child.stdout.read(4)
    if not prefix:
        raise RuntimeError("worker stopped")
    n, = struct.unpack("<I", prefix)
    data = child.stdout.read(n)
    assert len(data) == n
    return data


def apply(node, edit):
    if "Replace" in edit:
        node.clear()
        node.update(edit["Replace"])
    elif "Properties" in edit:
        node["props"].update(edit["Properties"])
    else:
        for index, change in edit["Children"]:
            apply(node["groups"][""][index], change)


def walk(node):
    yield node
    for group in node.get("groups", {}).values():
        for child in group:
            yield from walk(child)


def patch_bytes(base, changes):
    for c in reversed(changes):
        base = base[:c["at"]] + c["data"] + base[c["end"]:]
    return base


def pending(data):
    if data.startswith(b"KED2") and data[4] == 1:
        n, = struct.unpack_from("<I", data, 5)
        return data[13+n:].decode()
    if not data.startswith(b"KED3"):
        return None
    import msgpack
    data, value, ready, seq = data[4:], b"", False, 0
    while len(data) >= 4:
        n, = struct.unpack_from("<I", data)
        if len(data) < n + 4:
            break
        assert data[4:8] == b"KMB1"
        entry = msgpack.unpackb(data[8:4+n])
        assert entry["base"] == seq
        value = patch_bytes(value, entry["text"])
        ready = entry["pending"]
        data = data[4+n:]
        seq += 1
    return value.decode() if ready else None


retained = "--retained" in sys.argv
document = retained or "--document" in sys.argv


def replay(children, documents):
    draft = session = b""
    turns = 0
    root = None

    def step(event=b"T", value=None, record=b"", action=b"", version=0, flags=3):
        nonlocal turns, draft, session, root
        turns += 1
        request = (struct.pack("<cdB", event, float(turns), flags | (4 if value is not None else 0))
                   + string(b"Alice") + blob(draft) + blob(session) + blob(value or b"")
                   + blob(record) + string(action) + struct.pack("<I", version))
        for child in children:
            child.stdin.write(blob(request))
            child.stdin.flush()
        a, b = map(response, children)
        assert a == b, f"runtime divergence at turn {turns}"
        if documents:
            import msgpack
            req = "FollowSlots" if event == b"I" else None
            if value is not None or action:
                key = {b"":1,b"keep":2,b"use":3,b"both":4}[action]
                req = {"Invoke":dict(id=key, data=None if action else {"text":value.decode()},
                                      seq=turns, stamp=0)}
            turn = dict(codec=0, seq=turns, base=turns-1, request=req, event=event[0],
                        time=float(turns), flags=flags, user="Alice", draft=draft, session=session,
                        record=record, version=version)
            if retained:
                turn.update(retain=1, draft=b"", session=b"")
                if value is not None:
                    edit = next(n for n in walk(root) if n["kind"] == "Edit")["props"]
                    req["Invoke"]["data"] = dict(start=0, end=len(edit["value"].encode()), insert=value.decode())
                    edit["value"] = value.decode()
            for child in documents:
                child.stdin.write(blob(b"KMB1" + msgpack.packb(turn)))
                child.stdin.flush()
            left, right = map(response, documents)
            assert left == right and left[:4] == b"KMB1"
            reply = msgpack.unpackb(left[4:])
            view = reply.pop("view")
            if retained:
                assert reply.pop("base") == turns-1
                effects = reply
                effects["save"] = patch_bytes(draft, effects.pop("changes"))
            else:
                effects = reply["effects"]
            assert view["id"] == view["ack"] == turns
            if root is None:
                root = view["root"]
            else:
                assert view["root"]["base"] == turns-1
                apply(root, view["root"]["edit"])
        offset = 8

        def read():
            nonlocal offset
            n, = struct.unpack_from("<I", a, offset)
            offset += 4 + n
            return a[offset - n:offset]

        draft, session, out = read(), read(), read()
        offset += 4
        fields = {}
        while offset < len(a):
            n = a[offset]
            offset += 1
            key = a[offset:offset+n].decode()
            offset += n
            fields[key] = read()
        if documents:
            expected = dict(save=draft, send=out, wake=struct.unpack_from("<d",a)[0],
                            version=struct.unpack_from("<I",a,20+len(draft)+len(session)+len(out))[0])
            if not retained:
                expected["session"] = session
            assert effects == expected, turns
            props = [n.get("props",{}).get("value") for n in walk(root)]
            for key, data in fields.items():
                if data or key == "value":
                    assert data.decode() in props, (turns,key)
            assert next(n for n in walk(root) if n["kind"]=="Edit")["props"]["value"] == fields["value"].decode()
        return fields, out

    step(b"I", flags=0)
    assert step(b"O")[1] == b"FOLIO/01" + string(b"Alice")
    step(b"D", record=snapshot(1, b"a\nb"))
    step(value=b"x\nb")
    assert step()[1] == b"W" + struct.pack("<I", 1) + blob(b"x\nb")
    step(value=b"xx\nb")
    step(b"C", flags=0)
    session = b""
    step(b"O")
    fields, out = step(b"D", record=snapshot(2, b"x\nb", b"Alice"))
    assert fields["value"] == b"xx\nb" and out.endswith(b"xx\nb")
    fields, out = step(b"D", record=snapshot(3, b"x\ny", kind=b"R"))
    assert fields["value"] == b"xx\ny" and out.endswith(b"xx\ny")
    fields, out = step(b"D", record=snapshot(4, b"zz\ny", kind=b"R"))
    assert fields["conflict"] and not out
    assert not step(action=b"both", version=3)[1]
    assert step(action=b"both", version=4)[1].endswith(b"zz\ny\n\nxx\ny")
    step(b"D", record=snapshot(5, b"zz\ny\n\nxx\ny", b"Alice", b"A"))
    for val in ["", "á 中 🪴", "w " * 30000, "a" * 60001]:
        data = val.encode()
        assert step(value=data)[0]["value"] == data
        result, wire = step()
        if len(data) > 60000:
            assert not wire
        else:
            assert wire.endswith(blob(data))
            step(b"D", record=snapshot(6, data, b"Alice", b"A"))
    # Each side is valid alone, but their concatenation exceeds the draft limit.
    step(value=b"m"*80000)
    fields, out=step(b"D", record=snapshot(7,b"s"*60000))
    assert fields["conflict"] and not out
    fields, out=step(action=b"both",version=7)
    assert fields["value"]==b"m"*80000 and b"128 KiB" in fields["conflict"] and not out
    step(value=b"short")
    fields, out=step(action=b"both",version=7)
    assert fields["value"]==b"s"*60000+b"\n\nshort" and not fields["conflict"]
    print(f"{turns} identical proposals including reconnect, stale writes, conflict, Unicode and size limits")


if __name__ == "__main__":
    with ExitStack() as stack:
        workers, documents = [], []
        for abi in ([2,3] if document else [2]):
            for runtime in ["lua", "wasm"]:
                child = stack.enter_context(subprocess.Popen(
                    [folio.CLI, "__surface-worker"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env={}))
                child.stdin.write(blob(folio.package(runtime,abi).read_bytes()))
                child.stdin.flush()
                (workers if abi==2 else documents).append(child)
        replay(workers, documents)


def recovery(runtime, abi):
    import os
    import tempfile
    import time
    from pathlib import Path

    with tempfile.TemporaryDirectory() as folder:
        cmd = [folio.CLI, "__surface-bench", folio.package(runtime,abi)]
        env = {**os.environ, "KUI_DEMO_DRAFTS": folder}
        if retained:
            env["KUI_FOLIO_RETAIN"] = "1"
        with subprocess.Popen(cmd, stderr=subprocess.PIPE, env={**env, "KUI_BENCH_SLOW": "1"}) as child:
            while True:
                line = child.stderr.readline()
                if not line:
                    raise RuntimeError("native trace did not start")
                if b"editor trace started" in line:
                    break
            end = time.monotonic() + 1.5
            while time.monotonic() < end:
                files = [p for p in Path(folder).iterdir() if not p.name.startswith(".")]
                if files and pending(files[0].read_bytes()):
                    child.kill()  # only this test's headless viewer
                    break
                time.sleep(.003)
            else:
                raise RuntimeError("no pending draft saved")
        data = files[0].read_bytes()
        text = pending(data)
        if retained:
            # Simulate a torn append after a complete pending edit.
            with files[0].open("ab") as f:
                f.write(blob(b"KMB1incomplete")[:-4])
        assert text.startswith("Folio draft") and len(text) > 64 * len("Folio draft with native input.\n")
        subprocess.run(cmd, check=True, env={**env, "KUI_BENCH_RESTORE": text})


if __name__ == "__main__":
    for name in ["lua", "wasm"]:
        recovery(name,3 if document else 2)
        if retained:
            import tempfile
            import os
            with tempfile.TemporaryDirectory() as folder:
                run = subprocess.run([folio.CLI,"__surface-bench",folio.package(name,3)],
                    env={**os.environ,"KUI_FOLIO_RETAIN":"1","KUI_BENCH_CRASH":"1","KUI_DEMO_DRAFTS":folder},
                    check=True,capture_output=True,text=True,timeout=15)
                stats=json.loads(run.stdout.splitlines()[-1])
                assert stats["restarts"]==1 and stats["bytes"]==2107
                assert "injecting crash" in run.stderr and run.stderr.count("started pid")==2
                expected = "Folio draft with native input.\n"*64 + "".join("ab écd界 "[i % 8] for i in range(90))
                subprocess.run([folio.CLI,"__surface-bench",folio.package(name,3)], check=True,
                               env={**os.environ,"KUI_FOLIO_RETAIN":"1","KUI_DEMO_DRAFTS":folder,
                                    "KUI_BENCH_RESTORE":expected})
                print(name, "worker restarted once, 90 edits intact,", stats["bytes"], "bytes, first accepted frame",
                      round(stats["recovery_ms"],1), "ms")
