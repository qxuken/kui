# Temporary AccessKit macOS patch (F274)

This adapter comes from [accesskit_macos 0.27.1](https://github.com/AccessKit/accesskit/tree/ce8164ba92995cfa86005b6259115e08c8244253/adapters/macos).
The [MIT](../LICENSE-MIT) and [Apache 2.0](../LICENSE-APACHE) licenses
and [Chromium notice](../LICENSE.chromium) apply.

The workspace patch supplies the same adapter to `accesskit_winit` and
`kui-access`. Its standalone manifest enables AppKit's
`NSAccessibilityCustomAction`. Only `src/node.rs` differs from the upstream
Rust sources. Scroll views expose the system scroll area role, their
contents and an entry in VoiceOver's Actions menu for each supported
direction. The names of these custom actions are currently in English.
The adapter retains the existing reveal action on children.

## Applications outside this workspace

Cargo reads patches only from the application's workspace root. A
crates.io consumer can opt in by adding this entry to that manifest,
using the path to this checkout.

```toml
[patch.crates-io]
accesskit_macos = { path = "../kui/third_party/accesskit/macos" }
```

If a different 0.27.x version is already locked, run
`cargo update -p accesskit_macos --precise 0.27.1`. On macOS check
`cargo tree --locked -i accesskit_macos` for this local path. Applications
without the patch use the version resolved from crates.io.

## Verification and removal

Follow the build commands in [the AppKit probe](../../../scripts/ax-scroll-probe.m).
The strict mode checks the localized role description, child identity,
scrolling in four directions, reveal and focus. Run the accessibility
example with VoiceOver to check spoken feedback.

Once a released adapter covers these checks, remove the macOS entry
from the workspace patch table and this directory, update the lockfile,
and retest both hosts. Keep the Unix patch and the shared licenses
while the Unix adapter still needs them.
