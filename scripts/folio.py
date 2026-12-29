#!/usr/bin/env python3
"""Prototype. One local sync service, a remote page and two copies of a local app."""
import argparse
import asyncio
import contextlib
import json
import os
from pathlib import Path
import struct
import subprocess
import zipfile

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / os.environ.get("CARGO_TARGET_DIR", "target")
CLI = TARGET / "release/kui"
SRC = ROOT / "examples/lua/folio"


def package():
    output = TARGET / "folio.kui"
    with zipfile.ZipFile(output, "w") as pack:
        for name in ("surface.json", "main.lua"):
            pack.writestr(zipfile.ZipInfo("app/" + name), (SRC / "client" / name).read_bytes(),
                          compress_type=zipfile.ZIP_DEFLATED)
    return output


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


async def launch(args):
    args.state.mkdir(parents=True, exist_ok=True)
    book = Notebook(args.state / "shared.json")
    service = await asyncio.start_server(book.session, "127.0.0.1", 0)
    address = "127.0.0.1:%d" % service.sockets[0].getsockname()[1]
    print("Folio sync", address, "state", args.state, flush=True)
    pack = package()
    children = []
    async with service:
        try:
            for user, placement, pos in [("Alice", "standalone", "10,48"), ("Bob", "embedded", "690,48")]:
                if args.only and args.only != placement:
                    continue
                env = {**os.environ, "KUI_WINDOW_AT": pos, "KUI_DEMO_USER": user,
                       "KUI_DEMO_SERVICE": address, "KUI_DEMO_DRAFTS": str(args.state / user)}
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
    parser.add_argument("--state", type=Path, default=TARGET / "folio-demo")
    parser.add_argument("--only", choices=["standalone", "embedded"])
    args = parser.parse_args()
    subprocess.run(["cargo", "build", "--locked", "--release", "-p", "kui-cli", "--features", "surface-wasm"],
                   cwd=ROOT, check=True)
    try:
        asyncio.run(launch(args))
    except KeyboardInterrupt:
        pass
