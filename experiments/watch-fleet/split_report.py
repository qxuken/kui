"""Check a --split log, print comparisons and optionally export timing-only traces."""

import argparse
import csv
import json
import statistics
from pathlib import Path

MIB = 1 << 20


def parse(log, expected=10):
    primers, blocks, files, edits = {}, {}, {}, {}
    for line in log:
        row = line.split()
        if not row or row[0] not in {"PRIME", "BLOCKS", "DONE", "EDIT"}:
            continue
        tag, actor, route, profile, mode, *data = row
        key = actor, route, profile, mode
        assert actor in ("Alice", "Bob") and route in ("LAN", "WSS")
        assert mode in ("adaptive", "scheduled", "split", "fifo")
        assert profile in ("fast1", "fast2", "fast3", "step", "2")
        if tag == "PRIME":
            assert key not in primers
            primers[key] = tuple(map(int, data))
        elif tag == "EDIT":
            index, main, both, start, end = data
            event = (*key, int(index))
            assert event not in edits and 0 < float(main) <= float(both)
            assert 0 < int(start) <= int(end) <= MIB
            edits[event] = float(main), float(both), int(start), int(end)
        elif tag == "BLOCKS":
            assert key not in blocks
            blocks[key] = json.loads(data[0])
        else:
            assert key not in files
            total, us, renewals = map(int, data)
            prime, first = primers[key]
            assert prime > 0 and renewals >= 2 and blocks[key][0][0] == first
            prev = clock = 0
            for offset, stamp in blocks[key]:
                assert prev < offset <= prev + 16384 and clock <= stamp
                if mode != "adaptive":
                    assert offset - prev == 16384
                prev, clock = offset, stamp
            assert total == MIB == prev and us >= clock
            files[key] = prime, us, renewals, len(blocks[key]), first
    assert primers.keys() == blocks.keys() == files.keys()
    assert {k[:-1] for k in edits} == files.keys()
    routes = {k[1] for k in files}
    assert routes and len(files) == 30 * len(routes), "incomplete route"
    for key in files:
        ids = sorted(k[-1] for k in edits if k[:-1] == key)
        assert ids == list(range(1, len(ids) + 1)), f"missing edit for {key}"
        assert len(ids) == expected or (
            len(ids) < expected and edits[(*key, ids[-1])][-1] == MIB
        ), f"incomplete edits for {key}"
    return files, edits


def report(files, edits):
    for route in sorted({key[1] for key in files}):
        for profile in ("fast", "2", "step"):
            for mode in ("adaptive", "scheduled", "fifo", "split"):
                if (mode == "fifo" and profile != "step") or (
                    mode == "scheduled" and profile == "2"
                ):
                    continue
                keys = sorted(
                    k
                    for k in files
                    if k[1] == route and k[2].startswith(profile) and k[3] == mode
                )
                assert len(keys) == (6 if profile == "fast" else 2)
                times = [files[k][1] / 1e6 for k in keys]
                pairs = [(files[k][0] + files[k][1]) / 1e6 for k in keys]

                def included(start, end, profile=profile):
                    return (
                        131072 <= start <= end < 655360
                        if profile == "step"
                        else end < MIB
                    )

                samples = [
                    both
                    for k, (_, both, start, end) in edits.items()
                    if k[:-1] in keys and included(start, end)
                ]
                assert samples, f"no overlapping edits for {route} {profile} {mode}"
                first = []
                if profile == "step":
                    for key in keys:
                        after = [
                            edits[k][1]
                            for k in sorted(edits)
                            if k[:-1] == key and edits[k][2] >= 131072
                        ]
                        first.append(str(round(after[0])) if after else "n/a")
                print(
                    f"| {route} | {profile} | {mode} | {len(samples)} | {statistics.median(samples):.0f} | {max(samples):.0f} | {statistics.mean(times):.2f} | {statistics.median(times):.2f} | {statistics.mean(pairs):.2f} |",
                    "/".join(first) or "–",
                    "|",
                )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--samples", type=int, choices=range(5, 21), default=10)
    args = parser.parse_args()
    if not __debug__:
        parser.error("enable assertions")
    lines = args.log.read_text().splitlines()
    assert any(line.startswith("PASS paired edits") for line in lines)
    files, edits = parse(lines, args.samples)
    report(files, edits)
    print(
        len(files),
        "files,",
        len(edits),
        "edits,",
        sum(e[-1] == MIB for e in edits.values()),
        "finished at or after EOF",
    )
    if args.out:
        for name, rows, fields in [
            ("split", edits, "index main_ms both_ms start_bytes end_bytes"),
            ("split-transfer", files, "primer_us us renewals blocks first_bytes"),
        ]:
            with (args.out / (name + ".csv")).open("w") as f:
                writer = csv.writer(f, lineterminator="\n")
                writer.writerow(("client route profile mode " + fields).split())
                writer.writerows([*k, *v] for k, v in sorted(rows.items()))
