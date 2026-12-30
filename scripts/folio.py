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


def package(runtime, abi=2, incremental=False, resume=False):
    assert not resume or incremental
    client = SRC / "client"
    output = TARGET / (f"folio-{runtime}.kui" if abi == 2 else f"folio-{runtime}-document.kui")
    if incremental:
        output = TARGET / (f"folio-{runtime}-resume.kui" if resume else f"folio-{runtime}-sync.kui")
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
                            *(["--cfg", "incremental_sync"] if incremental else []),
                            *(["--cfg", "resume_sync"] if resume else []),
                            ROOT / "examples/wasm/folio/guest.rs", "-o", path], check=True)
            name, code = "guest.wasm", path.read_bytes()
    else:
        name, code = "main.lua", (client / "main.lua").read_bytes()
        if incremental:
            code = b"local incremental_sync=true\n" + code
        if resume:
            code = b"local resume_sync=true\n" + code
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
        self.clients = {}
        self.trace = None
        self.drop_resume_ack = 0
        data = json.loads(path.read_text()) if path.exists() else (
            1, "Studio", "Morning light at the inlet\nTwo boats by the pier\nWind from the south")
        self.rev, self.author, self.body = data[:3]
        self.token, self.history = data[3:] or (os.urandom(16).hex(), [])

    def persist(self, updated):
        tmp = self.path.with_suffix(".tmp")
        tmp.write_text(json.dumps(updated, ensure_ascii=False))
        tmp.replace(self.path)

    def commit(self, user, text, patch=None, origin=None):
        updated = [self.rev + 1, user, text]
        if patch is not None:
            # Each entry records the identity of its parent. The snapshot and
            # the retained tail always change together, including on restart.
            entry = [self.token, user, patch]
            if origin and origin != self.token:
                entry.append(origin)
            history = self.history + [entry]
            def cost(entry):
                return sum(len(text.encode()) for _, _, text in entry[2])
            total = sum(map(cost, history))
            while len(history) > 32 or total > 131072:
                total -= cost(history.pop(0))
            updated.extend([os.urandom(16).hex(), history])
        self.persist(updated)
        self.rev, self.author, self.body = updated[:3]
        if patch is not None:
            self.token, self.history = updated[3:]
        print(user, "committed revision", self.rev, flush=True)

    def publish(self, writer, kind):
        body, author = self.body.encode(), self.author.encode()
        b = struct.pack("<cIB", kind, self.rev, len(author)) + author + struct.pack("<I", len(body)) + body
        writer.write(struct.pack("<I", len(b)) + b)

    def join(self, hello):
        if hello[:8] != b"FOLIO/01" or len(hello) < 10 or len(hello) != 9 + hello[8]:
            raise ValueError("bad hello")
        return hello[9:].decode(), ()

    def write(self, user, change):
        kind, rev, length = struct.unpack_from("<cII", change)
        if kind != b"W" or length > 60000 or length != len(change) - 9:
            raise ValueError("bad write")
        if rev != self.rev:
            return False, ()
        self.commit(user, change[9:].decode())
        return True, ()

    def resume(self, hello):
        user, cursor = self.join(hello)
        return user, b"S", cursor

    async def session(self, reader, writer):
        user = "unidentified"
        try:
            hello = await record(reader)
            if self.trace and len(hello) >= 9:
                self.trace(hello[9:9+hello[8]].decode(), True, hello)
            revision = self.rev
            user, kind, cursor = self.resume(hello)
            print(user, "connected at revision", self.rev, flush=True)
            if self.drop_resume_ack and self.rev != revision:
                self.drop_resume_ack -= 1
                if not self.drop_resume_ack:
                    print(user, "cut before resume acknowledgement", flush=True)
                    return
            self.clients[writer] = user
            self.publish(writer, kind, *cursor)
            while True:
                change = await record(reader)
                if self.trace:
                    self.trace(user, True, change)
                accepted, cursor = self.write(user, change)
                if accepted:
                    for client in list(self.clients):
                        if not client.is_closing():
                            self.publish(client, b"A" if client == writer else b"S", *cursor)
                else:
                    self.publish(writer, b"R", *cursor)
                await writer.drain()
        except (asyncio.IncompleteReadError, ConnectionError, ValueError, struct.error):
            pass
        finally:
            self.clients.pop(writer, None)
            writer.close()
            print(user, "disconnected", flush=True)


class EditNotebook(Notebook):
    """FOLIO/02 prototype. Serialized commits, one ordered reply per write."""

    def __init__(self, path):
        super().__init__(path)
        self.persist([self.rev, self.author, self.body, self.token, self.history])

    def join(self, hello):
        if hello[:8] != b"FOLIO/02" or len(hello) < 30 or len(hello) != 29 + hello[8]:
            raise ValueError("bad hello")
        return hello[9:-20].decode(), struct.unpack("<I16s", hello[-20:])

    @staticmethod
    def decode_ranges(data):
        count, = struct.unpack_from("B", data)
        if not 1 <= count <= 32:
            raise ValueError("bad splice count")
        ranges, cursor, pos = [], 0, 1
        for _ in range(count):
            start, end, size = struct.unpack_from("<III", data, pos)
            pos += 12
            if not cursor <= start <= end <= 60000 or pos + size > len(data):
                raise ValueError("bad range")
            ranges.append([start, end, data[pos:pos+size].decode()])
            cursor, pos = end, pos + size
        if pos != len(data):
            raise ValueError("bad write size")
        return ranges

    def apply_ranges(self, ranges):
        body, cursor, parts = self.body.encode(), 0, []
        for start, end, insert in ranges:
            if end > len(body) or (end < len(body) and body[end] & 0xc0 == 0x80):
                raise ValueError("invalid UTF-8 boundary")
            parts.extend((body[cursor:start].decode(), insert))
            cursor = end
        return "".join(parts) + body[cursor:].decode()

    def write(self, user, change):
        kind, rev, token = struct.unpack_from("<cI16s", change)
        if kind != b"W":
            raise ValueError("bad write")
        if (rev, token.hex()) != (self.rev, self.token):
            return False, (rev, token)
        ranges = self.decode_ranges(change[21:])
        text = self.apply_ranges(ranges)
        if len(text.encode()) > 60000:
            raise ValueError("bad write size")
        self.commit(user, text, ranges)
        return True, (rev, token)

    def publish(self, writer, kind, rev, token):
        author = self.author.encode()
        header = struct.pack("<cI16sB", kind, self.rev, bytes.fromhex(self.token), len(author)) + author
        missing = self.rev - rev
        if kind == b"A" or (missing == 0 and token.hex() == self.token):
            payload = b"="
        elif 0 < missing <= len(self.history) and self.history[-missing][0] == token.hex():
            edits = bytearray(struct.pack("<cI16s", b"P", rev, token))
            for _, who, ranges, *_ in self.history[-missing:]:
                name = who.encode()
                edits += bytes([len(name)]) + name + bytes([len(ranges)])
                for start, end, text in ranges:
                    data = text.encode()
                    edits += struct.pack("<III", start, end, len(data)) + data
            payload = edits if len(header) + len(edits) <= 65536 else None
        else:
            payload = None
        if payload is None:
            data = self.body.encode()
            payload = b"F" + struct.pack("<I", len(data)) + data
        frame = header + payload
        if self.trace:
            self.trace(self.clients[writer], False, frame)
        print(kind.decode(), chr(payload[0]), rev, "->", self.rev, len(frame) + 4, "bytes", flush=True)
        writer.write(struct.pack("<I", len(frame)) + frame)


class ResumeNotebook(EditNotebook):
    """FOLIO/03. A reconnect may propose a write or ask for its receipt."""

    @staticmethod
    def transform(local, committed):
        # Both batches refer to the same immutable input. Translate only
        # strictly separated ranges. Touching endpoints need client review.
        result = []
        for start, end, text in local:
            shift = 0
            for left, right, insert in committed:
                if right < start:
                    shift += len(insert.encode()) - (right - left)
                elif left <= end:
                    return None
            result.append([start + shift, end + shift, text])
        return result

    def resume(self, hello):
        if hello[:8] != b"FOLIO/03" or len(hello) < 30 or not hello[8]:
            raise ValueError("bad hello")
        stop = 9 + hello[8]
        user = hello[9:stop].decode()
        rev, token = struct.unpack_from("<I16s", hello, stop)
        extra = hello[stop+20:]
        cursor = rev, token
        if not extra:
            return user, b"S", cursor

        # A Folio demo actor has one outstanding proposal per base ID.
        # The origin may differ from the parent of a transformed commit.
        missing = self.rev - rev
        known = ((missing == 0 and self.token == token.hex()) or
                 (0 < missing <= len(self.history) and self.history[-missing][0] == token.hex()))
        query = extra == b"?"
        if not query and extra[:1] != b"+":
            raise ValueError("bad intent")
        if not known:
            return user, b"U" if query else b"R", cursor
        local = None if query else self.decode_ranges(extra[1:])
        for parent, actor, ranges, *origin in self.history[len(self.history)-missing:]:
            source = origin[0] if origin else parent
            if actor == user and source == token.hex():
                if query or local == ranges:
                    return user, b"K", cursor
                return user, b"U", cursor
            if local is not None:
                local = self.transform(local, ranges)
        if local is None:
            return user, b"R", cursor

        # There is no await between checking the history, persisting the
        # transformed commit and enqueuing its push to existing subscribers.
        parent = self.rev, bytes.fromhex(self.token)
        text = self.apply_ranges(local)
        if len(text.encode()) > 60000:
            return user, b"R", cursor
        self.commit(user, text, local, origin=token.hex())
        for peer in list(self.clients):
            if not peer.is_closing():
                self.publish(peer, b"S", *parent)
        return user, b"K" if missing else b"A", cursor


async def launch(args, folder):
    args.state.mkdir(parents=True, exist_ok=True)
    incremental = args.abi == 3 and not args.full_sync
    resume = incremental and not args.cursor_only
    backend = ResumeNotebook if resume else EditNotebook if incremental else Notebook
    book = backend(args.state / "shared.json")
    book.drop_resume_ack = int(args.drop_resume_ack)
    context, root = local_tls(folder)
    service = await asyncio.start_server(book.session, "127.0.0.1", 0, ssl=context)
    address = "127.0.0.1:%d" % service.sockets[0].getsockname()[1]
    print("Folio sync", backend.__name__, address, "state", args.state, flush=True)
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
                    packs[runtime] = package(runtime, args.abi, incremental, resume)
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
    parser.add_argument("--drop-resume-ack", action="store_true", help="cut once after committing a reconnect edit, before replying")
    parser.add_argument("--cursor-only", action="store_true", help="compare FOLIO/02 reconnect before sending edits")
    parser.add_argument("--full-sync", action="store_true", help="compare the original whole-note protocol")
    parser.add_argument("--stateless", action="store_true", help="send full checkpoints and text as in the first ABI 3 experiment")
    parser.add_argument("--abi", type=int, choices=[2, 3], default=3)
    parser.add_argument("--codec", choices=["msgpack","compact","protobuf","minimal"], default="msgpack")
    parser.add_argument("--state", type=Path)
    parser.add_argument("--only", choices=["standalone", "embedded"])
    parser.add_argument("--runtime", default="mixed", choices=["mixed", "swap", "lua", "wasm"])
    args = parser.parse_args()
    if args.drop_resume_ack and (args.abi != 3 or args.full_sync or args.cursor_only):
        parser.error("--drop-resume-ack requires the FOLIO/03 demo")
    if args.abi == 2 and args.codec != "msgpack":
        parser.error("--codec only applies to ABI 3")
    args.retained = args.abi == 3 and args.codec == "msgpack" and not args.stateless
    if not args.state:
        args.state = TARGET / ("folio-workers" if args.abi == 2 else
                               "folio-documents" if args.full_sync else
                               "folio-incremental" if args.cursor_only else "folio-resume")
    print("ABI", args.abi, args.codec if args.abi == 3 else "legacy", "retained" if args.retained else "stateless", flush=True)
    subprocess.run(["cargo", "build", "--locked", "--release", "-p", "kui-cli", "--features", "surface-wasm"],
                   cwd=ROOT, check=True)
    try:
        with tempfile.TemporaryDirectory() as tmp:
            asyncio.run(launch(args, Path(tmp)))
    except KeyboardInterrupt:
        pass
