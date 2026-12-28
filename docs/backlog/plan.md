# Kui backlog execution plan

**All 12 batches reviewed through 2026-12-29.** [42 items closed](README.md)
and [7 remain active](../BACKLOG.md). The alpha.94 review found 42 items.
Font investigations added C162 and C163. Mobile testing added F290 through
F293. The Mac input check added F294.
The [11 deferred items](../BACKLOG.md#deferred-work) have no scheduled batch.

| Batch | Focus | Active tasks |
| --- | --- | --- |
| [10](#batch-10) · Partial | Desktop input and Windows builds | W19, W16, F272 |
| [11](#batch-11) · Partial | Graphics and mobile qualification | F244, W21, F289 |
| [12](#batch-12) · Partial | VoiceOver confirmation | F274 |

## Subsequent assignments

On Windows, start with W19 in Explorer and W16 in the smoke workflow.
Run the GPU checks separately on an idle machine. Input and mobile
verification can proceed independently. Batch 12 needs a listening
check on macOS. Update the [backlog](../BACKLOG.md) after each check.

## Batch 10

| Owner | Task | What to verify |
| --- | --- | --- |
| A · Windows input | **W19** · Explorer file drags | Run the [two-zone example](../../examples/rust/features/drop.rs) with `--two-zones` at 1× and 2×. Cross both zones, leave, return and release in Right. Check Copy feedback, cancellation, one drop at the release point and cleanup on close. Linux passed in batch 9. |
| B · Windows builds | **W16** · Runner DLL | Start each sequence with a clean `cargo xtask cbuild` in a separate target directory. Compare the combined headless run with standalone `lua_panel --headless`. Check the `kui_run` export and both C hosts after each run. Document the safe sequence in [Releasing](../releasing.md). |
| C · Desktop input | **F272** · Trackpads and wheels | Use a physical trackpad on macOS and Wayland. Compare GLFW and SDL3 with the native runner at 1× and 2×. Start a new swipe on the outer list during inner-list momentum. Record travel, one wheel notch, device metadata and behavior without hints. |

**Batch 10 results.** The Windows callback lifetime fix and new hidden
OLE test cross-compiled. The two-zone replay passed. Both Windows MSVC
cross-builds retained all 71 required imports. Explicitly building
`kui-ffi` without defaults removed `kui_run`. The [smoke workflow](../../.github/workflows/smoke.yml)
now exercises the two hosts after each example build. Trackpad replays
passed at both scales and the live AppKit probe recorded 2× input.
Windows execution, Explorer drags and the physical input comparisons
remain open.

## Batch 11

| Owner | Task | What to verify |
| --- | --- | --- |
| A · Windows GPU | **F244** · Intermittent Vulkan failures | On two Windows machines, capture loader logs during parallel adapter and device creation. Compare serial Vulkan and DX12 runs. Record failure rates before deciding whether to serialize more work. |
| Coordinator · GPU | **W21** · Full-frame uploads | Run the [paired benchmark](../stream-upload.md) on native Vulkan and DX12 on the same GPU. Check readbacks, sustained frame time and memory with overlapping draws. Run separately from F244 on shared hardware. |
| C · Mobile | **F289** · Device support | Update the [support matrix](../mobile-support-matrix.md) with signed runs on Android API 28 ARM64, a second Android GPU family and an A12 iPhone on iOS 17.x. Check Japanese input, autocorrection, spoken feedback, restoration, exact iOS 17.0 and independent iPadOS 17 Split View scenes. |

**Batch 11 results.** [F287 closed](closed-2026-09.md#eleventh-batch-after-alpha94)
after 72 stable samples across both apps, including 24 after unplugging
the monitor. The [loader diagnostic](../windows-vulkan-loader.md) and
[overlapping upload benchmark](../stream-upload.md) passed local Metal
checks and cross-compiled for Windows. The requested Vulkan and DX12
runs still need Windows hardware. **F290 closed** after correcting
reversed typing on the Android API 28 emulator. The same four keys
produced `dcba` before the fix and `abcd` afterward. The [simulator
round](../mobile-support-matrix.md#simulator-checks-on-2026-12-29) added
two iPhone sizes, independent iPad edits and Android TalkBack navigation.
**F291 closed** after the Android 9 emulator confirmed that a tap at the
reported accessibility coordinates reached the visible button and editor.
**F292 and F293 closed** after the Android 15 emulator verified caret
stability during hardware typing and TalkBack navigation on startup.
F289 still tracks the minimum iOS runtime and hardware qualification.

## Batch 12

| Owner | Task | What to verify |
| --- | --- | --- |
| A · Accessibility | **F274** · VoiceOver listening check | Run the [accessibility example](../adr/0001-accessibility-as-data.md#scroll-areas-on-macos-f274-2026-12-28). Confirm the spoken role, both scroll directions via the Actions menu and child focus. |

**Final Mac check.** The [workspace patch](../../third_party/accesskit/macos/README.md)
exposes scroll areas in both macOS hosts. The strict AppKit probe passed
the system role description, all four directions, child focus and reveal.
VoiceOver speech remains unverified.

[C124 and F294](README.md#twelfth-batch-after-alpha94) closed in this pass.
The Kit stress test found no duplicate progress reports over 28,800
frames. The Japanese input check exposed a crash on long key names.
The C adapters now pass the full names through, with press and release
coverage for Backspace in both adapters.

The combined integration run for batches 10–12 included eight crates,
the bindings and Node. It reported **3,700 passed, 0 failed and 21
ignored**. The strict AppKit role check above runs separately. Both
the CLI and npm documentation bundles passed checks for 77 example
links and 17 live demos each.

## Hardware and design decisions

These follow-up checks belong to [archived items](README.md). Run them
alongside the matching platform work. They are outside the seven active tasks.

- **F271**. Japanese Romaji on macOS confirmed candidate placement and
  cancellation in SDL3. A focused Cocoa client delivered one `日本`
  commit. Confirm Return with the live keyboard on a future input run.
- **F288**. The AppKit test passed a replacement after an emoji, a palette
  insert and a marked-text commit. Check real macOS microphone dictation.
- **F276**. Check timeout diagnostics with Windows ProcDump and Linux procfs
  on their respective platforms.

## Batch 1 · Verified 2026-12-28

| Subagent | Completed work | Regression coverage |
| --- | --- | --- |
| A · Book | **DX28, DX30**. Corrected the C button call and added a runnable Conditions chapter. | Compile the chapter's C snippet against `kui.h`. Run the tutorial tests at wide and narrow sizes, including the cache switch. |
| B · Distribution | **DX29**. Rewrote example and live demo links in the CLI and npm chapters while keeping the [text bundles](../adr/0071-docs-that-travel-with-kui.md) small. | Compare both a fresh `kui new demo --docs` and an unpacked `npm pack` with the generated book. Check the 76 example links and 16 live links in each. |
| C · Core | **RG160, F213**. Recovered nested tooltip state and resolved app tabs when opening devtools. | Exercise both malformed callbacks, the warning count, first open, changes while hidden and the built-in fallback. |

The [archive](closed-2026-09.md#first-batch-after-alpha94) records each
original report and its outcome. Run the focused checks from the repository
root. The Node tests use the addon built by the generation check.

```sh
cargo test --locked -p xtask --test book
cargo test --locked -p kui-native --example tutorial_08b_conditions
cargo test --locked -p kui-devtools --lib every_example_is_in_the_readme
cargo test --locked -p kui-core --lib --test extensions --test tooltip_hover --test devtools_tab --test reframe --test docs
cargo test --locked -p kui-cli --bin kui docs::tests
cargo test --locked -p kui-cli --test run docs_and_agents_write_them_and_the_manifests_tooling
node --test packages/kui/prepack.test.mjs
cargo xtask gen --check
node --test --test-name-pattern=devtools packages/kui/test.mjs
cargo xtask book-build --install-tools
```

## Batch 2 · Implemented 2026-12-28

| Subagent | Completed work | Regression coverage |
| --- | --- | --- |
| A · Book | **DX31, DX32**. Added setup instructions for the Rust host and two Lua scripts. Corrected navigation, sample counts and gallery coverage. | Run the extensions example in a fresh project and the workspace. Check chapter links and compare generated pages with their source directories. |
| B · Keyboard | **F214**. Added `keepKeyboard` for panes that own the keyboard while allowing pointer selection. | Cover drag, Shift-click, clearing, toolbar copy, nested sinks and Tab. Click a child, then send Enter to its sink in all five bindings. |
| C · SDL3 | **F271**. Added composition, cancellation and candidate placement to C and Odin. | Verify UTF-8 byte ranges, wrong windows, focus loss and a single commit after preview clearing. Check the candidate rectangle at 1× and 2×. |

The [archive](closed-2026-09.md#second-batch-after-alpha94) records the
results and the remaining visual check. The pane focus field first appeared in
ABI 44. Recompile C and Odin hosts against the current header.

```sh
cargo test --locked -p kui-lua --example tutorial_11_extensions
cargo test --locked -p kui-cli --test run sample
cargo xtask book-examples --check
cargo xtask book-build --install-tools
cargo xtask gen --check
cargo xtask test --bindings --node -p kui-core,kui-ffi,kui-lua,kui-node
cargo xtask odin test
```

Run the C `pointer` and `conformance` executables built by the binding
tests. The [Odin SDL3 test](../../packages/odin/tests/sdl3.odin)
includes its command for machines with SDL3 installed.

## Batch 3 · Verified 2026-12-28

| Subagent | Outcome | Regression coverage |
| --- | --- | --- |
| A · Documentation | **DX35, DX36**. Separated the reverted Wasm experiment from current builds. Recorded what shipped in the gallery, type-ahead, system and canvas decisions. | Checked 114 local links and nine pinned references, gallery and CLI tests, the web build helper and the canvas probe. |
| B · Accessibility | **C121, C139**. Carried explicit unchecked states and multiple selection through the bindings, Kit and AccessKit. | Compare the three check states in the virtual list scene across five bindings. Change selection mode on lists, tables and grids. Verify cache updates. |
| C · Diagnostics | **F276**. Retain stderr and a bounded sample on timeout. **C124** closed as unreproduced in [batch 12](#batch-12). | Tested a hanging example with a working, missing and stalled sampler on macOS. The Kit trace showed one layout event in 307 consecutive frames after navigation. |

The [archive](closed-2026-09.md#third-batch-after-alpha94) records five
closures. **Recompile C and Odin hosts for ABI 45** before testing.
Windows ProcDump and Linux procfs collection still need native runs.

```sh
cargo xtask web-build-test
cargo xtask canvas-cost
cargo test --locked -p kui-devtools --bin smoke
cargo xtask test --bindings --node -p kui-core,kui-ffi,kui-lua,kui-node,kui-access,kui-kit
cargo xtask odin test
KUI_CONFORMANCE="$PWD/target/conformance.txt" target/debug/conformance
cargo xtask gen --check
cargo test --locked -p kui-core --test docs
```

## Batch 4 · Verified 2026-12-28

| Subagent | Outcome | Regression coverage |
| --- | --- | --- |
| A · Rendering | **DX33**. Updated the rendering and menu references. Added a [canvas chapter](../book/src/canvas.md) with a runnable chart. | Verify shared clipping, clicks, keyboard activation and wraparound. Check the CLI and npm chapter links against the built book. |
| B · Extensions | **F219, F218, F217**. Added slot counts before placement, contribution replacement and separate namespaces in one Lua interpreter. | Verify empty wrappers disappear, retained instances keep their keys, invalid updates preserve previous rows and events reach the correct plugin. Check all five bindings. |
| C · Native input | **F288**. Applied external macOS revisions at UTF-16 ranges. **W19 remains open** in the [backlog](../BACKLOG.md#input-and-accessibility). | An AppKit probe replaced a word after an emoji and inserted a second emoji. The Windows target cross-compiled and simulated two-zone drags passed. X11 omitted motion and Wayland delivered no files in the [Linux probes](../adr/0031-a-drop-zone-is-a-row-and-the-files-are-an-event.md#platform-checks-2026-12-28). |

The [archive](closed-2026-09.md#fourth-batch-after-alpha94) records five
closures. Repeat W19 with Explorer on a Windows desktop. The AppKit
probe exercised the selector directly. Real dictation remains a manual check.

```sh
cargo test --locked -p kui-native --example tutorial_08c_canvas
cargo xtask book-build --install-tools
cargo test --locked -p kui-native --lib
cargo check --locked -p kui-native --target x86_64-pc-windows-msvc
cargo xtask test --bindings --node -p kui-core,kui-ffi,kui-lua,kui-node
cargo xtask odin test
KUI_CONFORMANCE="$PWD/target/conformance.txt" target/debug/conformance
target/debug/surface
cargo xtask gen --check
cargo test --locked -p kui-core --test docs
```

## Batch 5 · Verified 2026-12-28

| Subsystem | Outcome | Regression coverage |
| --- | --- | --- |
| A · Documentation | **DX34, C87**. Distinguished portable and native font loading, shared sessions and window atlases. Defined built-in controls in the glossary and generated references. | Ran three font examples against the checkout and published alpha.94. Checked strict rustdoc, book links and stable binding names. |
| B · Host adapters | **F270**. Exposed AT-SPI window state and a wake callback. **F272 remains open** for [physical trackpad testing](../BACKLOG.md#input-and-accessibility). | Orca followed focus after a window move, resize and restore on Xvfb. AT-SPI actions woke the host. Replayed a new contact during momentum with AppKit and compared Wayland deltas with the native pixel path. |
| C · Font loading | **C161**. Returned primary family names with face counts in Rust, C, Odin and Node. | Verified aliases, collections and count-only callers. All 176 [Kawoosh launches](../startup-performance.md#bundled-family-names-in-one-pass) returned the same names. Timing varied with background work and launch order. |

The [archive](closed-2026-09.md#fifth-batch-after-alpha94) records four
closures. The Linux entry includes the Orca verification steps. The
[scrolling guide](../adr/0038-a-scroll-gesture-latches-its-target.md#embedded-glfw-and-sdl3-hosts-f272-2026-12-28)
describes per-event hints and the fallback for hosts without device information.

```sh
cargo test --locked -p kui-core --test fonts --test named_family --test tokens
cargo test --locked -p kui-native --lib system::fonts
cargo test --locked -p kui-access
cargo test --locked -p kui-ffi --lib --no-default-features
cargo xtask test --bindings --node -p kui-core,kui-ffi,kui-lua,kui-node,kui-access
target/debug/pointer
cargo xtask odin test
KUI_CONFORMANCE="$PWD/target/conformance.txt" target/debug/conformance
target/debug/surface
cargo xtask gen --check
cargo test --locked -p kui-core --test docs
```

## Batch 6 · Verified 2026-12-28

| Owner | Completed work | Regression coverage |
| --- | --- | --- |
| A · Core and Kit | **C159**. Added named one-shot messages across bindings and migrated toast dismissal and copied-state reset. | Test replay, replacement, cancellation, nested owners, unmount, a reused key, hover and repeated copying. Check deadline changes during idle Node pumps. |
| B · Node | **C140, F285**. Reused retained trees across animation frames and added explicit JSX memoization. | Count lowerings over ten native frames and JS calls over eight pumps with a click and async dispatch. Exercise invalidation, nested keys, failed draws and event delivery. |
| C · Profiling | **C145, C146**. Measured [font fallback and Kit memory](../memory-profile.md) in 21 processes. | Check glyph coverage, loaded faces, font mappings, live allocation sizes, dirty pages and graphics for matched gallery tours. |
| Coordinator · Bindings and uploads | Integrated C and Odin timers. **W21 remains open** after [paired uploads on Metal and MoltenVK](../stream-upload.md). | Check both surface examples, all 68 conformance scenes per binding and pixel readbacks for changing 1080p frames with both staging paths. |

The [archive](closed-2026-09.md#sixth-batch-after-alpha94) records five
closures. The measured first miss prompted [C162](../memory-profile.md#c162--fallback-after-a-miss).
Keep its fallback experiment separate from the replay benchmarks.

```sh
cargo test --locked -p kui-native --lib host_timer_deadlines
cargo xtask gen --check
cargo xtask test --bindings --node -p kui-core,kui-ffi,kui-lua,kui-node,kui-kit -j 5
cargo xtask odin check
cargo xtask odin test
cargo test --locked -p kui-core --test docs
cargo xtask check clippy
cargo fmt --all -- --check
```

## Batch 7 · Verified 2026-12-28

| Owner | Outcome | Verification |
| --- | --- | --- |
| A · Core and FFI | **F283**. Reused plain and non-box specifications, short animation tracks and transformed hit records. | [Four 1,000-row fixtures](../replay-allocations.md) made zero warm allocations. Test the spill path for longer tracks and the idle storage cap. |
| Coordinator · Layout | **F284**. Reused one independent fixed-size panel while a sibling changes. | [Five paired runs](../performance.md#one-changing-sibling) isolate layout and emission. Compare fresh geometry, quads, clips, hits and accessibility after movement and resource changes. |
| B · Files | **C-io, partial**. Implemented [seven operations](../adr/drafts/the-cores-io-asks.md#contract-for-hosts) in native Rust and the desktop runner. | Pause a 16 MiB save after one chunk and draw during the write. Check progress, failed and cancelled saves, dependency ordering and bounded shutdown. |
| C · Runner | **C133**. Added searchable topics, a live layout scratchpad and standalone Lua export. | Run from an empty folder, simulate folder choice, preserve existing files and run the export headlessly. Visit all 16 gallery pages. |

The [archive](closed-2026-09.md#seventh-batch-after-alpha94) records three
closures. [ADR 0073](../adr/0073-the-runner-carries-a-playground.md)
distinguishes the layout editor from the wider playground proposal.

```sh
cargo test --locked -p kui-core --lib layout_reuse
cargo test --locked -p kui-ffi --no-default-features --test messages
cargo test --locked -p kui-cli -- --test-threads=3
cargo xtask test --bindings --node -p kui-core,kui-ffi,kui-lua,kui-node,kui-kit,kui-native -j 5
cargo xtask gen --check
cargo xtask check clippy
cargo fmt --all -- --check
cargo test --locked -p kui-core --test docs
```

## Batch 8 · Verified 2026-12-28

| Subagent | Completed work | Regression coverage |
| --- | --- | --- |
| A · Text | **C162**. Checked single-character coverage before preparing catch-all fallback faces. | Compare first and repeat misses with common and mixed-script controls. Check a late face in a collection and a new registration after a miss. |
| B · Node and coordinator · C and Odin | **C-io**. Verified Node first, then the shared C and Odin implementation. [Host contract](../adr/drafts/the-cores-io-asks.md#delivery-and-owner-lifetime). | Check all seven operations, wake, cancellation, errors, delivery and shutdown. Drop a service with pending work and terminate a Node worker. |
| C · Accessibility | **F273**. Chose [host mirrors](../adr/0076-an-island-is-a-window-the-host-draws.md#mirroring-a-moving-surface). | Exercise focus, clipping, scale, state and names on a moving surface. Check pointer, keyboard and accessibility requests and reject hidden targets. |

The [archive](closed-2026-09.md#eighth-batch-after-alpha94) records three
closures. The [font probe](../memory-profile.md#c162--fallback-after-a-miss)
compares five pairs of fresh processes on the same machine. Registration
after a miss revealed a separate cache issue for measurements between
frames (C163).

A concurrent wake test exposed shared diagnostic labels across headless
loops. Each runner now keeps its labels with its own pending wakes.
The Kit gallery also uses scroll geometry when navigating back to the
first search result. A headless check returned a scrolled page to the top.

On macOS the combined suite passed 3,581 tests with 21 ignored. The
C and Odin programs each matched 68 conformance scenes. Both fresh
documentation packages included the file service reference, the island
instructions, 77 working example links and 17 live demos. These checks
cover the accessibility tree and input routing. VoiceOver announcements
and physical display changes still need device checks.

```sh
cargo test --locked -p kui-native --lib system::fonts
cargo test --locked -p kui-ffi --no-default-features --lib files::
cargo test --locked -p kui-access --no-default-features --example island
cargo xtask test --bindings --node -p kui-core,kui-access,kui-ffi,kui-lua,kui-node,kui-kit,kui-native -j 5
cargo xtask odin check
cargo xtask odin test
```

## Batch 9 · Verified 2026-12-28

| Owner | Outcome |
| --- | --- |
| Coordinator · Text | **C163**. Verified immediate plain and rich queries after registration. Preserved active and displayed text and each window’s redraw. |
| A · Linux | **W19, partial**. Verified native X11 and Wayland receivers with GTK drags at both scales. [Probe results](../adr/0031-a-drop-zone-is-a-row-and-the-files-are-an-event.md#platform-checks-2026-12-28) include motion, cancellation and release. The Windows build passed a cross-check. |
| B · Accessibility | **F274**. Reproduced `AXUnknown` in AppKit. All six buttons and reveal work. The [batch 12](#batch-12) adapter patch subsequently passed the strict probe. |
| C · Host investigations | **C124**. Added a 360-frame Kit regression. Only opening and resizing produced layout events. Capture a trace if the original flood recurs. |

The [archive](closed-2026-09.md#ninth-batch-after-alpha94) records C163.
The [macOS probe](../adr/0001-accessibility-as-data.md#scroll-areas-on-macos-f274-2026-12-28)
has a separate strict check for the role and actions. The two-zone headless
drive verifies the application’s phase sequence independently of the
native receivers.

The seven-crate integration run included the bindings and Node. It
reported 3,586 passed, 0 failed and 21 ignored. Both the CLI and npm
documentation bundles passed checks for 77 example links and 17 live
demos each.

```sh
cargo test --locked -p kui-core --test session --test caret_in_text --test text_hit
cargo test --locked -p kui-native --lib system::fonts
cargo test --locked -p kui-lua --test kit the_gallery_progress_track
cargo test --locked -p kui-access --no-default-features --test scroll_area
cargo run --locked -p kui-native --example drop -- --two-zones --headless
```

## Integration rules

- The coordinator owns shared generated outputs, backlog edits and the
  [closed index](README.md). Agents change sources and report the generator
  steps they need. Coordinate shared schema, ABI, manifest and binding changes
  before editing. Run generation once the owning changes are together.
- Run benchmarks without other builds or measurements competing for the same
  machine. Record revision, workload, device and comparison baseline. Treat
  old timings as hypotheses.
- For each change, return the reproduction, changed files, test results and
  remaining uncertainty. Check `cargo xtask gen --check` and
  `cargo test --locked -p kui-core --test docs` after integration. For binding
  changes, include `cargo xtask test --bindings --node` and the affected
  C/Odin examples. Repeat the packaged-link checks after book generation.
- Move an item to the archive only when its own checks pass or a documented
  decision closes it. Keep partial work under its original ID. Leave the 11
  deferred items parked until their recorded trigger occurs.
