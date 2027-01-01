# /// script
# requires-python = ">=3.11"
# dependencies = ["msgpack>=1,<2"]
# ///
"""uv run scripts/probe-preferences.py — compare real server and child frames."""
import contextlib
import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import tomllib
import zlib

import msgpack

sys.dont_write_bytecode = True
import preferences as demo


def record(data):
    return struct.pack("<I", len(data)) + data


@contextlib.contextmanager
def stream(folder, local):
    config = folder / "settings.toml"
    with contextlib.ExitStack() as stack:
        if local:
            child = subprocess.Popen([demo.CLI, "__surface-worker"], stdin=-1, stdout=-1,
                                     env={"KUI_DOCUMENT_CONFIG": str(config)})
        else:
            child = subprocess.Popen([demo.CLI, "serve", demo.APP, "--mode", "document",
                                      "--listen", "127.0.0.1:0", "--", "--config", config], stderr=-1)
        stack.callback(child.wait)
        stack.callback(child.terminate)
        if local:
            writer, reader = child.stdin, child.stdout
            writer.write(record(demo.package(folder).read_bytes()))
        else:
            for line in child.stderr:
                if b"Open with kui connect " in line:
                    address = line.split(b"Open with kui connect ")[1].split()[0]
                    break
            else:
                raise RuntimeError("server stopped")
            sock = stack.enter_context(socket.create_connection(("127.0.0.1", int(address.split(b":")[1])), 5))
            reader = writer = stack.enter_context(sock.makefile("rwb"))
            writer.write(b"KUI-DOC1")
        yield writer, reader, config


def nodes(root):
    yield root
    for group in root.get("groups", {}).values():
        for child in group:
            yield from nodes(child)


def trace(folder, binary, slots, local=False):
    sizes = []
    with stream(folder, local) as (writer, reader, config):
        def send(value):
            payload = b"KMB1" + msgpack.packb(value) if binary else json.dumps(value).encode()
            writer.write(record(payload))
            writer.flush()

        def receive(seq):
            length, = struct.unpack("<I", reader.read(4))
            body = reader.read(length)
            if binary:
                assert body[:4] == (b"KMB1" if local else b"KMZ1")
                raw = body[4:] if local else zlib.decompress(body[4:])
                frame = msgpack.unpackb(raw)
            else:
                raw = zlib.decompress(body)
                frame = json.loads(raw)
            sizes.append((len(raw), length + 4))
            assert (frame["id"], frame["ack"]) == (seq + 1, seq), frame.keys()
            if not local:
                send({"Applied": frame["id"]})
            return frame["root"]

        send("FollowSlots" if slots else "Follow")
        tree = receive(0)
        actions = {n["props"]["key"]: n["events"] for n in nodes(tree) if n.get("events")}
        assert len(actions) == 14
        for seq, (key, event, data) in enumerate([
            ("device_name", "change", {"text": "Travel"}),
            ("device_name", "change", {"text": "Travel A"}),
            ("open_at_login", "toggle", {"on": False}),
            ("menu", "menu", {"item": "save"}),
        ], 1):
            send({"Invoke": dict(id=actions[key][event]["id"], data=data, seq=seq, stamp=seq)})
            delta = receive(seq)
            assert delta["base"] == seq
            if seq == 2:
                assert ("Slots" in str(delta)) == slots
                assert "Travel A" in str(delta)
        saved = tomllib.loads(config.read_text())
        assert saved["device_name"] == "Travel A" and saved["open_at_login"] is False
    if local:
        with stream(folder, local) as (writer, reader, _):
            send("FollowSlots")
            props = {n.get("props", {}).get("key"): n.get("props", {}) for n in nodes(receive(0))}
            assert props["device_name"]["value"] == "Travel A" and not props["open_at_login"]["on"]
            sizes.pop()
    return sizes, saved


if __name__ == "__main__":
    demo.build()
    expected = None
    print("Bytes (raw / framed)          open      first edit   next edit    toggle       save")
    for label, params in [
        ("JSON legacy", (False, False)), ("MessagePack legacy", (True, False)),
        ("JSON slots", (False, True)), ("MessagePack slots", (True, True)),
        ("Worker slots", (True, True, True)),
    ]:
        with tempfile.TemporaryDirectory() as folder:
            sizes, saved = trace(Path(folder), *params)
            if expected is None:
                expected = saved
            assert expected == saved
            print(f"{label:22}", *(f"{raw:5}/{wire:<5}" for raw, wire in sizes))
