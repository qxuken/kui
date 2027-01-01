#!/usr/bin/env python3
"""Loopback research probe for the shop. Build kui-cli in release mode first.

Run against a private host only. Measure single-viewer attachment while the
previous socket stays quiet. Compare two request schedules on the real asset
frames using a deterministic serialization model, without a GUI or real loss.
"""
import hashlib
import json
import os
from pathlib import Path
import select
import socket
import struct
import subprocess
import time
import tempfile
import zlib

ROOT = Path(__file__).resolve().parents[1]
SHOP = ROOT / "addons/kit/samples/shop"
CLI = ROOT / os.environ.get("CARGO_TARGET_DIR", "target") / "release" / ("kui.exe" if os.name == "nt" else "kui")


def send(sock, req):
    body = json.dumps(req, separators=(",", ":")).encode()
    sock.sendall(struct.pack("<I", len(body)) + body)
    return len(body) + 4


def receive(reader):
    size, = struct.unpack("<I", reader.read(4))
    frame = reader.read(size)
    assert len(frame) == size
    return frame


def attach(addr):
    sock = socket.create_connection(addr, timeout=5)
    sock.sendall(b"KUI-DOC1")
    send(sock, "Attach")
    return sock


def root(sock, reader):
    offer = None
    while True:
        view = json.loads(zlib.decompress(receive(reader)))
        send(sock, {"Applied": view["id"]})
        offer = view.get("offer", offer)
        if "qty-wake" in json.dumps(view["root"]):
            return offer


def warm_up(port):
    # Wait for the ledger restore before timing a leased (delta) subscriber.
    with attach(("127.0.0.1", int(port))) as sock, sock.makefile("rb") as reader:
        root(sock, reader)


def resources(sock, reader, offer, pipelined):
    requests, data, pairs = [], {}, []
    items = json.loads(offer["body"])["entries"]
    for index, item in enumerate(items):
        data[index] = bytearray()
        for offset in range(0, item["size"], 4096):
            requests.append(dict(index=index, major=item["major"], digest=item["digest"], offset=offset))

    def fetch(req):
        return send(sock, {"Fetch": req})

    pending = [fetch(req) for req in requests] if pipelined else []
    for i, req in enumerate(requests):
        sent = pending[i] if pipelined else fetch(req)
        chunk = receive(reader)
        assert chunk.startswith(b"KAR1")
        data[req["index"]].extend(chunk[4:])
        pairs.append((sent, len(chunk) + 4))
    for index, item in enumerate(items):
        assert hashlib.sha256(data[index]).hexdigest() == item["digest"]
    return pairs


def cost(pairs, one_way, kbps, pipelined):
    # Independent upload/download FIFO queues, zero jitter and processing.
    up = down = 0
    for request, reply in pairs:
        if not pipelined and down:
            up = down + one_way
        up += request * 8 / kbps
        down = max(down, up + one_way) + reply * 8 / kbps
    return round(down + one_way)


def probe(addr):
    with attach(addr) as first, first.makefile("rb") as reader:
        offer = root(first, reader)
        for pipelined in (False, True):
            pairs = resources(first, reader, offer, pipelined)
            print("pipelined" if pipelined else "serial", pairs, flush=True)
            for latency, kbps in [(350, 256), (1100, 64)]:
                print(f"  {latency} ms each way, {kbps} kbps: modeled {cost(pairs, latency, kbps, pipelined)} ms", flush=True)
        with attach(addr) as second, second.makefile("rb") as replacement:
            start = time.monotonic()
            ready = select.select([second], [], [], 32)[0]
            print(f"Replacement socket readable after {time.monotonic() - start:.2f} s? {bool(ready)}", flush=True)
            released = time.monotonic()
            reader.close()
            first.close()
            root(second, replacement)
            print(f"Replacement document after release: {(time.monotonic() - released)*1000:.1f} ms")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder, subprocess.Popen(
        [CLI, "serve", SHOP, "--mode", "document", "--listen", "127.0.0.1:0", "--", "--db", Path(folder) / "shop.sqlite"],
        env={**os.environ, "KUI_RESOURCE_DIR": str(SHOP / "resources")},
        stderr=subprocess.PIPE, text=True,
    ) as host:
        try:
            for line in host.stderr:
                if "Open with kui connect " in line:
                    ip, port = line.split("Open with kui connect ")[1].split()[0].split(":")
                    probe((ip, int(port)))
                    break
            else:
                raise SystemExit("Shop failed to listen")
        finally:
            host.terminate()
