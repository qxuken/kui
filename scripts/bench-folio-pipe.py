# /// script
# dependencies = ["msgpack>=1,<2"]
# ///
"""Run after building the release viewer. Isolate worker latency from frame pacing."""
import json
import statistics
import struct
import subprocess
import sys
import time

import msgpack

sys.dont_write_bytecode = True
import folio


def blob(data):
    return struct.pack("<I", len(data)) + data


def request(codec, seq, size):
    # Alternate the last byte, with the previous value in the accepted draft.
    def value(n):
        return b"a" * (size-1) + bytes([97 + (n & 1)])
    before = value(seq-1)
    text = value(seq)
    draft = bytes(8) + blob(before) + bytes(6)
    session = struct.pack("<BBd", 0, 0, seq - 1 + .32)
    if codec == -1:
        return blob(struct.pack("<cdB", b"T", seq, 4) + b"\x05Alice" + blob(draft) +
                    blob(session) + blob(text) + bytes(9))
    invoke = {"Invoke": dict(id=1, data={"text":text.decode()}, seq=seq, stamp=0)}
    data = dict(codec=codec, seq=seq, base=seq-1, request=invoke, event=ord("T"), time=float(seq),
                flags=4, user="Alice", draft=draft, session=session, record=b"", version=0)
    return blob(b"KMB1" + msgpack.packb(data))


def trial(pack, codec, size, count):
    elapsed = []
    with subprocess.Popen([folio.CLI, "__surface-worker"], stdin=-1, stdout=-1, env={}) as child:
        child.stdin.write(blob(pack))
        for seq in range(1, count + 21):
            packet = request(codec, seq, size)
            start = time.perf_counter_ns()
            child.stdin.write(packet)
            child.stdin.flush()
            n, = struct.unpack("<I", child.stdout.read(4))
            reply = child.stdout.read(n)
            duration = (time.perf_counter_ns() - start) / 1000
            assert len(reply) == n
            if codec >= 0:
                assert reply.startswith([b"KMB1", b"KPB1", b"KMN1", b"KMT1"][codec])
            if seq > 20:
                elapsed.append(duration)
        child.stdin.close()
        assert child.wait() == 0
    return dict(up=len(packet), down=4+n, p50_us=statistics.median(elapsed),
                p95_us=sorted(elapsed)[int(.95*len(elapsed))-1], count=count)


if __name__ == "__main__":
    for runtime in ["lua","wasm"]:
        packs = {abi:folio.package(runtime,abi).read_bytes() for abi in (2,3)}
        for size in [32, 2048, 60000]:
            for label, codec in [("legacy",-1), ("msgpack",0), ("compact",3), ("protobuf",1), ("minimal",2)]:
                data = trial(packs[2 if codec == -1 else 3], codec, size, 200 if size == 60000 else 500)
                print(json.dumps(dict(runtime=runtime, codec=label, size=size, **data)), flush=True)
