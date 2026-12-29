"""Rebuild the disposable shop fixtures and viewer trust pin together.

From repo root: uv run --with fonttools --with cryptography scripts/build-shop-resources.py
This generates a NEW demo identity. Never authorize a key supplied by a network peer.
"""
import base64
from hashlib import sha256
import json
from pathlib import Path

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from fontTools import subset
from fontTools.ttLib import TTFont

root = Path("addons/kit/samples/shop")
out = root / "resources"
out.mkdir(exist_ok=True)
src = Path("crates/kui-cosmic-text-tests/fonts")
font = TTFont(src / "FiraMono-Medium.ttf", recalcTimestamp=False)
opts = subset.Options()
opts.hinting = False
opts.name_IDs += [13, 14]
cut = subset.Subsetter(options=opts)
cut.populate(text="".join(map(chr, range(32, 127))) + "–—×·−")
cut.subset(font)
for rec in font["name"].names:
    names = {1: "Port Mono", 2: "Regular", 3: "PortMono-1", 4: "Port Mono",
             6: "PortMono-Regular", 16: "Port Mono", 17: "Regular"}
    if rec.nameID in names:
        rec.string = names[rec.nameID].encode(rec.getEncoding())
font.save(out / "1.asset")
license_text = (src / "FiraMono-LICENSE").read_text()
(out / "OFL.txt").write_text("\n".join(line.rstrip() for line in license_text.splitlines()) + "\n")

# Pure row / column composition. No event names or external references.
def block(kind, w, h, color, radius, children=()):
    node = dict(kind=kind, props=dict(width=w, height=h, radius=radius, bg=color))
    if children:
        node["props"].update(main_align="center", cross_align="center", gap=2)
        node["groups"] = {"": children}
    return node


def compact(obj):
    return json.dumps(obj, separators=(",", ":"))


mark = block("Row", 37, 37, "#213d30", 10, [
    block("Column", 5, h, "#d3f77a", 3) for h in (10, 20, 25, 14)])
# A slotted declaration can decorate a host control without owning its
# key, actions, units, current value or draft semantics.
rail = dict(kind="Row", props=dict(gap=4, cross_align="center"), groups={"": [
    {"kind": {"Component": "content"}},
    block("Column", 4, 18, "#41755a", 2), block("Column", 4, 10, "#79a07a", 2)
]})
(out / "0.asset").write_text(compact({"seal": mark, "rail": rail}))
entries = []
for i, (name, kind, major) in enumerate([("print", "layout", 2), ("print/mono", "font", 1)]):
    data = (out / f"{i}.asset").read_bytes()
    entries.append(dict(name=name, kind=kind, major=major, size=len(data), digest=sha256(data).hexdigest()))
key = Ed25519PrivateKey.generate()
body = compact(dict(format=1, publisher="port-demo", entries=entries))
signature = key.sign(b"kui-resources-v1\0" + body.encode())
(out / "manifest.json").write_text(compact(dict(body=body, signature=base64.b64encode(signature).decode()))+"\n")
# Independently supplied to the viewer. Pin both allowed artifacts as well as the signer.
pin = dict(publisher="port-demo", public_key=base64.b64encode(key.public_key().public_bytes_raw()).decode(),
           approved={r["name"]: r["digest"] for r in entries})
(root / "viewer-lock.json").write_text(json.dumps(pin, indent=2)+"\n")
