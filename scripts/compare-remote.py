#!/usr/bin/env python3
"""Compare remote Preferences or run --console, --chat, --chat --pair, --shop or --checklist."""

from contextlib import closing
import os
from pathlib import Path
import signal
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
SAMPLES = ROOT / "addons/kit/samples"
DEFAULTS = ["--latency", "100", "--jitter", "35", "--kbps", "256", "--offline", "8000"]


def log(mode, stream):
    for line in stream:
        print(f"[{mode}] {line}", end="", flush=True)


def listen(start, app, mode, args, address="127.0.0.1:0"):
    server = start("serve", app, "--mode", mode, "--listen", address, "--", *args)
    for line in server.stderr:
        print(f"[{mode}] {line}", end="", flush=True)
        if "Open with kui connect " in line:
            addr = line.split("Open with kui connect ")[1].split()[0]
            threading.Thread(target=log, args=(mode, server.stderr), daemon=True).start()
            return server, addr
    raise SystemExit(f"{mode} server exited before listening")


def snapshot(ledger, dest):
    # Take the baseline after the app has opened its journal and before
    # attaching viewers. Never restore over a user's database.
    witness = Path(str(ledger)+".witness")
    for _ in range(100):
        # Opening another connection during the switch from WAL to DELETE
        # would keep a shared lock on the old journal.
        if witness.exists() and witness.stat().st_size and not Path(str(ledger)+"-wal").exists():
            with closing(sqlite3.connect(ledger)) as db:
                if db.execute("SELECT 1 FROM sqlite_master WHERE name='receipt_head'").fetchone():
                    with closing(sqlite3.connect(dest)) as stale:
                        db.backup(stale)
                    return
        time.sleep(.05)
    raise SystemExit("Timed out waiting for receipt history")


def client_args(args):
    # Client names can be identical to launcher flags, including --help.
    flags, client = [], []
    args = iter(args)
    for arg in args:
        if arg == "--client":
            name = next(args, None)
            if name is None:
                raise SystemExit("--client requires a name")
            client = [arg, name]
        else:
            flags.append(arg)
    return flags, client


def main():
    flags, client = client_args(sys.argv[1:])
    if "--help" in flags or "-h" in flags:
        print(__doc__)
        print("--shared sqlite|wal|weekend uses an independent mailbox and per-client observation stores.")
        print("Add --prefetch to shared chat, or --confirm-publication to shared shop.")
        print("Use --drop-publication-ack with --confirm-publication to lose the first acknowledgement.")
        print("Shop --handoff with --shared and --restore-pair opens Bob on a stale host after Alice closes.")
        print("Pass kui connect options to the viewer(s). Preferences defaults:", *DEFAULTS)
        print("Chat/shop --rollback switches F7 between a stale backup and the current database.")
        print("Chat/shop --restore-pair restores both server files together. F7 again returns to the original.")
        print("Set KUI_RECEIPT_LIMIT to the number of decisions retained. Default 64, zero expires immediately.")
        print("Chat --ledger PATH keeps the journal and viewer outboxes across launches.")
        print("Shop: --cold uses a private empty cache, --basic skips resources and local play, --layout-major 1 simulates a mismatch.")
        print("Shop: --ledger PATH keeps orders across runs. Review offers two host crash points.")
        print("Shop: Solar Shift runs in a worker. --inline-guest compares the original trusted Lua VM. F7 restarts the host.")
        print("Shop: --transport tries QUIC then TCP + TLS (requires uv). F8 toggles simulated UDP loss.")
        print("Shop: --split or --single-stream uses the Go IP simulator. Add --tcp or --drop-font for matched loss.")
        print("Shop: --polled compares previous input scheduling. --wasm runs the local Wasm edition.")
        print("Individual samples use 350 ms latency and a 12000 ms outage.")
        return
    pair = "--pair" in flags
    if pair:
        flags.remove("--pair")
        if "--chat" not in flags or client:
            raise SystemExit("--pair uses --chat and assigns the two client names.")
    sizes = {"--shop": "1060x730", "--chat": "1100x780", "--checklist": "780x580", "--console": "1060x790"}
    selected = [flag for flag in flags if flag in sizes]
    if len(selected) > 1 or "--mode" in flags:
        raise SystemExit("The launcher chooses the mode. Pick one of --console, --chat, --shop or --checklist.")
    sample = selected[0] if selected else None
    shared = {}
    engine = None
    if "--shared" in flags:
        i = flags.index("--shared")
        if sample not in ("--chat", "--shop") or i + 1 == len(flags):
            raise SystemExit("Use --chat or --shop with --shared sqlite|wal|weekend")
        engine = flags[i + 1]
        del flags[i:i+2]
    prefetch = "--prefetch" in flags
    confirm = "--confirm-publication" in flags
    lose_ack = "--drop-publication-ack" in flags
    if prefetch and not (engine and sample == "--chat"):
        raise SystemExit("--prefetch requires --chat --shared ENGINE")
    if confirm and not (engine and sample == "--shop"):
        raise SystemExit("--confirm-publication requires --shop --shared ENGINE")
    if lose_ack and not confirm:
        raise SystemExit("--drop-publication-ack needs --confirm-publication")
    flags = [f for f in flags if f not in ("--prefetch", "--confirm-publication", "--drop-publication-ack")]
    handoff = "--handoff" in flags
    if handoff:
        if not (engine and sample == "--shop" and "--restore-pair" in flags and not client):
            raise SystemExit("--handoff requires --shop --restore-pair --shared ENGINE")
        flags.remove("--handoff")
    cold = sample == "--shop" and "--cold" in flags
    basic = sample == "--shop" and "--basic" in flags
    transport = sample == "--shop" and "--transport" in flags
    inline = sample == "--shop" and "--inline-guest" in flags
    if inline:
        flags.remove("--inline-guest")
    if transport:
        flags.remove("--transport")
    def take(flag):
        if sample == "--shop" and flag in flags:
            flags.remove(flag)
            return True
        return False

    single, split, tcp, loss = map(take, ("--single-stream", "--split", "--tcp", "--drop-font"))
    polled, wasm = take("--polled"), take("--wasm")
    if single and split:
        raise SystemExit("Select one stream configuration")
    if wasm and (basic or inline or "--surface" in flags or "--local-app" in flags):
        raise SystemExit("--wasm needs the shop worker")
    lab = single or split or tcp or loss
    transport = transport or lab
    if transport and client:
        raise SystemExit("Shop transport simulation requires the default viewer. Remove --client to use the leased connection.")
    cold = cold or loss
    if cold and (basic or "--resource-cache" in flags):
        raise SystemExit("--cold and --drop-font require shop resources and a fresh cache. Remove --basic and --resource-cache.")
    if loss and "--resource-lock" in flags:
        raise SystemExit("--drop-font requires the bundled shop resource lock.")
    ledger = None
    if sample in ("--shop", "--chat") and "--ledger" in flags:
        i = flags.index("--ledger")
        if i + 1 == len(flags) or flags[i + 1].startswith("-"):
            raise SystemExit("--ledger requires a database path")
        ledger = Path(flags[i + 1]).resolve()
        ledger.parent.mkdir(parents=True, exist_ok=True)
        del flags[i:i + 2]
    paired = sample in ("--chat", "--shop") and "--restore-pair" in flags
    if paired:
        flags.remove("--restore-pair")
    rollback = sample in ("--chat", "--shop") and "--rollback" in flags
    if rollback:
        flags.remove("--rollback")
    rollback = rollback or paired
    if "--cold" in flags and cold:
        flags.remove("--cold")
    if basic:
        flags.remove("--basic")
    if sample:
        flags.remove(sample)
        flags = ["--size", "680x670" if pair else sizes[sample], "--latency", "350", "--offline", "12000", *flags]
    features = ["--features", "surface-wasm"] if wasm else []
    target = ROOT / os.environ.get("CARGO_TARGET_DIR", "target")
    subprocess.run(["cargo", "build", "--locked", "--release", "-p", "kui-cli",
                    "--target-dir", target, *features],
                   cwd=ROOT, check=True)
    kui = target / "release" / ("kui.exe" if os.name == "nt" else "kui")
    if lab:
        helper = target / "shop-link"
        subprocess.run(["go", "build", "-o", helper, "."], cwd=ROOT / "scripts/shop-link", check=True)
    children = []

    def start(*args, position=None):
        env = os.environ.copy()
        if position:
            env["KUI_WINDOW_AT"] = position
        if sample in ("--chat","--shop") and args[0] == "serve":
            env["KUI_DEMO_HISTORY"] = str(ledger)
        if sample == "--chat" and args[0] == "serve":
            env["KUI_DEMO_JOURNAL"] = str(ledger)
        if sample in ("--chat", "--shop") and args[0] == "connect":
            env.update(shared)
            env["KUI_DEMO_RESTART"] = str(restart)
        if sample == "--shop" and args[0] == "serve":
            if confirm:
                env["KUI_CONFIRM_RELAY"] = shared["KUI_DOC_RELAY"]
            env["KUI_RESOURCE_DIR"] = str(SAMPLES / "shop/resources")
        if sample == "--shop" and args[0] == "connect":
            if polled:
                env["KUI_DEMO_POLLED"] = "1"
            if inline:
                env["KUI_DEMO_INLINE"] = "1"
            env["KUI_DEMO_SAVES"] = str(target / "shop-saves")
            if transport:
                env["KUI_DEMO_UDP"] = str(udp_gate)
        child = subprocess.Popen([kui, *args], cwd=ROOT, text=True, stderr=subprocess.PIPE, env=env)
        children.append(child)
        return child

    with tempfile.TemporaryDirectory(prefix="kui-compare-") as directory:
        try:
            if sample == "--shop" and not basic:
                if "--local-app" not in flags and "--surface" not in flags:
                    packs = Path(directory) / "packs"
                    if wasm:
                        subprocess.run([sys.executable, ROOT / "scripts/pack-flight.py", packs], cwd=ROOT, check=True)
                    else:
                        subprocess.run([kui, "pack", ROOT / "examples/lua/apps/solar-shift",
                                        "--format", "kui", "--out", packs], cwd=ROOT, check=True)
                    pack, = packs.glob("*.kui")
                    flags += ["--surface", f"Solar-Shift={pack}"]
                if "--resource-lock" not in flags:
                    flags += ["--resource-lock", str(SAMPLES / "shop/viewer-lock.json")]
                if "--resource-cache" not in flags:
                    cache = Path(directory) / "resources" if cold else ROOT / "target/shop-cache"
                    flags += ["--resource-cache", str(cache)]
            servers, viewers = [], []
            for mode in (("document",) if sample else ("quads", "document")):
                if sample in ("--chat", "--checklist", "--shop"):
                    app, args = SAMPLES / sample[2:], []
                elif sample == "--console":
                    app, args = SAMPLES / "server-console", [directory]
                else:
                    config = Path(directory) / mode / "tidewater.toml"
                    config.parent.mkdir()
                    app, args = SAMPLES / "preferences", ["--config", config]
                if sample == "--chat":
                    ledger = ledger or Path(directory) / "chat-prototype.sqlite"
                    restart = Path(directory) / "restart-host"
                    fault = Path(directory) / "kill-host"
                    if "--outbox-dir" not in flags:
                        flags += ["--outbox-dir", str(ledger)+".outbox"]
                    print(f"Chat journal {ledger}", flush=True)
                if sample == "--shop":
                    ledger = ledger or Path(directory) / "shop-prototype.sqlite"
                    restart = Path(directory) / "restart-host"
                    fault = Path(directory) / "kill-host"
                    args = ["--db", ledger, "--fault", fault]
                    if "--outbox-dir" not in flags:
                        flags += ["--outbox-dir", str(ledger)+".outbox"]
                    print(f"Shop ledger {ledger}", flush=True)
                if engine:
                    import observations
                    shared = observations.start(engine, ledger, children, "KUI_DOC_RELAY")
                    if prefetch:
                        shared["KUI_PREFETCH"] = "1"
                    if confirm:
                        shared["KUI_CONFIRMED_ONLY"] = "1"
                    if lose_ack:
                        Path(str(ledger) + ".relay.drop-ack").touch()
                server, addr = listen(start, app, mode, args)
                servers.append(server)
                if rollback:
                    original = ledger
                    stale = Path(directory) / "stale.sqlite"
                    snapshot(original, stale)
                    if paired:
                        shutil.copyfile(str(original)+".witness", str(stale)+".witness")
                viewer_addr = addr
                if transport:
                    udp_gate = Path(directory) / "block-udp"
                    port = addr.split(":")[1]
                    adapter = ["uv", "run", "--script", ROOT / "scripts/shop-path.py", port, udp_gate]
                    if lab:
                        adapter = [helper, "-host", port, "-gate", udp_gate]
                        adapter += [flag for active, flag in [(single, "-single"), (tcp, "-tcp"), (loss, "-loss")] if active]
                    bridge = subprocess.Popen(adapter, cwd=ROOT, stdout=subprocess.PIPE, text=True)
                    children.append(bridge)
                    line = bridge.stdout.readline()
                    if not line.startswith("Bridge "):
                        raise SystemExit("Transport simulator failed to start")
                    viewer_addr = line.split()[1]
                    threading.Thread(target=log, args=("path", bridge.stdout), daemon=True).start()
                    servers.append(bridge)
                for name, position in ([("Alice", "10,65"), ("Bob", "705,65")] if pair else [(None, None)]):
                    identity = ["--client", name] if name else client
                    options = flags if mode == "document" else [f for f in flags if f != "--binary"]
                    viewer = start("connect", viewer_addr, "--mode", mode, *DEFAULTS, *options, *identity,
                                   position=position)
                    viewers.append(viewer)
                    threading.Thread(target=log, args=(name or mode, viewer.stderr), daemon=True).start()
            controls = "F3 cycles profiles. F4 cuts the socket."
            if sample == "--chat":
                controls += " F6 drops the next committed receipt and disconnects. F7 restarts the host."
            if sample in (None, "--console", "--shop"):
                controls += " F5 toggles prediction in document mode."
            if sample == "--shop":
                controls += " F6 drops the next receipt. F7 or Ctrl+7 kills and restarts the shop host."
            if rollback:
                controls += " In rollback mode F7 toggles stale and current databases."
            if transport:
                controls += " F8 or Ctrl+8 blocks or restores UDP."
            print(controls, "Close all viewers or press Ctrl+C to stop.", flush=True)
            while True:
                statuses = [v.poll() for v in viewers]
                if any(statuses) or any(s.poll() is not None for s in servers):
                    raise SystemExit("A comparison process exited unexpectedly.")
                switching = handoff and statuses[-1] == 0
                if switching:
                    restart.touch()
                    handoff = False
                elif None not in statuses:
                    break
                if sample in ("--chat", "--shop") and (fault.exists() or restart.exists()):
                    # The checkout fault suspends a transaction. F7 works independently.
                    # Only kill the child we launched. Leave the real viewer connected.
                    server.kill()
                    server.wait()
                    point = f"{fault.read_text()} commit" if fault.exists() else "manually"
                    for marker in (fault, restart):
                        if marker.exists():
                            marker.unlink()
                    # A manual kill can even arrive during database startup.
                    try:
                        db = sqlite3.connect(ledger)
                        try:
                            if sample == "--chat":
                                count, last = db.execute("SELECT count(*), max(seq) FROM operation_receipts").fetchone()
                            else:
                                count, last = db.execute("SELECT count(*), max(receipt) FROM orders").fetchone()
                            summary = f"{count} records, last receipt {last}"
                        finally:
                            db.close()
                    except sqlite3.Error as error:
                        summary = f"ledger unavailable ({error})"
                    print(f"[{sample[2:]}] killed pid {server.pid} {point}, {summary}. "
                          f"Restarting on {addr}…", flush=True)
                    time.sleep(2)
                    if rollback and point == "manually":
                        if ledger == original:
                            with closing(sqlite3.connect(stale)) as backup, closing(sqlite3.connect(original)) as live:
                                stamp = "SELECT stamp FROM receipt_head"
                                if backup.execute(stamp).fetchone() != live.execute(stamp).fetchone():
                                    if not paired:
                                        shutil.copyfile(str(original)+".witness", str(stale)+".witness")
                                    ledger = stale
                                else:
                                    print("No decisions since snapshot. Keeping current database.", flush=True)
                        else:
                            ledger = original
                        if sample == "--shop":
                            args = ["--db", ledger, "--fault", fault]
                        print(f"Switching to {ledger}", flush=True)
                    children.remove(server)
                    server, _ = listen(start, app, mode, args, addr)
                    servers[0] = server
                    if switching:
                        i = flags.index("--outbox-dir") + 1
                        flags[i] = flags[i] + ".Bob"
                        viewer = start("connect", viewer_addr, "--mode", mode, *DEFAULTS, *flags, *client)
                        viewers.append(viewer)
                        threading.Thread(target=log, args=("Bob", viewer.stderr), daemon=True).start()
                    print(f"[{sample[2:]}] new pid {server.pid}", flush=True)
                time.sleep(0.1)
        finally:
            for child in reversed(children):
                if child.poll() is None:
                    child.terminate()
                try:
                    child.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    try:
        main()
    except KeyboardInterrupt:
        pass
