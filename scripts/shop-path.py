# /// script
# requires-python = ">=3.11"
# dependencies = ["aioquic==1.3.0"]
# ///
"""Loopback transport experiment. The two local adapters share a process
so the simulator can turn UDP delivery off without touching the OS network.
The middle hop carries the unmodified document stream over QUIC or TLS.
"""
import asyncio
from datetime import datetime, timedelta, timezone
from pathlib import Path
import ssl
import sys
import tempfile

from aioquic.asyncio import QuicConnectionProtocol, connect, serve
from aioquic.quic.configuration import QuicConfiguration
from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.x509.oid import NameOID

LOOP = "127.0.0.1"
ALPN = ["kui-doc1"]


def identity(folder):
    # Per-run test identity. Only our two adapters trust this certificate.
    key = ec.generate_private_key(ec.SECP256R1())
    name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "localhost")])
    now = datetime.now(timezone.utc)
    cert = (x509.CertificateBuilder().subject_name(name).issuer_name(name)
            .public_key(key.public_key()).serial_number(x509.random_serial_number())
            .not_valid_before(now - timedelta(minutes=1)).not_valid_after(now + timedelta(days=1))
            .add_extension(x509.SubjectAlternativeName([x509.DNSName("localhost")]), critical=False)
            .sign(key, hashes.SHA256()))
    pem = serialization.Encoding.PEM
    chain, secret = folder / "cert.pem", folder / "key.pem"
    chain.write_bytes(cert.public_bytes(pem))
    secret.write_bytes(key.private_bytes(pem, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()))
    return str(chain), str(secret)


async def copy(reader, writer):
    while data := await reader.read(16384):
        writer.write(data)
        await writer.drain()


async def relay(left, right, watch=None):
    tasks = [asyncio.create_task(copy(left[0], right[1])),
             asyncio.create_task(copy(right[0], left[1]))]
    if watch:
        tasks.append(asyncio.create_task(watch()))
    try:
        await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
    finally:
        for task in tasks:
            task.cancel()
        await asyncio.gather(*tasks, return_exceptions=True)
        left[1].close()
        right[1].close()


async def run(host_port, blocked, folder, benchmark=None):
    cert, key = identity(folder)
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(cert, key)
    trust = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    trust.load_verify_locations(cert)
    for ctx in (tls, trust):
        ctx.minimum_version = ssl.TLSVersion.TLSv1_3
        ctx.set_alpn_protocols(ALPN)

    async def host(reader, writer):
        try:
            upstream = await asyncio.open_connection(LOOP, host_port)
            await relay((reader, writer), upstream)
        except OSError:
            writer.close()

    tcp = await asyncio.start_server(host, LOOP, 0, ssl=tls)
    port = tcp.sockets[0].getsockname()[1]

    class Path(QuicConnectionProtocol):
        def datagram_received(self, data, addr):
            if not blocked.exists():
                super().datagram_received(data, addr)

    server = QuicConfiguration(is_client=False, alpn_protocols=ALPN, idle_timeout=9)
    server.load_cert_chain(cert, key)
    quic = await serve(LOOP, port, configuration=server, create_protocol=Path,
                       stream_handler=lambda r, w: asyncio.create_task(host(r, w)))

    async def viewer(reader, writer):
        # A separate connection attempt is always a fresh attach. Never
        # replay application bytes into a fallback after delivery has begun.
        attempted = False
        try:
            config = QuicConfiguration(is_client=True, server_name="localhost",
                                       cafile=cert, alpn_protocols=ALPN, idle_timeout=9)
            try:
                async with connect(LOOP, port, configuration=config, create_protocol=Path,
                                   wait_connected=False) as protocol:
                    protocol.transmit()
                    established = asyncio.create_task(protocol.wait_connected())
                    done, _ = await asyncio.wait([established], timeout=1.2)
                    if not done:
                        established.add_done_callback(lambda t: t.exception() if not t.cancelled() else None)
                        raise TimeoutError
                    established.result()
                    stream = await protocol.create_stream()
                    attempted = True
                    print("QUIC connected", flush=True)
                    writer.write(b"Q")
                    await relay((reader, writer), stream)
                    return
            except OSError as e:
                if attempted:
                    return
                print(f"QUIC unavailable ({type(e).__name__}), trying TCP + TLS", flush=True)

            stream = await asyncio.open_connection(LOOP, port, ssl=trust, server_hostname="localhost")
            writer.write(b"T")
            print("TCP + TLS connected", flush=True)

            async def restored():
                while blocked.exists():
                    await asyncio.sleep(.1)

            await relay((reader, writer), stream, restored if blocked.exists() else None)
        finally:
            writer.close()

    client = await asyncio.start_server(viewer, LOOP, 0)
    print(f"Bridge {LOOP}:{client.sockets[0].getsockname()[1]}", flush=True)
    try:
        async with tcp, client:
            if benchmark:
                await benchmark(port, cert, trust)
            else:
                await client.serve_forever()
    finally:
        quic.close()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir=Path(sys.argv[2]).parent) as tmp:
        asyncio.run(run(int(sys.argv[1]), Path(sys.argv[2]), Path(tmp)))
