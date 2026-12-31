# Fonts, missing components and publisher identity

[Port Roast](../addons/kit/samples/shop/README.md) now loads the two
pinned resources in the [native experiment](remote-priorities.md).
Its signed manifest and in-process verification are separate from the
[earlier OpenSSH probe](../scripts/remote-package-probe.py) below.
The broader deployment design, including executable providers, remains
a proposal.

## Start with local font roles

A document can already use Kit's `font_ui`, `font_title`, `font_content`
and `font_data` lists. The [skin](../addons/kit/src/skin.tl) exposes these
through named family tokens. [Core](../crates/kui-core/src/tokens.rs)
picks an available family in order. The shop asks for Georgia with a serif
fallback on Shelf, Menlo with a mono fallback on Shell and sans on Bulk.
Prices use a separate data role. Send preferences once. Leave shaping,
layout, hit testing, selection and IME on the viewer. Avoid exporting a
device's full font inventory.

### Why a font change is a layout change

```sh
cargo build --locked --release -p kui-cli --target-dir target
target/release/kui run examples/lua/tools/font-probe.lua --size 840x400 --shot /tmp/kui-font-probe.png
```

![Four labels in three font families](../addons/kit/samples/shop/shots/fonts.png)

In this macOS run, four samples at 16 px in a fixed 240 px column took
154 px in sans, 132 px in serif and 176 px in mono, excluding spacing.
The apparent Arabic spacing and breaks around the Latin SKU and currency
in the mono example need inspection by a native reader. Keep localized
names, identifiers and complete price strings in independent fields. Check
reading order, shaping, caret position and all fractional digits. These
measurements do not establish multilingual correctness.

[Core tracks text revisions](../crates/kui-core/src/runtime/replay.rs).
The [virtual collection](../crates/kui-cli/src/remote/document/collection.lua)
has its own height cache and anchors on page or width changes. A replacement
face at fixed width can leave stale heights. Before enabling late font swaps,
expose a local measurement revision covering fonts, roles, scale and text
settings. Invalidate affected measurements, capture the top visible record
and its offset, then restore that anchor after reflow. Defer changes during a
press or IME composition. Never let an unchanged pointer release buy a
different item.

### Optional brand fonts

* Paint from installed fallbacks immediately. Offer a bounded, licensed
  asset with a digest and declared size. Prefer pinning it for the next
  view opening while reflow behavior is unproven. See the [CSS font loading
  model](https://www.w3.org/TR/css-fonts-4/#font-display-desc) for the
  tradeoff between waiting and swapping.
* Scope downloaded faces to the app and document. Resolve them by internal
  handle so a face cannot shadow a trusted control by family name. Use
  decoded limits, format checks and a sanitizer such as [OTS](https://github.com/khaledhosny/ots)
  before registration. [Core's byte API](../crates/kui-core/src/runtime/resources_api.rs)
  is an integration point. Asset isolation and sanitizing still need work.
* Avoid per-keystroke glyph requests. Use fixed coverage bundles. Keep
  viewer chrome and permission dialogs on viewer-controlled fonts.
  At 256 kbit/s a 64 KiB asset occupies about 2.05 seconds of bandwidth.
  Pace chunks and leave capacity for replies. Test with a cold cache.
* An app-specific font can inherit integrity from a trusted manifest
  covering its digest. A reusable cross-origin package needs an independent
  publisher policy. A signature alone says nothing about parser safety or
  distribution rights.

## Missing components

**Require a verified publisher for reusable packages.** Keep author identity,
the interface and the implementation distinct. A short name alone is
ambiguous. A signature from any available key would leave it ambiguous.

| Scope | Example | Who decides |
| --- | --- | --- |
| Local alias | `qxuken/shop/quantity` | Project lock maps the alias to an identity |
| Contract | `(publisher-01, shop, quantity, major 1)` | Interface owner defines units, events, draft semantics and supported revisions |
| Implementation | Approved provider, target, release and digest | Viewer policy determines who may implement the contract |
| Attachment | Compact connection-local binding ID | Both peers agree on a concrete revision before enabling actions |
| Grant | Read a user-selected file for this operation | Device owner, separately from installing code |

Publisher IDs above are placeholders. In a deployment a trusted registry
could assign stable identifiers and authorize key rotations, or an
organization could provision its own identity map and trust roots.
A self-hosted project can pin a key directly and explicitly migrate on
rotation. Keep aliases local. Never merge identities through equal handles,
a change of registry order or a server claim. Preserve drafts across verified
key rotation only when contract semantics and field identity still match.

1. Resolve an installed implementation first. Otherwise try host expansion
   into built-in controls with matching units and events. A missing chart
   can become a list if both express the same action.
2. If allowed, fetch a missing **data-only** package from the host or a
   mirror. Obtain the expected identity and pin from independent policy.
   Verify the exact signed manifest, payload digests, interface, platform,
   dependency closure, limits and update policy. Bind only after validation.
3. Keep verified releases side by side. Pin an active session to one set.
   Atomically activate a complete set. Check revocation and expiry before
   offline reuse according to local policy. Use update metadata that covers
   rollback and freeze risks. [TUF's threat model](https://theupdateframework.io/docs/security/)
   and [Sigstore's verification policy](https://docs.sigstore.dev/cosign/verifying/verify/)
   cover different parts of this decision.
4. Treat executable extensions as a separate installation path requiring
   local approval, isolation and restricted capabilities. A package mirror
   cannot grant execution or device access. No automatic Lua, bytecode or
   native library execution on connect. If a required behavior is missing,
   explain it and disable only that workflow.

## What the signing probe proves

```sh
python3 scripts/remote-package-probe.py
```

The fixture uses [OpenSSH file signatures](https://man.openbsd.org/ssh-keygen)
and two fresh temporary test publishers. An independent local allowlist
associates each identity with its test key. A disposable HTTP mirror on
loopback serves small signed JSON declarations. The consumer accepts one
literal label type. No package code runs. The demo alias `qxuken` has no
relationship to an actual account or key.

| Case | Observed |
| --- | --- |
| Both publishers offer `shop/quantity@1` | Independent values, Bags and Cases |
| Mirror supplies the other approved publisher's valid package | Signer check refuses substitution |
| Correct publisher, different expected release digest | Pin check fails |
| Mirror stopped after verification | Same-process cache returns Bags |

This demonstrates the resolver boundary. It does not implement registry
enrollment, upgrades, revocation, persistence, a sandbox, executable
extensions or actual installation in `kui connect`. A useful next test
would bind the signed declaration to a real component fallback in two
different viewer builds and compare the quote with all providers absent.
