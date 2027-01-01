# Temporary AccessKit Unix patch

For the separate macOS scroll area fix, see the [AppKit adapter](macos/README.md).

[RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html)
prompted the move to zbus 6.9. The workspace now requires zbus 6.12.0
or later for [RUSTSEC-2026-0740](https://rustsec.org/advisories/RUSTSEC-2026-0740.html)
and [RUSTSEC-2026-0752](https://rustsec.org/advisories/RUSTSEC-2026-0752.html). The released AccessKit Unix adapter and its
AT-SPI dependencies require zbus 5. The workspace patches `accesskit_unix`
for both `kui-access` and `accesskit_winit` to keep Unix accessibility enabled.

## Using Kui from crates.io

Cargo only reads patches from the root manifest of the application being
built. A Linux app using `kui-native` 0.1.0-alpha.93 with default features
can therefore resolve zbus 5.19 through `accesskit_winit`, even though
this repository uses zbus 6.12. The same issue affects the Unix platform
bridge in `kui-access`.

Add this entry to your application's **workspace root** `Cargo.toml`.
If it already has a `[patch.crates-io]` table, add just the second line.
The revision pins the adapter to the Kui alpha.93 release.

```toml
[patch.crates-io]
accesskit_unix = { git = "https://github.com/qxuken/kui", rev = "f1bcf5311e34c0af2bd5b684df2234c0d33395fe" }
```

Refresh the lockfile and check the dependency tree for your Linux target.
The older adapter revision allows zbus 6.9, so update the resolved zbus
version too if your lockfile still selects it.

```sh
cargo update -p accesskit_unix
cargo update -p zbus@6
cargo tree --locked --target x86_64-unknown-linux-gnu -i zbus
cargo audit
```

Use your actual target triple when building for another architecture.
Check that the adapter comes from the pinned Kui revision and that every
zbus version is at least 6.12.0. If Cargo reports several versions, use
`-i zbus@<version>` for each to identify its users. Another dependency
may need a separate upgrade. Commit the updated `Cargo.lock`.

This patch addresses RUSTSEC-2026-0724. Alpha.93 can still report the
unmaintained `ttf-parser` dependency. Once the released adapters use a
fixed zbus, remove the patch, repeat the commands and verify the result
before committing the new lockfile.

## Source and changes

These are the sources of `accesskit_unix` 0.24.2 and
`accesskit_atspi_common` 0.21.2 from crates.io, both from
[AccessKit 6d0a5fe](https://github.com/AccessKit/accesskit/tree/6d0a5fef47a2b4a4395b8689eb6db9d35874f7f8/adapters).
The original MIT and Apache-2.0 licenses are included here.

- Both manifests use standalone package metadata and pin the same revision
  of [AT-SPI's zbus 6 port](https://github.com/odilia-app/atspi/pull/391).
  The Unix adapter depends on the local translation layer by path.
- Wire types and derives come from zbus 6. The adapter uses the typed
  AT-SPI object reference for `Embed`. A successful new interface
  registration now returns `None`.
- zbus drives its own connections. The adapter keeps its event loop and
  drops the old executor wrapper and manual connection polling.

## Verification and removal

Run these from the workspace root on Linux to test both excluded crates
against the workspace lockfile.

```sh
cargo test --locked -p accesskit_atspi_common -p accesskit_unix
cargo tree --locked -i zbus
cargo audit --deny warnings
```

Once both consumers resolve a released adapter with a patched zbus,
remove the Unix workspace patch and the `unix` and `atspi-common` directories.
Keep the shared licenses and `exclude` entry while the macOS patch is in use.
Refresh the lockfile and confirm the Linux dependency tree and audit
still contain no affected zbus version.
