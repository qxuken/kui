// kui for Node - Elm-shaped: `view(model)` returns a JSX tree, event payloads
// are your messages — the one a node's handler declared, with the event's
// data in a field named for it (ADR 0047), always a map, a bare message
// under `tag` (`onClick: 'save'` is `{tag: 'save'}`) — and `update(model, msg, event)`
// returns the next model, `event.event` saying which event it was.
import native from './native.cjs';
import { createEncoder } from './encoder.js';

export const {
  Ctx, KuiWindow, SpriteBuffer, VertexShader, RowHeights, Channel, quadStride, clipStride, protocol,
  decodeImage, decodeAnimation, animationAt, encodeImage, AnimationEncoder,
  showInFolder, openExternal, openRecording, threadSpanBegin, threadSpanEnd,
  loadTokens,
} = native;
export { createEncoder };

// Native code queues channels without passing them through a JS callback
// on a worker thread. The wake function below runs on this owner's loop.
function fileError(code, message) {
  return Object.assign(new Error(message), { code });
}

function fileOptions(request) {
  const opts = { ...request };
  const invalid = message => { throw fileError('invalid', message); };
  const extra = {
    write: ['data', 'createDirs'], read: ['maxBytes'], rename: ['to'],
    remove: [], mkdir: [], stat: [], list: [],
  };
  if (typeof opts.op !== 'string' || !Object.hasOwn(extra, opts.op)) invalid('Unknown file operation');
  for (const key of Object.keys(opts)) {
    if (!['op', 'path', 'after', ...extra[opts.op]].includes(key)) {
      invalid(`Unexpected ${opts.op} option: ${key}`);
    }
  }
  for (const key of opts.op === 'rename' ? ['path', 'to'] : ['path']) {
    if (typeof opts[key] !== 'string' || !opts[key] || opts[key].includes('\0')) invalid(`Invalid ${key}`);
  }
  for (const key of ['after', 'maxBytes']) {
    if (opts[key] !== undefined && (!Number.isSafeInteger(opts[key]) || opts[key] < 0)) {
      invalid(`Invalid ${key}`);
    }
  }
  if (opts.op === 'write') {
    if (opts.createDirs !== undefined && typeof opts.createDirs !== 'boolean') invalid('Expected boolean createDirs');
    if (opts.data instanceof Channel) {
      opts.channel = opts.data;
      delete opts.data;
    } else if (typeof opts.data === 'string') {
      opts.text = opts.data;
      delete opts.data;
    } else if (!(opts.data instanceof Uint8Array)) {
      invalid('Expected a byte channel, Uint8Array or string');
    }
  }
  return opts;
}

export class FileService {
  #owner = native.fileOwner();
  #jobs = new Map();
  #closing;
  #drained;

  #drain = () => {
    for (let item; (item = native.fileNext(this.#owner));) {
      const job = this.#jobs.get(item.id);
      this.#jobs.delete(item.id);
      if (item.code) job.reject(fileError(item.code, item.message));
      else job.resolve(item.value);
    }
    if (!this.#jobs.size) {
      native.fileIdle(this.#owner);
      this.#drained?.();
    }
  };

  get pending() { return this.#jobs.size; }

  start(request) {
    const opts = fileOptions(request);
    if (this.#closing) throw fileError('closed', 'File service is shut down');
    let ticket;
    try {
      ticket = native.fileStart(this.#owner, opts, this.#drain);
    } catch (error) {
      const parts = /^\[([a-z_]+)\] (.*)$/s.exec(error.message);
      if (!parts) throw error;
      throw fileError(parts[1], parts[2]);
    }
    const id = native.fileJob(ticket).id;
    const result = new Promise((resolve, reject) => this.#jobs.set(id, { resolve, reject }));
    return {
      id, result,
      cancel: () => native.fileCancel(ticket),
      pending: () => native.fileJob(ticket).pending,
      progress() {
        const { done, total } = native.fileJob(ticket);
        return { done, total };
      },
    };
  }

  shutdown(ms = 5000) {
    if (this.#closing) return this.#closing;
    if (!Number.isInteger(ms) || ms < 0 || ms > 0x7fffffff) {
      throw fileError('invalid', 'Expected an integer shutdown budget in milliseconds');
    }
    this.#closing = new Promise(resolve => {
      let timer;
      const finish = drained => {
        clearTimeout(timer);
        this.#drained = undefined;
        native.fileStop(this.#owner, drained ? undefined : this.#drain);
        resolve(drained);
      };
      if (!this.pending || !ms) finish(!this.pending);
      else {
        this.#drained = () => finish(true);
        timer = setTimeout(() => finish(false), ms);
      }
    });
    return this.#closing;
  }
}

// N-API converts arguments before Rust can mark a failed recording. Cancel
// here too in case the callback catches a conversion error. Fixed signatures
// avoid allocating an argument array for each primitive.
class Recorder {
  #pen;
  constructor(pen) { this.#pen = pen; }
  #fail(error) {
    this.#pen.cancel();
    throw error;
  }
  rect(x, y, w, h, rgba, radius) {
    try { this.#pen.rect(x, y, w, h, rgba, radius); }
    catch (error) { this.#fail(error); }
  }
  segment(x, y, u, v, width, rgba) {
    try { this.#pen.segment(x, y, u, v, width, rgba); }
    catch (error) { this.#fail(error); }
  }
  sprite(id, sx, sy, sw, sh, x, y, w, h) {
    try { this.#pen.sprite(id, sx, sy, sw, sh, x, y, w, h); }
    catch (error) { this.#fail(error); }
  }
  sprites(id, frames, instances) {
    try { this.#pen.sprites(id, frames, instances); }
    catch (error) { this.#fail(error); }
  }
  buffer(id, buffer, shader, params) {
    try { this.#pen.buffer(id, buffer, shader, params); }
    catch (error) { this.#fail(error); }
  }
}

/** Record synchronously. A view can retain the immutable result across frames. */
export function drawing(draw) {
  const pen = new native.Recorder();
  try {
    const result = draw(new Recorder(pen));
    if (typeof result?.then === 'function') {
      // A suspended callback can reject when it next uses the expired pen.
      // Report the misuse synchronously without leaving an unhandled rejection.
      Promise.resolve(result).catch(() => {});
      throw new TypeError('drawing requires a synchronous callback');
    }
    return pen.finish();
  } catch (error) {
    pen.cancel();
    throw error;
  }
}

// The brand on what `update` (or a function `init`) returns to hand the loop
// effects beside the model. A Symbol rather than a shape, because the model
// is untyped by the loop — an array model *is* a tuple, and `{ model,
// effects }` is a model with two keys — so nothing but a brand tells a
// wrapped return from a plain one. `docs/adr/0013-effects-as-data.md`.
const EFFECTS = Symbol.for('kui.effects');

// The driver's door to the loop's waiters (`settled` / `frame`). A throw
// from `win.pump()` happens outside `step()`, and an awaited frame that will
// never be painted has to reject rather than hang, so the pump's `catch`
// needs a way in. Private to this module — the loop's public shape is what
// `Loop` in index.d.ts says it is.
const FAILED = Symbol('kui.failed');
// How long the windowed driver may park in one pump — see `runWindowed`.
const BUDGET = Symbol('kui.budget');
// The frame a `dispatch` made outside the loop is owed, drawn before the
// driver pumps — see `runWindowed`.
const OWED = Symbol('kui.owed');
// `step`, answering what the turn was *for* beside whether it drew — the
// windowed driver paces itself on the first and a tick's own frame is not
// the user doing anything (backlog F57).
const STEP = Symbol('kui.step');
// The windowed driver's backoff, as a value — see `pacer`.
const PACE = Symbol('kui.pace');
// A headless `Ctx`'s `size()` before its first frame: the size `createApp`
// will frame at, `null` once a frame has run — see `Ctx.prototype.size`.
const SIZE = Symbol('kui.size');

/**
 * What `update` returns when it has effects to hand the loop besides the
 * next model: the model — or `undefined` to keep the current one, as a bare
 * `undefined` does — and the effects, which are the app's own values (kui
 * defines no effect vocabulary; its own effects stay where they are — a
 * sound is `surface.play` or an `<audio>` node, a window is `windows`).
 * The loop unwraps it, sets the model, queues the effects, and after the
 * next frame hands each one to the `effects` handler the app was created
 * with, as `effects(effect, dispatch, surface)`; headless, `app.effects()`
 * drains them for a test whether or not a handler ran. `init` may return
 * one too, for the effect an app starts with.
 */
export function withEffects(model, ...effects) {
  return { [EFFECTS]: true, model, effects };
}

// A frame crosses the boundary one way: JS encodes the tree into one
// Float64Array + string table and the addon lowers it zero-copy. One encoder
// serves every context — its buffers are consumed synchronously. Measuring
// has one of its own: a `<devtoolsTab>`'s function child is called in the
// middle of an encode, and a `measureText` there reset the frame's buffers
// under it ("binary frame must start with the root op").
const encoder = createEncoder(native.protocol());
const measurer = createEncoder(native.protocol());

// A prop name the schema does not know has no wire id, so it never crosses:
// the encoder is the only side that can see it, and it reports what it
// dropped so the core can warn about it like any other misconfiguration.
// A `$name` that resolved to no token is the same case one row over.
function reportUnknown(surface, unknown, unknownTokens) {
  if (unknown.length) surface.warnUnknownProps(unknown);
  if (unknownTokens.length) surface.warnUnknownTokens(unknownTokens);
}

// The encoder's side of a surface's tokens (`docs/adr/0027`): the map from
// a declared name to its kind and wire index, kept on the surface because
// one encoder serves every surface and each surface has its own table.
// Insertion order is the index, after the roles — the same order the
// addon's `setTokensRaw` reads the object in.
const TOKENS = Symbol('kui.tokens');
// kui's own families, which a family token cannot be named for.
const STOCK_FAMILIES = new Set(['sans', 'serif', 'mono']);

function setTokens(decl) {
  const d = decl ?? {};
  const map = new Map();
  // A role's name takes no index: the core drops it from the table with
  // `reserved-token`, so counting it here would put every name after it
  // one off from the core's. `$surface` still resolves — to the role.
  // A derived token (ADR 0028) whose source is not a role or a colour
  // declared before it is dropped the same way, with `unknown-token`, so
  // the same rule is applied here before an index is given out.
  const colors = [];
  const isColorSource = (name) =>
    encoder.roleKind(name) === 'color' || map.get(name)?.kind === 'color';
  let i = encoder.roleCounts.colors;
  for (const [name, value] of Object.entries(d.colors ?? {})) {
    if (encoder.isRole(name)) {
      colors.push([name, value]);
      continue;
    }
    if (value !== null && typeof value === 'object' && 'from' in value) {
      const recipe = normalizeRecipe(name, value);
      colors.push([name, recipe]);
      const sources = [recipe.from, ...recipe.ops.filter((op) => op.length === 3).map((op) => op[1])];
      if (!sources.every(isColorSource)) continue;
    } else {
      colors.push([name, value]);
    }
    map.set(name, { kind: 'color', index: i++ });
  }
  i = encoder.roleCounts.lengths;
  for (const name of Object.keys(d.lengths ?? {})) {
    if (!encoder.isRole(name)) map.set(name, { kind: 'length', index: i++ });
  }
  // A family token (ADR 0049) takes no index: a `family` crosses by name
  // and the core resolves the `$`, so the encoder never looks one up. It
  // does take its name: the core declares families after colours and
  // lengths, and a name declared as two kinds binds the later one, so a
  // colour or length of the same name is left reachable by index only.
  // Kept here, `bg: '$code'` would paint from that slot where the core
  // and every other binding raise `unknown-token`. A stock family's or a
  // role's name is refused as a family (`reserved-token`) and takes
  // nothing.
  for (const name of Object.keys(d.families ?? {})) {
    if (!encoder.isRole(name) && !STOCK_FAMILIES.has(name)) map.delete(name);
  }
  for (const k of Object.keys(d)) {
    if (k !== 'colors' && k !== 'lengths' && k !== 'families')
      throw new Error(`setTokens(): unknown key ${JSON.stringify(k)} (colors, lengths, families)`);
  }
  // The addon first, as ordered pairs — a JSON object's key order does not
  // survive the crossing, and the order is the index — so a declaration it
  // refuses (a bad colour, a half missing) leaves the encoder's map as it
  // was.
  this.setTokensRaw({ colors, lengths: Object.entries(d.lengths ?? {}), families: Object.entries(d.families ?? {}) });
  this[TOKENS] = map;
}
Ctx.prototype.setTokens = setTokens;
KuiWindow.prototype.setTokens = setTokens;

// A derived token's recipe as the addon takes it: `ops` always a list of
// `[verb, …]` tuples. A bare single tuple (`ops: ['lift', 0.3]`) is wrapped
// — the two are told apart by the first element, a verb or a tuple — and
// a missing `ops` is the empty chain, an alias. Verbs and arities are the
// addon's to check; what is done here is only what the index needs.
function normalizeRecipe(name, value) {
  const { from, ops } = value;
  for (const k of Object.keys(value)) {
    if (k !== 'from' && k !== 'ops') throw new Error(`setTokens(): ${name}: unknown key ${JSON.stringify(k)} (from, ops)`);
  }
  if (typeof from !== 'string') throw new Error(`setTokens(): ${name}.from names a colour token or role`);
  let list;
  if (ops == null) list = [];
  else if (!Array.isArray(ops)) throw new Error(`setTokens(): ${name}.ops is a list of [verb, …] tuples`);
  else if (typeof ops[0] === 'string') list = [ops];
  else list = ops;
  for (const op of list) {
    if (!Array.isArray(op) || typeof op[0] !== 'string') throw new Error(`setTokens(): ${name}.ops: each op is a [verb, …] tuple`);
  }
  return { from, ops: list };
}

/**
 * Types a token declaration's names as the references a prop takes
 * (`docs/adr/0027-tokens-beside-the-theme.md`, decision 5): given
 * `{ colors: { peach: '#ffcc99' }, lengths: { sideW: 132 } }` it returns
 * `{ peach: '$peach', sideW: '$sideW' }`, each a literal type branded by
 * kind — so `bg={T.peach}` type-checks, `bg={T.sideW}` does not, and
 * `T.peech` does not exist. Zero runtime: the object *is* the references,
 * and the declaration goes to `setTokens` as it was. A name a role owns
 * (`surface`, `radius`) is refused by the core with a `reserved-token`
 * warning; the roles are already references under `roles`.
 */
export function defineTokens(decl) {
  const out = {};
  for (const name of Object.keys(decl.colors ?? {})) out[name] = '$' + name;
  for (const name of Object.keys(decl.lengths ?? {})) out[name] = '$' + name;
  for (const name of Object.keys(decl.families ?? {})) out[name] = '$' + name;
  return out;
}

/** The theme's and metrics' roles as references: `roles.surface` is
 *  `'$surface'`, the same value whoever declared what. */
export const roles = Object.freeze(
  Object.fromEntries(
    [...(native.protocol().tokenRoles?.colors ?? []), ...(native.protocol().tokenRoles?.lengths ?? [])].map(
      (name) => [name, '$' + name],
    ),
  ),
);

Ctx.prototype.frame = function frame(width, height, scale, tree) {
  // The declared devtools tab on show, read once before the encode so a
  // `<devtoolsTab>`'s function child is called only for it (ADR 0032).
  const shownTab = this.devtoolsShownTab();
  const lazy = this.lazyChoices();
  const { stream, strings, layers, unknown, unknownTokens } = encoder.encode(tree, this[TOKENS], { shownTab, lazy });
  this.frameBinary(width, height, scale, stream, strings, layers);
  this[SIZE] = null;
  reportUnknown(this, unknown, unknownTokens);
};

// The viewport the app lays out into, as `KuiWindow.size()` answers it, so
// `init`, `view` and `update` read one `S` under either driver (backlog
// F91). A headless context has no window to ask; its size is whatever its
// caller frames at. Once a frame has run that is `env().viewport`, the
// frame's less a docked devtools pane, as F43 made both readings. Before
// the first it is the size `createApp` will frame at, which only the loop
// knows — `env().viewport` is 0×0 until a frame establishes it, and no
// `resize` follows the first frame to correct a model built from that.
Ctx.prototype.size = function size() {
  const planned = this[SIZE];
  return planned ? { ...planned } : this.env().viewport;
};

// `window` names which window the tree is for: 'main' when left out, else
// one of the names `windows()` lists.
KuiWindow.prototype.setView = function setView(tree, window) {
  // The tab's content lives in the main window's tree (ADR 0032,
  // decision 6): another window's tree calls no function child.
  const shownTab = window == null || window === 'main' ? this.devtoolsShownTab() : null;
  const lazy = this.lazyChoices();
  const { stream, strings, layers, unknown, unknownTokens } = encoder.encode(tree, this[TOKENS], { shownTab, lazy });
  this.setViewBinary(stream, strings, window, layers);
  reportUnknown(this, unknown, unknownTokens);
};

// An effect can schedule a timer while libuv is already waiting. Wake
// only the loop driving this surface. A headless Ctx can also stand in
// for a window in runWindowed tests.
const retimePump = new WeakMap();
for (const Surface of [KuiWindow, Ctx]) {
  for (const name of ['after', 'at', 'nextFrame']) {
    const schedule = Surface.prototype[name];
    Surface.prototype[name] = function (...args) {
      const accepted = schedule.apply(this, args);
      if (accepted) retimePump.get(this)?.(name === 'nextFrame');
      return accepted;
    };
  }
}

// `measureText(content, style, maxWidth)`: the text crosses the way a
// frame's does — one encoded `<text>` element — so the label a view
// measures is flattened and styled by exactly the code that lowers the one
// it draws. A style name the schema does not know is reported like a
// view's would be.
function measureText(content, style, maxWidth) {
  const { stream, strings, unknown, unknownTokens } = measurer.encodeText(content, style, this[TOKENS]);
  const m = this.measureTextBinary(stream, strings, maxWidth);
  reportUnknown(this, unknown, unknownTokens);
  return m;
}
Ctx.prototype.measureText = measureText;
KuiWindow.prototype.measureText = measureText;

// `caretInText(content, style, maxWidth, byte)`: where byte `byte` of the
// same text lands laid out at `maxWidth`, crossing as `measureText`'s does
// — for a caret on the frame its text is new, before any node drew it.
function caretInText(content, style, maxWidth, byte) {
  const { stream, strings, unknown, unknownTokens } = measurer.encodeText(content, style, this[TOKENS]);
  const r = this.caretInTextBinary(stream, strings, maxWidth, byte);
  reportUnknown(this, unknown, unknownTokens);
  return r;
}
Ctx.prototype.caretInText = caretInText;
KuiWindow.prototype.caretInText = caretInText;

// `span(name, fn)`: runs `fn` inside a span named `name` on the recording's
// timeline (ADR 0058) and returns what it returned — the closure form of
// `spanBegin` / `spanEnd`, timed in the core so it nests with the core's own
// spans. The span ends however `fn` leaves, a throw included. While nothing
// is recorded the two calls are no-ops.
function span(name, fn) {
  const id = this.spanBegin(name);
  try {
    return fn();
  } finally {
    this.spanEnd(id);
  }
}
Ctx.prototype.span = span;
KuiWindow.prototype.span = span;

// ---------------------------------------------------------------------------
// One loop, two surfaces.
//
// A surface is whatever the loop drives: a headless `Ctx`, or a `KuiWindow`
// for a real window. Both answer the same handful of calls — `pollEvents`,
// `warnings`, `setDiagnostics`, and a way to be shown a tree — so the Elm
// loop, the diagnostics gate and every test affordance are written once,
// here, over whichever one they were handed. The two drivers below differ
// only where they really differ: `runWindowed` pumps the OS and resolves
// with the final model, `createApp` is synchronous and holds its own clock.

// The core reports silent misconfigurations (a grow weight with nothing to
// split against, a transition on a positional key, two nodes on one key) as
// data. The checks run in development only (off under NODE_ENV=production, so
// a shipped app pays and prints nothing); `diagnostics` overrides either way.
/** The name of the core's devtools window while the panel is popped out
 *  (`setDevtoolsDock('window')`): what `windows()` lists it as, and what
 *  the loop never asks the app to draw. */
export const DEVTOOLS_WINDOW = 'kui-devtools';

// Function components run immediately. Only the synchronous view can
// skip their construction. The encoder still sees ordinary JSX and
// resolves tokens, lazy choices and event messages on every submission.
let memoScope;

/** Reuse a pure JSX builder's result under one key in the current view.
 *  Each dependency is compared with Object.is. Include all model, event
 *  and surface data the builder reads and treat the result as immutable.
 *  An outer hit skips the entire body, including any nested memo calls. */
export function memo(key, deps, render) {
  const scope = memoScope;
  if (!scope) throw new Error('kui: memo() belongs in a createApp or runWindowed view');
  if (!(typeof key === 'string' && key.length) && !Number.isSafeInteger(key)) {
    throw new TypeError('kui: memo key must be a nonempty string or safe integer');
  }
  if (!Array.isArray(deps) || typeof render !== 'function') {
    throw new TypeError('kui: memo(key, deps, render) requires a dependency array and a function');
  }
  const next = scope.next ??= new Map();
  if (next.has(key)) throw new Error(`kui: duplicate memo key ${JSON.stringify(key)} in one scope`);
  const old = scope.previous?.get(key);
  if (old && old.deps.length === deps.length && old.deps.every((v, i) => Object.is(v, deps[i]))) {
    next.set(key, old);
    return old.tree;
  }
  const snapshot = Array.from(deps);
  const inner = { previous: old?.children };
  memoScope = inner;
  try {
    const tree = render();
    if (typeof tree?.then === 'function') {
      // Report the misuse here even if the suspended builder later fails.
      Promise.resolve(tree).catch(() => {});
      throw new TypeError('kui: memo render must be synchronous');
    }
    next.set(key, { deps: snapshot, tree, children: inner.next });
    return tree;
  } finally {
    memoScope = scope;
  }
}

/** A branch built only when it can be shown (ADR 0069): `render()` when
 *  the parent offers the room `needs` names (`{ w, h }`, either or both) —
 *  laid out at exactly that size — or while `query` holds over the
 *  parent's size, the window's or the environment's; `fallback()` (if
 *  any) otherwise, and neither before the first layout. The decision
 *  comes from the last layout and the frame is built again when this
 *  one's disagrees. `onQuery` is the message the decision's changes
 *  arrive as. */
export function Lazy(props) {
  const { key, ...rest } = props ?? {};
  return { type: 'lazy', key: key != null ? String(key) : undefined, props: rest, children: [] };
}

const formatWarning = (w) => `kui: warning [${w.code}] node ${w.key}: ${w.message}`;
const diagnosticsByDefault = () => process.env.NODE_ENV !== 'production';

/** How a tree reaches a surface — the transport the two really differ on.
 *  A window surface keeps a view per open window and redraws each at its
 *  own size, so `open()` lists the names to draw. A headless `Ctx` *is* one
 *  window, the main: it lowers one frame at the size it is told, and a
 *  second frame for another name would be a second frame of the same core
 *  — so it opens for `main` alone, whatever its `windows()` says the
 *  declared set has grown to. */
function transport(surface, opts) {
  if (typeof surface.setView === 'function') {
    return {
      show: (tree, name) => surface.setView(tree, name),
      // A surface that cannot say which windows it has, has one. The
      // devtools' own window is the core's: it draws itself, and the app's
      // `view` is not asked for it (docs/adr/0024, decision 6).
      open: () =>
        typeof surface.windows === 'function'
          ? surface.windows().filter((name) => name !== DEVTOOLS_WINDOW)
          : ['main'],
    };
  }
  const width = opts.width ?? 800;
  const height = opts.height ?? 600;
  const scale = opts.scale ?? 1;
  // What `size()` answers before the first frame: the size every frame of
  // this loop is drawn at. A `Ctx` the app framed itself before handing it
  // over already has an answer, the frame it drew, until the loop's first
  // frame replaces it.
  if (surface[SIZE] === undefined) surface[SIZE] = { width, height, scale };
  return {
    show: (tree) => surface.frame(width, height, scale, tree),
    open: () => ['main'],
  };
}

/** The declared window set on the root box, where the encoder reads it:
 *  `windows(model)` is the config-level spelling of the root's `windows`
 *  prop, so an app never writes the prop by hand. */
function withWindows(tree, windows) {
  if (!windows || tree == null || typeof tree !== 'object' || tree.type !== 'box') return tree;
  return { ...tree, props: { ...(tree.props ?? {}), windows } };
}

/**
 * The Elm loop over one surface: the model, `update`, the clock, and the
 * affordances a test drives it with. Both drivers build one of these.
 *
 * `clock` is where time comes from — `Date.now` under a window. Without one
 * the loop holds the hands itself and `advance(ms)` moves them, which is what
 * makes a ticking app drivable headless. Passing a fake one is how the
 * windowed half of the tick bookkeeping gets tested without a display.
 */
function createLoop({ init, update, view, tick, windows, teardown }, opts, surface, clock) {
  surface.setDiagnostics(opts.diagnostics ?? diagnosticsByDefault());
  // The app's input feel (ADR 0050): the window copies it to every window
  // it opens after the main.
  if (opts.smoothWheel !== undefined) surface.setSmoothWheel(opts.smoothWheel);
  // A window created by runWindowed already took this from windowOptions.
  if (opts.maxWheelAcceleration != null && (opts.surface != null || !(surface instanceof KuiWindow))) {
    surface.setMaxWheelAcceleration(opts.maxWheelAcceleration);
  }
  if (opts.wheelAcceleration != null && (opts.surface != null || !(surface instanceof KuiWindow))) {
    surface.setWheelAcceleration(opts.wheelAcceleration);
  }
  // A window took its feel when it opened (`windowOptions`), where
  // `KUI_WHEEL` in the environment overrides it; set here it would win.
  if (opts.wheelFeel !== undefined && !(surface instanceof KuiWindow)) surface.setWheelFeel(opts.wheelFeel);
  if (opts.edgeScrollFeel !== undefined && !(surface instanceof KuiWindow)) surface.setEdgeScrollFeel(opts.edgeScrollFeel);
  const { show, open } = transport(surface, opts);
  let model;
  // Whether `teardown` has run: once, whichever end reaches it first — the
  // window's own (from inside the pump that saw it), the driver noticing
  // the pump that returned false, or a headless drive calling it.
  let tornDown = false;

  // ADR 0013: what `update` returned besides the model. `pending` is what
  // the handler has not been handed yet, flushed after the next frame — so
  // an effect that dispatches synchronously lands in the next turn rather
  // than inside the frame that caused it, and one that reads the surface
  // sees the frame its cause produced. `unread` is the same effects kept
  // for `app.effects()`, the assertion point a headless test has whether or
  // not a handler ran; a real driver drains it every frame, as it drains
  // the core's own channels (ADR 0008, decision 6).
  const handler = typeof opts.effects === 'function' ? opts.effects : null;
  let pending = [];
  let unread = [];
  // A model changed since the last frame by a `dispatch` the loop did not
  // make itself — an effect handler's, or the app's own from a timer or a
  // promise. `step()` draws on it, the way it draws on an event: without
  // this a "loaded" message an effect dispatched sat in the model until
  // the next OS event happened to redraw (the devtools' tree tab asked for
  // a frame after its own and got none). The windowed driver draws it
  // earlier still, before it pumps — see `OWED`.
  let dirty = false;
  // Reads what `update` (or `init`) returned: a branded `withEffects` queues
  // its effects and sets the model unless that model is `undefined`, which
  // keeps the current one; anything else but `undefined` is the model.
  // Returns whether the model changed, which is what a tick redraws on.
  function apply(next) {
    const changed = take(next);
    // The cadence may depend on the model (backlog F46), so it is asked
    // again after every `update` — whether or not the model changed, since
    // a tick handler that mutates in place and returns undefined still
    // moved what the function reads.
    reschedule();
    return changed;
  }
  function take(next) {
    if (next === undefined) return false;
    if (next !== null && typeof next === 'object' && next[EFFECTS] === true) {
      for (const e of next.effects) {
        pending.push(e);
        unread.push(e);
      }
      if (next.model === undefined) return false;
      model = next.model;
      dirty = true;
      return true;
    }
    model = next;
    dirty = true;
    return true;
  }
  // Hands the handler what `update` returned since the last flush. With no
  // handler the queue for it is simply dropped — `unread` still has them.
  function flushEffects() {
    if (pending.length === 0) return;
    const batch = pending;
    pending = [];
    if (!handler) return;
    for (const e of batch) handler(e, (msg) => app.dispatch(msg), surface);
  }

  let now = clock ? clock() : (opts.startTime ?? Date.now());
  const at = () => (clock ? clock() : now);
  // The frame clock behind `transition` is set here and before every frame,
  // so `render()` and an event-driven frame see the same hands `advance`
  // moves: a tween's baseline is taken under a clock, not under none (where
  // the core snaps). A real window has no `setTime` — its runner stamps the
  // frame from its own epoch — so a wall-clock loop over one is a no-op here.
  //
  // That stamping is why the surface's own `setTime` is taken away from the
  // app (backlog F16): a time set by hand is overwritten by the next draw,
  // and the hands it is overwritten with only move in `advance`, so a
  // tween driven that way never leaves its start and `animating()` never
  // falls — a test waiting on it hangs. The loop keeps the native method
  // for itself and the instance gets one that says so, the way `advance`
  // refuses a wall clock.
  const stamp = typeof surface.setTime === 'function' ? surface.setTime.bind(surface) : null;
  if (stamp) {
    surface.setTime = () => {
      throw new Error('kui: this loop owns the frame clock; app.advance(ms) moves it');
    };
  }
  stamp?.(at() / 1000);
  // The clock, when asked for: `tick.msg` (or `tick.msg(now)`) goes through
  // `update` every `tick.every` ms. `every` is a number or a function of the
  // model (backlog F46: a countdown wants 16 ms while it runs and a second
  // while it is stopped, and one static cadence pinned the idle pump at the
  // faster of the two). `every` here is the current reading, 0 for no tick;
  // `lastTick` is where the cadence counts from — the loop's start, then
  // each tick as it fires — so a reading that changes moves `nextTick` to
  // `lastTick + every` rather than letting the tick already queued stand: a
  // stopped app's next tick is a second after its last, not 16 ms, and one
  // that just started ticks 16 ms on rather than a second from now.
  const everyOf = typeof tick?.every === 'function' ? tick.every : null;
  const everyConst = tick?.every > 0 ? tick.every : 0;
  let every = 0;
  let lastTick = at();
  let nextTick = Infinity;
  // The tick whose `update` is running, or null outside one: a change the
  // tick itself makes counts from the tick's own time, not from the clock —
  // which under `advance(ms)` is already at the end of the span, and a
  // replay that read it would skip the ticks the new cadence owes inside it.
  let inTick = null;
  // Reads the cadence off the model and, when it changed, reschedules from
  // the last tick — keeping the beat — unless that is already past, when it
  // counts from the change instead, the way a fresh loop counts from its
  // start: a cadence that shortens after a long quiet owes one tick `every`
  // from now, not a burst back to `lastTick` and not one this instant.
  function reschedule() {
    if (!tick) return;
    const read = everyOf ? everyOf(model) : everyConst;
    const next = read > 0 ? read : 0;
    if (next === every) return;
    every = next;
    if (!every) {
      nextTick = Infinity;
      return;
    }
    const now = inTick ?? at();
    const kept = lastTick + every;
    nextTick = kept > now ? kept : now + every;
  }

  // Fires the ticks owed at `t`. `catchUp` fires every one inside the span —
  // what `advance(ms)` asked for. Without it the loop takes one and resyncs
  // to the cadence: real time jumps (a drag, a GC pause) and a burst of stale
  // ticks helps nobody. Ticks are frequent, so unlike UI events they redraw
  // only when `update` returns a new model — so a tick that mutates in place
  // has to return the model to be drawn.
  function ticksTo(t, catchUp) {
    let redraw = false;
    while (t >= nextTick) {
      lastTick = nextTick;
      nextTick += every;
      if (!catchUp && nextTick <= t) {
        lastTick = t;
        nextTick = t + every;
      }
      // A relative timer in update starts at the tick being processed,
      // even when advance() catches up several ticks before one draw.
      stamp?.((catchUp ? lastTick : t) / 1000);
      // `every` beside `now`: the cadence this tick fired on, so a model
      // can tell a 16 ms reading from a 1000 ms one (backlog F59).
      const msg = typeof tick.msg === 'function' ? tick.msg(t, every) : tick.msg;
      inTick = lastTick;
      try {
        // `event: 'tick'`: the loop's own clock, which no node declared.
        if (apply(updateFrom(msg, { origin: 0, window: 0, key: '', event: 'tick', payload: msg, instance: null, from: null }))) {
          redraw = true;
        }
      } finally {
        inTick = null;
      }
      if (!catchUp) break;
    }
    return redraw;
  }

  // Warnings collect on `app.warnings` and print once unless `warnings: false`.
  function drainWarnings() {
    const ws = surface.warnings();
    if (!ws.length) return;
    app.warnings.push(...ws);
    if (opts.warnings !== false) for (const w of ws) console.warn(formatWarning(w));
  }

  // Everything the surface has queued, through `update`. The loop draws once
  // after, not once per event.
  //
  // All but one: a `uniformList`'s sentinel says its container scrolled,
  // and the widget slices by the geometry the next frame reads for itself.
  // So it is a redraw and nothing else — an app that had to handle a
  // `layout` event for a widget to work has not been given a widget.
  function drainEvents() {
    const events = surface.pollEvents();
    for (const ev of events) {
      if (isVirtualLayout(ev)) continue;
      app.dispatch(ev.payload, ev);
    }
    return events.length > 0 || (lowersAtOnce && surface.owed?.().requested === true);
  }

  // A frame, without the `stats()` round trip `render` hands back — the
  // windowed pump draws sixty times a second and asks for none of it.
  // `view(model, name, surface)` runs once per open window; the main window's
  // tree also carries what `windows(model)` declares, so the set the loop
  // draws is the set the core diffs. A headless `Ctx` is one window, the main.
  // The surface rides along as the third argument so a view can measure —
  // `measureText` to size a column to its widest label, `size()` to pick a
  // tier — without the app parking it in a module-level variable. It is
  // aimed at the window being drawn first (`useWindow`, backlog AR12), so
  // `editText`, `focus` and the rest answer for that window's tree and
  // not the main one's, and aimed back at main once every view has run.
  // A headless surface lays its frame out as the view is handed over, so a
  // `<Lazy>` whose decision the layout overturned is drawn again at once;
  // a window lays out on its own schedule, and its next turn redraws
  // (ADR 0069, decision 15).
  const lowersAtOnce = surface instanceof Ctx;
  let memos;
  let redrawing = false;
  function draw() {
    dirty = false;
    stamp?.(at() / 1000);
    // A view runs before the frame it is for, so a headless `Ctx` starts
    // that frame's record first: `frameCause()` and `owedBy()` read from
    // the view answer this frame, not the last (backlog RG81). A window
    // has none — its view is not one frame's.
    surface.beginFrameCause?.();
    const declared = windows ? windows(model) : undefined;
    // Only keys used by the complete, successfully submitted draw survive.
    // A failed builder or encoder cannot publish a partial cache. Restore
    // the caller's scope even if another app renders inside this view.
    const previous = memos;
    memos = undefined;
    let next;
    const outer = memoScope;
    try {
      for (const name of open()) {
        surface.useWindow?.(name);
        const scope = { previous: previous?.get(name) };
        memoScope = scope;
        const tree = view(model, name, surface);
        show(name === 'main' ? withWindows(tree, declared) : tree, name);
        if (scope.next) (next ??= new Map()).set(name, scope.next);
      }
      memos = next;
    } finally {
      memoScope = outer;
      surface.useWindow?.();
    }
    if (lowersAtOnce && !redrawing && surface.rerunOwed?.()) {
      redrawing = true;
      try {
        draw();
      } finally {
        redrawing = false;
      }
      return;
    }
    drainWarnings();
    flushEffects();
  }

  // `update` with the surface aimed at the window the event came from —
  // a `change` from a second window's editor has `setEditText` seed that
  // editor — and at main for a message with no event behind it (a tick,
  // an effect); aimed back at main after, whatever `update` did. While the
  // window is recorded (ADR 0058) the call is a `handler` span, as the
  // Rust runner times its app's; otherwise it costs one check.
  function updateFrom(msg, event) {
    surface.useWindow?.(event?.window ?? 0);
    const span = surface.perfMeasuring?.() ? surface.spanBegin('handler') : 0;
    try {
      return update(model, msg, event, surface);
    } finally {
      if (span) surface.spanEnd(span);
      surface.useWindow?.();
    }
  }

  // What `settled()` and `frame()` are waiting for (backlog F30). A driver
  // pumps from a timer the test cannot see into, so instead of guessing a
  // duration the test parks a waiter here and the pump answers it: `step()`
  // drains the list at the end of every turn, and a throw anywhere in the
  // pump rejects it. Empty unless something is awaiting.
  let waiters = [];

  // Nothing left to draw for: no transition, ghost or keyframe in flight,
  // and no effect the handler has not been handed. The second half matters
  // because an effect that dispatches is a model change the next turn owes
  // a frame to — a frame "settled" would otherwise promise had happened.
  function nothingOwed() {
    return !surface.animating() && pending.length === 0;
  }

  // The same with a keyframe cycle allowed (`quiet()`, backlog F64): the
  // core says what is owed by kind, and a cycle never ends.
  function nothingOwedButCycles() {
    const o = surface.owed();
    return !(o.transition || o.depart || o.requested || o.autoscroll || o.scroll) && pending.length === 0;
  }

  // The pump is over, drawn or not: every `frame` waiter is answered, a
  // `settled` one when it left nothing moving, a `quiet` one when it left
  // nothing but a cycle — or when its cap has passed, which resolves with
  // `animating()` still true, the way `runOut` returns `maxMs` headless
  // rather than throwing.
  function drainWaiters() {
    if (waiters.length === 0) return;
    let still = null;
    let quietNow = null;
    const t = at();
    const keep = [];
    for (const w of waiters) {
      if (w.frame) {
        w.resolve();
        continue;
      }
      const done = w.cycles ? (quietNow ??= nothingOwedButCycles()) : (still ??= nothingOwed());
      if (done || t - w.started >= w.maxMs) w.resolve(t - w.started);
      else keep.push(w);
    }
    waiters = keep;
  }

  // A pump that threw, or a window that closed, takes the waiters with it.
  function failWaiters(err) {
    const all = waiters;
    waiters = [];
    for (const w of all) w.reject(err);
  }

  // Both promises are answered from inside the driver's pump, so a loop that
  // holds its own clock has nobody to answer them — it moves time by hand,
  // and `runOut` is the same wait, synchronous. Refused rather than hung,
  // the way `advance` refuses a wall clock.
  function mustPump(name) {
    if (!clock) {
      throw new Error(
        `kui: ${name}() waits on the driver's pump; this loop moves its own clock — app.runOut() / app.advance(ms)`,
      );
    }
  }

  // An input call the surface does not take: a real window gets its input
  // from the OS, so it offers only some of them.
  function must(name) {
    const fn = surface[name];
    if (typeof fn !== 'function') {
      throw new Error(`kui: this loop's surface has no ${name}() to drive it with`);
    }
    return fn.bind(surface);
  }

  const app = {
    /** The surface this loop drives. */
    surface,
    /** The same object under the name headless tests reach for. */
    ctx: surface,
    /** Every warning the core raised while rendering, in order (each is
     *  also printed unless `warnings: false`). Assert on it, or on its
     *  emptiness. */
    warnings: [],
    get model() {
      return model;
    },
    dispatch(msg, event) {
      // A message the app hands the loop itself — `setup`'s, an effect
      // handler's — has no node behind it, and `update` is still handed an
      // envelope that says so, as a tick's does: one that reads
      // `event.event` to tell a click from a submit must not throw here.
      apply(updateFrom(msg, event ?? { origin: 0, window: 0, key: '', event: 'dispatch', payload: msg, instance: null, from: null }));
    },
    /** The end: the config's `teardown(model)`, once, with the model as it
     *  stands. `runWindowed` hands this to the window (`win.onTeardown`),
     *  which calls it from inside the pump that saw the window go — and on
     *  a Mac's ⌘Q that pump is the last thing the process runs, so this is
     *  where a session is saved (backlog RG1). Headless, a drive calls it
     *  itself to assert on what the app would have kept. A second call is
     *  nothing. */
    teardown() {
      if (tornDown) return;
      tornDown = true;
      memos = undefined;
      teardown?.(model);
    },
    /** What `update` (and `init`) returned besides the model since the
     *  last drain — every effect, whether or not a handler ran. Headless
     *  this is the assertion point; a window drains it every frame. */
    effects() {
      const out = unread;
      unread = [];
      return out;
    },
    render() {
      draw();
      return surface.stats();
    },
    /** One turn of the loop: whatever the surface queued, then the ticks the
     *  clock owes, then a frame if either changed the model. The windowed
     *  driver runs one after every `win.pump()`.
     *
     *  Returns whether the turn drew. */
    step() {
      return app[STEP]().drew;
    },
    /** `step`, saying what the turn was for as well: `drew`, whether a
     *  frame went out, and `used`, whether something other than the loop's
     *  own clock asked for it — an event the surface queued, or a model a
     *  `dispatch` outside the loop changed. A tick that returned a model
     *  draws and is not `used`: the windowed driver paces itself on `used`,
     *  so a stopped app drawing a clock digit once a second stays at its
     *  idle rate instead of paying the busy one for half of every second
     *  (backlog F57). */
    [STEP]() {
      let used = false;
      let drew = false;
      try {
        drainWarnings();
        // A window's `<Lazy>` whose decision its last layout overturned
        // owes the view again.
        if (!lowersAtOnce && surface.rerunOwed?.()) dirty = true;
        used = drainEvents() || dirty;
        drew = used;
        if (ticksTo(at(), false)) drew = true;
        if (dirty) drew = true;
        // A tick that returned effects and no model draws nothing, so the
        // step that owed them is what hands them on.
        if (drew) draw();
        else flushEffects();
      } catch (e) {
        failWaiters(e);
        throw e;
      }
      // The turn is over, so whatever was waiting for one has its answer.
      drainWaiters();
      return { drew, used };
    },
    /** Drain events -> update -> re-render until no events remain. */
    settle() {
      for (let round = 0; round < 8; round++) {
        if (!drainEvents()) return;
        draw();
      }
    },
    /** Moves the loop's own clock `ms` forward: every tick inside the span
     *  fires, the frame clock behind `transition` follows it, and the app
     *  re-renders. The test-driver counterpart of the window's timer — a
     *  window runs on the wall clock and ticks itself. */
    advance(ms) {
      if (clock) {
        throw new Error('kui: advance() moves the loop\'s own clock; this one runs on the wall clock');
      }
      now += ms;
      ticksTo(now, true);
      draw();
      app.settle();
    },
    /** Draws a frame, then advances the clock in frame steps until nothing
     *  is animating — the settled frame a capture or an end-state assertion
     *  wants, by name rather than by the loop both alpha.7 field reports
     *  wrote (backlog F22). Returns the milliseconds advanced; stops at
     *  `maxMs` with `animating()` still true if something never settles. */
    runOut(maxMs = 10_000, stepMs = 16) {
      draw();
      let elapsed = 0;
      while (surface.animating() && elapsed < maxMs) {
        app.advance(stepMs);
        elapsed += stepMs;
      }
      return elapsed;
    },
    /** The windowed `runOut`: resolves the first time a pump plus its step
     *  leaves nothing animating and nothing queued, with the wall-clock
     *  milliseconds it waited — and at `maxMs` with `animating()` still
     *  true, as `runOut` returns its cap. A promise rather than a loop
     *  because a window's clock is the wall's: `advance` cannot move it, so
     *  the driver's pump is the only thing that can say a frame happened
     *  (backlog F30). */
    settled(maxMs = 10_000) {
      mustPump('settled');
      must('animating');
      const started = at();
      return new Promise((resolve, reject) => {
        waiters.push({ frame: false, cycles: false, started, maxMs, resolve, reject });
      });
    },
    /** `settled` with a keyframe cycle allowed: the first pump that leaves
     *  nothing owed but a `repeat` cycle. The pomodoro's first window has a
     *  looping keyframe and could only ever wait on `frame()`; this is the
     *  wait that means "the transitions have run out" there (backlog F64).
     *  Its own name rather than an option, since a wait that ignores
     *  something should say so. */
    quiet(maxMs = 10_000) {
      mustPump('quiet');
      must('owed');
      const started = at();
      return new Promise((resolve, reject) => {
        waiters.push({ frame: false, cycles: true, started, maxMs, resolve, reject });
      });
    },
    /** How long the windowed driver may wait before the next pump, in ms —
     *  the loop answering for its own timing. `idleMs` is what it would
     *  like to wait; a tick due sooner shortens it, and `animating` cuts it
     *  to the frame cadence, since a gap past the next frame is a dropped
     *  frame. The driver passes `animating` in rather than letting this ask
     *  again: it has just read it to pace itself, and one turn should not
     *  decide two things from two answers. */
    [BUDGET](busyMs, idleMs, animating) {
      if (animating) return busyMs;
      const untilTick = nextTick - at();
      return Math.max(busyMs, Math.min(idleMs, untilTick));
    },
    /** One more pump, whether or not it drew. The cheap half of `settled`
     *  — what a test that only needs the loop to have turned was buying
     *  with a `setTimeout`. A waiter asks for no paint:
     *  `win.frameStats().framesTotal` moving is the paint. */
    frame() {
      mustPump('frame');
      return new Promise((resolve, reject) => {
        waiters.push({ frame: true, resolve, reject });
      });
    },
    /** The driver's door to those waiters; see `FAILED`. */
    [FAILED](err) {
      failWaiters(err);
    },
    /** Draws the model a `dispatch` outside the loop changed, if there is
     *  one, and says whether it did. The windowed driver calls this
     *  *before* `win.pump()`, so the frame a foreign `dispatch` is owed
     *  comes before any frame the runner paints on its own — a redraw
     *  the `update` asked for, the caret blink, a hover — since each of
     *  those re-lowers the tree the window already has, and what the
     *  `update` held for the next view (a `setEditText` seed, backlog
     *  F42) expires on that older tree. The event path already has this
     *  order: `update`, `view` and `setView` share one turn there. Not a
     *  synchronous draw inside `dispatch` itself, because an effect
     *  handler dispatches from inside `flushEffects`, which runs inside
     *  `draw()`. The waiters are `step`'s to answer, after the pump. */
    [OWED]() {
      if (!dirty) return false;
      try {
        draw();
      } catch (e) {
        failWaiters(e);
        throw e;
      }
      return true;
    },
    click(x, y, clicks = 1) {
      const mouse = must('mouse');
      must('cursor')(x, y);
      mouse(true, clicks);
      mouse(false, clicks);
      app.settle();
    },
    rightClick(x, y) {
      const mouse = must('mouse');
      must('cursor')(x, y);
      mouse(true, 1, 'secondary');
      mouse(false, 1, 'secondary');
      app.settle();
    },
    type(text) {
      must('text')(text);
      app.settle();
    },
    key(name, mods) {
      must('key')(name, mods);
      app.settle();
    },
    /** A whole key going down, the way a window sends it: the raw press to
     *  an `onKey` sink, and then what the core is asked to do with that key
     *  — Escape dismisses a modal, Tab walks the focus ring, an arrow
     *  nudges a focused slider, Space presses a focused control, a
     *  printable character reaches the focused editor. This is the one a
     *  test that means "the user pressed this key" wants; `key` and
     *  `ctx.keyDown` are its two halves. */
    press(code, mods, repeat, physical) {
      must('press')(code, mods, repeat, physical);
      app.settle();
    },
    /** The same key coming up, spelled the way `press` spells it. One
     *  channel: the editing keys act on the way down, so this is the
     *  release a sink that declared `keyUp` hears. */
    release(code, mods, physical) {
      must('release')(code, mods, physical);
      app.settle();
    },
    /** What assistive technology sees of the last render. */
    accessTree() {
      return surface.accessTree();
    },
    /** Drive the app the way a screen reader would: `access(key, 'click')`
     *  activates a node, `access(key, 'setValue', text)` types into an
     *  editor; the events that follow go through `update`. */
    access(key, action, value) {
      surface.access(key, action, value);
      app.settle();
    },
  };

  // Resources before the model: `setup` registers fonts and images so `init`
  // can name their ids. `init` is handed the surface too, so a first model
  // can be built against the real size — the window's, or headless the one
  // `transport` frames at — and the fonts just registered rather than
  // against constants corrected on a `resize` that, for the first frame,
  // never comes.
  opts.setup?.(surface, app);
  // `init` may return `withEffects` too: the effect an app starts with — a
  // file to open, a request to send — has nowhere else to go.
  apply(typeof init === 'function' ? init(surface) : init);
  return app;
}

/**
 * Opens a real kui window (winit + wgpu) and runs the loop against it.
 * The winit event loop is pumped from the main thread between libuv turns,
 * so Node stays fully responsive while the window is open.
 *
 * Resolves with the final model when the main window closes. One event
 * loop per process (winit event loops are not recreatable everywhere); any
 * number of windows on it — `windows: (model) => [...]` declares them, and
 * `view(model, window, win)` is called once per open window, with `win`
 * aimed at that window (`useWindow`): `win.editText`, `win.focus` and
 * every other per-window door answer for the tree being drawn. `update`
 * gets it aimed at the window the event came from, and main for a tick
 * or an effect; `win.useWindow(name)` re-aims it from anywhere.
 *
 * **What the loop costs when nothing is happening.** A pump is not free and
 * costs the same empty as full: on macOS it runs a whole `NSApp` iteration
 * and posts a synthetic event through the window server to break out of it
 * again, about 1.2 ms of CPU. The rate is therefore the whole bill, and it
 * is linear — at a pump every 8 ms an idle window costs 8-15% of a core,
 * at 16 ms half that, at 100 ms a tenth. So the gap between pumps grows
 * while nothing happens: `pumpMs` (8) while the app is being used, doubling
 * once it has been quiet for `quietMs` (500), up to `idlePumpMs` (32).
 * Anything the *user* does — an event, a transition, a `dispatch` from
 * outside the loop, and any OS event the app itself never sees — puts it
 * back to `pumpMs` on the spot. A tick is not that: the loop's own clock
 * firing says nothing about whether anyone is there, and the frame a tick
 * draws needs no faster pumping, since the next tick is a deadline the
 * pump already sleeps to. So a stopped app that draws a clock digit once a
 * second idles at `idlePumpMs` between digits, where it used to spend the
 * first `quietMs` after every digit back at `pumpMs` — half of every second
 * at the busy rate, for a change that should have cost sixty times less
 * (backlog F57, the pomodoro's mid tier: 4.5% of a core against 2.2%).
 *
 * `idlePumpMs` is the whole trade and it was measured both ways, clicking a
 * real window with posted `CGEvent`s. A driver that never backs off answers
 * a click in 34 ms; at 32 ms it answers in ~55 ms, and an idle window costs
 * ~3% of a core instead of ~9%. Raising it is linear in both directions.
 * The delay is only ever paid by the *first* event after half a second of
 * complete silence — the second is already back at `pumpMs`.
 *
 * The gap is only ever the *ceiling*. `win.nextDeadlineMs()` is the runner
 * saying when it next needs pumping — the caret blink, a transition's next
 * frame, the audio poll, a window's first-frame retry — and the driver
 * sleeps to that instead whenever it is sooner, so a deadline the shell
 * worked out precisely is not then missed by a whole interval. What it
 * cannot say is whether an OS event is waiting, which is why there is a
 * ceiling at all.
 *
 * The cost of the backoff is that an OS event arriving into a *deep* idle
 * waits for the next pump, up to that gap. In practice a pointer moves
 * before it clicks and the first move has already reset it, so what pays
 * is the first event after a window has been left alone — raise
 * `idlePumpMs` to spend less and feel that more.
 *
 * What the driver deliberately does *not* do is park inside the pump.
 * `KuiWindow.pumpUntil` blocks until an OS event, which sounds strictly
 * better — the wake is the event itself, so there is no latency at all —
 * and it is wrong twice over. A blocked main thread is a blocked libuv:
 * 200 sequential `await readFile` went from 6 ms to 4 s behind a 50 ms
 * park. And it does not even save CPU, because winit stops a parked pump
 * on the first wake of any kind: a 200 ms park runs 101 ms, and a 32 ms
 * period costs 4.59% of a core parked against 1.80% polled. Parking buys
 * latency and nothing else; a driver that owns its whole process and does
 * no async I/O can spend that way, but this one cannot assume either.
 */
export function runWindowed(config, opts = {}) {
  // `surface` is the slot a test fills with a stand-in window — anything
  // that answers what a surface does plus `pump`, `animating` and
  // `nextDeadlineMs` — to run this driver, pump order and all, without a
  // display; the mirror of `createApp`'s.
  const win = opts.surface ?? new KuiWindow(opts.title ?? 'kui', windowOptions(opts));
  const app = createLoop(config, opts, win, opts.clock ?? Date.now);
  // The window calls this from inside the pump that saw it go — the close
  // button, `close()`, Quit from the menu or the dock — before that pump
  // returns; under ⌘Q on a Mac it never does, and nothing after this
  // function's promise runs, not even `process.on('exit')`. A stand-in
  // surface without the door is covered below, at the pump that returned
  // false.
  if (typeof win.onTeardown === 'function') win.onTeardown(() => app.teardown());
  const busyMs = opts.pumpMs ?? 8;
  const at = opts.clock ?? Date.now;
  const pace = pacer({ busyMs, idleMs: Math.max(opts.idlePumpMs ?? 32, busyMs), quietMs: opts.quietMs ?? 500 });
  app.render();
  return new Promise((resolve, reject) => {
    let pending;
    let wakeAt;
    const park = (delay) => {
      wakeAt = at() + delay;
      pending = setTimeout(pump, delay);
    };
    retimePump.set(win, (immediate) => {
      // During a pump the normal scheduling pass below reads fresh deadlines.
      if (pending === undefined) return;
      const due = immediate ? 0 : win.nextDeadlineMs();
      if (due === null || at() + due >= wakeAt) return;
      clearTimeout(pending);
      park(Math.max(1, due));
    });
    const pump = () => {
      pending = undefined;
      let alive;
      let worked;
      let animating;
      try {
        // A model a `dispatch` outside the loop changed — from `setup`, a
        // timer, a promise, an effect handler — is drawn first, so the
        // runner never paints a tree older than that `dispatch` (F42).
        worked = app[OWED]();
        alive = win.pump();
        // `step` draws if anything arrived; a transition draws without it.
        animating = win.animating();
        worked = app[STEP]().used || worked || animating;
        // A real driver drains every channel every frame, the app's
        // effects included: the handler had them at the frame, and what
        // `effects()` keeps is for a headless test.
        app.effects();
      } catch (e) {
        // `step` and the owed draw have already rejected what they were
        // holding; this is for a throw out of `win.pump()` itself.
        app[FAILED](e);
        reject(e);
        return;
      }
      if (!alive) {
        // The window already ran `teardown` from inside that pump (and a
        // throw out of it came out of `win.pump()` above, into the catch);
        // a surface without the door has it run here, once either way.
        try {
          app.teardown();
        } catch (e) {
          app[FAILED](e);
          reject(e);
          return;
        }
        // No further frames will be painted, so an awaited one is told
        // rather than left waiting for a pump that has stopped.
        app[FAILED](new Error('kui: the window closed while a frame was awaited'));
        resolve(app.model);
        return;
      }
      // When the runner next wants pumping. Zero means the pump saw an OS
      // window event and has its redraw to present — which is also the
      // only way this driver hears about OS input the *app* never sees: a
      // pointer crossing a window that declares no hover produces no app
      // event at all, and a driver pacing itself on app events alone reads
      // that as an idle window and goes on backing off while somebody is
      // reaching for a button. It measured 520 ms from click to update
      // before this counted as work, against 34 ms for a driver that never
      // backs off. A frame `step` drew for a tick does not read as zero:
      // only the pump's own events set that deadline (`saw_event`), and a
      // redraw is presented inside the pump that asked for it. The pumps
      // that set it are counted, `win.frameStats().wokenPumps` (F94), so a
      // test can tell a backoff the desktop reset from one the app did.
      const due = win.nextDeadlineMs();
      const gap = pace.after(worked || (due !== null && due <= 1), at());
      // The loop's own timing (ticks, anything animating) capped by the
      // backoff, and then the runner's deadline if it is sooner. Floored at
      // 1ms rather than `busyMs`: every deadline the shell reports is one it
      // set in the future and recomputes each pump, so there is no gap to
      // spin in — and rounding a 2 ms blink up to 8 would put the precision
      // back where it was.
      let wait = app[BUDGET](busyMs, gap, animating);
      if (due !== null) wait = Math.min(wait, Math.max(1, due));
      park(wait);
    };
    pump();
  }).finally(() => retimePump.delete(win));
}

/**
 * `runWindowed`'s backoff as a value: how long to wait before the next
 * pump, and since when there has been nothing to pump for. `after(used,
 * now)` is one turn's verdict — `used` when something other than the
 * loop's own clock happened — and answers the gap to sleep. Doubling
 * rather than jumping: the window that just went quiet is the one most
 * likely to be used again in a moment, and it keeps its cadence for the
 * first `quietMs` either way. A value so the pacing has a test of its own
 * (`runWindowed[PACE]`), where it used to be four variables in the pump.
 */
function pacer({ busyMs, idleMs, quietMs }) {
  let gap = busyMs;
  let quietSince = 0;
  return {
    get gap() {
      return gap;
    },
    after(used, now) {
      if (used) {
        gap = busyMs;
        quietSince = 0;
      } else if (!quietSince) {
        quietSince = now;
      } else if (now - quietSince >= quietMs) {
        gap = Math.min(gap * 2, idleMs);
      }
      return gap;
    },
  };
}
runWindowed[PACE] = pacer;

/**
 * The `KuiWindow` constructor's options, picked out of `runWindowed`'s —
 * which carry the loop's own (`title`, `pumpMs`, `setup`, ...) beside them.
 * For an app that opens its window itself and wants the same set; and the
 * one place an option can be lost between the two, which is why it is a
 * function a test can call rather than a destructure inside `runWindowed`.
 * `system` is the launcher's pin over `env.system` (backlog F47): the
 * runner writes the real reading before every frame, so a window has no
 * `setEnv`, and `{ system: { motion: 'reduced' } }` here is how a window
 * is opened as a user who asked for less motion would see it.
 */
export function windowOptions(opts = {}) {
  const { width, height, minWidth, minHeight, maxWidth, maxHeight, chrome, textAa, frameLatency, system, icon, appId, backdrop, titlebar, wheelAcceleration, maxWheelAcceleration, wheelFeel, edgeScrollFeel, extensions } = opts;
  return { width, height, minWidth, minHeight, maxWidth, maxHeight, chrome, textAa, frameLatency, system, icon, appId, backdrop, titlebar, wheelAcceleration, maxWheelAcceleration, wheelFeel, edgeScrollFeel, extensions };
}

/**
 * Headless app driver: the same loop over a headless `Ctx`.
 *
 * const app = createApp({ init, update, view }, { width, height });
 * app.render(); app.click(x, y); app.model
 *
 * `update(model, msg, event, ctx)` returns the next model (returning
 * undefined keeps the current one - useful when you mutate in place). A
 * `tick` runs here too: `app.advance(ms)` is the window's timer, by hand.
 */
export function createApp(config, opts = {}) {
  const surface = opts.surface ?? new Ctx();
  // The window's `extensions` option, for a headless app: loaded before
  // the first frame, in order, so origins match the window's.
  for (const e of opts.extensions ?? []) {
    const { path, namespace = '' } = typeof e === 'string' ? { path: e } : e;
    surface.addExtension(namespace, path);
  }
  return createLoop(config, opts, surface, opts.clock ?? null);
}

/**
 * Decodes `ctx.quads()` into JS objects (debugging/testing aid).
 * Layout mirrors KuiQuad in include/kui.h; coordinates are physical px.
 */
// -- Virtual lists ----------------------------------------------------------
// The core builds every child a view declares, so a ten-thousand-row list
// costs ten thousand rows of build and layout on every frame. A view that
// knows how tall the container is and how far it is scrolled can declare a
// screenful and two spacers instead — `ctx.scrollGeometry(key)` is that
// knowledge, and `widgets::uniform_list` is this same arithmetic in Rust.
//
// What Rust does not need and this does: a *reason to run again*. The wheel
// moves the core's retained offset and raises no event, and a window redraws
// by re-lowering the tree it was last handed — so a view that sliced by the
// geometry once would slice by it once and never again. The zero-height
// first child below has an `onLayout` whose rect changes whenever the
// content moves, and `createLoop` redraws on it *without* handing it to
// `update`: it is the widget's own bookkeeping, not a message the app wrote.

/** The field on that sentinel's `onLayout` message — a string key so it
 *  survives the wire as the plain data every payload is, and one nothing
 *  else would spell. */
const VIRTUAL_TAG = '@kui/virtual';

/** Whether an event is one of those sentinels rather than an app message:
 *  read off the envelope, since a payload is the app's message and says
 *  nothing of which event it came with (ADR 0047). */
function isVirtualLayout(ev) {
  const payload = ev.payload;
  return (
    ev.event === 'layout' &&
    payload !== null &&
    typeof payload === 'object' &&
    typeof payload[VIRTUAL_TAG] === 'string'
  );
}

const spacer = (h, key) => ({
  type: 'box',
  key,
  props: { width: 'grow', height: h },
  children: [],
});

/**
 * A vertically scrolling column of `rows` uniform rows that declares only
 * the visible ones, in JSX.
 *
 *   uniformList(ctx, { key: 'log', rows: lines.length, rowH: 28, bg: '#111' },
 *     (i) => <box width="grow" height="grow" onClick={{ kind: 'pick', row: i }}>
 *              <text>{lines[i]}</text>
 *            </box>)
 *
 * `ctx` is the surface `view(model, window, ctx)` is handed. `key` names the
 * container — the geometry is read back by that name, so it has to be one
 * (two lists on one name is the `ambiguous-key` warning). Every other prop
 * is the container's own; it is forced to `scrollY` with no `gap`, because
 * `rowH` is the whole stride and spacing belongs inside a row that pads
 * itself.
 *
 * `row(i)` returns row `i`'s *contents*. The widget owns the row's own node:
 * `rowH` tall and keyed by the row's data index (`index`), so a row keeps
 * its hover, focus, edit buffer and tweens as the built range slides over
 * it, and so a virtualised list and a full one agree on identity. A
 * clickable row puts its `onClick` on a `width="grow" height="grow"` child,
 * which is what the example above does.
 *
 * The geometry it slices by is the previous frame's, so the first frame —
 * before any layout has resolved the container — slices by the viewport
 * instead, and a resize is one frame late and covered by `overscan` (two
 * rows each side by default).
 *
 * To reach a row that is not built, scroll to it: `ctx.setScroll(key, 0, i *
 * rowH)` puts row `i` at the top. `ctx.reveal` of an unbuilt row finds
 * nothing, because nothing declared it.
 */
export function uniformList(ctx, opts, row) {
  const { key, rows, rowH, overscan = 2, rowProps, ...box } = opts ?? {};
  if (typeof key !== 'string' || key === '') {
    throw new Error('kui: uniformList needs a string `key` — its geometry is read back by that name');
  }
  if (typeof rowH !== 'number' || !(rowH > 0)) {
    throw new Error('kui: uniformList needs a positive `rowH` — one row\'s height is the whole stride');
  }
  // Said rather than coerced: `rows` misspelled draws an empty list, which
  // looks like a broken widget rather than a typo.
  if (typeof rows !== 'number' || !Number.isFinite(rows) || rows < 0) {
    throw new Error('kui: uniformList needs a `rows` count — how many rows the list has, built or not');
  }
  if (typeof row !== 'function') {
    throw new Error('kui: uniformList needs a row builder — uniformList(ctx, opts, (i) => node)');
  }
  const n = Math.floor(rows);
  // Null until a layout has resolved the container, which is the first
  // frame: a container is not taller than the window in the ordinary case,
  // so a screenful of the viewport is a safe over-build for one frame.
  const g = ctx.scrollGeometry(key);
  const vh = Math.max(0, g ? g.h : ctx.env().viewport.height);
  // Layout puts the flow's origin at `padT - offset`, so the visible band
  // starts there. Only the top padding shifts it; the shorthand family
  // falls back the same way `PadShorthand` does in the core.
  const padT = box.padT ?? box.padY ?? box.pad ?? 0;
  const top = (g ? g.offset.y : 0) - padT;
  // Both ends are clamped to the list, `first` included: the geometry is the
  // previous frame's, so a list that shrank under its own scroll offset
  // slices past its new end. Left unclamped that builds a lead spacer taller
  // than the whole list and no rows at all, and the oversized spacer keeps
  // the offset legal, so it unwinds one viewport a frame instead of landing
  // in one. `widgets::visible_rows` clamps the same way.
  const first = Math.min(n, Math.max(0, Math.floor(top / rowH) - overscan));
  const last = Math.max(first, Math.min(n, Math.ceil((top + vh) / rowH) + overscan));

  const children = [
    {
      type: 'box',
      key: 'kui:at',
      props: { width: 'grow', height: 0, onLayout: { [VIRTUAL_TAG]: key } },
      children: [],
    },
  ];
  // Keyed, not auto-keyed: an auto key *is* the sibling index, and the rows
  // already occupy that namespace at their data indices.
  if (first > 0) children.push(spacer(first * rowH, 'kui:lead'));
  for (let i = first; i < last; i++) {
    // A row's own node takes `rowProps(i)` — its click, stripe, hover —
    // with its `index` and `height` staying the list's (backlog DX22).
    const own = rowProps ? rowProps(i) : null;
    children.push({
      type: 'box',
      props: { width: 'grow', ...own, index: i, height: rowH },
      children: row(i),
    });
  }
  if (last < n) children.push(spacer((n - last) * rowH, 'kui:tail'));

  return {
    type: 'box',
    key,
    // `rowCount` is the whole list's size, built or not: what Select All
    // inside a `selectable` list spans (ADR 0017, tier 3).
    props: { ...box, scrollY: true, gap: 0, rowCount: n },
    children,
  };
}

/**
 * Scrolls the `uniformList` keyed `key` so row `i` shows, when it does not:
 * to the middle, so a jump lands with rows on both sides (backlog DX22,
 * Rust's `widgets::reveal_row`). Call it before the list is built, so the
 * frame that scrolls builds the rows it scrolled to; `ctx.reveal` finds
 * nothing for a row the list has not built. True when it scrolled; before
 * the list has laid out it scrolls nothing. Assumes the rows start at the
 * list's content top, as they do without top padding.
 */
export function revealRow(ctx, key, i, rowH) {
  const g = ctx.scrollGeometry(key);
  if (!g) return false;
  const y = i * rowH;
  // A row past the content, or no stride, scrolls nothing (backlog RG75).
  if (!(rowH > 0) || y + rowH > g.contentH + 0.5) return false;
  if (g.offset.y <= y && y + rowH <= g.offset.y + g.h) return false;
  ctx.setScroll(key, g.offset.x, Math.max(0, y + rowH / 2 - g.h / 2));
  return true;
}

/** How many whole rows of `rowH` the list keyed `key` shows as of the last
 *  layout — a page's stride; 0 before it has laid out. */
export function rowsInView(ctx, key, rowH) {
  const g = ctx.scrollGeometry(key);
  return g && rowH > 0 ? Math.max(0, Math.floor(g.h / rowH)) : 0;
}

/**
 * A divider between two panes that the pointer drags (backlog DX22, Rust's
 * `widgets::splitter`): `thickness` px across (4 unless said) and growing
 * along the rest of its parent, in the theme's border colour and its accent
 * while hovered or held, with the resize arrows, and `keepFocus`. `dir` is
 * the parent's: `'row'` (the default) for panes side by side, `'column'` for
 * panes stacked. The split is the handler's: the drag's `x` against its
 * `parent` rect is the new fraction.
 */
export function splitter(ctx, { key, dir = 'row', thickness = 4, onDrag } = {}) {
  const t = ctx.theme();
  const across = dir === 'row';
  return {
    type: 'box',
    key,
    props: {
      width: across ? thickness : 'grow',
      height: across ? 'grow' : thickness,
      cursor: across ? 'ewResize' : 'nsResize',
      bg: t.border,
      hoverBg: t.accent,
      pressedBg: t.accent,
      onDrag,
      keepFocus: true,
    },
    children: [],
  };
}

/** The padding a list's rows sit inside, from its container's props: the
 *  top shifts where the window starts, the two sides narrow what a row is
 *  measured at. The shorthands fall back as `PadShorthand` does in the
 *  core; a `'$token'` is not resolved here and counts as none. */
function listPadding(box) {
  const n = (v) => (typeof v === 'number' ? v : undefined);
  const all = n(box.pad);
  return {
    padT: n(box.padT) ?? n(box.padY) ?? all ?? 0,
    padX: (n(box.padL) ?? n(box.padX) ?? all ?? 0) + (n(box.padR) ?? n(box.padX) ?? all ?? 0),
  };
}

/**
 * A vertically scrolling column of rows of *different* heights that declares
 * only the visible ones — `uniformList` where no single stride describes the
 * list: a chat, a log whose lines wrap, cards with and without an image.
 *
 *   const heights = new RowHeights(messages.length, 40); // once, in the model
 *   list(ctx, { key: 'chat', heights },
 *     (i, width) => ctx.measureText(messages[i], style, width - 16).height + 12,
 *     (i) => <box pad={6}><text>{messages[i]}</text></box>)
 *
 * `heights` is the core's own `RowHeights`, which the app makes once and
 * keeps: a measured height per row where one is known, the mean of those
 * for every other row, and the prefix sums over both. `setLen` it when rows
 * are appended; `clear()` it when rows change under the same indices.
 *
 * `measure(i, width)` returns row `i`'s height at that content width, and is
 * called only for rows this frame builds that `heights` has no number for —
 * `ctx.measureText(content, style, width)` is layout's own answer for a
 * text row. What it returns is the height the row *gets*: the widget fixes
 * each row's node to it. `row(i)` returns row `i`'s contents, as
 * `uniformList`'s does, keyed by the row's data `index`.
 *
 * Measuring moves the estimate, and with it every row above the window, so
 * the widget puts the row the window starts in back where it was
 * (`ctx.shiftScroll`) — and mid-glide, on a container with a `transition`,
 * the row the glide is going to (RG18). That arithmetic is the core's,
 * `widgets::list`'s in Rust; this is the loop around the app's `measure`.
 *
 * `ctx.setScroll(key, 0, heights.offsetOf(i))` puts row `i` at the top.
 */
export function list(ctx, opts, measure, row) {
  const { key, heights, overscan = 2, ...box } = opts ?? {};
  if (typeof key !== 'string' || key === '') {
    throw new Error('kui: list needs a string `key` — its geometry is read back by that name');
  }
  if (!(heights instanceof RowHeights)) {
    throw new Error('kui: list needs `heights` — a `new RowHeights(rows, estimate)` the app keeps between views');
  }
  if (typeof measure !== 'function') {
    throw new Error('kui: list needs a measure function — list(ctx, opts, (i, width) => height, row)');
  }
  if (typeof row !== 'function') {
    throw new Error('kui: list needs a row builder — list(ctx, opts, measure, (i) => node)');
  }
  const env = ctx.env();
  const { padT, padX } = listPadding(box);
  const begun = heights.sliceBegin({
    geometry: ctx.scrollGeometry(key),
    scrollY: ctx.scrollOffset(key).y,
    viewportW: env.viewport.width,
    viewportH: env.viewport.height,
    padT,
    padX,
    overscan,
  });
  let pending = begun.rows;
  while (pending.length > 0) {
    pending = heights.sliceMeasured(pending.map((i) => measure(i, begun.width)));
  }
  const plan = heights.sliceFinish();
  if (plan.shift) ctx.shiftScroll(key, plan.shift.drawn, plan.shift.target);

  // The sentinel `uniformList` declares, for the same reason: the wheel
  // raises no event, and this is what re-runs `view` when the list moves.
  const children = [
    {
      type: 'box',
      key: 'kui:at',
      props: { width: 'grow', height: 0, onLayout: { [VIRTUAL_TAG]: key } },
      children: [],
    },
  ];
  if (plan.lead > 0) children.push(spacer(plan.lead, 'kui:lead'));
  for (let i = plan.first; i < plan.last; i++) {
    children.push({
      type: 'box',
      props: { index: i, width: 'grow', height: plan.heights[i - plan.first] },
      children: row(i),
    });
  }
  if (plan.tail > 0) children.push(spacer(plan.tail, 'kui:tail'));

  return {
    type: 'box',
    key,
    props: { ...box, scrollY: true, gap: 0, rowCount: heights.length },
    children,
  };
}

export function decodeQuads(buffer) {
  const stride = quadStride();
  const quads = [];
  for (let off = 0; off + stride <= buffer.byteLength; off += stride) {
    const f = new Float32Array(buffer.buffer, buffer.byteOffset + off, stride / 4);
    const u = new Uint32Array(buffer.buffer, buffer.byteOffset + off, stride / 4);
    quads.push({
      x: f[0], y: f[1], w: f[2], h: f[3],
      color: [f[4], f[5], f[6], f[7]],
      borderColor: [f[8], f[9], f[10], f[11]],
      // Corner radii clockwise from the top-left; `radius` is the top-left
      // one, which is the uniform value for boxes rounded with `radius`.
      radii: [f[12], f[13], f[14], f[15]],
      radius: f[12],
      borderW: f[16],
      // Shadow quads only: the blur radius, which is also how far the rect
      // is inflated past the shape being blurred.
      blur: f[17],
      kind: u[18],
      // Which entry of `decodeClips(ctx.clips())` clips this quad. An
      // index rather than the clip itself since ABI 11: a clip is 32 bytes
      // and a frame has a handful of them, so carrying one per quad was
      // paid by every quad of every frame. Entry 0 clips nothing.
      clip: u[19],
      uv: [u[20], u[21], u[22], u[23]],
      // Segment quads (kind 6) only: the endpoints `uv` carries as float
      // bits, x0, y0, x1, y1 in physical px; `borderW` is the stroke width.
      ends: u[18] === 6 ? [f[20], f[21], f[22], f[23]] : null,
    });
  }
  return quads;
}

/**
 * Decodes `ctx.clips()` into JS objects (debugging/testing aid).
 * Layout mirrors KuiClip in include/kui.h; coordinates are physical px.
 * A quad's `clip` indexes this list.
 */
export function decodeClips(buffer) {
  const stride = clipStride();
  const clips = [];
  for (let off = 0; off + stride <= buffer.byteLength; off += stride) {
    const f = new Float32Array(buffer.buffer, buffer.byteOffset + off, stride / 4);
    clips.push({
      rect: [f[0], f[1], f[2], f[3]],
      // Corner radii clockwise from the top-left: a clipping node with a
      // radius rounds what it clips. All zero = a plain rect clip.
      radii: [f[4], f[5], f[6], f[7]],
      // The turn every quad naming this entry is drawn through (ADR
      // 0043): angle in radians, scale, tx, ty — `[0, 1, 0, 0]`, the
      // identity, on a frame that turns nothing.
      transform: [f[8], f[9], f[10], f[11]],
      // The stretch before the turn (`scaleX` / `scaleY`, backlog C149):
      // sx, sy, shear — `[1, 1, 0]` on an entry that stretches nothing.
      stretch: [f[12], f[13], f[14]],
      // A second clip in the quad's own space, before the turn, and its
      // radii: from clipping nodes inside a turned subtree.
      inner: [f[15], f[16], f[17], f[18]],
      innerRadii: [f[19], f[20], f[21], f[22]],
    });
  }
  return clips;
}
