# Apps in Lua: Kit and the runner

At the end of this chapter, a task list runs from one Lua file, with no
Rust of your own, drawn by Kit — and a test checks it without a window.

<a data-kui-example="440" href="live/tasks/index.html">Live Lua task list</a>

To write a view directly in the book, open the [Lua playground](playground.md).

## Build for the browser

The browser example was built by `kui pack --format web` from the Lua
project below. Its data file is stored in this browser.

```bash
kui pack tasks --format web --out dist
```

Serve `dist` over HTTP during development or deploy its contents to a
static HTTPS host. Apps on the same site store data separately by
their project ID.

The checkout also embeds this project on
[iOS and Android](mobile.md). Each mobile app keeps its own data.

## The host you do not write

The last chapter's host was yours. `kui` is one written for you
([ADR 0064](https://github.com/qxuken/kui/blob/main/docs/adr/0064-the-kui-runner.md)):
a binary that opens the window, loads your script as the app, loads
**Kit** beside it — a UI kit of ready components, drawn in a skin — and
gives the script a standard library: files, processes, HTTP, timers,
tasks. Install it with the script each release carries (Windows has
`install.ps1` beside it), or from npm:

```bash
curl -fsSL https://github.com/qxuken/kui/releases/download/v0.1.0-alpha.68/install.sh | sh
```

```bash
npm i -g @qxuken/kui-cli
```

`kui upgrade` later moves it to the newest release.

Then start an app, and run it:

```bash
kui new tasks
```

```bash
kui run --watch tasks
```

`--watch` reloads the script when you save it and keeps the model, so the
window you are looking at is the one you are editing.

## The docs, at your version

The runner carries kui's docs for its own version: the prop reference,
the how-do-I index, Kit's components, this book as text and the design
records. Ask it from a terminal:

```bash
kui docs hover_bg
```

```bash
kui docs kit.table
```

A prop in either spelling, a component or a question finds the rows and
entries that match, best first; `kui docs --adr 64` prints a design
record, and `kui docs` alone opens this book.

To keep them beside the app, for your editor or the coding agent you
work with, ask when you start it:

```bash
kui new tasks --docs
```

`--docs` writes them into `.kui/docs`, next to the types in `.kui/types`
(both gitignored). `--agents` writes them too, and a short block for
coding agents into `AGENTS.md` — or between markers at the end of an
`AGENTS.md` or `CLAUDE.md` the app already has — naming the version,
where the types and docs are, and the commands. `kui types --docs` (or
`--agents`) does the same for an app that already exists. Either is
remembered in `kui.config.lua` as `tooling = { docs = true }`, and when
`kui upgrade` brings a new runner, the next `kui run` or `kui check`
writes `.kui/` — and the block, between its markers — again for it.

## The folder

An app is a folder. `kui.config.lua` names it, gives it an `id` and a
version, and says its entry and its window:

```lua
{{#include ../../../examples/lua/tutorial/tasks/kui.config.lua:config}}
```

The entry is a Lua script. The runner looks for three globals,
`init`, `update` and `view`. Together they implement the loop from
[State and messages](messages.md).

## The model

`init()` returns the model, which the runner keeps in the global
`model`. It reads the tasks from a file, if there is one — a call that
waits, at the top level, which is fine before the window opens:

```lua
{{#include ../../../examples/lua/tutorial/tasks/main.lua:init}}
```

`kui.fs.read` raises an error when the file cannot be read, and
`kui.json.decode` when it is not JSON. Each has a `try_` form, as every
runner call that can fail on its input or on the world does: `true` and
what the call returns, or `false` and the error's message. `init`
puts the message where Kit draws a mistake, so a broken file opens the
app and says why, where the plain calls would have stopped it.

Where the file is comes from the command line. `kui.parse_args` reads
the app's own arguments — what follows `--` — against a spec, and
writes `--help` from it:

```lua
{{#include ../../../examples/lua/tutorial/tasks/main.lua:args}}
```

```bash
kui run tasks -- --file /tmp/tasks.json
```

For an app with command-line actions as well as a window, add `commands`
to the spec. Each command is another spec with its own options and
positional arguments:

```lua
local opts = kui.parse_args {
  commands = {
    export = {
      about = "Export tasks",
      args = { { name = "file", required = true } },
    },
  },
}
if opts.command == "export" then
  -- Export to opts.command_args.file here.
  kui.exit(0)
  return
end
```

`kui run tasks -- export tasks.json` selects the command;
`kui run tasks -- export --help` prints its help before opening a window.
With no command, parsing returns normally so the app can open its window.
Set `command_required = true` to require a command. Commands can nest;
each selection adds `command` and `command_args` to that scope's result.
Parent options work before or after the command and stay in the parent's
result; the nearest definition wins when flag spellings overlap. Fixed
parent positionals precede the command; variadic positionals and `rest`
belong in a spec without commands.

## The view, from Kit

`require("kit.ui")` gives you Kit's components as functions. Each takes
its props and any children. An `on_*` prop names the message its event
arrives as. The view uses the same `column` and `text` builders as the
[notes plugin](extensions.md#a-component-placed-by-name), with `$kitBg`
for the window background.

```lua
{{#include ../../../examples/lua/tutorial/tasks/main.lua:view}}
```

The runner loads Kit as an [extension](extensions.md), so
`kit.button(…)` places the component `kit/button`. Its
events are your messages, with the event's fields under the event's
name — a checkbox's `toggle = { checked }`, a field's `change = { text }`.

## Update

`update(msg)` hears every message — your nodes', Kit's, and what the
app dispatches itself — and changes `model`. The next frame draws it:

```lua
{{#include ../../../examples/lua/tutorial/tasks/main.lua:update}}
```

An empty task is refused with `error`, which Kit draws under the field
in the danger colour and reads after its name.

## Saving a task

This example uses the synchronous `kui.fs.write`. On desktop, `kui.spawn` starts
immediately and yields only for operations that support waiting. On mobile
and in the browser, queued tasks run between frames. Keep writes small so
the window stays responsive. After saving, the task sends a message back
with `kui.dispatch`.

```lua
{{#include ../../../examples/lua/tutorial/tasks/main.lua:save}}
```

`kui.json.array` marks the list, so that an empty one is written `[]`
and not `{}`.

### A larger save on desktop

For a large export, start a file job from the app's update handler.
Here `data` is the text or byte channel to save and `path` is the
destination. The runner sends the callback to the app when the job ends.

```lua
local function export(path, data)
  local accepted, job, code = kui.fs.try_start({
    op = "write", path = path, data = data, progress = true
  }, function(ok, result, reason)
    if ok then
      kui.dispatch({ kind = "saved" })
    else
      kui.dispatch({ kind = "save_failed", message = result, code = reason })
    end
  end)
  if not accepted then
    kui.dispatch({ kind = "save_failed", message = job, code = code })
    return nil
  end
  return job
end
```

Handle `save_failed` in your update function and keep the returned job
until the callback arrives. Read `job:progress()` for the bytes copied
and expected. The destination changes only when the completed file is
published. A successful `job:cancel()` prevents that replacement.
For a second save to the same path, use `after = job.id` to wait for
the first one. Independent jobs may finish in either order.

## The test

`kui test` discovers test files and runs their named cases. Start the app
with arguments pointing at a temporary file, drive its actual controls,
and inspect its model. Each case gets fresh app state:

```lua
{{#include ../../../examples/lua/tutorial/tasks/test/main.lua:test}}
```

```bash
cd tasks && kui test
```

`kui test --headed` shows the same execution. `--debug` opens the Kit
inspector and pauses before actions; `--ui` browses recorded frames,
state, messages and I/O. See [Testing without a window](testing.md) for
snapshots, mocks and CI output.

What `update` cannot show is what the keyboard and the pointer do on
their way to it: which control Tab lands on, which key a focused control
keeps, what is under a click. `kui.input` sends a headless run what a
window gets from the OS — `kui.input.key("tab")`,
`kui.input.key("down", { alt = true })`, `kui.input.move(x, y)`,
`kui.input.click(x, y)`, `kui.input.text("hi")` — each handled before
the next frame, so a timer step that presses Tab and a view that prints
`env.focus` a step later read the frame after it.

## Desktop audio streams

The desktop runner can capture and play raw PCM. Call
`kui.audio.devices("input")` or `kui.audio.devices("output")` for a
list of devices, then pass an ID to `kui.audio.open_input({device = id})`
or `kui.audio.open_output({device = id})`. Leaving out the options uses
the system default. Open the microphone in response to a user action.

A timer can poll `stream:status().levels` for each channel's peak and RMS.
`input:read()` returns interleaved 32-bit little-endian floats as a binary
string. `output:write(bytes)` returns the number of whole frames queued.
Close each stream with `stream:close()` when finished. To see a working
recorder with two device selectors, run `kui run examples/lua/features/audio`
from the repository. The [runner reference](https://github.com/qxuken/kui/blob/main/crates/kui-cli/README.md#desktop-audio)
covers formats, device errors, and routing UI sounds.

## Open a recording or a shared app

Start Kui Desktop with `kui desktop`. Choose a file with ⌘O on macOS or
Ctrl+O on Windows and Linux, or drop it on the window. The desktop
installer also registers both of Kui's file types with the file manager.

- A `.kuitrace` opens in the trace inspector. Select a frame or span to
  see its details. Use **Filters** on narrow windows or **?** for shortcuts.
- A `.kui` file is an executable app. Check its path and choose **Run app**
  only if you trust the source. It opens in a separate process with your
  permissions. Press Escape to cancel.

To share an app with someone who has Kui Desktop, run
`kui pack tasks --format kui`. To launch the archive directly from a
terminal, use `kui run path/to/app.kui`. The CLI runs it immediately.

## Connect to a document server

Kui Desktop on macOS, Linux and Windows registers `kui://` links. A link
such as `kui://chat.lan:43965` fills in **Document URL**. Check the address
before connecting. Follow the
[server setup](https://github.com/qxuken/kui/blob/main/docs/document-sessions.md)
in the matching checkout. For a disposable local server, build the release
preview and run the following from the repository root.

```bash
cargo build --release --locked --target-dir target -p kui-cli --features document-sessions
python3 -B experiments/watch-fleet/documents.py --direct --desktop
```

The trial fills in the server address and prints the invitation file path.
Select **Choose invitation…**, pick that file and press **Enroll and connect**.
The viewer opens separately. Closing Desktop removes this trial's profiles
and stops the server.

For a private document, open the host's link or enter the same address by hand.
Ask the administrator for a private `.kui-invite` file for that exact
hostname and port. They create it with `kui session invite` and transfer it
separately using a verified, confidential channel. It pins the server
and lets the first device to present it claim the account within 15 minutes.
Keep it confidential and delete it after enrollment. Your device key stays
on this machine. For later visits, enter the address and press **Connect**
or run `kui connect kui://chat.lan:43965`. Manually paired profiles
such as `kui://studio` still work. Browser links require an explicit port. Private DNS links
must resolve to private IPv4 or loopback. A CLI build alone does not install a
system URL handler.

The experimental [Internet gateway](https://github.com/qxuken/kui/blob/main/docs/public-documents.md)
uses `kui://HOST:443#wss=FINGERPRINT` for a trusted app. Open the full link,
check the DNS name and choose **Browse as guest**. Internet guests sign in
through their browser. Device invitations stay on private connections.

To host the sample on a single Unix server, follow the
[site setup guide](https://github.com/qxuken/kui/blob/main/docs/public-documents.md#run-with-a-confidential-oidc-provider).
It uses a session-enabled runner, a private Node adapter, HTTPS and a
confidential OIDC client. The setup helper generates the two configurations.
Run its `check` and `probe` commands before opening the public route. Test
checkout with disposable accounts. An identity provider outage can prevent
sign-in while existing and new guests continue browsing.

With matching experimental builds, open the shop and its editable basket
together with `kui connect "$SHOP_LINK" --workspace basket`. To try the
[native workspace](https://github.com/qxuken/kui/blob/main/docs/document-workspace.md)
locally from a checkout with a session-enabled release runner, run

```bash
python3 -B experiments/watch-fleet/documents.py --shop --viewer --workspace --demo-device
```

Change quantities in either pane. **F6** starts or stops a test download.
**F3** cycles network profiles even during a transfer. The host
[adjusts block size](https://github.com/qxuken/kui/blob/main/docs/adaptive-scheduling.md)
as the viewer acknowledges data. To test
[reuse](https://github.com/qxuken/kui/blob/main/docs/retained-scheduling.md),
let one download complete and start another within 15 seconds. The viewer and host
check delivery spacing before reusing the previous estimate.
A sudden slowdown can still delay edits
while queued data drains. To try a
[separate connection for downloads](https://github.com/qxuken/kui/blob/main/docs/split-transfers.md),
run the same command with `KUI_SPLIT_BULK=1` in the viewer environment.
Only public exports can use it. It uses fixed blocks and falls back to
the primary if setup fails. A shared network queue can still delay edits.
**F4** cuts the primary connection and any attached download. Both
views reconnect automatically. Restart interrupted downloads manually.
To open one view, use `--origin-document main` or `--origin-document basket`
instead of `--workspace basket`. To finish checkout from a standalone
basket, close it and reopen the main document with the same guest identity.

A LAN guest shop link includes a server fingerprint beginning with `#sha256=`.
Use the complete link from a trusted source. Select **Browse as guest**
to start without an invitation. This visit is remembered on your device.
To try checkout with a disposable enrolled account, run the following
after the release build above.

```bash
python3 -B experiments/watch-fleet/documents.py --shop --desktop --demo-device
```

Pick a quantity, select **Review order**, then **Sign in** and **Use this
device as Viewer**. Check the account and quote before placing the demo
order. An operator can also verify your identity separately. The grant
applies only to the current quote.

A guest link can also offer **Continue in browser**. Desktop opens the
site's sign-in page in your browser. Compare the site and request reference
with Kui before approving. Switch back to Kui if it stays behind the browser.
The grant applies to the current quote. Placing the order takes a separate
click.

The [Keycloak trial](https://github.com/qxuken/kui/blob/main/docs/document-auth-pipe.md)
uses a disposable local issuer, a trusted server adapter and the same
Desktop viewer. No sign-in code or local browser launcher is needed.
Use only the documented test accounts in that realm.

F3 cycles link profiles.
Press F4 to disconnect and watch the viewer reconnect. Private sessions
authenticate both peers. Guest sessions pin the server and reuse a visitor
key. Persistence
of edits and receipts depends on the app. Bare numeric loopback commands
without `kui://` remain unencrypted and unauthenticated. A [watch](watch.md)
read grant does not give permission to operate a document.

## Shipping it

Each desktop package bundles the native runner and your Lua project.
`kui pack` can assemble all the desktop targets from one machine.

```bash
kui pack tasks --target all --installer https://example.com/tasks/
```

`dist/` then holds a `.app` for macOS, an `.exe` for Windows, a binary for
each Linux, `SHA256SUMS`, and an `install.sh` and `install.ps1` that
fetch the right one from the URL you gave. Upload the folder there, and
`curl -fsSL https://example.com/tasks/install.sh | sh` installs it.
`--format npm` writes a package instead, for a team that already has
Node and a registry of its own.

The `id` is what names the app's own folder, `kui.data_dir` — which is
why the task list keeps its file there: a packed app's own files are
read-only.

Install `rcodesign` when packing macOS apps on Linux. For direct macOS
distribution, add `--macos-notarize` to the pack command.
The [Linux packaging guide](pack-macos.md) shows the Docker workflow and
the checks to run on the receiving Mac.

## Where the runner goes from here

- **The standard library** — `kui.http` (a client and a server),
  `kui.process`, `kui.timer`, `kui.fs.walk`, workers on other cores,
  sqlite — is listed in the
  [runner's README](https://github.com/qxuken/kui/blob/main/crates/kui-cli/README.md).
- **Kit** — fields, tables of a hundred thousand rows, charts, a trace
  waterfall, dialogs, toasts, three skins — is in
  [`addons/kit`](https://github.com/qxuken/kui/tree/main/addons/kit);
  `kui play` opens its built-in gallery. Try `kui play minColumn` to edit
  the layout, gap, minimum column width and labels. Save to an empty
  folder, then run `kui run` there to replay the example from `main.lua`.
  Use Find for other topics, or open a component with `kui play kit.table`.
  From a checkout, `kui run addons/kit/app` opens the same gallery.
- **[Kit samples](https://github.com/qxuken/kui/tree/main/addons/kit/samples)**
  include an HTTP client with a mock API, an operations dashboard in Teal,
  a SQLite notebook, a settings window and a [presentation](presentations.md).
- **Teal**, typed Lua: name the entry `main.tl` and `kui check` types
  it against kui's, Kit's and the runner's declarations.
- **Devtools**: `kui run --devtools` opens the panel, and its Log tab
  has what the app printed.
