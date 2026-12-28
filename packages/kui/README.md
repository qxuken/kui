# kui

kui for Node: JSX views (a custom jsx-runtime, no React) lowered into the kui
IR in one call per frame, Elm-style messages as data. The library itself is
documented in the [kui repository](https://github.com/qxuken/kui).

Install it from npm:

```
npm install @qxuken/kui@alpha
```

Releases up to 0.1.0-alpha.67 are also on the Forgejo npm registry the
project grew up on, which takes no new ones; a project still scoped to it
(`@qxuken:registry` naming `drydock9.qxuken.dev`) drops that line to get
the later versions from npmjs.

Or start from the template: `npm create @qxuken/kui-node my-app`.

Every release so far is a prerelease, so `latest` and `alpha` point at the same
newest alpha and a bare `npm install @qxuken/kui` gets it; `npm view
@qxuken/kui@alpha version` is the query that still answers if `latest` is ever
absent. Ranges do not pin a prerelease — `^0.1.0-alpha.8` and `~0.1.0-alpha.8`
both admit every later alpha of the same `0.1.0` — so an app that wants the
version it tested writes that version exactly and commits its lockfile.

The native addon comes in a package of its own per platform —
`@qxuken/kui-linux-x64`, `-linux-arm64` (both glibc 2.28 or newer),
`-darwin-arm64` and `-win32-x64` — which this package names as exact-version
`optionalDependencies`, so npm downloads only the one for the machine it
runs on and `native.cjs` loads it. An install that leaves optional
dependencies out (`--omit=optional`), or a lockfile written on another OS
([npm/cli#4828](https://github.com/npm/cli/issues/4828)), can leave it
missing; the error then says which package was expected and how to get it
(deleting `node_modules` and the lockfile and installing again, or
`npm install @qxuken/kui-<platform>@<the same version>`). On any other
platform — an Intel Mac among them, since 0.1.0-alpha.41, and a musl Linux
— build it from the repo (`cargo build -p kui-node --release`) and set
`KUI_NODE_LIB` to the resulting library.

The `kui` runner, for apps written in Lua or Teal, is `@qxuken/kui-cli` on
npm (the same shape: a `bin` shim over `@qxuken/kui-cli-<platform>`), or
the release's `install.sh` / `install.ps1`.

Native presentations use `present` from `@qxuken/kui/kit/presentation`:
keyed TSX slide views with reveals, notes, presenter controls and PNG
export. Paper, Signal, Stage and Minimal are Kit Settings presets; project
fonts, colors and sizes merge over them. See the
[authoring guide](https://github.com/qxuken/kui/blob/main/addons/kit/PRESENTATIONS.md)
and [TSX example](https://github.com/qxuken/kui/blob/main/examples/node/apps/presentation.tsx).

```tsx
// tsconfig: "jsx": "react-jsx", "jsxImportSource": "@qxuken/kui"
import { createApp, runWindowed } from '@qxuken/kui';
import type { Ctx, KuiWindow, UiEvent } from '@qxuken/kui';

type Model = { count: number };
// This app's own messages, and nothing else: even a resize or a window
// opening arrives as a message the view declared (`windowEvents` on the
// root, `onWindow` on a `windows` entry).
type Msg = { kind: 'add'; by: number } | { kind: 'reset' };

// The fourth argument is the surface the loop drives — the headless `Ctx`
// under `createApp`, the `KuiWindow` under `runWindowed` — for `editText`,
// `focus`, `play` and the rest. Both drivers pass it.
function update(model: Model, msg: Msg, ev: UiEvent<Msg>, ui: Ctx | KuiWindow): Model | undefined {
  switch (msg.kind) {                       // one union, no casts
    case 'add': return { count: model.count + msg.by };
    case 'reset': return { count: 0 };
  }
}

// `init` is the first model, or a function the surface is handed to — after
// `setup`, so the fonts and images it registered are there to measure
// against. Under a window that argument is the window, so a first model can
// be built at the size it really opened at instead of at a constant
// corrected on the first `resize`:
//   runWindowed({ init: (win) => ({ count: 0, size: win.size() }), ... })
const init = (): Model => ({ count: 0 });

// `view(model, window, surface)`: the window's name (`'main'` unless
// `windows` declared others) and the surface, for the measurement a tree
// needs while it is being built. A single-window app that measures nothing
// takes `model` alone.
const view = (model: Model, _window: string, ui: Ctx | KuiWindow) => (
  <box pad={24} gap={16}>
    <button onClick={{ kind: 'add', by: 1 }}>+1</button>
    {/* Wide enough for the widest count it will ever show, so the button
        beside it does not shift as the number grows. */}
    <box width={ui.measureText('count = 0000', { size: 20 }).width}>
      <text size={20}>{`count = ${model.count}`}</text>
    </box>
  </box>
);
const app = createApp({ init, update, view }, { width: 640, height: 480 });   // headless
const final = await runWindowed({ init, update, view }, { title: 'counter' }); // a window
```

Both drivers run one loop over one surface, so what differs between them is
only what really differs: `runWindowed` pumps the OS and resolves with the
final model, `createApp` is synchronous. Everything else — the clock, the
diagnostics gate, the test affordances — is the same code either way. To
drive the window one of these opens — a smoke test reading `win.quads()`,
say — press with `access(key, 'click')`: against a real window that is not
only the screen reader's path but the only synthetic input it takes, since
`click`, `type` and `key` are refused on a surface the OS drives.

That loop takes a clock — `tick: { every: 250, msg: (now) => ({ kind: 'tick',
now }) }` — and re-renders on a tick only when `update` returns a new model,
so a countdown is free between displayed seconds. That contract cuts both
ways; see **A clock** below. A window fires the ticks off its own timer; a
test moves the hands itself with `app.advance(ms)`, so an app with a clock
still runs headless.

For a single message, call `ui.after('toast', 1500, { kind: 'hide' })`
from `update` or an effect. Use `ui.at(id, seconds, message)` for an
absolute time on the `ui.now()` clock, or `ui.nextFrame(id, message)` for
the next completed frame. The loop delivers the message to `update`
with `event.event === 'timer'`. Reusing an id in the same window replaces
its pending timer. `ui.cancelTimer(id)` returns whether it cancelled one.
Scheduling in every view would restart the timer on every submission.

An effect the app defines and kui knows nothing about — a file write, a
request, the clipboard — is data on the same terms as everything else the
loop handles ([ADR 0013](../../docs/adr/0013-effects-as-data.md)).
`update` returns it beside the model:

```ts
case 'save': return withEffects({ ...model, dirty: false }, { kind: 'write', path: model.path, text: model.text });
```

and the app says once, in the options, what performing one means —
`effects: (effect, dispatch, surface) => { … }` — which the loop calls
after the frame, so an effect that dispatches its result
(`dispatch({ kind: 'saved' })`) lands in the next turn, and one that reads
the surface sees the frame its cause produced. `update` stays pure, the
same handler serves `createApp` and `runWindowed`, and headless
`app.effects()` drains what `update` returned whether or not a handler
ran, so a test asserts the effect the way it asserts an audio command.
`withEffects(undefined, …)` keeps the model, and a function `init` may
return one too. kui's own effects stay where they are: a sound is
`surface.play` or an `<audio>` node, a window is `windows`.

## Background file jobs

Keep one `FileService` for the app. Use it from an effect or event
handler. The service wakes Node when results arrive. A window can
dispatch a message from the result handler to show the new state.

```js
import { FileService } from '@qxuken/kui';

const files = new FileService();
try {
  const save = files.start({ op: 'write', path: 'table.csv', data: 'id,name\n1,Sam\n' });
  await save.result;
  const data = await files.start({ op: 'read', path: 'table.csv' }).result;
  console.log(data.bytes().toString('utf8'));
} catch (error) {
  console.error(error.code, error.message);
} finally {
  await files.shutdown();
}
```

Every request takes a `path`, relative to the working directory at
submission or absolute. A rejected submission throws immediately.
An accepted job returns a ticket. Its `result` promise rejects on
failure. Both errors carry a `code` such as `invalid`, `busy`, `closed`,
`denied`, `not_found`, `too_large` or `cancelled`.

| Operation | Options and result |
| --- | --- |
| `write` | Replace a regular file or create one from `data`. A UTF-8 string, Buffer or Uint8Array is copied at submission. A byte Channel shares its existing data. Set `createDirs: true` for missing parents. |
| `read` | Read a regular file into a byte Channel. `maxBytes` defaults to 256 MiB. `channel.bytes()` copies into a Buffer. |
| `list` | List one directory in filesystem order as a Channel with columns `name`, `kind`, `size` and `modified` (Unix milliseconds, 0 if unavailable). |
| `stat` | Follow links and return `{ file, dir, size, readonly, modified }`. The last field is Unix milliseconds or null. |
| `mkdir` | Create a directory and missing parents. |
| `remove` | Permanently delete a file. |
| `rename` | Rename to `to`, with native replacement rules. |

Mutations resolve to `true`. Unrelated jobs can finish in either order.
Set `after: previous.id` to wait for an earlier job in this service to
post its result, even after failure. Await its result first if success
matters. Overlapping mutations return `busy` unless ordered this way.
The check compares paths and their ancestors within this service. Link
aliases and writes through other APIs can bypass it.

Sample `job.progress()` for `{ done, total }` in bytes, or entries for a
listing. A total of zero can mean unknown. A write syncs a temporary file
beside the destination before renaming it into place. If `job.cancel()`
returns true, the result rejects with `cancelled`. A failed or cancelled
write leaves the old destination intact. Parent directories may remain.
Read-only files and symlink destinations are refused. Replacement can
change ownership and other metadata.

`job.pending()` tracks worker activity. `files.pending` counts results
still owed to JavaScript. Active jobs keep Node alive. Call
`await files.shutdown(ms)` to stop new work immediately and wait for
delivery. The default is five seconds. A timeout returns false and
requests cancellation. Committed work or blocked system calls can finish
later. Late results still reach a live owner but no longer keep Node
running. Terminating a worker thread retires its service and discards
undelivered results.

## Reusing JSX

When only a core animation advances, a window can reuse its last frame.
Submitting a tree or routing an event to JS changes the revision used by
the native driver. When the app does need to run its view, use `memo` to
skip an expensive part whose inputs held steady.

```tsx
import { memo } from '@qxuken/kui';

function view(model: { item: number; title: string; count: number }) {
  const { item, title } = model;
  return <box>
    {memo('preview', [item, title], () => (
      <box onClick={{ kind: 'open', item }}><text>{title}</text></box>
    ))}
    <text>{model.count}</text>
  </box>;
}
```

The builder runs synchronously inside a `createApp` or `runWindowed` view.
Use one unique string or integer key per sibling memo in each window.
Skipping a key for a draw releases it. Each dependency is compared with
`Object.is`, so replace changed objects or pass a revision number.
Include every value the builder captures, including event data and any
surface readings such as width or focus. An outer hit skips nested
builders too, so include their dependencies in the outer list.

Keep builders pure and treat returned nodes as immutable. A cache hit
reuses the JSX result. The encoder still processes the tree and the core
still handles layout, input and events. A failed draw discards its cache.

## Canvas layers

A canvas occupies one layout and input node. Record static and dynamic
layers separately. A drawing can contain rectangles, line segments, image
crops, streamed sprites and GPU-resident geometry.

```tsx
import { drawing, SpriteBuffer, VertexShader } from '@qxuken/kui';

const grid = drawing(p => p.segment(0, 75, 320, 75, 1, 0x40516bff));
const sprites = new SpriteBuffer(
  new Float32Array([0, 0, 24, 16, 48, 32]),
  new Float32Array([0, 10, 20, 0, 120, 40]),
);
const bob = new VertexShader(`
  fn vertex(v: SpriteVertex, p: array<vec4<f32>, 4>) -> SpriteVertex {
    var o = v;
    o.position.y += sin(v.time + f32(v.index)) * p[0].x;
    return o;
  }`);

function scene(sheet: string) {
  const moving = drawing(p => p.buffer(sheet, sprites, bob, [8]));
  return <canvas width={320} height={150} layers={[grid, moving]} animate />;
}
```

Register the sheet once with `addImage`. Frame rows contain source x, y,
width and height in texels followed by destination width and height.
Placement rows contain a zero-based frame number, x and y in logical pixels.
Both arrays are copied on creation. Use `p.sprites(sheet, frames, items)`
to stream CPU-updated placements. A shader accepts up to 16 numbers.
Native redraws update `v.time` without calling the JS view. In headless
tests set `startTime: 0` on `createApp` so seconds fit in a shader float.
For a Unix clock, pass elapsed seconds as a parameter instead.

Custom frame encoders should pass the returned `layers` alongside the
stream and strings to `frameBinary` or after the window name to
`setViewBinary`. The normal JSX drivers do this automatically.

[Canvas lab](https://github.com/qxuken/kui/blob/main/examples/node/apps/canvas.tsx)
shows a chart, 20,000 animated particles and a sketch pad with undo.

## Testing

`createApp` runs the same app headless, and everything a frame produces
comes back as data, so a test drives the app the way a user would and
asserts on what the core produced:

- **Input**: `app.click(x, y)`, `app.type(s)`, `app.press(code)` settle the
  loop for you; `app.ctx.cursor` / `mouse` / `scroll` / `modifiers` are the
  raw events (a drag is cursor, mouse down, cursor, mouse up).
  **`press` is the key one.** A real key press is two channels and a window
  drives both — the raw press an `onKey` sink hears, and then what the core
  is asked to do with that key (Escape dismisses a modal, Tab walks the
  ring, an arrow nudges a focused slider, Space presses a focused control).
  `press('escape')` does both; `app.key(name)` and `app.ctx.keyDown(code)`
  are its two halves, for a test that means to drive one channel and not
  the other. `app.release(code)` is the key coming up. The loop sets the frame clock before every frame, so a
  `transition` eases from the frame that changes it and `app.advance(ms)`
  is what moves it; a test that wants only the end state advances past
  the duration. (A bare `Ctx` whose `setTime` is never called snaps.)
- **Time**: `app.advance(ms)` is the window's timer by hand. It fires every
  `tick` that falls inside the span, moves the frame clock behind
  `transition` with it, and re-renders — so a ticking app (a countdown, a
  clock, a game loop) is driven from a test the same way a user's window
  drives it, and a transition can be watched a step at a time
  (`app.ctx.animating()` says when it has settled). `startTime` in the
  options pins where that clock starts, so assertions on `tick.msg(now)`
  are exact.
- **Effects**: `app.effects()` drains what `update` returned with
  `withEffects` since the last drain — the file write or request the app
  asked for, as a value — whether or not an `effects` handler was
  registered; with one, the handler already ran after the frame and its
  `dispatch` has already gone through `update`.
- **Either surface**: `settle`, `access`, `accessTree`, `dispatch`, `render`
  and `step` are the loop's, not the headless driver's, so they work against
  a real window too — `runWindowed`'s `setup(win, app)` hands you the same
  object. Synthetic input (`click` / `type` / `key`) needs a surface that
  takes it: a `Ctx` does, and a window, which the OS drives, says so rather
  than pretending.
- **The frame**: `decodeQuads(app.ctx.quads())` is the display list
  (`x`, `y`, `w`, `h`, `color`, `radii`, `kind`), so "the compact tier fits
  its window" is `every((q) => q.x + q.w <= width)`.
- **Events and sound**: `app.ctx.pollEvents()`, and `app.ctx.audioCommands()`
  is what a window would have played.
- **Measurement**: `app.ctx.measureText(content, style, maxWidth)` is what
  layout gives the same `<text>`, so a breakpoint assertion is arithmetic.
  It is the same object `view`'s third argument is, so a test measures what
  the view measured.
- **Warnings**: `app.warnings` is every silent misconfiguration the core
  noticed (a `grow` weight with nothing to split, a transition on an unkeyed
  list item, a duplicate key); assert it is empty.

## Windowed app checklist

Things the package already does that are easy to miss when building a
real window. The full prop / element / event reference ships with the
package as [props.md](props.md) (`docs/props.md` in the repository), and so
do [CHANGELOG.md](CHANGELOG.md) — every release lists what it adds and,
separately, what you can delete — and the ADRs under `docs/adr/`, which
is where a doc comment pointing at `docs/adr/0003-modal-surfaces.md`
resolves from inside `node_modules`. [howto.md](howto.md) ships with them:
about twenty questions — playing a sound, animating a removal, resetting an
editor, driving a real window in a test — answered in two sentences each and
pointing into the other three. The book's chapters are under `docs/book/`
as text, and Kit's components are listed in
[kit/reference.md](kit/reference.md).

- **Hover and pressed colors** are props, not queries: `hoverBg`,
  `pressedBg`, and `hoverGroup="name"` to light connected pieces together.
  Add `transition={150}` and the swap eases. `<button>` is exactly that data.
  For hover-dependent *layout* use `onHover={msg}` and react to the
  message arriving with `hover: {phase: 'enter' | 'leave', by}` in it;
  `win.isHovered(key)` and `isPressed` answer for keys you got from events.
- **The pointer shape is declared**, not derived: `cursor="pointer"` on a
  control, `cursor="grab"` on a handle (and `'grabbing'` while its drag
  runs), `cursor="ewResize"` on a splitter. A node that declares nothing is
  `default` — an `onClick`, `focusable` or `onDrag` box included, as a
  native button is — except over an editor or a `selectable` scope, where
  it is `text`. The stock `<button>` declares its own hand. A window applies
  it by itself; `ctx.cursorShape()` reads it back for a test.
- **Motion that never settles** is data too: `keyframes` takes CSS-style
  stops for `width` / `height` / `bg` / `radius`, cycled over
  `transition` ms in CSS's `animation-direction` (`repeat="alternate"`)
  and held back by `delay` ms so siblings stagger —
  `<box transition={1100} easing="easeInOut" repeat="alternate" delay={i * 550}
  width={{ grow: 0 }} keyframes={[{ width: { grow: 1 } }]} />` slides
  forever without the app ever waking up to flip it. Stops spread evenly
  unless they name `at` (0..1); a slot a stop leaves out falls back to the
  node's own prop, so `[{ at: 0.5, bg: '#f5a97f' }]` is a pulse.
- **Arrivals** are data too. A node's first frame snaps, so a slide-in
  needed an off-screen frame and a second render; `enter` states the
  starting point instead: `<box key="toast" float="viewport" transition={200}
  enter={{ dx: 320, bg: '#00000000' }} …/>` slides in from the right and
  fades up on the frame it appears, and enters again after being dismissed.
  Add `slide` if it should also glide when layout moves it later — a float
  whose `dx`/`dy` changes eases to the new offset with `slide` alone.
- **Frame timing without the overlay**: `win.frameStats()` is the latency
  HUD as data (`last.viewMs`, `avgWorkMs`, …), `win.stats()` the display
  list summary, and `win.animating()` tells a test when motion has settled.
- **Tooltips**: `tooltip="hint"` on any box (implies hover tracking).
- **Per-corner radius**: `radius` for all four, `radiusTL` / `radiusTR` /
  `radiusBR` / `radiusBL` after it for the exceptions.
- **Sound**: register bytes once (`win.addSound(buf)` in `setup`, any
  wav/ogg/mp3/flac), then reach for it three ways. As props — `clickSound`
  and `hoverSound` on any box, the audio equivalent of `hoverBg`. As an
  element — `<audio key="music" src={id} loop volume={0.3} />` is a playback
  retained by key: it plays while the view declares it, stops when the view
  drops it, and `volume` / `paused` changes apply to the running sound
  rather than restarting it, so `{model.music && <audio … />}` is the whole
  on/off story. Or imperatively — `win.play(id, { volume, loop, fadeIn,
  tag })` returns a playback id for `stop` / `setVolume` / `pause` /
  `resume`, and the `tag` message comes back with `sound: {phase:
  'ended', playback}` in it (a `SoundMsg`) when that playback finishes on
  its own, which is how a chime chains into the next state. Volumes are
  linear amplitude. Headless (`createApp`) nothing plays: `ctx.audioCommands()`
  hands you what a window would have played, which is what to assert on.
- **Fonts**: `win.loadFontsDir('fonts')` then `win.addSystemFont('Antonio')`,
  or `win.loadFontFile('fonts/Antonio.ttf')`, `win.addFont(bytes)`, or an
  installed family by name (see `systemFontFamilies()`, or `systemFonts()`
  for which are monospaced, their weights and italics); then
  `<text font={id}>`. Register in `setup(win)` before the first frame.
  The installed ones are rescanned when macOS or Windows says a font was
  installed or removed, and the root's `windowEvents.onFonts` message
  follows for a model that keeps the list; on Linux
  `win.reloadSystemFonts()` scans again.
- **Window chrome**: open with `chrome: 'custom'`, put a `<titlebar>` (or
  your own strip with `window="drag"` plus `<windowButtons/>`) in the root;
  on macOS it insets past the traffic lights itself. The root box's
  `title` prop names the window each frame.
- **Overlays**: `float="below" | "above"` or
  `float={{ anchor: 'viewport', at: ['end','end'], self: ['end','end'] }}`
  draws on top without shifting anything.
- **Sliders and dividers**: `onDrag={msg}` gives the message back with
  `drag: { phase, x, y, dx, dy, parent }` in it — `parent` is the container
  rect, so a fraction needs no geometry query.
- **Measuring text**: `win.measureText('1,234', { size: 48, font })` (and
  `ctx.measureText` headless) returns `{ width, height, lines }` — what
  layout gives a `<text>` with that content and those props, at the
  window's scale; pass a `maxWidth` to see it wrapped, and `wrap` /
  `maxLines` / `ellipsis` apply. Size a column to its widest label, or pick
  the tier whose labels fit, from these numbers; they follow the font. Both
  are reachable where the sizing happens: `view(model, window, surface)`
  gets the surface third, and `init(surface)` gets it before the first
  model, so neither needs the surface parked in a module-level variable.
- **Where did layout put it**: `onLayout={msg}` on a keyed box brings the
  message back with `layout: { x, y, w, h, parent, scale }` in it — on its first frame and
  whenever the rect changes, never on a frame that left it alone, so
  keeping it in the model and re-rendering does not loop. A `slide` reports
  every frame it moves. It is the numbers layout already computed, handed
  back, for the case no prop covers yet.
- **Warnings**: the core notices what used to fail silently — a `{ grow: 2 }`
  on the only grow child (or across the parent's main axis), a `transition`
  on an unkeyed list item whose siblings changed count, two nodes on one
  `key` — and `runWindowed` prints each once (`warnings: false` in the
  options to stop it; `win.warnings()` drains them yourself). The checks
  are a development aid: under `NODE_ENV=production` they do not run at
  all (`diagnostics: true` forces them on).
- **Window size**: `win.size()` gives `{width, height, scale}` (logical px)
  — in `setup(win)` before the first frame, in `init(win)` while the first
  model is built, and any time after. It is the viewport the app lays out
  into: the window's inner size, less the devtools' dock while the panel is
  docked (`KUI_DEVTOOLS=1`), and the same number `env().viewport` reads once
  a frame has run. `win.hostArea()` gives that viewport's place in the
  window after a frame, `{x, y, w, h}` — right of the pane under a left
  dock — which is what tells the app's quads from the dock's.
  Headless, `ctx.size()` answers the same shape: the size
  `createApp` frames at (its `width` / `height` / `scale`) before the first
  frame, and the last frame's after. Changes
  arrive as the root's `windowEvents.onResize` message with `resize:
  {width, height, scale}` in it — a dock coming, going or being dragged
  among them — so a model that tracks the size declares
  `windowEvents={{ onResize: { kind: 'resized' } }}` and updates in
  `update` like anything else. Bound what the
  user can resize to with `minWidth` / `minHeight` / `maxWidth` / `maxHeight`
  next to `width` / `height` at open; either half of a pair may stand alone,
  and `width`/`height` are clamped into the bounds the OS will enforce.
- **A clock**: `tick: { every, msg }` on either driver (`app.advance(ms)`
  fires them headless), or `setTimeout` toward the next boundary in your own
  loop; do not call `update` every pump. Ticks are frequent, so unlike UI events **a tick re-renders only
  when `update` returns a new model** — a countdown that returns
  `undefined` until the displayed second changes costs nothing in
  between. The same rule read backwards is the trap: a tick handler that
  mutates the model in place and returns `undefined` (the escape hatch
  the rest of `update` allows) never reaches the screen. Any
  non-`undefined` return renders, so `return model` after a mutation is
  the whole fix. `every` may read the model — `every: (m) => m.running
  ? 16 : 1000` — for an app whose cadence depends on its state: the loop
  re-reads it after every `update`, and since the windowed driver never
  sleeps through a tick, a stopped countdown then costs a pump a second
  instead of pinning the idle backoff at 16 ms.
- **Keys**: `onKey` on the root plus `keyFocus`; presses arrive as the
  sink's message with `key: { phase: 'down', code, ... }` in it (and
  `event: 'key'` on the envelope), with `code` a character or a
  name (`'space'`, `'enter'`, `'f5'`), and that is all a keymap needs — no
  `phase` check. A held-key interaction (WASD, press-and-hold) adds `keyUp`
  to the sink and hears releases too, as the same shape with
  `phase: 'up'`. `repeat` marks an auto-repeat, and a release carries a
  null `text`. A key only comes up where it went down — focus moving
  delivers the release first — so nothing is left stuck. `location`
  (`'numpad'`, `'left'`, `'right'`, else `'standard'`) says which of a
  key's twins it was, `caps_lock` and `num_lock` what was locked, and a
  sink that adds `modifierKeys` hears the modifier keys themselves
  (`'shift'`, `'capslock'`, …).
  `onKey={null}` is a sink whose events arrive as their field alone,
  `{ key: { … } }` (the same goes for every handler), so a root sink needs
  no inert message in the app's union.
- **An event arrives as the message its handler declared**
  ([ADR 0047](../../docs/adr/0047-an-event-arrives-as-the-message-its-handler-declared.md)):
  `onDrag={{ kind: 'pan' }}` hears `{ kind: 'pan', drag: { phase, x, y, dx,
  dy, parent } }` — your message plus one field named for the event — and
  `ev.event` says which event it was. Every payload a node sends is a map:
  a message that is not one — a string, a number, a boolean, a list — is
  kept under `tag`, so `onClick: 'save'` is heard as `{ tag: 'save' }` even
  though a click has no data, and a `null` one arrives as the field alone,
  or `{}` (`Arrived<M>` in the types). A node that declares no handler for
  an event hears none of it: an `<edit>` reports through `onChange`
  (`change: { text }`, the whole text), `onSubmit`, `onCancel` and
  `onBoundary`, and takes a `value` it is brought back to on every frame it
  differs, so `value={model.title} onChange={{ kind: 'title' }}` keeps the
  field and the model one text.
- **The window's own events are declared too**
  ([ADR 0048](../../docs/adr/0048-a-window-declares-the-messages-its-events-arrive-as.md)),
  where the window is: the root box's `windowEvents={{ onResize,
  onFocus, onSystemSettingsChange, onFonts, onModifiers, onOpen }}` (each
  a message, `onFocus` the window's keyboard, `onOpen` the documents the
  OS opens, read on the main window), a `windows` entry's `onWindow`
  (`window: { phase: 'opened' | 'closed', id }`) and `onDismiss` (a
  popup's), and `<menuBar onMenu>` for a choice from the application
  menu bar. A key left out is an event nobody hears; `env()` still reads
  every fact. A view re-runs only for a message, so one that follows the
  OS's dark mode declares `onSystemSettingsChange`.
- **Messages are yours**: annotate `update` and the loop follows —
  `createApp` / `runWindowed` infer the union, so `ev`, `dispatch` and
  `tick.msg` speak it too (a `tick.msg` written inline needs the union named
  — `runWindowed<Model, Msg>(...)`, or a `msg` annotated where it is
  written — since its return is what would be inferred from). A message
  that carries an event is spelled with its helper — `DragMsg<{ kind:
  'pan' }>` is `{ kind: 'pan' } & WithDrag`, and `EditChangeMsg`,
  `SliderChangeMsg`, `KeySinkMsg` (an `onKey` sink's four: `key`, `text`,
  `preedit`, `select`) and the rest name the others, the window's own
  among them (`ResizeMsg`, `WindowMsg`, `SystemMsg`, `ModifiersMsg`,
  `OpenMsg`, typed at the root by `WindowEvents`);
  `pollEvents<KeyMsg<{ pane: number }>>()` types a raw
  poll the same way. To have the *message props* checked at the node as
  well, register the app's own union once:

  ```ts
  type MyMsg = { kind: 'save' } | DragMsg<{ kind: 'pan' }> | EditChangeMsg<{ kind: 'title' }>;
  declare module '@qxuken/kui/jsx-runtime' {
    interface KuiMsg { msg: MyMsg }
  }
  ```

  `onClick` then takes exactly `MyMsg`, and each handler prop the messages
  that carry its field, as declared without it (`HandlerMsg<WithDrag>`):
  `onDrag={{ kind: 'pan' }}` fits, `onDrag={{ kind: 'save' }}` does not,
  and `<edit onChange>` takes only an editor's `change`. Register the
  messages you wrote, and `update` takes `MyMsg`. A bare
  message is registered as declared (`'save'`) and read as it arrives:
  `update`, `ev.payload`, `dispatch` and `tick.msg` are typed
  `Arrived<MyMsg>`, where it is `{ tag: 'save' }`; one that
  carries an event is registered as it arrives (`DragMsg<{ tag: 'pan' }>`)
  and the handler prop still takes `onDrag="pan"` (`Declared<M>`). It is a
  program-wide declaration (one app per tsconfig); left out, message props
  stay untyped and nothing else changes.
