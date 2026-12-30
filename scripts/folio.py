#!/usr/bin/env python3
"""Prototype. One local sync service, a remote page and two copies of a local app."""
import argparse
import asyncio
import contextlib
import json
import os
from pathlib import Path
import ssl
import tempfile
import struct
import subprocess
import zipfile

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / os.environ.get("CARGO_TARGET_DIR", "target")
CLI = TARGET / "release/kui"
SRC = ROOT / "examples/lua/folio"


def package(runtime, abi=2):
    client = SRC / "client"
    output = TARGET / (f"folio-{runtime}.kui" if abi == 2 else f"folio-{runtime}-document.kui")
    manifest = json.loads((client / "surface.json").read_text())
    manifest["runtime"] = runtime + ("-reducer" if abi == 3 else "-components")
    manifest["abi"]["major"] = abi
    if abi == 3:
        manifest["optional"].append("storage.private")
    ui = "document.json" if abi == 3 else "controls.json"
    if runtime == "wasm":
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "guest.wasm"
            subprocess.run(["rustc", "--edition=2024", "--target=wasm32-unknown-unknown",
                            "--crate-type=cdylib", "-Copt-level=s", "-Cpanic=abort", "-Cstrip=symbols",
                            ROOT / "examples/wasm/folio/guest.rs", "-o", path], check=True)
            name, code = "guest.wasm", path.read_bytes()
    else:
        name, code = "main.lua", (client / "main.lua").read_bytes()
    with zipfile.ZipFile(output, "w") as pack:
        for member, data in [("surface.json", json.dumps(manifest).encode()),
                             (ui, (client / ui).read_bytes()), (name, code)]:
            pack.writestr(zipfile.ZipInfo("app/" + member), data, compress_type=zipfile.ZIP_DEFLATED)
    return output


def local_tls(folder):
    # A fresh trust anchor per launch, scoped to these viewers. No OS trust changes.
    conf = folder / "local.cnf"
    conf.write_text("""[req]
prompt=no
distinguished_name=demo
x509_extensions=server
[demo]
CN=Folio loopback
[server]
subjectAltName=IP:127.0.0.1
basicConstraints=critical,CA:FALSE
extendedKeyUsage=serverAuth
""")
    key, cert, der = folder / "key.pem", folder / "cert.pem", folder / "root.der"
    subprocess.run(["openssl", "req", "-new", "-newkey", "rsa:2048", "-nodes", "-x509",
                    "-days", "1", "-sha256", "-config", conf, "-keyout", key, "-out", cert],
                   check=True, stderr=subprocess.DEVNULL)
    der.write_bytes(ssl.PEM_cert_to_DER_cert(cert.read_text()))
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(cert, key)
    key.unlink()
    return ctx, der


async def record(reader):
    length, = struct.unpack("<I", await reader.readexactly(4))
    if not 0 < length <= 65536:
        raise ValueError("bad record size")
    return await reader.readexactly(length)


class Notebook:
    def __init__(self, path):
        self.path = path
        self.clients = set()
        self.rev, self.author, self.body = json.loads(path.read_text()) if path.exists() else (
            1, "Studio", "Morning light at the inlet\nTwo boats by the pier\nWind from the south")

    def publish(self, writer, kind):
        body, author = self.body.encode(), self.author.encode()
        b = struct.pack("<cIB", kind, self.rev, len(author)) + author + struct.pack("<I", len(body)) + body
        writer.write(struct.pack("<I", len(b)) + b)

    async def session(self, reader, writer):
        user = "unidentified"
        try:
            hello = await record(reader)
            if hello[:8] != b"FOLIO/01" or len(hello) < 10 or len(hello) != 9 + hello[8]:
                return
            user = hello[9:].decode()
            print(user, "connected at revision", self.rev, flush=True)
            self.clients.add(writer)
            self.publish(writer, b"S")
            while True:
                change = await record(reader)
                kind, rev, length = struct.unpack_from("<cII", change)
                if kind != b"W" or length > 60000 or length != len(change) - 9:
                    return
                if rev != self.rev:
                    self.publish(writer, b"R")
                    print(user, "stale write", rev, "current", self.rev, flush=True)
                    continue
                updated = [self.rev + 1, user, change[9:].decode()]
                tmp = self.path.with_suffix(".tmp")
                tmp.write_text(json.dumps(updated))
                tmp.replace(self.path)
                self.rev, self.author, self.body = updated
                print(user, "committed revision", self.rev, flush=True)
                for client in list(self.clients):
                    if not client.is_closing():
                        self.publish(client, b"A" if client == writer else b"S")
                await writer.drain()
        except (asyncio.IncompleteReadError, ConnectionError, ValueError, struct.error):
            pass
        finally:
            self.clients.discard(writer)
            writer.close()
            print(user, "disconnected", flush=True)


async def launch(args, folder):
    args.state.mkdir(parents=True, exist_ok=True)
    book = Notebook(args.state / "shared.json")
    context, root = local_tls(folder)
    service = await asyncio.start_server(book.session, "127.0.0.1", 0, ssl=context)
    address = "127.0.0.1:%d" % service.sockets[0].getsockname()[1]
    print("Folio sync", address, "state", args.state, flush=True)
    packs = {}
    children = []
    async with service:
        try:
            for user, placement, pos in [("Alice", "standalone", "10,48"), ("Bob", "embedded", "690,48")]:
                if args.only and args.only != placement:
                    continue
                runtime = args.runtime
                if runtime in ("mixed", "swap"):
                    runtime = "lua" if (user == "Alice") == (runtime == "mixed") else "wasm"
                if runtime not in packs:
                    packs[runtime] = package(runtime, args.abi)
                pack = packs[runtime]
                print(user, placement, runtime, pack, flush=True)
                env = {**os.environ, "KUI_DOCUMENT_CODEC": args.codec, "KUI_DEMO_CA": str(root), "KUI_WINDOW_AT": pos, "KUI_DEMO_USER": user,
                       "KUI_DEMO_SERVICE": address, "KUI_DEMO_DRAFTS": str(args.state / user)}
                env.pop("KUI_FOLIO_RETAIN", None)
                if args.retained:
                    env["KUI_FOLIO_RETAIN"] = "1"
                cmd = [CLI, "surface", pack]
                if placement == "embedded":
                    host = await asyncio.create_subprocess_exec(
                        CLI, "serve", SRC / "page", "--mode", "document", "--listen", "127.0.0.1:0",
                        stderr=asyncio.subprocess.PIPE)
                    children.append(host)
                    while line := await host.stderr.readline():
                        if b"Open with kui connect " in line:
                            page = line.split(b"Open with kui connect ")[1].split()[0].decode()
                            break
                        print(line.decode(), end="")
                    else:
                        raise RuntimeError("page host failed")
                    async def log():
                        async for line in host.stderr:
                            print(line.decode(), end="")
                    logger = asyncio.create_task(log())
                    cmd = [CLI, "connect", page, "--mode", "document", "--size", "660x730",
                           "--latency", "350", "--jitter", "35", "--kbps", "256", "--offline", "12000",
                           "--surface", f"Folio={pack}"]
                viewer = await asyncio.create_subprocess_exec(*cmd, env=env)
                children.append(viewer)
            viewers = [p for p in children if not p.stderr]
            results = await asyncio.gather(*(p.wait() for p in viewers))
            if any(results):
                raise SystemExit("viewer failed")
        finally:
            for p in children:
                if p.returncode is None:
                    with contextlib.suppress(ProcessLookupError):
                        p.terminate()
            await asyncio.gather(*(p.wait() for p in children))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stateless", action="store_true", help="send full checkpoints and text as in the first ABI 3 experiment")
    parser.add_argument("--abi", type=int, choices=[2, 3], default=3)
    parser.add_argument("--codec", choices=["msgpack","compact","protobuf","minimal"], default="msgpack")
    parser.add_argument("--state", type=Path)
    parser.add_argument("--only", choices=["standalone", "embedded"])
    parser.add_argument("--runtime", default="mixed", choices=["mixed", "swap", "lua", "wasm"])
    args = parser.parse_args()
    if args.abi == 2 and args.codec != "msgpack":
        parser.error("--codec only applies to ABI 3")
    args.retained = args.abi == 3 and args.codec == "msgpack" and not args.stateless
    if not args.state:
        args.state = TARGET / ("folio-workers" if args.abi == 2 else "folio-documents")
    print("ABI", args.abi, args.codec if args.abi == 3 else "legacy", "retained" if args.retained else "stateless", flush=True)
    subprocess.run(["cargo", "build", "--locked", "--release", "-p", "kui-cli", "--features", "surface-wasm"],
                   cwd=ROOT, check=True)
    try:
        with tempfile.TemporaryDirectory() as tmp:
            asyncio.run(launch(args, Path(tmp)))
    except KeyboardInterrupt:
        pass
