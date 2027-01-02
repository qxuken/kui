# kui — the runner

`kui` runs a Lua or Teal app with Kit and a standard library, and nothing
else to install ([ADR 0064](../../docs/adr/0064-the-kui-runner.md)).

Install it from a release — `install.sh` (macOS, Linux) and `install.ps1`
(Windows) are assets of each, beside the runners and their `SHA256SUMS`
— or from npm, and `kui upgrade` keeps it current:

```bash
curl -fsSL https://github.com/qxuken/kui/releases/download/v0.1.0-alpha.68/install.sh | sh
```

```bash
npm i -g @qxuken/kui-cli
```

```bash
kui new hello
```

```bash
kui run --watch hello
```

An app is a kui-lua script: `view(env)` returns its tree, `update(msg)`
hears every event its nodes raise and every `kui.dispatch`, and `init()`,
when it is defined, makes the `model` a `--watch` reload keeps.

```lua
local kit = require("kit.ui")

function init() return { count = 0, joke = nil } end

function update(msg)
  if msg.kind == "add" then
    model.count = model.count + 1
  elseif msg.kind == "fetch" then
    kui.spawn(function()                       -- a task: the window keeps drawing
      local r = kui.http.get("https://icanhazdadjoke.com/", { headers = { accept = "text/plain" } })
      kui.dispatch({ kind = "joke", text = r.body })
    end)
  elseif msg.kind == "joke" then
    model.joke = msg.text
  end
end

function view(env)
  return column { width = "grow",
    kit.toolbar({}, {
      kit.button({ label = "Add one", variant = "primary", on_press = { kind = "add" } }),
      kit.button({ label = "Fetch a joke", on_press = { kind = "fetch" } }),
    }),
    kit.stat({ label = "Count", value = tostring(model.count) }),
  }
end
```

## Commands

| Command | What |
| --- | --- |
| `kui run [path]` | Runs the app at `path`: a `.lua` or `.tl` file, or a folder (its `kui.config.lua` names the entry, else `main.lua`, `main.tl`, `app.lua`). `kui <path>` is the same. |
| `kui serve [path]` | Runs one headless app for a [native remote window](#native-remote-window). |
| `kui connect [IP:PORT]` | Opens a native viewer with optional network simulation. |
| `kui play [topic]` | Opens the built-in Kit gallery, with live components, source, guides, themes and an editable layout playground. Try `kui play minColumn` or `kui play kit.table`. Run options apply. |
| `--watch` | Reloads when the app's files change, keeping `model`; a load that fails keeps the old code and shows the error over the window. |
| `--headless` | No window: a server, a script, a test. |
| `--shot out.png [--after ms]` | No window: writes a frame after `ms` (800) and ends. |
| `--shot out.gif --record ms` | No window: records `ms` of frames from `--after` on into an animation (`.gif`, or `.png` for an animated PNG) and ends: a switch's slide, a toast's exit, to look at frame by frame. |
| `--size WxH` | The window's size (1000×700, or the manifest's). |
| `--scale S` | With `--headless` or `--shot`, the display's scale (1): `1.5` draws as a 150% display does, fractional pixels and all. A window takes its monitor's. |
| `KUI_PAINT_AUDIT=1` | In the environment: every frame checks that nothing a node draws leaves the box that clips or scrolls it (ADR 0074), a `paint-escape` warning per node that does; a headless run prints the counts at its end. A test aid. |
| `--appearance light\|dark` | Pins the appearance over the OS's, so a token with a light and a dark value takes that one; headless has no OS to ask, so a `--shot` in light needs it. |
| `--platform macos\|windows\|linux` | With `--headless` or `--shot`, draws as that platform does rather than this machine's: a menu's shortcuts (`⌥⌘8` or `Ctrl+Alt+8`), the modifier a shortcut and an editing key mean (⌘ or Ctrl), `env.platform` and the `platform` conditions, and under custom chrome its titlebar — on `macos` the traffic lights' room at macOS 27's place for the manifest's `titlebar`. So a README's pictures match whichever machine takes them. |
| `-- args…` | What follows is the app's own, in `kui.args`: `kui run . -- --port 3001`. |
| `--devtools` | Opens with the devtools panel; its Log tab has what the app printed and logged. |
| `--no-rename` | Keeps the name "kui" in the Dock and ⌘Tab (macOS names an app by its binary, so a windowed run relaunches as a free clone named after the app). |
| `kui desktop [file]` | Opens the desktop viewer. Traces open directly. Running an executable `.kui` archive requires confirmation. |
| `kui perf [recording]` | Opens a `.kuitrace` in kui-perf, the trace inspector (ADR 0075), carried inside the runner; the run options apply. |
| `kui perf <query> ...` | Windowless `summary`, `frames`/`frame`, `spans`/`span`, `counters`, `marks` and `compare`, with text or `--json`, scopes, filters and explicit result limits. `kui perf --help` lists the options; `kui perf RECORDING --frame ID`, `--span ID`, `--frames FIRST:LAST` or `--time FROM:TO` continues in the viewer (ADR 0078). |
| `kui test [path]` | Discovers Lua/Teal app tests; `--headed` shows execution, `--debug` pauses with the Kit inspector, `--ui` opens recorded history. See [Testing](../../docs/book/src/testing.md). |
| `kui test report\|output\|events PATH` | Reads saved results, full stdout/stderr, or structured events without a window; `--json` supports agents. Test runs also accept `--json`. |
| `kui check [path]` | Type-checks the app's `.tl` files against kui's, Kit's and the runner's declarations. |
| `kui new <dir>` | Starts an app, with its editor declarations. |
| `kui types [path]` | Writes `.kui/types` (lua-language-server's and Teal's declarations), `.luarc.json` and `tlconfig.lua`. |
| `kui pack [path]` | Builds the app for desktop or the web. Use `--format web` for a static site, or `--target linux-x64,darwin-arm64,win32-x64,linux-arm64` (or `all`) for desktop. See [Shipping an app](#shipping-an-app). |
| `kui upgrade [version]` | Replaces this `kui` with the release's (the latest by default); one npm or Homebrew installed says the command to use instead. |
| `kui runners fetch <version> --to <dir>` | Downloads every platform's runner with its checksums, laid out as the release is, for a mirror (`latest` also writes `latest.txt`). |

For an end-to-end perf workflow, option reference, JSON contract and Lua
examples, see the [perf exploration guide](../../tools/kui-perf/README.md).

When saving or replaying a frame in `kui test`, the runner allows 64 MiB
of uncompressed drawing metadata and a separate 64 MiB of uncompressed
sprite geometry. Draws that use identical sprite data count only once
toward the geometry limit.

## Native remote window

See [the networking proposal](../../docs/kui-networking.md) for ownership, reconnects and the limits of these experiments.

A [guest shop link](../../docs/document-sessions.md#guest-shop-and-checkout)
includes a public server fingerprint. Select **Browse as guest** to start.
Use the original Desktop window for optional device enrollment. At checkout,
choose **Sign in** in the viewer. The site may offer device or
[browser approval](../../docs/document-auth-pipe.md) for one quote.

For a private LAN, see [authenticated document sessions](../../docs/document-sessions.md).
For a controlled Internet pilot, see the [public guest gateway](../../docs/public-documents.md).
Build with `document-sessions` on macOS, Linux or Windows and open
`kui desktop kui://192.168.1.20:43965` with your server's private address.
Choose a private invitation from the trusted host and approve enrollment.
Reconnect with `kui connect kui://192.168.1.20:43965`. Manually paired
profiles such as `kui://studio` also work. Install Kui Desktop for browser links.
For a DNS address, issue the invitation with `--host chat.lan` and use
`kui://chat.lan:43965` on the client.

The original numeric address commands use unencrypted, unauthenticated TCP on loopback.
Only shared collection apps support multiple viewers. Use matching builds on a trusted machine with an app you trust.
Anyone who can reach the port can operate the app.

### Try a virtual chat timeline

Run `python3 scripts/compare-remote.py --chat --pair --offline 25000` for
[the Nightshift conflict and recovery walkthrough](../../addons/kit/samples/chat/README.md).
Both windows use the same server. When connecting by hand, give each
viewer a distinct name with `kui connect ADDRESS --mode document --client NAME`.
Names scope demo reactions and receipts. Anyone can claim a name.

Run `python3 scripts/compare-remote.py --chat` for one larger window.
Jump to a message by ID, press F4, send two messages and react to a third.
The installed collection component queues the operations and retries them
when the same server reconnects. The sample README covers the optional
`--outbox-dir DIR` setting for recovering after a viewer restart.
Use a separate directory per service and one viewer per identity. With
`--client NAME`, the viewer keeps the outbox and witness together under
`DIR/client.<hex bytes of NAME>`, so `Alice` and `alice` stay separate.
The default identity, also written `--client Local`, uses `DIR` directly.
If the viewer detects a legacy name directory, stop the viewers and verify
its owner. Copy the contents, including the witness, into the indicated
location in a fresh directory. Keep the original offline. An unreadable
outbox pauses collection writes until you repair it and restart the viewer.

Run `python3 scripts/compare-remote.py --checklist` to try the same
[collection operations](../kui-document/README.md#collection-experiment)
with fixed-height tasks and a two-field form. Press F4, add a task
and toggle an existing task.

### Try optimistic settings

Run `python3 scripts/compare-remote.py --console` to open the
[Harbor prototype](../../addons/kit/samples/server-console) with a
temporary server workspace, live log and read-only file browser.
Open `config/monitor.toml` and change a setting. F5 switches between
immediate local feedback and waiting for confirmation. Try a batch
size of 8 for a rejection or press F4 to edit offline for 12 seconds.

### Compare document placements

Run `python3 scripts/preferences.py` to open the same Preferences app on a
server, in a local worker and embedded in a remote page. Ctrl+4 cuts the
focused page's link for 12 seconds. See the [placement experiment](../../docs/remote-unified.md)
for the binary wire option and measured patch sizes.

### Compare document and quads

From the repository root, run the [comparison launcher](../../scripts/compare-remote.py).

```sh
python3 scripts/compare-remote.py --stats
```

It builds the release CLI and opens two independent copies of Preferences
on separate loopback ports. Both start at 100 ± 35 ms each way and 256 kbps.
F4 disconnects the active window for eight seconds. Close both windows or
press Ctrl+C in the launcher's terminal to stop the pair and remove their
temporary settings files. Pass viewer flags to change both profiles.
`--binary` selects MessagePack for the document viewer only.
Quads supports up to 8192 physical pixels per side. On a 2× display that
means 4096 logical pixels. Reduce the window size to resume a paused view.

Try typing `sync`, resizing and scrolling in each window. Press F4, select
the search text and type `proxy`. The document viewer shows an amber offline
notice with a count of local drafts. Check the title bar for pending edits
and the active profile. F3 changes only the focused viewer.

| Mode | Runs in the viewer | During an outage |
| --- | --- | --- |
| `--mode quads` (default) | Draw the server's display list, glyphs, images and shaders | Keep the last frame and gate input |
| `--mode document` | Run local Core and bundled Kit on data-only declarations, lay out the window, route input and apply bindings | Resize, scroll cached content, hover, select and edit text. Server actions wait for connectivity and must be triggered again. |

In document mode, the server owns search results, validation, navigation
and saves. The viewer shows the latest local draft while waiting. On reconnect,
a matching server value retires the draft. The viewer retries a different
value only when the field remains mounted and enabled in the same session,
the proposed value is still allowed and the server value matches the base
or last sent edit. Conflicts, removed or unavailable fields and new sessions
discard the affected drafts. Drafts live only in the viewer process. If a
draft cannot be restored, the viewer shows a warning for eight seconds and
logs the reason.

The [document prototype](../kui-document) supports the Preferences subset of
Kit and ordinary rows, columns, text and menu bars. The Sync folder field
allows typing a host path. Its Choose button is omitted until a picker can
specify which machine owns the directory. The viewer loads no Lua source or
bytecode from the server. Both sides use their installed runtimes.

### Run one mode

From the repository root, start the existing Kit Preferences sample with a
temporary settings file so you can try saving changes safely.

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked -p kui-cli
target/debug/kui serve addons/kit/samples/preferences -- --config "$(mktemp -d)/tidewater.toml"
```

In a second terminal at the same root, open the viewer.

```sh
target/debug/kui connect --stats
```

For document mode, add `--mode document` to both commands, before the
server's `--` separator. Match the ports and modes on both sides.

Change a toggle, leave it unsaved, type `sync` in search, then scroll.
Try the same actions on each profile. Cut the connection while dragging a
slider. In quads mode the window keeps the last frame and ignores app input until a fresh
frame arrives. The server cancels pointer capture and keeps changes it has
already processed. Check that your pending change and search are still there.

| Viewer key | Effect |
| --- | --- |
| F1 / F2 | Decrease / increase one-way latency by 25 ms. |
| F3 | Cycle through local, 40 ± 10 ms at 5,000 kbps, and 100 ± 35 ms at 256 kbps. |
| F4 | Close the socket, wait three seconds by default, then reconnect. |
| F5 / Ctrl+5 | In document mode, toggle prediction for switches and value controls. Text editing and split drags stay local. |
| F6 / Ctrl+6 | Arm or cancel a one-shot disconnect on the next accepted shared collection write. Its receipt is dropped. |

Ctrl+1 through Ctrl+4 do the same. For a repeatable test, close the viewer,
leave `serve` running and launch this viewer instead.

```sh
target/debug/kui connect --stats --latency 100 --jitter 35 --kbps 256 \
  --disconnect-after 5000 --offline 2000
```

The timer starts when the first frame is shown or document installed and cuts the connection once.
The simulator schedules ordered messages in both directions. Latency and
jitter are in milliseconds each way. Bandwidth is in kilobits per second per
direction, with zero for unlimited. It models queueing and outages, without
packet-level loss or retransmission. Quads mode reports the age of the latest
echoed input when a frame is applied. Document mode reports the time from
sending a semantic action to applying the server response. Neither measures
local input-to-screen latency.

Both network modes disconnect after 30 seconds without progress while waiting
for setup or a frame acknowledgment. At 1 kbps even a 32 KB first frame
takes about 256 seconds. If the viewer keeps reconnecting, press F3 to
switch profiles or raise `--kbps`. Document snapshots and deltas have a
4 MiB uncompressed record limit and a 4 MiB limit on the reconstructed
root measured as compact JSON.

When started separately, closing the viewer leaves the session running. Stop `serve` with Ctrl+C to
end it. Restarting the server loses unsaved state. Quads mode supports
one window and no sprite batches. The headless clipboard serves app
requests only. Quads does not forward the system clipboard or implement
the editor shortcuts for Copy, Cut and Paste. Key events omit Caps Lock
and Num Lock state and the viewer uses the platform default for Option. Select All, Undo and Redo
work in stock editors. Use document mode for native text interaction.
For another port,
pass `--listen 127.0.0.1:7879` to `serve` and `127.0.0.1:7879` to `connect`.
Run `kui connect --help` for the remaining options.

## App subcommands

`kui.parse_args` accepts a `commands` table whose keys are command names
and whose values are specs of their own:

```lua
local opts = kui.parse_args {
  about = "A notes app",
  options = { verbose = { type = "boolean", short = "v" } },
  commands = {
    export = {
      about = "Export notes to a file",
      options = { format = { choices = { "json", "text" }, default = "json" } },
      args = { { name = "file", required = true } },
    },
  },
}
if opts.command == "export" then
  local export = opts.command_args
  -- Write export.file in export.format; opts.verbose applies here too.
  kui.exit(0)
  return
end
-- With no command, continue to the app's window.
```

```sh
kui run . -- export notes.json --format=json -v
kui run . -- export --help
```

The result keeps parent options at the parent level, the selected name
in `command`, and the child's parsed values in `command_args`. A child
can declare `commands` too, with the same result shape at each level.
Commands are optional; set `command_required = true` on any spec to
require one there. Help lists commands and describes the selected command;
unknown commands get typo suggestions. Help and argument errors end the
app before a window opens, with exit codes 0 and 2 respectively.

Parent options work before or after a command. For a repeated flag
spelling, the nearest command's definition wins; its value stays in that
command's result. Fixed positional arguments on a parent precede its
command. Put variadic positionals (`many`) and `rest` in a spec without
commands. `command` and `command_args` are reserved result names in specs
with commands. `--` ends option and command recognition in the current
scope, so a leaf can accept literal values such as `--help`.

## The standard library

A call marked *waits* yields inside a task (`kui.spawn`) and blocks
anywhere else, so a script's top level reads its config the plain way and
a task never stops a frame.

A call that can fail on its input or on the world — a file, text read
in, the network, a process, a database, a worker's script — has a `try_`
form that returns `true` and what the call returns, or `false`, the
error's message and a code to match on: `local ok, text, code =
kui.fs.try_read(path)`, `db:try_query(sql)`. The plain call is made from it and raises the
message at the line that called it, with no traceback. Only an argument
of the wrong type raises from a `try_` form. A `try_` form waits as its
call does; a decoded `null` is `true, nil`, not a failure; an HTTP 404
is a response, a refused connection is `false`. The `try_` forms:
`decode`/`encode` of `kui.json`, `kui.toml` and `kui.yaml`; `kui.fs`'s
`read`, `write`, `append`, `create`, `list`, `lines`, `walk`, `mkdir`,
`remove`, `rename`, `start`, `bytes`; `kui.process.run` and `spawn`, and a process's
`read_line`, `write`, `wait`; every `kui.http` request and `serve`;
`kui.sqlite.open` and a database's `query`, `first`, `exec`,
`transaction`; `kui.trace.open` and `read`; `kui.worker` and a worker's
`dispatch`; `decode` of `kui.base64` and `kui.hex`; `kui.crypto`'s
`encrypt`, `decrypt`, `pbkdf2`, `argon2`, `hash_password`,
`verify_password`;
`kui.secrets`' `get`, `set`, `delete` and `kui.images`' `load`, `decode`.
The `kui.audio` module also provides `try_` forms for all four functions
and for the stream methods `read`, `write` and `status`.

The codes are one set across the runner, named alike on every OS where
the messages are each OS's own:

| Code | When |
| --- | --- |
| `not_found` | No such file or folder (`kui.fs`, `kui.worker`), no such command (`kui.process`). |
| `exists` | It is there already: `kui.fs.mkdir` where a file is. |
| `denied` | Not allowed: permissions, a packed app's own files, a read-only database, a refused secrets prompt. |
| `not_empty` | `kui.fs.rename` onto a folder that holds something. |
| `invalid` | The input does not fit: a URL, a method, a key's length, a cipher's or a cost's name, TOML with no table at the top, a parameter a statement does not take. |
| `parse` | Text that does not read as its format: `json`, `toml`, `yaml`, `base64`, `hex` `decode`. |
| `encoding` | Bytes that are not the text expected: a file read as lines, a secret. |
| `integrity` | `kui.crypto.decrypt`: the wrong key or `aad`, or altered data. |
| `timeout` | A request past its `timeout`; an OS's own time-out. |
| `dns` | A request's host has no address. |
| `refused` | Nothing answered: refused, reset, unreachable. |
| `tls` | A request's secure connection failed. |
| `in_use` | `kui.http.serve` on a port that is taken. |
| `closed` | A process's stdin, a stopped worker, a closed database or HTTP client, or a stopped file service. |
| `too_large` | A file exceeds the requested read limit or cannot fit in memory. |
| `cancelled` | A file job was cancelled before commit. |
| `busy` | A file mutation overlaps a pending one. Another connection has locked the database or another task owns the current transaction. |
| `constraint` | A database constraint: unique, not null, a foreign key, a check. |
| `sql` | The statement is wrong: its syntax, a table or column that is not there. |
| `full` | The disk or a quota is full. |
| `too_long` | Past a limit: a response's body, a secret, a database's value. |
| `unavailable` | The service is not there: no secret store, a database file that will not open. |
| `failed` | Anything else, and an error the app's own function raised in a `try_transaction`. |

A `try_transaction` whose function raised a database's error (a plain
`db:exec` that broke a constraint) answers that error's code.

| | |
| --- | --- |
| `kui.spawn(fn, ...)` | Runs `fn` as a task. |
| `kui.dispatch(msg)` | To `update`, before the next frame (in a worker: to the app). |
| `kui.sleep(ms)` *waits*, `kui.timer.after/every(ms, fn)` | Time. |
| `kui.json`, `kui.toml`, `kui.yaml` | `decode(text)`, `encode(value)`. |
| `kui.env`, `kui.getenv` | The environment, after `.env` and `.env.local` beside the app (a variable already set wins). |
| `kui.args`, `kui.cwd`, `kui.platform`, `kui.cpus`, `kui.name` | The app's arguments (after `--`), the folder `kui` started in, `"macos"`/`"windows"`/`"linux"`, the cores to share work between, the app's name. |
| `kui.parse_args(spec)` | The arguments read against `{ about, options = { port = { type = "integer", default = 3000, short = "p", help = … } }, args = { { name = "files", many = true } } }`: `--help` written from it, a mistake said with what to type instead (`--prot` → did you mean `--port`?), both ending the app before its window. Options also take `env`, `choices`, `required`, `many`. |
| `kui.log(...)`, `kui.log.warn/error/debug(...)`, `print` | Printed, and kept for the devtools' Log tab, with the runner's errors and every worker's lines. |
| `kui.devtools(on)` | The panel on, off, or toggled; `kui.devtools("log")` opens it at the Log tab. |
| `kui.hash.sha1/sha256/sha384/sha512(data, enc)` | Digests, as hex unless `enc` says `"base64"`, `"base64url"` or `"raw"`; `kui.hash.hmac("sha256", key, data, enc)` signs; `fnv(data)` is a quick name, not a secret. |
| `kui.base64`, `kui.hex` | `encode(bytes)` and `decode(text)`. `kui.base64.encode(s, { url = true })` is a JWT's alphabet, unpadded; `decode` reads either alphabet, padded or not, past line breaks. |
| `kui.crypto` | `random(n)` bytes; `equal(a, b)` in constant time (a MAC's check); `encrypt(key, data, { alg, aad })` and `decrypt` with a 32-byte key, AES-256-GCM or `alg = "chacha20-poly1305"`, the nonce kept in front of what it returns. Keys from passwords *wait*: `pbkdf2(password, salt, { iterations = 600000 })`, `argon2(password, salt, { memory, iterations, parallelism })` (Argon2id); `hash_password(pw)` makes a PHC string to keep and `verify_password(pw, hash)` checks one. |
| `kui.secrets` | The OS's own store — the Keychain, the Credential Manager, the Secret Service — under the app's `id` (or `{ service = … }`): `get(name)` (nil when absent), `set(name, text)`, `delete(name)`, each *waits*. `probe()` answers `true`, or `false`, why and the code — `denied` (a Keychain prompt refused, a locked collection), `unavailable` (no Secret Service on the bus) — never raising. Nothing falls back to a file: what to do without a store is the app's choice. `kui.secrets.store` names the store; `KUI_SECRETS=memory` keeps secrets in the process, for a test. |
| `kui.images.load(path)`, `kui.images.decode(bytes)` | Synchronously read an app file or decode bytes for PNG, JPEG, WebP or GIF. Both return width, height and a straight RGBA8 string. Register it once with `env.add_image(w, h, rgba)`. Use `env.update_image(id, w, h, rgba)` or `env.remove_image(id)` during a view. See [Solar Shift](../../examples/lua/apps/solar-shift/README.md) for sprite crops, persistent GPU buffers and a custom vertex shader. |
| [`kui.fs.start(request, complete)`](#file-jobs) | Runs a file job in the background. Returns a ticket for progress and cancellation. |
| `kui.fs.temp_dir(opts)`, `temp_file(opts)` | Creates an absolute temporary path, automatically removed at app shutdown; `{ prefix, suffix, dir, keep = true }` customizes allocation or retains it. Both have `try_` forms. |
| `kui.fs` | `read`, `write`, `append`, `create` (only if absent: a lock), `exists`, `list`, `lines`, `stat`, `mkdir`, `remove`, `rename` — at once; paths are the app's folder's. `walk(dir, { match, skip, dirs })` and `read_all(paths)` *wait*: a tree or a batch of files in one hop off the frame. |
| `kui.json.array(t)` | Marks a list, so that empty it encodes as `[]`; a decoded empty list comes back marked. |
| `kui.process.run(cmd, args, opts)` *waits* | `{ code, ok, stdout, stderr }`. |
| `kui.process.spawn(cmd, args, opts)` | `p:read_line(stream)` *waits*, `p:lines(stream)`, `p:write`, `p:wait()` *waits*, `p:kill(sig)`. `group = true` makes it lead a process group, and its `kill` reaches all it started; it ends with the app unless `detach = true`. |
| `kui.process.executable` | Absolute path of this executable when the OS can provide it. |
| `kui.process.kill(pid, sig, group)` | A signal to any process (`0` asks whether it is alive); `kui.process.pid` is the app's. |
| `kui.process.command_line(pid)` *waits* | The command a process was started with, nil when none: what tells a stale pid that is still yours from a reused one, on Windows too. |
| `kui.http.client(opts)` | An independent pooled client with colon request methods and composed middleware. |
| `kui.http.configure(opts)` | Replaces process-wide client defaults (`base_url`, `headers`, `timeout`, `ca_file`, `pins` or `pin_file`); no options resets them. |
| `kui.http.get/post/...(url, opts)` *waits* | `{ status, ok, headers, body, json }`; `opts` takes `headers`, `json` or `body`, and `timeout` in milliseconds (30,000 by default) for the whole request; `pins = { "sha256/<base64 SPKI digest>", ... }` restricts HTTPS to the listed server public keys; `pin_file` reads a certificate from a path instead; `ca_file` adds trusted CAs from a PEM bundle (see below). |
| `kui.http.serve{ port, static }` | `s:get("/api/items/:id", function(req) ... end)`; each request is a task. |
| `kui.sqlite.open(path)` | `db:query`, `db:first`, `db:exec` *wait*; `db:transaction(fn)`. |
| [`kui.audio.devices`, `open_input`, `open_output`, `set_output`](#desktop-audio) | Desktop audio devices, raw PCM streams, live peak and RMS levels, and routing for UI sounds. |
| `kui.trace.open(path, { message })` | A recording (`.kuitrace`, ADR 0075) as channels: `rec.spans` (Kit's waterfall's `bars`), `rec.frames`, `rec.instants` (its `marks`); `rec:frame(row)`, `rec:span(row)`, `rec:stats(first, last)`, `rec:series(name)`; `rec:filter{ origins, name, hide_names, min_us, verdicts, hide_unchanged, where }` (`where`, a function handed each span). The file is watched: as it grows, `update` gets `message`, and `rec:poll()` appends what came. |
| `rec:query(operation, opts)` | The shared Rust exploration results (ADR 0078). `first_frame`/`last_frame` select recorded numbers, `from_ms`/`to_ms` select time, `sort`/`descending` order lists, and `limit`/`all` control completeness. Active filters apply; `rec:frame_id(id)` and `rec:span_id(id)` resolve stable references independently. `rec:readings(from_ms, to_ms)` returns the viewer's complete tables over the expanded frame scope. [Examples](../../tools/kui-perf/README.md#explore-from-the-terminal). |
| `kui.worker(path, handler)` | A module on a thread of its own: `w:dispatch(msg)` reaches its `on_message`; what it dispatches reaches `handler` (or `update`). A channel in a message crosses without a copy. |
| `kui.next_frame(fn)` | Runs `fn(env)` before the next `view`: `env.set_clipboard`, `env.set_focus`, `env.measure_text` from `update`, a task or a timer. |
| `kui.exit(code)` | Ends the app: the window closes, then `on_exit()` runs, then what it spawned is ended. Ctrl-C, `SIGTERM` and `SIGHUP` do the same. |

Set defaults for the default client, or create independent pooled clients:

```lua
kui.http.configure { timeout = 15000 }
local api = kui.http.client {
  base_url = "https://internal.example.com/v1/",
  ca_file = "certs/company-ca-bundle.pem",
  timeout = 15000,
  headers = { accept = "application/json" },
}
local response = api:get("/profile") -- https://internal.example.com/v1/profile
```

Clients have `request`, `get`, `post`, `put`, `patch`, `delete`, `head`,
`configure`, `compose`, `close`, their `try_` forms, and `destroy`, called
with `:`. `kui.http.try_client` returns `true, client` or `false, message,
code`. Each client owns a connection pool and starts with standard defaults
plus its supplied configuration. It does not inherit `kui.http.configure`
settings. `KUI_EXTRA_CA_CERTS` applies to every client.

`base_url` uses prefix joining. With `https://example.com/v1/`, both
`"/profile"` and `"profile"` produce `https://example.com/v1/profile`.
Trailing base slashes and leading request slashes are joined with one slash;
query strings on request paths are preserved. An empty path selects the
base prefix with a trailing slash. Absolute HTTP(S) request URLs override
the prefix and may target another origin; configured CA/pin checks still
apply. The base must be an absolute HTTP(S) URL without user info, query or
fragment. Scheme-relative `//host/path` requests are rejected. Relative
requests without a base return `invalid`.

Configuration replaces all defaults: `base_url`, `headers`, `timeout`,
`ca_file`, and either `pins` or `pin_file`. `api:configure()` or
`api:configure {}` resets that client's defaults; `kui.http.configure()`
resets the default client's. The default client's configuration and pool
are shared across workers and watch reloads. Independent clients retain
their own configuration. Runner release downloads use the environment's
trust settings independently.

Request options override configured values. Headers merge by
case-insensitive name; unrelated default headers remain. A request's
`pins` replaces a configured `pin_file`, and vice versa. Nil or omitted
options inherit defaults. Each request snapshots defaults when it starts.
Relative configured certificate paths resolve from the configuring app or
worker's folder; request-specific certificate paths resolve from the
calling app or worker's folder. Invalid configuration leaves previous
defaults intact. Timeouts are positive finite milliseconds and cover each
network attempt, including its response body.

Connections are reused within a client, with separate transport pools for
different effective CA contents, public-key pins and timeouts. Certificate
files are read off the UI thread for each network attempt; changing a file
selects a matching transport pool, so an existing connection cannot bypass
changed trust or pin requirements. Concurrent calls may open additional
connections. File errors surface when making the network request.

Compose middleware around a client's dispatch:

```lua
local logged = api:compose(function(next)
  return function(request)
    kui.log(request.method, request.url)
    local ok, response_or_error, code = next(request)
    if ok then kui.log(response_or_error.status) end
    return ok, response_or_error, code
  end
end)
local response = logged:get("/profile")
logged:close() -- also closes api's shared pool
```

A middleware takes a dispatch function and returns a dispatch function.
Dispatch accepts merged request options and returns `true, response` or
`false, message, code`. It can yield inside a task. Middleware can change
options, transform a response, recover from a failure, return a cached
response without calling `next`, or explicitly call `next` again for another
attempt. Every layer normalizes thrown errors into failed try-results for
the outer layer. Invalid dispatch return values produce `invalid`.

`api:compose(a, b)` and `api:compose { a, b }` return a new view: request
flow is `b -> a -> transport`, and response flow is `transport -> a -> b`.
The source view is unchanged. Chained composition wraps the existing
chain; it does not rebuild its middleware. `try_compose` reports constructor
or validation failures. `kui.http.compose` supports the same pattern for
the default client. URL prefix joining happens before middleware runs and
again before network dispatch if middleware changes the URL to a relative
path. Body serialization and TLS validation happen at network dispatch.
HTTP status codes, including 4xx/5xx, remain responses. Body-read failures,
truncated bodies, timeouts and response-limit errors propagate as failures
through middleware and the usual `try_`/raising calls.

Observe upload and download progress with a per-request callback:

```lua
local response = api:get("/download", {
  on_progress = function(p)
    kui.dispatch {
      kind = "http_progress", direction = p.direction,
      loaded = p.loaded, total = p.total, done = p.done,
    }
  end,
})
```

The event has `direction` (`"upload"` or `"download"`), `loaded` body bytes,
optional `total` and `fraction` (`loaded / total`), and `done`. Upload counts
body bytes read by the HTTP sender, excluding headers; upload completion
means the body was handed to the transport. Download counts decoded body
bytes from the final response. Chunked, close-delimited and decompressed
responses have no known `total` or `fraction`. Known empty bodies finish
with `loaded = 0`, `total = 0`, and `fraction = 1`.

Updates are throttled to about one per 50 ms per direction, with initial
and terminal updates delivered as well. Failed transfers preserve their
last byte count and do not report download completion. Small transfers
may only have initial and terminal updates. Middleware can set or wrap
`request.on_progress`; each call to `next(request)` starts fresh counts.
A middleware-provided cached response has no network progress events.

Callbacks run synchronously on the initiating Lua state/coroutine, for
both tasks and blocking calls, including workers. Keep them short; use
`kui.dispatch` for UI updates or spawn a task for waiting work. Callbacks
must not yield. If a callback raises, further callback delivery stops and
the network operation drains before its normal result is replaced with
the callback error through the usual `try_`/raising interface. Progress
callbacks are request options, rather than shared client defaults.

Composed views share their source's configuration, pool and lifecycle.
Reconfiguring a view affects its siblings, while each request retains its
snapshot. Middleware functions belong to their Lua state; construct a view
inside a worker when needed. `configure()` keeps existing middleware.

`api:close()` rejects new calls with `closed`, waits for dispatched network
operations to finish, and closes idle connections. `api:destroy()` rejects
new calls and immediately shuts down open sockets; interrupted operations
return `closed`. DNS lookup or a TCP connect already underway remains
bounded by its timeout. Closing or destroying any composed view closes the
shared client. Repeated close/destroy is harmless; closed clients cannot
be reopened by `configure`. Create a fresh client instead. Unreferenced
independent clients release their pools after outstanding operations finish.

`kui.http` accepts optional certificate pinning on every request method:

```lua
local response = kui.http.get("https://api.example.com/profile", {
  pins = { "sha256/<current key digest>", "sha256/<backup key digest>" },
})
```

Replace the placeholders with standard padded Base64 encodings of the
SHA-256 digest of the leaf certificate's DER SubjectPublicKeyInfo (SPKI).
Obtain these from the server operator through a trusted channel. Several
pins allow a key rotation: any one may match. Renewing a certificate with
the same key keeps its pin.

Alternatively, pin the public key from a local PEM or DER certificate:

```lua
local response = kui.http.get("https://api.example.com/profile", {
  pin_file = "certs/api.pem",
})
```

`pin_file` accepts an absolute path or one relative to the app's folder.
It reads the file for each request, off the UI thread; PEM uses the first
`CERTIFICATE` block. Use either `pins` or `pin_file`. A missing file returns
`not_found`, an unreadable file its filesystem error code, and an invalid
certificate returns `invalid`. The file supplies the expected public key;
it does not add a trusted CA or bypass certificate validation.

Pins add to normal CA, hostname and expiry verification. They are checked
before sending HTTP headers or a body, on the same connection that carries
the request. Every HTTPS redirect destination must match a supplied pin;
HTTP URLs and redirects to HTTP are refused. A CONNECT proxy retains its
own normal TLS validation; the pins apply to the server inside the tunnel.
An empty or malformed pin list (including a digest other than 32 bytes) or
an initial HTTP URL returns `invalid`; a mismatch returns `tls` through
`try_get`, `try_post`, or `try_request` (and raises through the ordinary
calls). Leaving both options out of the request and client defaults uses normal HTTPS verification.

To trust a private or company CA, set a bundle for the runner:

```sh
KUI_EXTRA_CA_CERTS=/path/to/company-ca-bundle.pem kui run my-app
```

The file contains one or more PEM `CERTIFICATE` blocks. These CAs add to
the built-in public roots for `kui.http` and the runner's release/mirror
downloads, including TLS to HTTPS proxies. The path is captured at process
startup, relative to the launch directory when not absolute; setting it
in an app's `.env` has no effect. The bundle is loaded once, on the first
HTTP operation, and kept across requests, workers and watch reloads.
Restart the runner after changing it. An unset or empty variable keeps
the normal roots. An unreadable, empty or malformed bundle fails requests
with `tls` and a message naming `KUI_EXTRA_CA_CERTS`.

For additional CAs on one request, use `ca_file`:

```lua
local response = kui.http.get("https://internal.example.com", {
  ca_file = "certs/company-ca-bundle.pem",
  -- Optional public-key restriction, verified after normal TLS validation:
  pin_file = "certs/internal-server.pem",
})
```

`ca_file` accepts the same PEM bundle format. Relative paths are resolved
from the app's folder; absolute paths work too. It adds to both the
built-in and environment-provided roots for this request and its redirects,
including HTTPS proxies, without affecting other requests. The file is
read for each request, off the UI thread. Missing/unreadable files return
their filesystem error code; empty or malformed bundles return `invalid`.
CA bundles preserve hostname and expiry validation, and neither CA option
bypasses `pins` or `pin_file`.

A packed macOS app reads `PATH` and `SHELL` from the user's Nu, Zsh, Bash,
or PowerShell login/interactive configuration in the background. Its first
process waits if that read is still running; an explicit `opts.env` wins.

Keep state that must survive `--watch` in `model` or a global. A successful
reload replaces callbacks and timer subscriptions. Timers whose handles
remain in the model or globals keep running. Modules load afresh.
Existing processes, servers and workers keep running, so store their handles
in the model if you plan to reuse them.

If a save fails, the runner restores the previous globals, Lua table contents
and module cache. It discards queued callbacks from the failed load and stops
its new workers and servers. File writes, other external effects and changes
inside native objects cannot be undone. Put work that should begin only after
a reload succeeds in `kui.spawn`.

### File jobs

The desktop runner shares four file workers across the app and its Lua
workers. Call `kui.fs.start` from a handler or task. Keep the ticket in
your model to show progress or cancel the save.

```lua
local function save(bytes)
  return kui.fs.start({
    op = "write", path = "output/table.csv", data = bytes,
    create_dirs = true, progress = true
  }, function(ok, result, code)
    if ok then print("Saved") else print(code, result) end
  end)
end
```

A rejected request raises immediately. `kui.fs.try_start` returns
`false, message, code` on rejection and `true, job` on acceptance.
Each accepted job answers once to its live owner in a task, with
`true, result, nil` or `false, message, code`. Mutations return `true`
as their result. Paths follow the usual app and packed-file rules.

| `op` | Request and result |
| --- | --- |
| `write` | Replace `path` from a `data` string or byte channel. A string is copied on submission. Set `create_dirs = true` for missing parents. |
| `read` | Read a regular file into a byte channel. `max_bytes` defaults to 256 MiB. `kui.fs.bytes(channel)` copies the result into a Lua binary string. Pass the channel directly to another write to avoid the copy. |
| `list` | List one directory in filesystem order. The channel columns are `name`, `kind` (file, dir, symlink or other), `size` and `modified` (Unix milliseconds, 0 if unknown). |
| `stat` | Return the usual stat table. A missing file fails with `not_found`. |
| `mkdir` | Create the directory and missing parents. |
| `remove` | Delete a file permanently. |
| `rename` | Rename `path` to `to`, following the OS's replacement rules. |

`job:progress()` returns completed and estimated total bytes (entries for
a listing), with 0 for an unknown total. `progress = true` requests
redraws as this changes. `job:pending()` tracks worker activity. Only the
callback confirms a save. `job:cancel()` returns true if this call stopped
the operation before commit. The callback then reports `cancelled`.

A write syncs a temporary file beside the target and renames it into
place. A failed or cancelled save leaves the original intact. New parent
directories may remain. Read-only destinations and symlinks are refused.
Replacement can change ownership and other metadata.

Add `after = prior.id` to order jobs in one run. This waits for the
earlier result to be posted, even on failure. Submit from its success
callback if success matters. Otherwise jobs may finish in any order.
Overlapping mutations, including both ends of a rename, return `busy`
unless ordered this way. This check compares lexical paths and covers
only jobs in this run. A synchronous call or a different path through a
symlink can bypass it. Wait for confirmation before exiting if the app
must know the outcome. Cleanup drains file work for up to five seconds,
then requests cancellation. Closed owners receive no callbacks.

### Desktop audio

Run [Sound check](../../examples/lua/features/audio/main.lua) with
`kui run examples/lua/features/audio`. Choose a microphone and playback
device, record up to three seconds in memory, then play the clip.
The example uses the first input channel and copies it to every output
channel. It only opens the microphone when you press Record.

`kui.audio.devices("input")` and `kui.audio.devices("output")` return
fresh lists of `{ id, name, default }`. Display the name and keep the
opaque ID for selection. Omit `device` to use the system default.
An explicit ID that disappears fails to open. Refresh the list and let
the user choose again.

```lua
-- Inside a kui.spawn task started by a user action
local ok, mic, code = kui.audio.try_open_input({ device = selected_id })
if not ok then
  print(code, mic)  -- e.g. "denied" and the OS message
  return
end
local timer = kui.timer.every(25, function()
  local s = mic:status()
  if s.error then
    kui.dispatch({ kind = "audio_error", message = s.error })
    return
  end
  local pcm = mic:read()  -- consume all currently buffered frames
  local frames = #pcm // (4 * s.channels)
  kui.dispatch({ kind = "meter", levels = s.levels, frames = frames })
end)
-- Keep this function and call it on Stop or audio_error.
local function stop()
  timer:cancel()
  mic:close()
end
```

Both `open_input(opts)` and `open_output(opts)` start an independent
stream. All options are optional. `sample_rate` (Hz) and `channels`
default to the selected device's format. Explicit values must be
supported by the device. `capacity_frames` sizes the application queue
(default 8192 frames, maximum 4,194,304 samples across all channels).
The four module calls wait. Use `kui.spawn` to keep the window responsive
during discovery, device setup and permission prompts. Outside a task
these calls block. Reads, writes and status checks never wait for audio.
Explicit PCM streams work in desktop scripts and `--headless` runs.
Under `kui test` hardware access returns `unavailable`.

A frame contains one sample per channel. PCM is a Lua binary string of
interleaved little-endian 32-bit floats (`f32le`). Use `string.unpack("<f", pcm)`
to inspect the first sample of a nonempty buffer. `mic:read(max_frames)`
returns up to that many frames immediately, or an empty string when
none are ready. `out:write(pcm)` accepts whole frames and returns the
number queued. Keep any remainder for the next call. For example, with
a clip whose rate and channels match the output stream, call this from
a timer until `pump` returns true, then close the stream. The app queue
can empty while the device still has audio to play. `drained` waits for
the estimated playback time of the last submitted frame.

```lua
local out = kui.audio.open_output({ device = speaker_id, sample_rate = rate, channels = channels })
local pos = 1
local function pump(clip)
  local s = out:status()
  if s.error then error(s.error) end
  if pos > #clip then return s.drained end
  local stride = 4 * s.channels
  local n = out:write(clip:sub(pos, pos + s.free_frames * stride - 1))
  pos = pos + n * stride
  return false
end
```

`stream:status()` reports `direction`, the opening `device` ID and `name`,
`format`, `sample_rate`, `channels`, `capacity_frames`, `queued_frames` and
`free_frames`. Each entry of `levels` gives linear `peak` and `rms` for
one channel of the latest device callback (1 is full scale). Output
samples are clipped to the range −1 to 1. Non-finite samples become zero.
Meters keep updating even if the input queue fills. `frames` counts all
device frames, `dropped_frames` counts new input frames lost to a full
queue, `silent_frames` counts output frames filled with silence, and
`xruns` counts driver-reported overruns and underruns. A terminal
`error` means the stream needs reopening. `close()` stops immediately
and may be called repeatedly. Lua's `<close>` also works.

For existing UI sounds in the main windowed state, call
`kui.audio.set_output(id)` or `kui.audio.set_output()` to restore system
routing. The change applies when all playbacks are idle, so stop loops
first. If an explicitly selected UI output disconnects, playback fails
on that device until you select an available output or restore system
routing. Each PCM stream has its own device and meters. `env.audio`
continues to describe UI sound playback.

## The manifest

`kui.config.lua` beside the app (or `kui.config.tl`) returns a table:

| | |
| --- | --- |
| `name` | The app's name (the folder's when left out). |
| `entry` | The file to run. |
| `size`, `min_size` | `{ w = 900, h = 600 }`: the window's first and least size. |
| `chrome` | `"native"` (the default), `"custom"` (the app draws its titlebar), `"borderless"`. |
| `titlebar` | `"standard"`, `"medium"`, `"tall"`: the macOS strip under custom chrome. |
| `wheel_acceleration` | `true` gives rapid mouse-wheel notches more travel on desktop scroll containers. Defaults to `false`. |
| `max_wheel_acceleration` | Maximum multiplier on the travel of a rapid notch. Defaults to `2`. |
| `icon` | A PNG for the Dock, the taskbar and the window. |
| `id` | Reverse DNS, as `"dev.example.notes"`: names `kui.data_dir`, `kui.cache_dir` and the macOS bundle. `kui pack` needs one; `kui run` takes the folder's name. |
| `version` | The app's own version: `kui.app_version`, the bundle's, the file names `kui pack` writes. |
| `kui` | The runner the app was written against, as `"0.1.0-alpha.68"`: `kui run` warns when it is not this runner or one it lists as compatible; `kui pack` packs that runner. |
| `pack` | `{ exclude = { "fixtures/**" }, console = true, devtools = false, npm = { name = "@company/app" } }`: what `kui pack` leaves out, a Windows `exe` with a console, devtools off in the packed app, the npm package's name. |
| `devtools` | `true` opens with the devtools panel. Without it they are there, hidden: F12 brings them up at the Log tab, as does View › Toggle Developer Tools on macOS. |
| `devtools_key` | The chord that brings them up: F12 by default; another as a menu item spells one (`"mod+alt+i"`), or `false` to leave F12 to the app — the core's own Ctrl+Shift+I and the macOS menu still reach them. |
| `rename` | `false` keeps the name "kui" in the Dock (as `--no-rename`). |
| `watch` | `{ include = { "*.json" }, exclude = { "data/**" } }` beside the app's `.lua` and `.tl`. |

The app also reads who it is and where it may write: `kui.id`,
`kui.app_version`, `kui.data_dir` and `kui.cache_dir` (its own folders,
in each system's place, the same packed and not), and `kui.packed` (what
`kui pack` wrote, in a packed app). Lua bytecode loads only from a
packed app's own files; `load`, `loadfile`, `dofile` and `require` take
source everywhere else.

## Shipping an app

`kui pack` takes the target's prebuilt runner and adds the app to it — a
zip with the app's files under `app/` and a generated `kui.pack.lua` — so
one machine builds for every platform, with nothing to compile:

| Format | What |
| --- | --- |
| `exe` | Windows: one file, the archive appended (`unzip -l app.exe` lists it), GUI unless `pack.console`. |
| `app` | macOS: a zipped `.app`, the archive in `Resources/app.zip`, the icon as `.icns`; signed ad hoc when packed on a Mac. |
| `bin` | Linux: one file, the archive appended, and its icon, in a `.tar.gz`. |
| `npm` | A package of the app's sources with a `bin` and an exact dependency on `@qxuken/kui-cli`, for a registry of your own (`npm publish` it). |
| `kui` | The archive alone, which `kui run app.kui` runs. |
| `web` | A static site with a versioned Lua and Kit Wasm runner and the app's files. |

- Sources by default; `--bytecode` compiles them (`--strip` drops their
  debug information), tied to the runner it packs.
- `--installer https://host/app/` also writes `install.sh` and
  `install.ps1` that fetch the builds from there, check them against the
  `SHA256SUMS` beside them, and install into the user's own folders.
- Runners for other versions or platforms come from the GitHub release,
  cached; `--runner-mirror` (or `KUI_RUNNER_MIRROR`) names a mirror with
  the release's layout, which `kui runners fetch` fills, and `--runner`
  a file.
- A packed app gets every argument (`app --port 3001`); the runner's own
  flags come from `KUI_FLAGS` (`KUI_FLAGS=--devtools`). A packed GUI app
  logs to `kui.data_dir/logs/<name>.log` (the last few runs); `KUI_LOG`
  names another file, or `-` for none. Its own files are read-only.
- Signing is yours: `rcodesign` signs and notarizes a `.app` from Linux,
  `osslsigncode` an `.exe`.

### Shipping to a browser

```bash
kui pack ./my-app --format web --out dist
python3 -m http.server --directory dist
```

Open the local server or deploy the contents of `dist` to a static HTTPS
host. The packer resolves the runner version from `kui.config.lua`,
downloads and verifies the release's web runner, and caches it. If the
pinned version has no published web runner, build the matching source
checkout with the WASI SDK and `cargo xtask web-runner --install-tools`,
then pass the resulting ZIP with `--runner`.
Use `web` on its own in a pack command. Teal modules
are translated to Lua source during packing.

The browser runs Lua and Kit with the shared `kui-wgpu` renderer when
WebGPU is available. It uses Canvas 2D if the GPU renderer cannot start
or loses its device. Add `?renderer=canvas` to test the fallback directly.
Project files are mounted read-only at `kui.dir`. The packer skips symlinks
and honors `pack.exclude`. Files in `kui.data_dir` persist in browser storage for
the site's origin and the project's ID. `kui.cache_dir` lasts for the
page session. Browser apps can use `require`, file reads and writes,
JSON, and frame-serviced tasks. Desktop capabilities such as processes,
native libraries, SQLite, and workers are unavailable.

Kit is built in: `require("kit.ui")`. Its palette is readable from the app
too — `bg = "$kitPanel"` follows the skin.

## Gallery and layout playground

```bash
kui play
kui play kit.table
kui play minColumn
```

The runner carries Kit's gallery. The optional topic opens the first
matching page, component or example. Use **Find** to search again.
`minColumn` and `min_column` open the same example.

In **Playground**, switch between a row and a column, adjust the gap
and change the minimum column width. Edit **Scratchpad** to put your
own labels in the preview. Each nonempty line adds one box. The preview
and the Lua source update together. Labels are plain text, including
quotes and backslashes. Edits last until you reset or close the app.

Choose **Save main.lua…** and select a folder. The runner creates a
standalone Lua app and refuses to overwrite an existing `main.lua`.
Run `kui run` in that folder to reproduce the layout, or use
`kui run --watch` to keep editing the saved Lua. For the full property
reference, run `kui docs minColumn`.

From the repository root, `kui run --watch addons/kit/app` opens the
same gallery for editing.
