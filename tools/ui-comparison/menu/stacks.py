"""Count small live records below setMainMenu: in macOS malloc_history output."""
import csv
import sys
from collections import Counter

SITES = {
    "set_main": "-[NSApplication setMainMenu:]",
    "kui_set_main": "MacMenuBar5apply",
    "customize": " _customizeMainMenu]",
    "text_input": " _addTextInputMenuItems:]",
    "autofill": " _standardAutoFillMenuItem]",
    "aliases": " mappedAliases]",
    "symbol": "+[NSImage(NSSymbolImages) _imageWith",
}


def summarize(lines):
    counts = Counter()
    parents = []
    for line in lines:
        body = line.lstrip(" +!:|")
        if not body[:1].isdigit():
            continue
        depth = len(line) - len(body)
        while parents and parents[-1][0] >= depth:
            parents.pop()
        count = int(body.split(" ", 1)[0])
        if "<< TOTAL >>" in body:
            counts["total"] = count
        for name, marker in SITES.items():
            if marker not in body:
                continue
            parents.append((depth, name))
            ancestry = [k for _, k in parents]
            if ancestry.count(name) == 1 and "set_main" in ancestry:
                counts[name] += count
                if name == "set_main" and "kui_set_main" in ancestry:
                    counts["kui_set_main"] += count
            break
    if not counts["total"] or not counts["set_main"]:
        raise ValueError("Expected an uninverted, symbolicated menu call tree")
    return counts


if __name__ == "__main__":
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["probe", "total", *SITES])
    for pair in sys.argv[1:]:
        label, path = pair.split("=", 1)
        with open(path, errors="replace") as lines:
            counts = summarize(lines)
        writer.writerow([label, counts["total"], *(counts[k] for k in SITES)])
