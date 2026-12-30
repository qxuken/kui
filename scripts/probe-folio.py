"""Replay identical app events through both production-shaped child pipes."""
from contextlib import ExitStack
import struct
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


def replay(children):
    draft = session = b""
    turns = 0

    def step(event=b"T", value=None, record=b"", action=b"", version=0, flags=3):
        nonlocal turns, draft, session
        turns += 1
        request = (struct.pack("<cdB", event, float(turns), flags | (4 if value is not None else 0))
                   + string(b"Alice") + blob(draft) + blob(session) + blob(value or b"")
                   + blob(record) + string(action) + struct.pack("<I", version))
        for child in children:
            child.stdin.write(blob(request))
            child.stdin.flush()
        a, b = map(response, children)
        assert a == b, f"runtime divergence at turn {turns}"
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
    print(f"{turns} identical proposals including reconnect, stale writes, conflict, Unicode and size limits")


if __name__ == "__main__":
    with ExitStack() as stack:
        workers = []
        for runtime in ["lua", "wasm"]:
            child = stack.enter_context(subprocess.Popen(
                [folio.CLI, "__surface-worker"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env={}))
            child.stdin.write(blob(folio.package(runtime).read_bytes()))
            child.stdin.flush()
            workers.append(child)
        replay(workers)


def recovery(runtime):
    import os
    import tempfile
    import time
    from pathlib import Path

    with tempfile.TemporaryDirectory() as folder:
        cmd = [folio.CLI, "__surface-bench", folio.package(runtime)]
        env = {**os.environ, "KUI_DEMO_DRAFTS": folder}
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
                if files and files[0].read_bytes()[:5] == b"KED2\x01":
                    child.kill()  # only this test's headless viewer
                    break
                time.sleep(.003)
            else:
                raise RuntimeError("no pending draft saved")
        data = files[0].read_bytes()
        assert data[:5] == b"KED2\x01"
        n, = struct.unpack_from("<I", data, 5)
        text = data[13+n:].decode()
        assert text.startswith("Folio draft") and len(text) > 64 * len("Folio draft with native input.\n")
        subprocess.run(cmd, check=True, env={**env, "KUI_BENCH_RESTORE": text})


if __name__ == "__main__":
    for name in ["lua", "wasm"]:
        recovery(name)
