"""Exercise a real basket change racing the shop's signed font. Run from root."""
from pathlib import Path
import hashlib
import json
import os
import queue
import runpy
import socket
import statistics
import subprocess
import sys
import threading
import time
import tempfile
import zlib

base = Path(__file__).resolve().parent
probe = runpy.run_path(str(base / "probe-remote-link.py"))
cli, shop = probe["CLI"], probe["SHOP"]
send, receive = probe["send"], probe["receive"]
link = cli.parent.parent / "shop-link"


def find_action(n):
    if n.get("props", {}).get("key") == "qty-wake":
        return n["events"]["change"]["id"], int(n["props"]["value"])
    for rows in n.get("groups", {}).values():
        for child in rows:
            found = find_action(child)
            if found:
                return found


def trial(port, tcp):
    with socket.create_connection(("127.0.0.1", port), timeout=6) as sock, sock.makefile("rb") as reader:
        sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        sock.sendall(b"KUI-DOC1")
        assert reader.read(1) == (b"T" if tcp else b"Q")
        send(sock, "FollowLeased")
        while True:
            doc = json.loads(zlib.decompress(receive(reader)))
            send(sock, {"Applied": doc["id"]})
            action = find_action(doc["root"])
            if action:
                action, current = action
                count = 2 if current == 1 else 1
                break
        entry = json.loads(doc["offer"]["body"])["entries"][1]
        blob = bytearray()
        times = {}
        for offset in range(0, entry["size"], 4096):
            send(sock, {"Fetch": dict(index=1, major=entry["major"], digest=entry["digest"], offset=offset)})
            if offset == 0:
                # Put the first font segment on the link before the change.
                time.sleep(.012)
                start = time.perf_counter()
                send(sock, {"Invoke": dict(id=action, seq=1, stamp=1, data={"value": str(count)})})
            while len(blob) <= offset or "basket" not in times:
                frame = receive(reader)
                ms = (time.perf_counter()-start)*1000
                if frame.startswith(b"KAR1"):
                    blob.extend(frame[4:])
                    times.setdefault("chunk", ms)
                    times["font"] = ms
                else:
                    update = json.loads(zlib.decompress(frame))
                    send(sock, {"Applied": update["id"]})
                    if update["ack"] == 1:
                        assert f"${count * 22} USD" in json.dumps(update["root"])
                        times["basket"] = ms
        assert hashlib.sha256(blob).hexdigest() == entry["digest"]
        return times


def run(host_port, tcp, single, loss, rounds):
    args = [link, "-host", host_port]
    for enabled, flag in [(tcp, "-tcp"), (single, "-single"), (loss, "-loss")]:
        if enabled:
            args.append(flag)
    with subprocess.Popen(args, stdout=subprocess.PIPE, text=True) as path:
        try:
            # Bound the wait for proof of the drop if the font or packet sizes change.
            events = queue.Queue()

            def record_events():
                for line in path.stdout:
                    events.put(line)

            threading.Thread(target=record_events, daemon=True).start()
            port = int(events.get(timeout=6).split(":")[-1])
            rows = []
            for _ in range(rounds):
                rows.append(trial(port, tcp))
                assert "ready" in events.get(timeout=6)
                if loss:
                    assert "Dropped one" in events.get(timeout=6)
                time.sleep(.04)
        finally:
            path.terminate()
    print("TCP" if tcp else "QUIC", "one" if single else "split", "loss" if loss else "clean",
          *(f"{key} {statistics.median(r[key] for r in rows):.2f}" for key in ("basket","chunk","font")),
          "basket first", sum(r["basket"] < r["chunk"] for r in rows), "/", rounds, flush=True)


if __name__ == "__main__":
    rounds = int(sys.argv[1]) if len(sys.argv) > 1 else 12
    subprocess.run(["go", "build", "-o", link, "."], cwd=base / "shop-link", check=True)
    with tempfile.TemporaryDirectory() as folder, subprocess.Popen(
        [cli, "serve", shop, "--mode", "document", "--listen", "127.0.0.1:0", "--", "--db", Path(folder) / "shop.sqlite"],
        env={**os.environ,"KUI_RESOURCE_DIR": str(shop / "resources")},
        stderr=subprocess.PIPE, text=True,
    ) as host:
        try:
            port = next(line for line in host.stderr if "Open with kui connect " in line).split("127.0.0.1:")[1].split()[0]
            probe["warm_up"](port)
            for loss in [False, True]:
                for tcp in [False, True]:
                    for single in [True, False]:
                        run(port, tcp, single, loss, rounds)
        finally:
            host.terminate()
