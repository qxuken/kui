"""Run a separate, local weekend-db storage experiment without changing Kui dependencies."""
from contextlib import redirect_stdout
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
import folio


def run(folder, source):
    # Only the temporary crate has a path dependency on the private repository.
    (folder / "src").mkdir()
    (folder / "src/main.rs").write_text(Path(__file__).with_name("weekend-witness.rs").read_text())
    (folder / "Cargo.toml").write_text(f"""[package]
name = "witness-probe"
version = "0.0.0"
edition = "2024"

[dependencies]
weekend-db = {{ path = {json.dumps(str(source))} }}

[workspace]
""")
    subprocess.run(["cargo", "build", "--offline", "--release", "--target-dir", str(folder/"build")],
                   cwd=folder, check=True)
    for size in [2048, 59000]:
        directory = folder / str(size)
        directory.mkdir()
        book = folio.ResumeNotebook(directory / "shared.json")
        book.arm_pair(directory)
        records = bytearray()
        old = book.point()
        for i in range(100):
            draft = (str(i) + "x"*size)[:size].encode()
            payload = struct.pack("<BIII", 1, 0, len(book.body.encode()), len(draft)) + draft
            operation = f"{i:032x}".encode() + struct.pack("<Q", book.head)
            with redirect_stdout(sys.stderr):
                kind = book.resolve("Alice", (book.rev, bytes.fromhex(book.token)), operation + payload,
                                    reconnect=False)
            assert kind[:1] == b"A"
            record = book.point() + draft + operation
            records += struct.pack("<I", len(record)) + record
        assert book.compare(old) == b"X"
        assert book.db.execute("SELECT count(*) FROM continuity").fetchone() == (64,)
        output = subprocess.check_output([folder / "build/release/witness-probe", directory/"client.wdb"],
                                         input=records)
        result = json.loads(output)
        seen = bytes.fromhex(result.pop("point"))
        stale = folio.ResumeNotebook(directory / "pair.json")
        assert book.compare(seen) is None and not stale.rollback and stale.compare(seen) == b"C"
        print(json.dumps(dict(draft_bytes=size, paired_restore_detected=True, **result)), flush=True)
        book.db.close()
        stale.db.close()


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("Pass the path to your weekend-db checkout")
    with tempfile.TemporaryDirectory() as tmp:
        run(Path(tmp), Path(sys.argv[1]).resolve())
