# AppKit menu allocation costs

Kui installs an application menu with its Services registration, Edit and
Window by default. GPUI 0.3.0 initializes its platform menus to `None`
and installs them in `set_menus`. The [GPUI probe](../gpui/src/main.rs)
does not call it. An instrumented GPUI render queried NSApp directly.
The main menu had zero items and both Window and Services registrations
were absent. This is a difference in default work for the two probes.

## What changed

When the first request is a declaration, the runtime now retains winit's
application item and builds the standard bar only if requested later.
In [four alternating pairs](custom.csv) of a standalone native check
that installed an App and Tools declaration, median live heap blocks
fell from 16,836 to 16,784. This pilot drained an autorelease pool
after installation, waited 0.5 seconds and sampled `ps` and `heap`.
An app using the default standard menu still builds that menu at startup.

Reinstalling the same standard bar on macOS 27.2.1 grew its Edit menu
from 13 rows to 17 and then 21. Each time AppKit added three duplicate
hidden key equivalents and a redundant separator. The fix compares
hidden system rows by action, key and modifiers and removes trailing
system separators. App-declared rows are outside the comparison.
The native check reproduced the growth with the previous implementation
and retained all 13 rows, including five text actions, across restores
with the fix.

## What the Edit menu costs

In the [call trees](stacks.csv), 3,284 of 3,507 small live records under
`setMainMenu:` ran through Kui's menu application. AppKit's Edit setup
accounts for most of them. The application asks for the native menus once.
AppKit resolves system symbols, loads a CoreUI alias dictionary (1,322
records) and builds an AutoFill row (1,204 records). Removing the
unsupported AutoFill row after setup leaves shared image caches in place.
These counts overlap. The normal call tree includes calls to
`setMainMenu:` inside other calls to the same method. The parser counts
the outer call once. These samples use a separate process and can differ
slightly from the [inverted stack report](../stacks/README.md).

[Four exploratory pairs](no-edit.csv) compare the previous Kui probe with
a disposable copy that still built but never attached its Edit menu.
Median RSS fell from 95,024 to 94,344 KiB. Clean mapped files fell by
496 KiB and live default-zone allocations by 4,981. These diagnostic
windows were outside the quiet benchmark. The omission changes behavior
and is **excluded** from the runtime and main comparison.

AppKit scans a fresh menu root when installed. It supplies the current
Dictation and Emoji & Symbols commands, including hidden alternate
shortcuts. Deferring installation until opening the menu or focusing an
editor would leave those actions unavailable beforehand. Kui retains
the [standard menu behavior](../../../docs/adr/0030-the-standard-menus-the-runner-keeps.md).

## Checking menu transitions

From `tools/ui-comparison` on macOS, after building the release Kui probe,
run the native check in its own process on the main thread.

```bash
out=$(mktemp -d)
bash menu/check.sh "$out"
```

The [check](check.rs) exercises a declared bar, one beside the standard
menus, a switch to the default bar and successive restorations. It checks
application item and Services identity, Window registration, Copy chord
replay, declared tag lookup and AppKit's visible and hidden text actions.

## Reproducing the diagnostic comparison

Use two disposable copies of the previous source with the same release
probe. In the second copy only, omit the first
`root.addItem(&titled_head(mtm, "Edit", &edit));` in
[macos_menu.rs](../../../crates/kui-native/src/macos_menu.rs). Build
both probes. Run [rss/idle.py](../rss/idle.py) with the two paths as
`--kui` and `--gpui`, omitting the actual GPUI build from this comparison.
Use four rounds. For the stack breakdown, set `prev` and `noedit` to
those executables and use a fresh temporary directory.

```bash
out=$(mktemp -d)
capture_menu() (
  MallocStackLogging=1 SCENE=idle "$1" >/dev/null &
  pid=$!
  trap 'kill "$pid"' EXIT
  sleep 3
  malloc_history "$pid" -q -callTree -ignoreThreads -noContent '.*[1-64]'
)
capture_menu "$prev" > "$out/prev.tree"
capture_menu "$noedit" > "$out/noedit.tree"
python3 menu/stacks.py prev="$out/prev.tree" noedit="$out/noedit.tree"
```

Keep raw traces local. The [parser](stacks.py) emits aggregate counts.
