# /// script
# requires-python = ">=3.11"
# dependencies = ["aioquic==1.3.0"]
# ///
"""Build release kui-cli, then uv run --script scripts/bench-shop-path.py."""
import asyncio
from contextlib import asynccontextmanager
import hashlib
import json
import os
from pathlib import Path
import runpy
import statistics
import struct
import subprocess
import tempfile
import time
import zlib

from aioquic.asyncio import QuicConnectionProtocol, connect, serve
from aioquic.quic.configuration import QuicConfiguration

base = Path(__file__).parent
path = runpy.run_path(str(base / "shop-path.py"))
shop = runpy.run_path(str(base / "probe-remote-link.py"))
LOOP, ALPN = path["LOOP"], path["ALPN"]
now = time.perf_counter


def report(name, samples):
    data = sorted(samples)
    print(f"{name:28} n={len(data):4}  median={statistics.median(data):8.3f}  "
          f"p95={data[(95*len(data)-1)//100]:8.3f} ms", flush=True)


def config(cert):
    return QuicConfiguration(is_client=True, server_name="localhost", cafile=cert, alpn_protocols=ALPN)


@asynccontextmanager
async def connection(kind, port, cert, trust):
    if kind == "QUIC":
        async with connect(LOOP, port, configuration=config(cert)) as peer:
            yield await peer.create_stream()
    else:
        reader, writer = await asyncio.open_connection(LOOP, port, ssl=trust, server_hostname="localhost")
        try:
            yield reader, writer
        finally:
            writer.close()
            await writer.wait_closed()


async def actual(port, cert, trust):
    kinds = ["QUIC", "TLS/TCP"]
    data = {k: {m: [] for m in ["connect", "first document", "4 asset chunks", "echo"]} for k in kinds}
    for iteration in range(32):
        for kind in kinds:
            log = data[kind] if iteration >= 2 else {m: [] for m in data[kind]}
            start = now()
            async with connection(kind, port, cert, trust) as (reader, writer):
                log["connect"].append((now()-start)*1000)

                def send(obj):
                    buf = json.dumps(obj, separators=(",", ":")).encode()
                    writer.write(struct.pack("<I", len(buf)) + buf)

                async def receive():
                    size, = struct.unpack("<I", await reader.readexactly(4))
                    return await reader.readexactly(size)

                writer.write(b"KUI-DOC1")
                send("FollowLeased")
                while True:
                    snap = json.loads(zlib.decompress(await receive()))
                    send({"Applied": snap["id"]})
                    if "qty-wake" in json.dumps(snap["root"]):
                        break
                log["first document"].append((now()-start)*1000)
                entries = json.loads(snap["offer"]["body"])["entries"]
                t = now()
                chunks = 0
                for i, entry in enumerate(entries):
                    blob = bytearray()
                    for offset in range(0, entry["size"], 4096):
                        send({"Fetch": dict(index=i, major=entry["major"], digest=entry["digest"], offset=offset)})
                        packet = await receive()
                        assert packet.startswith(b"KAR1")
                        chunks += 1
                        blob.extend(packet[4:])
                    assert hashlib.sha256(blob).hexdigest() == entry["digest"]
                assert chunks == 4
                log["4 asset chunks"].append((now()-t)*1000)
                for seq in range(1, 11):
                    t = now()
                    send({"Probe": seq})
                    assert await receive() == b"KPE1" + struct.pack("<Q", seq)
                    log["echo"].append((now()-t)*1000)
                writer.close()
            # Let the single-seat host see EOF before timing the next visitor.
            await asyncio.sleep(.05)
        kinds.reverse()
    for kind, metrics in data.items():
        for name, values in metrics.items():
            report(kind + " " + name, values)


async def interference(folder):
    # Isolate stream ordering. Delay both directions and drop one bulk datagram.
    # The tiny reply follows in a separate datagram on the same connection.
    cert, key = path["identity"](folder)
    loop = asyncio.get_running_loop()
    class Lag(QuicConnectionProtocol):
        drop = False
        def datagram_received(self, data, addr):
            if self.drop and len(data) >= 1100:
                self.drop = False
                return
            loop.call_later(.020, super().datagram_received, data, addr)

    server = QuicConfiguration(is_client=False, alpn_protocols=ALPN)
    server.load_cert_chain(cert, key)
    peers = asyncio.Queue()
    listener = await serve(LOOP, 0, configuration=server, create_protocol=Lag,
                           stream_handler=lambda r, w: peers.put_nowait((r, w)))
    port = listener._transport.get_extra_info("sockname")[1]
    try:
        for drop in [False, True]:
            for split in [False, True]:
                times = []
                for _ in range(15):
                    async with connect(LOOP, port, configuration=config(cert), create_protocol=Lag) as c:
                        bulk, a = await c.create_stream()
                        a.write(b'a')
                        inbound, first = await peers.get()
                        await inbound.readexactly(1)
                        if split:
                            small, b = await c.create_stream()
                            b.write(b'b')
                            inbound, second = await peers.get()
                            await inbound.readexactly(1)
                        else:
                            small, second = bulk, first
                        c.drop = drop
                        first.write(b'x'*8192)
                        await asyncio.sleep(.001)
                        t = now()
                        second.write(b'y')
                        if not split:
                            await bulk.readexactly(8192)
                        assert await small.readexactly(1) == b'y'
                        times.append((now()-t)*1000)
                        if split:
                            await bulk.readexactly(8192)
                        assert not c.drop
                        a.close()
                        if split:
                            b.close()
                        first.close()
                        second.close()
                report(f"QUIC {'split' if split else 'one stream'} {'loss' if drop else 'clean'}", times)
    finally:
        listener.close()


async def main(folder):
    with subprocess.Popen(
        [shop["CLI"], "serve", shop["SHOP"], "--mode", "document", "--listen", "127.0.0.1:0", "--", "--db", folder / "shop.sqlite"],
        env={**os.environ, "KUI_RESOURCE_DIR": str(shop["SHOP"] / "resources")},
        stderr=subprocess.PIPE, text=True,
    ) as host:
        try:
            for line in host.stderr:
                if "Open with kui connect " in line:
                    port = int(line.split("Open with kui connect ")[1].split()[0].split(":")[1])
                    shop["warm_up"](port)
                    await path["run"](port, folder / "block", folder, actual)
                    break
            else:
                raise SystemExit("Shop failed to listen")
        finally:
            host.terminate()
    await interference(folder)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        asyncio.run(asyncio.wait_for(main(Path(tmp)), 100))
