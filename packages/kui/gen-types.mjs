// Regenerates everything derived from the Rust side, between generated markers:
//   - jsx-runtime.d.ts   the TS prop types, from the prop schema
//                        (`kui_core::schema::PROPS`, via the addon's protocol())
//   - ../../docs/props.md the cross-binding reference (JSX / Lua / C names),
//                        with the env reading and the warning codes
//                        (`kui_core::diag::WARNINGS`)
//   - index.d.ts         the `WarningCode` union, from the same table, the
//                        `AccessRole` / `AccessAction` unions from the
//                        core's `Role::ALL` / `AccessAction::ALL`, and the
//                        addon's own surface, from the `#[napi]`
//                        attributes in crates/kui-node/src/lib.rs
//   - jsx-runtime.d.ts   also the `MenuItemRole` union, from `MenuRole::ALL`
// Run after changing either: npm run gen. CI fails on stale output.
import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

// The addon is built before it is loaded: the schema tables below come from
// the addon `native.cjs` resolves, and loading it first meant every run
// described the *previous* build - a schema row added in Rust reached
// docs/props.md one `npm run gen` late while index.d.ts's `#[napi]` half,
// read from the type defs the build writes, was current (found while
// building backlog C17).
const defsPath = process.env.KUI_NAPI_DEFS
  ? join(process.env.KUI_NAPI_DEFS, 'kui-node')
  : new URL('../../target/napi-type-defs/kui-node', import.meta.url);
let defsSrc;
try {
  defsSrc = readFileSync(defsPath, 'utf8');
} catch {
  // The file is written while the addon compiles, so a target dir that is
  // up to date has it already. If it went missing on its own, a plain
  // `cargo build` says "Fresh" and writes nothing; NAPI_FORCE_BUILD_KUI_NODE
  // is the env var napi-build declares `rerun-if-env-changed` on, so a value
  // that has never been seen before re-runs the build script and the macro.
  console.log('no napi type defs yet - rebuilding the addon to emit them');
  execFileSync('cargo', ['build', '-p', 'kui-node', '--release'], {
    cwd: fileURLToPath(new URL('../../', import.meta.url)),
    env: { ...process.env, NAPI_FORCE_BUILD_KUI_NODE: String(Date.now()) },
    stdio: 'inherit',
  });
  defsSrc = readFileSync(defsPath, 'utf8');
}

const native = createRequire(import.meta.url)('./native.cjs');
const {
  prop, elements, events, resources, warnings, env, theme, metrics, doors,
  accessRoles, accessActions, menuRoles, editKeys, mouseButtons,
} = native.protocol();

const TS_BY_KIND = {
  // A length token resolves to a number in the core, so every f32 row
  // takes one (ADR 0027).
  f32: 'LengthProp',
  color: 'ColorProp',
  flag: 'boolean',
  sizing: 'SizingProp',
  min: 'MinProp',
  max: 'MaxProp',
  msg: 'AppMsg',
  // A handler row is typed by the events it delivers (`handlerType`).
  str: 'string',
  resource: 'string',
  keyframes: 'KeyframeProp[]',
  enter: 'EnterProp',
  gradient: 'GradientProp',
  rules: 'WhenEntry[]',
};

// The field type each event's data rides under in the handler's message
// (ADR 0047, decision 10), by the `field` column of the core's `EVENTS`.
// `null` is an event with no data — Enter's `submit`, Escape's `cancel` —
// whose message arrives as declared (a map as it is, anything else under
// `tag`, `null` as `{}`), so its row takes any message.
// A field the table grows that is not here stops the run: a handler typed
// as "anything" because nobody wrote its type is the bug this prevents.
const WITH = {
  click: 'WithClick',
  drag: 'WithDrag',
  key: 'WithKey',
  text: 'WithText',
  preedit: 'WithPreedit',
  select: 'WithSelect',
  selectionrange: 'WithSelectionRange',
  contextmenu: 'WithContextMenu',
  menu: 'WithMenu',
  forceclick: 'WithForceClick',
  button: 'WithButton',
  scroll: 'WithScroll',
  focus: 'WithFocus',
  hover: 'WithHover',
  drop: 'WithDrop',
  files: 'WithFiles',
  layout: 'WithLayout',
  range: 'WithRange',
  typeahead: 'WithTypeahead',
  itemkey: 'WithItemKey',
  query: 'WithQuery',
  // On a box the row serves both roles it applies to; `<edit>` and
  // `<slider>` narrow it to their own (jsx-runtime.d.ts).
  change: ['WithEditChange', 'WithSliderChange'],
  submit: null,
  cancel: null,
  boundary: 'WithBoundary',
  sound: 'WithSound',
  capture: 'WithCapture',
  dismiss: 'WithDismiss',
  // A window's own events (ADR 0048): the root's `windowEvents` keys and a
  // `windows` entry's `onWindow`, typed in index.d.ts beside the rest.
  resize: 'WithResize',
  window: 'WithWindow',
  system: 'WithSystem',
  modifiers: 'WithModifiers',
  open: 'WithOpen',
};
// The `onKey` sink's four, under the name the ADR gives the union.
const KEY_SINK = ['WithKey', 'WithText', 'WithPreedit', 'WithSelect'];
for (const e of events) {
  if (e.field && !(e.field in WITH)) {
    throw new Error(`event \`${e.kind}\` rides under \`${e.field}\`, which has no With type - teach gen-types.mjs about it`);
  }
}
// A row's events: those whose `handler` column names it (the column may
// go on to say where else the event arrives — `modal; a popup's …`).
const handlerOf = (e) => /^[A-Za-z]+/.exec(e.handler)?.[0];
function handlerType(name) {
  const fields = events.filter((e) => e.field && handlerOf(e) === name).map((e) => e.field);
  if (!fields.length) throw new Error(`handler row \`${name}\` delivers no event in the core's EVENTS table`);
  const types = fields.map((f) => WITH[f]);
  if (types.every((t) => t === null)) return 'AppMsg | null';
  if (types.some((t) => t === null)) throw new Error(`handler row \`${name}\` delivers events with and without data`);
  const flat = [...new Set(types.flat())];
  const union = flat.length === KEY_SINK.length && KEY_SINK.every((t) => flat.includes(t)) ? 'WithKeySink' : flat.join(' | ');
  return `HandlerMsg<${union}> | null`;
}

function field([name, def]) {
  // A family is the stock three, any installed name (ADR 0037) or a family
  // token (ADR 0049); `string & {}` keeps the three offered by an editor
  // beside the open case.
  const ts =
    def.kind === 'enum'
      ? def.values.map((v) => `'${v}'`).join(' | ')
      : def.kind === 'family'
        ? `${def.values.map((v) => `'${v}'`).join(' | ')} | FamilyToken | (string & {})`
        : def.kind === 'handler'
          ? handlerType(name)
          : TS_BY_KIND[def.kind];
  return `  /** ${def.doc} */\n  ${name}?: ${ts};`;
}

const entries = Object.entries(prop).filter(([, d]) => d.kind !== 'custom');
const spec = entries.filter(([, d]) => d.target === 'spec');
const style = entries.filter(([, d]) => d.target === 'style');
const custom = Object.entries(prop).filter(([, d]) => d.kind === 'custom');

// ---------------------------------------------------------------- types --

const block = `// -- generated from the addon's prop schema; edit schema.rs, then \`npm run gen\` --
export interface GeneratedSpecProps {
${spec.map(field).join('\n')}
}

export interface GeneratedStyleProps {
${style.map(field).join('\n')}
}
// -- end generated --`;

// The built-in button reads only the rows it names (`BUTTON_ROWS_JSX`, the
// list the encoder admits and drops the rest with an `unknown-prop`), so
// `ButtonProps` has to be exactly those and not the whole schema. Written
// by hand it fell behind twice - `description` was a row the type rejected
// until alpha.9, `accent` until alpha.10, each found by an app whose tsc
// said no to what docs/props.md advertised (backlog F24, then F37) - so the
// heritage clause comes off the same list. A row added in schema.rs is a
// prop here, and the CI step that reruns this generator and diffs the file
// is what says so the third time.
//
// `key` is `Keyed`, which the interface extends already; every other row is
// a schema prop (`GeneratedSpecProps`) or one of a composite's JSX
// spellings (`CustomSpecProps`), and a row that is neither stops the run
// rather than emitting a `Pick` of a name TypeScript has never heard of.
const specNames = new Set(spec.map(([name]) => name));
const customNames = new Set(custom.flatMap(([, d]) => d.names));
const buttonRows = elements.find((e) => e.name === 'button')?.rows;
if (!buttonRows) throw new Error('the button element admits every row; ButtonProps expects a list');
const fromSpec = [];
const fromCustom = [];
for (const row of buttonRows) {
  if (row === 'key') continue;
  if (specNames.has(row)) fromSpec.push(row);
  else if (customNames.has(row)) fromCustom.push(row);
  else throw new Error(`button row \`${row}\` is in neither the prop schema nor the composites`);
}
const picked = (names) => names.map((n) => `'${n}'`).join(' | ');
const heritage = ['Keyed'];
if (fromSpec.length) heritage.push(`Pick<GeneratedSpecProps, ${picked(fromSpec)}>`);
if (fromCustom.length) heritage.push(`Pick<CustomSpecProps, ${picked(fromCustom)}>`);
const buttonBlock = `// -- generated from the addon's button rows; edit BUTTON_ROWS_JSX in schema.rs, then \`npm run gen\` --
  extends ${heritage.join(',\n    ')}
  // -- end generated --`;

// The event types the handler rows are typed with, imported from
// index.d.ts where they are written: every With type the table can name.
const withNames = [...new Set(Object.values(WITH).flat().filter(Boolean))];
const importBlock = `// -- generated from the core's event table; edit EVENTS in schema.rs, then \`npm run gen\` --
import type {
  HandlerMsg,
  WithKeySink,
${withNames.map((n) => `  ${n},`).join('\n')}
} from './index.js';
// -- end generated --`;

const path = new URL('./jsx-runtime.d.ts', import.meta.url);
const src = readFileSync(path, 'utf8');
const re = /\/\/ -- generated from the addon's prop schema[\s\S]*?\/\/ -- end generated --/;
if (!re.test(src)) throw new Error('generated-region markers not found in jsx-runtime.d.ts');
const buttonRe = /\/\/ -- generated from the addon's button rows[\s\S]*?\/\/ -- end generated --/;
if (!buttonRe.test(src)) throw new Error('button-row markers not found in jsx-runtime.d.ts');
const importRe = /\/\/ -- generated from the core's event table[\s\S]*?\/\/ -- end generated --/;
if (!importRe.test(src)) throw new Error('event-import markers not found in jsx-runtime.d.ts');
writeFileSync(path, src.replace(re, block).replace(buttonRe, buttonBlock).replace(importRe, importBlock));
console.log(
  `jsx-runtime.d.ts: ${spec.length} spec + ${style.length} style props generated,` +
    ` ButtonProps over ${buttonRows.length} button rows`,
);

// ----------------------------------------------------------------- docs --
// Every table below comes from the core (`PROPS`, `CUSTOM`, `ELEMENTS`,
// `EVENTS`, `RESOURCES`, `ENV_FIELDS`, `C_FIELDS` in schema.rs; `WARNINGS`
// in diag.rs) through protocol(); this file only lays them out.

const TYPE_DOC = {
  f32: 'number, or a `"$length"` token',
  color: 'color (`#hex` or `0xRRGGBBAA`), or a `"$color"` token',
  flag: 'boolean',
  sizing: 'sizing (`number` \\| `"fit"` \\| `"grow"` \\| `"N%"` \\| a size expression \\| `"$length"`)',
  min: 'minimum (`number` \\| `"fit"` \\| a size expression \\| `"$length"`)',
  max: 'maximum (`number` \\| a size expression \\| `"$length"`)',
  msg: 'message (any plain data)',
  handler: 'handler (the message its events arrive as, each event\'s data in the field named for it; `null` for the field alone)',
  str: 'string',
  resource: 'resource handle',
  keyframes: 'keyframe list (`[{ at?, dx?, dy?, width?, height?, bg?, radius?, opacity?, rotate?, scale?, scaleX?, scaleY? }, …]`)',
  enter: 'entrance (`{ dx?, dy?, width?, height?, bg?, radius?, opacity?, rotate?, scale?, scaleX?, scaleY? }`)',
  gradient: 'gradient (`{ to? \\| angle? \\| radial?, at?, stops: [color \\| [color, at], …] }`)',
  rules: 'entry list (`[{ width?: { below?, above?, band? }, window?, dark?, hovered?, …, …props }, …]`)',
};

const cell = (s) => String(s).replace(/\|/g, '\\|');
// A warning's doc is the const's doc comment, line breaks and all.
const oneLine = (s) => String(s).replace(/\s+/g, ' ').trim();
const typeOf = (def) =>
  def.kind === 'enum'
    ? def.values.map((v) => `\`${v}\``).join(' \\| ')
    : def.kind === 'family'
      ? `${def.values.map((v) => `\`${v}\``).join(' \\| ')} \\| a family name \\| a \`$family\` token`
      : TYPE_DOC[def.kind];
const tableOf = (header, rows) =>
  [`| ${header.join(' | ')} |`, `|${header.map(() => '---').join('|')}|`, ...rows.map((r) => `| ${r.map(cell).join(' | ')} |`)].join('\n');

// A binding's key path(s) for one env fact; none is a dash, and the row's
// description says where that binding carries it instead.
const keysCell = (keys) => (keys.length ? keys.map((k) => `\`${k}\``).join(' / ') : '—');
const propRow = ([name, def]) => [`\`${name}\``, `\`${def.lua}\``, def.c, def.odin, typeOf(def), def.doc];

// A metric's column: the number, or for a row that is the platform's the
// pair `windows / elsewhere` — `stock` and `compact` from the addon are the
// running platform's reading, and printing them would make this file say
// which OS generated it (backlog W13). Both columns take the pair, because
// the schema test pins that `compact()` leaves a platform row alone.
const metricCell = (r, value) => (r.platform ? `${r.platform.windows} / ${r.platform.elsewhere}` : `${value}`);

// A verb table cell: the binding's spelling in code font, the same thing
// in another form as prose, or — in italics, so the reasons read as what
// they are — why the binding has none.
const doorCell = (c) => ('is' in c ? `\`${c.is}\`` : 'as' in c ? c.as : `*none: ${c.no}*`);

const md = `# kui props, elements, events and warnings

*Generated by \`npm run gen\` in \`packages/kui\` from the tables in
\`crates/kui-core/src/schema.rs\` and \`crates/kui-core/src/diag.rs\` — edit
those, not this file.*

One prop schema serves every binding: JSX props are camelCase, Lua keys are
their snake_case, C uses the \`KuiSpec\` / \`KuiTextStyle\` field named
below, and Odin the \`Spec\` / \`Text_Style\` field of the snake_case name
(packages/odin, whose generator checks every Odin spelling in this file). Container props apply to \`<box>\` (and to \`<edit>\` / \`<image>\`
where they make sense); text props apply to \`<text>\` and \`<edit>\`.

## Container props

${tableOf(['JSX', 'Lua', 'C', 'Odin', 'type', 'description'], spec.map(propRow))}

## Text props

${tableOf(['JSX', 'Lua', 'C', 'Odin', 'type', 'description'], style.map(propRow))}

## Composite props (hand-written per binding)

${tableOf(['JSX', 'Lua', 'C', 'Odin', 'description'], custom.map(([, d]) => [d.jsx, d.lua, d.c, d.odin, d.doc]))}

## Elements

${tableOf(['JSX', 'Lua', 'C', 'Odin', 'notes'], elements.map((e) => [e.jsx, e.lua, e.c, e.odin, e.doc]))}

### Built-in controls and components

The core draws **built-in controls** such as buttons, checkboxes and
sliders directly. Rust exposes them through \`widgets::\`. Every binding
can use them without loading an extension
([ADR 0034](adr/0034-stock-controls-over-the-roles.md)).
A **component** is supplied by an extension and placed by name, such as
\`fs/panel\` ([ADR 0067](adr/0067-slots-fold-into-components.md)).

## Events

Events are plain data: \`{ origin, window, key, event, payload, instance }\`
from \`pollEvents()\` in Node, \`on_event(ev)\` in Lua, and
\`kui_poll_event\` in C. \`event\` is which event it was; \`origin\` is which
frontend drew the node (0 = the app, 1+ = an extension) and \`window\` is
which OS window it happened in — an extension draws into all of them, so
the two are not one field.

An event arrives as the message its handler declared
([ADR 0047](adr/0047-an-event-arrives-as-the-message-its-handler-declared.md)):
the payload is the handler's message as declared, with the event's data in
one field of it named for the event — \`onDrag={{kind: "pan"}}\` hears
\`{kind: "pan", drag: {phase, x, y, dx, dy, parent}}\`. A node that declares
no handler for an event hears none of it. Every payload is a
map: a \`null\` message arrives as the field alone (\`{}\` for an event with
no data), and one that is not a map — a string, a number, a boolean, a
list — is kept under \`tag\`, beside the field or alone: \`onClick: "save"\`
is heard as \`{tag: "save"}\`.

There are no root events
([ADR 0048](adr/0048-a-window-declares-the-messages-its-events-arrive-as.md)):
what has no node of its own is declared where the app declares the
window. A window's own events — its size, its keyboard, the OS's
settings, the installed fonts, the modifiers, the documents the OS opens
— arrive as the messages of the root's \`windowEvents\` group
(\`onResize\`, \`onFocus\`, \`onSystemSettingsChange\`, \`onFonts\`,
\`onModifiers\`, \`onOpen\`); a declared window's opening, closing and a
popup's dismissal as its \`windows\` entry's \`onWindow\` and
\`onDismiss\`; a choice from the application menu bar as the \`menuBar\`
element's \`onMenu\`. A key nobody declared is an event nobody hears.

${tableOf(['event', 'handler', 'field', 'payload', 'when'], events.map((e) => [e.kind, /^[A-Za-z.]+$/.test(e.handler) ? `\`${e.handler}\`` : e.handler, e.field ? `\`${e.field}\`` : '—', e.payload, e.doc]))}

## Resources

A Rust host chooses the font catalog when it creates the session.
\`Core::new()\` uses a portable fallback. \`Session::with_fonts\` takes
the host's font bytes. For installed fonts and path loading use
\`kui_native::system::new_core()\` or \`kui_native::system::new_session()\`.
The session shares its font catalog across windows. Each window has its
own glyph atlas and shaped-text cache.

${tableOf(['what', 'Node', 'Lua', 'C', 'Odin'], resources.map((r) => [r.what, r.node, r.lua, r.c, r.odin]))}

Handles are slotmap keys with a generation: a removed resource's handle is
rejected (an image draws nothing, a font shapes as sans) rather than
aliasing whatever took its slot.

## Warnings

A misconfiguration that fails silently — a grow weight with nothing to
split against, two nodes sharing a key, a button with no name — comes back
as data instead: \`{ code, key, message }\`, each distinct (code, node) pair
once. Node collects them on \`app.warnings\` (\`ctx.warnings()\` headless),
Rust drains \`Core::take_warnings\`, C drains \`kui_take_warnings\`, and the
Lua runner prints them. \`code\` is stable — match on it; the message is for
people. In Node the codes are the \`WarningCode\` union.

${tableOf(['code', 'meaning'], warnings.map((w) => [`\`${w.code}\``, oneLine(w.doc)]))}
## Env

The host facts a view reads: \`ui.env()\` in Rust, \`view(env)\` in Lua,
\`ctx.env()\` / \`win.env()\` in Node. C is the host, so it *writes* them
(\`kui_env_set\`, \`kui_env_set_system\`, \`kui_env_set_window\`,
\`kui_env_set_audio\`, \`kui_env_set_assistive\`) and has no
reading; its column names the argument, and so does Odin's, whose setters
are C's. A real window's runner refreshes every fact each frame;
headless, \`ctx.setEnv\` in Node and the C setters are the writers, and
the conformance corpus drives its two chrome scenes through them. The
\`from\` column says which Rust struct holds the fact, or that it is derived
or the frame's rather than \`Env\`'s. Two divergences are deliberate:
\`native_controls\` is the \`Rect\` the core holds in Node and a width and
height at the window origin in Lua and C (the shape C's two numbers can
express, and where the macOS traffic lights sit), and \`frame_budget_ms\` is
derived from \`refresh_hz\` but part of the reading everywhere, so no view
restates the 120 Hz fallback.

The \`system.*\` rows are what the *user* set, and every one of them can
also be unknown — which is the default, and what a driver reports for a
fact its platform gives it no way to ask. The Rust runner asks the OS for
all four on macOS and Windows (the appearance through winit, the accent,
motion and locale through AppKit / Win32) and re-asks when the app takes
focus back or the theme changes; on X11 and Wayland it answers the locale
from \`LANG\` and leaves the rest unknown. Every other driver owns its own
window, so it pushes what it knows through its env setter.
Unknown is a reading, not a missing value: the enums
spell it \`"unknown"\` and always have a key, the two values are \`null\` in
Node and an absent key in Lua, and C reads zero as it does everywhere
else. The core acts on two of them in one way — \`appearance\` and
\`accent\` derive the theme below, so the built-in controls follow the OS — and
on nothing else: a dark appearance repaints none of the app's own colours
and a reduced motion shortens nothing, because only the view knows which
of its colours is the background and which of its animations carries
meaning. The fifth row, \`system.assistive\`, is not a setting but a fact
of the same shape: whether an accessibility client has asked for the tree,
written by the runner's bridge rather than by a settings query, and the
one reading that changes what a view *says* rather than what it draws.

${tableOf(
  ['field', 'from', 'Node', 'Lua', 'C', 'Odin', 'description'],
  env.map((f) => [`\`${f.name}\``, f.from, keysCell(f.node), keysCell(f.lua), f.c, f.odin, f.doc]),
)}

## Theme

The colours a view paints with, as roles rather than values, derived from
the two \`system\` facts above: the appearance picks the base and the accent
recolours it ([ADR 0019](adr/0019-a-theme-derived-from-appearance-and-accent.md)).
Built-in controls, menus, scrollbars and the focus ring use the theme.
A text's explicit \`color\` wins over inherited \`textColor\`. With neither,
the text uses the theme's \`fg\`.

Read it as \`ui.theme()\` in Rust, \`env.theme\` in Lua, \`ctx.theme()\` /
\`win.theme()\` in Node and \`kui_theme\` in C — one \`0xRRGGBBAA\` number per
role under the name below, so a role goes straight into a \`bg\` or \`color\`
prop. Three sources, and the default follows the OS for both facts: pin an
accent of the app's own and keep the OS's light/dark
(\`Core::set_accent\`, \`ctx.setAccent\`, \`kui_theme_set_accent\`), or pin a
whole palette that follows nothing (\`Core::set_theme\`, \`ctx.setTheme\`,
\`kui_theme_set\`). A Lua script reads but does not set: it is a guest in
someone else's frame, and the palette is the host's.

An unknown appearance takes the **dark** base — not a guess about the
user, but exactly what kui painted before this table existed, which is
what makes following the OS safe as the default rather than an opt-in.
Beside the roles ride \`appearance\` (which base this came from) and
\`disabled_opacity\` / \`disabledOpacity\` (a multiplier, not a colour,
which any number prop takes as \`$disabledOpacity\`, ADR 0049).

${tableOf(
  ['role', 'Node', 'dark', 'light', 'description'],
  theme.map((r) => [`\`${r.name}\``, `\`${r.node}\``, `\`${r.dark}\``, `\`${r.light}\``, r.doc]),
)}

## Metrics

Metrics give built-in controls and your own controls the same sizes,
in logical pixels before the renderer applies the scale factor.
The default density uses the values in the **stock** column. Choose
**compact** for smaller text, shallower padding and sharper corners.
Both use the platform's titlebar height. Scale the lengths for a density
slider (\`Metrics::scaled\`, \`scale\` in \`setMetrics\`).

Read it as \`ui.metrics()\` in Rust, \`env.metrics\` in Lua, \`ctx.metrics()\` /
\`win.metrics()\` in Node and \`kui_metrics\` in C; set it with
\`Core::set_metrics\`, \`ctx.setMetrics\` and \`kui_metrics_set\` (a Lua
script reads but does not set, as with the theme). The conformance corpus
uses the default metrics, including 15 px text and 14 × 8 px padding
on the built-in button.

A value written \`32 / 34\` is the platform's own — Windows first, then
everywhere else — and \`compact\` leaves it alone.

${tableOf(
  ['metric', 'Node', 'stock', 'compact', 'description'],
  metrics.map((r) => [`\`${r.name}\``, `\`${r.node}\``, metricCell(r, r.stock), metricCell(r, r.compact), r.doc]),
)}

## Doors

The verbs — what an app or a host *calls* on its context, as against what
it declares in the tree above — one row per verb across the five bindings
(\`schema::DOORS\`, backlog B1a). A cell is the binding's spelling (a
\`kui_*\` function; a procedure of Odin's package \`kui\`; a method on
both of Node's classes, or on the one it is prefixed with; a function on
Lua's \`env\`), the same thing in another
form (a prop, a reading, a callback, a constructor option), or — in
italics — the reason the binding has none. The reasons are the point: the
bindings are not one surface. A Lua script is a guest in the host's frame
([ADR 0067](adr/0067-slots-fold-into-components.md)) that can register
images while the host drives, paces and reads back frames. Node's \`Ctx\` drives a headless core and its \`KuiWindow\` is
driven by the runner, so the driver's half is on \`Ctx\` alone; and a
Node host never paints, so the renderer's rows are C's. Odin's doors are
kui.h's, so its column follows C's: the same function without its
\`kui_\`, and no door where C has none.

Each binding's own test pins its column both ways: every spelling here is
a door there, and every door there is a row here — so a verb added to one
binding is a row with its other cells, or a red test. Odin's is pinned by
its generator (\`cargo xtask odin gen --check\`).

${tableOf(
  ['verb', 'C', 'Odin', 'Node', 'Lua', 'description'],
  doors.map((d) => [`\`${d.rust}\``, doorCell(d.c), doorCell(d.odin), doorCell(d.node), doorCell(d.lua), d.doc]),
)}
`;

writeFileSync(new URL('../../docs/props.md', import.meta.url), md);
console.log(
  `docs/props.md: ${spec.length + style.length} schema rows, ${custom.length} composites, ${elements.length} elements, ${events.length} events, ${warnings.length} warnings, ${env.length} env fields, ${theme.length} theme roles, ${metrics.length} metrics, ${doors.length} doors`,
);

// ------------------------------------------------------ the warning codes --
// The `code` a Warning carries, as a union the app can `switch` over. The
// doc on each arm is the Rust const's own doc comment, re-wrapped.

const wrapDoc = (doc, width = 74) => {
  const lines = [];
  let line = '';
  for (const word of oneLine(doc).split(' ')) {
    if (line && line.length + 1 + word.length > width) {
      lines.push(line);
      line = word;
    } else {
      line = line ? `${line} ${word}` : word;
    }
  }
  if (line) lines.push(line);
  return `  /** ${lines.join('\n   *  ')} */`;
};

const warningBlock = [
  "// -- generated from the core's warning codes; edit crates/kui-core/src/diag.rs, then `npm run gen` --",
  'export type WarningCode =',
  ...warnings.map((w) => `${wrapDoc(w.doc)}\n  | '${w.code}'`),
].join('\n') + ';\n// -- end generated --';

const indexPath = new URL('./index.d.ts', import.meta.url);
let indexSrc = readFileSync(indexPath, 'utf8');
const warningRe = /\/\/ -- generated from the core's warning codes[\s\S]*?\/\/ -- end generated --/;
if (!warningRe.test(indexSrc)) throw new Error('warning-code markers not found in index.d.ts');
indexSrc = indexSrc.replace(warningRe, warningBlock);
console.log(`index.d.ts: ${warnings.length} warning codes generated`);

// The name lists a reader or a request is spelled from. Hand-written, the
// role union missed `terminal` for a release: `Role::ALL` grew and nothing
// said the union had to. Each is one line per name, wrapped like a
// hand-written union would be.
const union = (names) => {
  const lines = [];
  let line = ' ';
  for (const n of names) {
    const piece = ` | '${n}'`;
    if (line.length + piece.length > 78) {
      lines.push(line);
      line = ' ';
    }
    line += piece;
  }
  lines.push(line);
  return lines.join('\n');
};
const accessBlock = [
  "// -- generated from the core's access lists; edit Role::ALL / AccessAction::ALL in crates/kui-core/src/access.rs, then `npm run gen` --",
  '/** Every role a node of the tree can report: the ones a view declares',
  ' *  (`role`), the ones the core derives (a `cells` grid is a `terminal`,',
  ' *  an editor a text input, a scrolling box a scroll view, the root the',
  ' *  window). */',
  `export type AccessRole =\n${union(accessRoles)};`,
  '',
  '/** What assistive technology can ask of a node (`access(key, action)`). */',
  `export type AccessAction =\n${union(accessActions)};`,
  '// -- end generated --',
].join('\n');
const accessRe = /\/\/ -- generated from the core's access lists[\s\S]*?\/\/ -- end generated --/;
if (!accessRe.test(indexSrc)) throw new Error('access-list markers not found in index.d.ts');
indexSrc = indexSrc.replace(accessRe, accessBlock);
console.log(`index.d.ts: ${accessRoles.length} access roles, ${accessActions.length} access actions generated`);

// The envelope's `event` (`UiEvent.event`), one name per row of the core's
// `EVENTS` table, so an event kind added in Rust is a name here.
const eventBlock = [
  "// -- generated from the core's event table; edit EVENTS in crates/kui-core/src/schema.rs, then `npm run gen` --",
  '/** Which event it was, as `UiEvent.event` spells it: every row of the',
  ' *  events table in docs/props.md. */',
  `export type EventName =\n${union(events.map((e) => e.kind))};`,
  '// -- end generated --',
].join('\n');
const eventRe = /\/\/ -- generated from the core's event table[\s\S]*?\/\/ -- end generated --/;
if (!eventRe.test(indexSrc)) throw new Error('event-table markers not found in index.d.ts');
indexSrc = indexSrc.replace(eventRe, eventBlock);
console.log(`index.d.ts: ${events.length} event names generated`);

const inputBlock = [
  "// -- generated from the core's input lists; edit EditKey::ALL / MouseButton::NAMED in crates/kui-core/src/input.rs, then `npm run gen` --",
  '/** The buttons `ctx.mouse` takes by name; anything else is a code. */',
  `export type MouseButtonName =
${union(mouseButtons)};`,
  '',
  '/** The editing keys `ctx.key` takes, the spelling the corpus steps use. */',
  `export type EditKeyName =
${union(editKeys)};`,
  '// -- end generated --',
].join('\n');
const inputRe = /\/\/ -- generated from the core's input lists[\s\S]*?\/\/ -- end generated --/;
if (!inputRe.test(indexSrc)) throw new Error('input-list markers not found in index.d.ts');
indexSrc = indexSrc.replace(inputRe, inputBlock);
console.log(`index.d.ts: ${editKeys.length} edit keys, ${mouseButtons.length} mouse buttons generated`);

// The palette and the metrics as TypeScript, one property per row of the
// tables the readings are generated from (backlog AR44): `ctx.theme()`,
// `setTheme`'s overrides and `ctx.metrics()` were hand-written mirrors that
// a role added to `THEME_ROLES` left behind until someone noticed. The
// non-role fields around them (`appearance`, `disabledOpacity`) stay
// hand-written, outside the markers.
const docLines = (doc) => {
  // The table's one-line doc, wrapped as a `/** */` at the interface's
  // indent, for the hover a TypeScript editor shows.
  const words = doc.split(' ');
  const lines = [];
  let line = '';
  for (const w of words) {
    if (line && line.length + 1 + w.length > 72) {
      lines.push(line);
      line = w;
    } else {
      line = line ? `${line} ${w}` : w;
    }
  }
  if (line) lines.push(line);
  return lines.length === 1
    ? [`  /** ${lines[0]} */`]
    : [`  /** ${lines[0]}`, ...lines.slice(1, -1).map((l) => `   *  ${l}`), `   *  ${lines[lines.length - 1]} */`];
};
const roleLines = (rows, sig) => rows.flatMap((r) => [...docLines(r.doc), `  ${sig(r)}`]);
const themeBlock = [
  "  // -- generated from the core's theme roles; edit THEME_ROLES in crates/kui-core/src/schema.rs, then `npm run gen` --",
  ...roleLines(theme, (r) => `${r.node}: number;`),
  '  // -- end generated --',
].join('\n');
const themeRe = /  \/\/ -- generated from the core's theme roles;[\s\S]*?  \/\/ -- end generated --/;
if (!themeRe.test(indexSrc)) throw new Error('theme-role markers not found in index.d.ts');
indexSrc = indexSrc.replace(themeRe, themeBlock);
const overridesBlock = [
  "  // -- generated from the core's theme roles (overrides); edit THEME_ROLES in crates/kui-core/src/schema.rs, then `npm run gen` --",
  ...theme.map((r) => `  ${r.node}?: number | string;`),
  '  // -- end generated --',
].join('\n');
const overridesRe = /  \/\/ -- generated from the core's theme roles \(overrides\);[\s\S]*?  \/\/ -- end generated --/;
if (!overridesRe.test(indexSrc)) throw new Error('theme-override markers not found in index.d.ts');
indexSrc = indexSrc.replace(overridesRe, overridesBlock);
const metricsBlock = [
  "  // -- generated from the core's metric roles; edit METRIC_ROLES in crates/kui-core/src/schema.rs, then `npm run gen` --",
  ...roleLines(metrics, (r) => `${r.node}: number;`),
  '  // -- end generated --',
].join('\n');
const metricsRe = /  \/\/ -- generated from the core's metric roles;[\s\S]*?  \/\/ -- end generated --/;
if (!metricsRe.test(indexSrc)) throw new Error('metric-role markers not found in index.d.ts');
indexSrc = indexSrc.replace(metricsRe, metricsBlock);
console.log(`index.d.ts: ${theme.length} theme roles (twice), ${metrics.length} metric roles generated`);

const menuBlock = [
  "// -- generated from the core's menu roles; edit MenuRole::ALL in crates/kui-core/src/menu.rs, then `npm run gen` --",
  '/** What a menu row is: the app\'s own (`custom`), a divider, or one of',
  ' *  the standard rows the core performs itself. The same spelling a',
  ' *  `menu` message reports back. */',
  `export type MenuItemRole =\n${union(menuRoles)};`,
  '// -- end generated --',
].join('\n');
{
  const jsxPath = new URL('./jsx-runtime.d.ts', import.meta.url);
  const jsxSrc = readFileSync(jsxPath, 'utf8');
  const menuRe = /\/\/ -- generated from the core's menu roles[\s\S]*?\/\/ -- end generated --/;
  if (!menuRe.test(jsxSrc)) throw new Error('menu-role markers not found in jsx-runtime.d.ts');
  writeFileSync(jsxPath, jsxSrc.replace(menuRe, menuBlock));
  console.log(`jsx-runtime.d.ts: ${menuRoles.length} menu roles generated`);
}

// ------------------------------------------------------- the addon surface --
// napi-rs derives a TypeScript signature for every `#[napi]` item from the
// Rust one and writes them out; crates/kui-node's build.rs points it at
// target/napi-type-defs or a private directory for cargo xtask gen. That
// file is the authority for the generated region of index.d.ts: `Ctx` and
// `KuiWindow` are 39 shared methods each, generated in Rust by one
// `core_methods!` list, and this keeps the copy a JS user actually reads from
// being a third hand-written one. Where the derived type is too loose — every
// `Json` parameter and return — the Rust side names the real one with
// `#[napi(ts_args_type = ...)]` / `ts_return_type`, so the rich types below
// (`AccessTree`, `UiEvent<A>[]`, `PlayOptions`, ...) survive.
//
// This file only lays the defs out. It refuses a kind it has never seen
// rather than dropping it silently, which is the whole point of the exercise.
// It refuses an entry it has seen already too: napi appends to the file, so
// two builds of the addon writing it at once leave the surface in it twice,
// and d5c2d000 checked in an index.d.ts declaring `Ctx` and `KuiWindow` twice
// each. An item is one entry per name; a class may have several `impl`
// blocks, so an `impl` repeats only when its whole line does.

// Method lines arrive with one leading space and JSDoc lines with none, so
// that `/**`, ` * …` and ` */` land aligned under a two-space indent. A blank
// JSDoc line comes through as ` * `, which would check in trailing space.
const indent = (def) =>
  def
    .split('\n')
    .map((line) => ('  ' + (line.startsWith(' *') ? line : line.replace(/^ /, ''))).replace(/\s+$/, ''))
    .join('\n');

const classes = new Map();
const parts = [];
let members = 0;
const seen = new Set();
for (const line of defsSrc.trim().split('\n')) {
  const item = JSON.parse(line);
  const key = item.kind === 'impl' ? line : `${item.kind} ${item.name}`;
  if (seen.has(key)) {
    throw new Error(
      `the napi type defs list ${item.kind} ${item.name} twice - two builds of kui-node wrote ` +
        `target/napi-type-defs/kui-node at once; delete it and run \`npm run gen\` again, which rebuilds it`,
    );
  }
  seen.add(key);
  if (item.kind === 'fn') {
    parts.push({ text: `${item.js_doc}export declare ${item.def}` });
    members += 1;
  } else if (item.kind === 'struct') {
    const cls = { name: item.name, doc: item.js_doc, body: item.def ? [item.def] : [] };
    classes.set(item.name, cls);
    parts.push({ cls });
  } else if (item.kind === 'interface') {
    // A `#[napi(object)]`: plain data handed back, a field a line.
    parts.push({ text: `${item.js_doc}export interface ${item.name} {\n${indent(item.def)}\n}` });
    members += 1;
  } else if (item.kind === 'impl') {
    const cls = classes.get(item.name);
    if (!cls) throw new Error(`impl for an unknown class: ${item.name}`);
    cls.body.push(item.def);
  } else {
    throw new Error(`unhandled napi type-def kind ${item.kind} (${item.name}) - teach gen-types.mjs about it`);
  }
}

const nativeBlock = [
  "// -- generated from the addon's `#[napi]` surface; edit crates/kui-node/src/lib.rs, then `npm run gen` --",
  ...parts.map((p) => {
    if (!p.cls) return p.text;
    let body = p.cls.body.join('\n');
    // drawing() lends the recorder only inside the callback. The native
    // classes that start or seal the recording stay private to index.js.
    if (p.cls.name === 'Recorder') {
      const api = body.split('\n').filter(line => !/^\s*(constructor|finish|cancel)\(/.test(line));
      return `export interface Recorder {\n${indent(api.join('\n'))}\n}`;
    }
    if (p.cls.name === 'Drawing') return 'export interface Drawing { readonly [drawingBrand]: true }';
    if (p.cls.name === 'SpriteBuffer' || p.cls.name === 'VertexShader') {
      body = ' private readonly _brand: never;\n' + body;
    }
    members += (body.match(/^ [A-Za-z]/gm) ?? []).length;
    return `${p.cls.doc}export declare class ${p.cls.name} {\n${indent(body)}\n}`;
  }),
  '// -- end generated --',
].join('\n\n');

const nativeRe = /\/\/ -- generated from the addon's `#\[napi\]` surface[\s\S]*?\/\/ -- end generated --/;
if (!nativeRe.test(indexSrc)) throw new Error('generated-region markers not found in index.d.ts');
writeFileSync(indexPath, indexSrc.replace(nativeRe, nativeBlock));
console.log(`index.d.ts: ${classes.size} classes, ${members} members generated from the #[napi] surface`);
