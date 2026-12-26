// The shipped `.d.ts`, exercised: a typed drive that uses the app-facing
// types the type checker would otherwise never see used — `App`, `Ctx`,
// the message union, the event helpers (`KeyMsg`, `EditChangeMsg`,
// `SliderChangeMsg`, `ResizeMsg`, `HandlerMsg`, `Arrived`), the window's
// own declarations (`WindowEvents`, `WindowDecl`), `UiEvent`,
// `decodeQuads`. `npm run typecheck` is what runs it as
// types; `--headless` runs it as code and exits non-zero on a wrong answer,
// since a stale assumption typechecks fine (the `autofocus` one from
// 0.1.0-alpha.5 did). A tool, not an example: nothing here is a subject.
//
//   node dist/tools/types.mjs --headless
import { createApp, decodeQuads, defineTokens, revealRow, roles, rowsInView, splitter, uniformList, Ctx } from '@qxuken/kui';
import type {
  App, Arrived, ColorToken, DragMsg, EditChangeMsg, HandlerMsg, KeyMsg, ResizeMsg, SliderChangeMsg, Theme, UiEvent, WindowDecl,
  WindowEvents, WithDrag, WithResize,
} from '@qxuken/kui';
import { Button, Segmented } from '@qxuken/kui/kit';

// Tokens (ADR 0027): the names typed at the declaration. `T.peach` is the
// literal `'$peach'` branded as a colour, `T.sideW` a length; a colour
// token in a length slot is a type error, a name that was never declared
// is a property that does not exist. A derived token (ADR 0028) is a
// colour like any other to the type: its recipe is a chain of `[verb, …]`
// tuples, and the verb's arity is the tuple's.
const TOKENS = {
  colors: {
    peach: '#ffcc99',
    ink: { light: '#111111', dark: '#eeeeee' },
    peachHover: { from: 'peach', ops: [['lift', 0.3]] },
    peachWash: { from: 'peachHover', ops: [['alpha', 0.5], ['mix', 'ink', 0.1]] },
    peachInk: { from: 'peach', ops: ['readable', 'ink', 4.5] },
    accent2: { from: 'accent' },
  },
  lengths: { sideW: 132, gap: 6 },
  families: { code: ['JetBrains Mono', 'mono'], display: 'serif' },
} as const;
const T = defineTokens(TOKENS);
const peach: '$peach' = T.peach;
const hover: '$peachHover' = T.peachHover;
const sideW: '$sideW' = T.sideW;
// A chosen colour's shade is the app's map, typed over the declared names.
const HOVER = new Map<ColorToken, ColorToken>([[T.peach, T.peachHover]]);
const lit = <box bg={T.peach} hoverBg={HOVER.get(T.peach)} />;
// @ts-expect-error — nothing declared `peech`
const typo = T.peech;
// @ts-expect-error — a colour token is not a length
const wrongKind = <box width={T.peach} />;
// @ts-expect-error — a role is a colour or a length, never both
const wrongRole = <box width={roles.surface} />;
// ADR 0049: the theme's number fits any number prop, a family token any
// `family`, on a text or a span.
const dimmed = <box opacity={roles.disabledOpacity} />;
const code: '$code' = T.code;
const coded = <text family={T.code}>x<span family={T.display}>y</span></text>;
// @ts-expect-error — a family token is no length (a colour slot takes any
// string, so there it is `unknown-token` at encode time instead)
const wrongFamily = <box width={T.display} />;
// @ts-expect-error — `lift` takes one number, not a colour
const wrongArity = defineTokens({ colors: { x: { from: 'peach', ops: [['lift', 'ink', 0.3]] } } });
// @ts-expect-error — `glow` is no verb
const wrongVerb = defineTokens({ colors: { x: { from: 'peach', ops: [['glow', 0.3]] } } });
// @ts-expect-error — a text is content plus a style: `live` (and `role`, `label`, `onClick`) goes on the box around it (AR13)
const liveText = <text live="polite">saved</text>;
// The two element forms Lua and C had and JSX did not (backlog B1): the
// stock field, and a tooltip the view gates itself.
const field = <input label="search" initial="" />;
const hint = <box hoverable>{true && <tooltip value="a hint" />}<tooltip><text>legend</text></tooltip></box>;
// @ts-expect-error — `<input>` is the stock field: its text and its three messages, nothing else
const styledField = <input label="search" radius={4} />;
// Its text declared every frame, and the messages it reports in.
const valued = <input label="query" value="kui" onChange={{ kind: 'note' }} onSubmit={{ kind: 'reset' }} onCancel={null} />;
// ADR 0047: a handler takes only a registered message that carries its
// event's field, declared without it — `pan` is registered as a
// `DragMsg`, `reset` as a plain message.
const panned = <box onDrag={{ kind: 'pan' }} />;
// @ts-expect-error — `reset` carries no `drag`, so it is no drag's message
const wrongHandler = <box onDrag={{ kind: 'reset' }} />;
// @ts-expect-error — an editor's `onChange` is not a slider's
const wrongChange = <edit key="e" onChange={{ kind: 'tally' }} />;
// The prop type, named: what an `onDrag` takes, as an app can spell it.
const pan: HandlerMsg<WithDrag> = { kind: 'pan' };
// The three spellings of one arriving message mean the same thing.
interface PanIn extends WithDrag { kind: 'pan' }
const arrived: DragMsg<{ kind: 'pan' }> = { kind: 'pan', drag: { phase: 'end', x: 0, y: 0, dx: 0, dy: 0, parent: { x: 0, y: 0, w: 0, h: 0 } } };
const same: PanIn = arrived;
void valued; void panned; void wrongHandler; void wrongChange; void pan; void same;
// ADR 0047, decision 3: every node payload is a map. A bare message is
// declared bare and heard under `tag`, even from a click, which has no
// data — `Arrived<M>` is what `update` and `UiEvent.payload` are typed as.
const saveBtn = <box onClick="save" label="Save" />;
const savedIn: UiEvent<'save'>['payload'] = { tag: 'save' };
// @ts-expect-error — a bare-string click no longer arrives bare
const savedBare: UiEvent<'save'>['payload'] = 'save';
// A map is left as it is, so an all-map union is its own `Arrived`.
const resetIn: Arrived<'save' | { kind: 'reset' }> = { kind: 'reset' };
// @ts-expect-error — an `update` that reads `'save'` bare is not the loop's
const bareUpdate = () => createApp<number, 'save'>({ init: 0, update: (n: number, msg: 'save') => (msg === 'save' ? n + 1 : n), view: () => <box /> });
// A bare message with an event's field is registered as it arrives,
// `DragMsg<{ tag: 'nudge' }>`, and the handler takes it back bare
// (`Declared<M>`) or spelled out.
const nudged = <box onDrag="nudge" />;
const nudgedMap = <box onDrag={{ tag: 'nudge' }} />;
const nudge: HandlerMsg<WithDrag> = 'nudge';
// @ts-expect-error — `save` carries no `drag`
const wrongBare = <box onDrag="save" />;
void saveBtn; void savedIn; void savedBare; void resetIn; void bareUpdate; void nudged; void nudgedMap; void nudge; void wrongBare;
// ADR 0048: the window's own events are declared where the window is, and
// each key takes a registered message carrying its event's field: the
// root's `windowEvents`, a `windows` entry's `onWindow` / `onDismiss`, and
// `<menuBar onMenu>`. `onFonts` has no data, so it takes any message.
const windowEvents: WindowEvents = { onResize: { kind: 'resize' }, onFonts: { kind: 'reset' }, onModifiers: null };
const rooted = <box windowEvents={windowEvents} />;
// @ts-expect-error — `reset` carries no `resize`
const wrongResize: WindowEvents = { onResize: { kind: 'reset' } };
// @ts-expect-error — `onResise` is no key of the group
const typoKey: WindowEvents = { onResise: { kind: 'resize' } };
const resizeIn: HandlerMsg<WithResize> = { kind: 'resize' };
const entry: WindowDecl = { name: 'palette', onWindow: null, onDismiss: null };
// @ts-expect-error — `reset` carries no `window`
const wrongEntry: WindowDecl = { name: 'palette', onWindow: { kind: 'reset' } };
const bar = <menuBar menu={[{ label: 'File', items: [{ label: 'New' }] }]} onMenu={{ kind: 'language' }} />;
// @ts-expect-error — `reset` carries no `menu`
const wrongBar = <menuBar menu={[]} onMenu={{ kind: 'reset' }} />;
void rooted; void wrongResize; void typoKey; void resizeIn; void entry; void wrongEntry; void bar; void wrongBar;
void peach; void hover; void sideW; void lit; void typo; void wrongKind; void wrongRole; void wrongArity; void wrongVerb; void liveText;
// A scrolling terminal stamps where its screen sits, so a selection keeps
// its ends across a scroll (ADR 0017).
const term = <cells rows={1} cols={2} cells={new Uint32Array(8)} originLine={900} selectable />;
void field; void hint; void styledField; void term;
// Kit's handler props are typed as the core's are (backlog F208, from the
// kui-node-template field report): `onPress` takes a registered message
// that arrives with `press`, declared without it, where it took anything.
const run = <Button label="Run" onPress={{ kind: 'run' }} />;
// @ts-expect-error — `typo` is no registered message
const typoPress = <Button label="Run" onPress={{ kind: 'typo' }} />;
// @ts-expect-error — `reset` carries no `press`
const wrongPress = <Button label="Run" onPress={{ kind: 'reset' }} />;
const seg = <Segmented options={[]} value="a" onChange={{ kind: 'seg' }} />;
// @ts-expect-error — `run` carries no `change`
const wrongSeg = <Segmented options={[]} value="a" onChange={{ kind: 'run' }} />;
void run; void typoPress; void wrongPress; void seg; void wrongSeg;

type Model = { count: number; note: string };
// The editor's text and the slider's proposal arrive as the messages the
// two declared, with the event's data in their `change` field.
type CounterMsg =
  | { kind: 'add'; by: number }
  | { kind: 'reset' }
  | EditChangeMsg<{ kind: 'note' }>
  | SliderChangeMsg<{ kind: 'tally' }>;
type Msg = CounterMsg;

const init: Model = { count: 0, note: '' };

function update(model: Model, msg: Msg, ev: UiEvent<Msg>): Model | undefined {
  switch (msg.kind) {
    case 'add':
      return { ...model, count: model.count + msg.by };
    case 'reset':
      return { ...model, count: 0 };
    case 'note':
      // The whole text after the change, declared back as the editor's
      // `value` — the envelope says which event it was.
      return ev.event === 'change' ? { ...model, note: msg.change.text } : undefined;
    case 'tally':
      // A screen reader (or a key) moved the slider: its proposal is the
      // value to declare back as `valueNow`.
      return { ...model, count: msg.change.value };
  }
}

function Counter({ count, t }: { count: number; t: Theme }) {
  return (
    <box dir="row" gap={12} crossAlign="center">
      <button onClick={{ kind: 'add', by: 1 }} accent>+1</button>
      <button onClick={{ kind: 'add', by: -1 }}>-1</button>
      <button onClick={{ kind: 'reset' }} description="Back to zero">reset</button>
      <text size={20} color={t.fg}>{`count = ${count}`}</text>
      {/* The count as a slider, for assistive technology: the range it
          declares is the range the value is held to, or the core warns
          (`slider-value-out-of-range`). A nudge is proposed in its
          `onChange` message. */}
      <box key="tally" role="slider" label="count" valueNow={count} valueMin={-10} valueMax={10} valueStep={1}
           onChange={{ kind: 'tally' }} width={100} height={8} bg={t.sunken} radius={4} />
    </box>
  );
}

const view = (model: Model) => {
  const t = app.ctx.theme();
  return (
    <box pad={24} gap={T.gap} bg={t.bg} width="grow" height="grow">
      <box key="tokened" width={T.sideW} height={T.gap} bg={T.peach} padL={T.gap}
           borderW={T.gap} borderColor={T.ink} radius={roles.radius} />
      <text size={T.gap} color={roles.muted}>tokens</text>
      <text size={24} color={t.fg}><span bold color={t.accent}>kui</span> × Node × JSX</text>
      <Counter count={model.count} t={t} />
      <edit key="note" label="note" value={model.note} onChange={{ kind: 'note' }} size={16} width={280} padX={10} padY={6}
            bg={t.sunken} color={t.fg} radius={4} autofocus />
      <text size={14} color={t.muted}>{`note: ${model.note || '(empty)'}`}</text>
    </box>
  );
};

const app: App<Model, Msg> = createApp({ init, update, view }, { width: 640, height: 480 });
app.ctx.setTokens(TOKENS);

if (!process.argv.includes('--headless')) {
  console.log('types: a typecheck fixture; run with --headless to execute it');
  process.exit(0);
}

app.ctx.setInspect(true);
const stats = app.render();
console.log(`frame: ${stats.quadCount} quads @ ${stats.viewportW}x${stats.viewportH}`);
const tokened = app.ctx.nodes().find((n) => n.label === 'tokened');
// Canvas is a first-class inspection kind.
app.ctx.nodes().filter((n) => n.kind === 'canvas');
const resolved = app.ctx.tokens();

// Buttons are the radius-6 solid quads, in row order: +1, -1, reset.
const buttons = decodeQuads(app.ctx.quads())
  .filter((q) => q.kind === 0 && q.radius === 6)
  .sort((a, b) => a.x - b.x);
const center = (q: { x: number; y: number; w: number; h: number }) =>
  [q.x + q.w / 2, q.y + q.h / 2] as const;

app.click(...center(buttons[0])); // +1
app.click(...center(buttons[0])); // +1
app.click(...center(buttons[1])); // -1

// The editor is declared `autofocus`, but that only takes the keyboard
// while nothing else holds it (ADR 0002) — the three clicks above left
// focus on a button. So move it there by name.
app.ctx.focus('note');
app.type('hello from node');
app.key('backspace', { word: true });
app.type('jsx');
// reset, pressed by the name a reader hears: `keyNamed`'s own doc
// example, typechecked and run (backlog F209).
app.access(app.ctx.keyNamed('reset')!, 'click');
app.access('tally', 'decrement');

// The window resizing (ADR 0048): the root's `onResize` message, run on a
// bare context, whose frames choose their own size.
const sized = new Ctx();
const sizedTree = () => <box windowEvents={{ onResize: { kind: 'resize' } }} />;
sized.frame(320, 240, 1, sizedTree());
sized.frame(500, 400, 1, sizedTree());
const resized = sized.pollEvents<ResizeMsg<{ kind: 'resize' }>>().map((e) => e.payload);

// A fresh context: images and a key sink with a tag, both halves of a key.
const modal = new Ctx();
const pixels = Buffer.alloc(8 * 8 * 4);
for (let i = 0; i < 8 * 8; i++) pixels.writeUInt32BE(0xff8800ff, i * 4);
const img = modal.addImage(8, 8, pixels);
modal.frame(240, 240, 1, (
  <box pad={12} gap={8} keyFocus onKey={{ tool: 'brush' }} keyUp>
    <image src={img} width={32} radius={4} label="swatch" />
    <text><span bold>bold</span> and <span italic color={modal.theme().danger}>red italic</span></text>
  </box>
));
const imageQuads = decodeQuads(modal.quads()).filter((q) => q.kind === 3).length;
modal.keyDown('x', { ctrl: true });
modal.keyUp('x', { ctrl: true });
const kevs = modal.pollEvents<KeyMsg<{ tool: string }>>().filter((e) => e.event === 'key');
const p = kevs[0]?.payload;
const up = kevs[1]?.payload;

// DX22: a list's row props, the row reveal and the divider.
const lists = new Ctx();
const listTree = () => (
  <box dir="row" width={300} height={100}>
    {uniformList(
      lists,
      { key: 'l', rows: 50, rowH: 20, width: 200, height: 100, rowProps: (i) => ({ onClick: { kind: 'select', row: i } }) },
      (i) => <text>row {i}</text>,
    )}
    {splitter(lists, { key: 'bar', onDrag: { kind: 'pan' } })}
  </box>
);
lists.frame(300, 100, 1, listTree());
lists.frame(300, 100, 1, listTree());
const revealed = revealRow(lists, 'l', 40, 20);
const page = rowsInView(lists, 'l', 20);

// A bare-string click, run: `update` reads it under `tag` (ADR 0047).
const saves = createApp<{ saved: number }, 'save'>(
  {
    init: { saved: 0 },
    update: (m, msg) =>
      typeof msg === 'object' && 'tag' in msg && msg.tag === 'save' ? { saved: m.saved + 1 } : undefined,
    view: () => <box width={100} height={40} onClick="save" label="Save" />,
  },
  { width: 100, height: 40 },
);
saves.render();
saves.click(50, 20);

const checks: [boolean, string][] = [
  [revealed && page === 5, 'revealRow scrolls to a row the list has not built; rowsInView is a page'],
  [saves.model.saved === 1 && saves.warnings.length === 0, 'a bare-string click arrives as {tag}'],
  [resized.length === 1 && resized[0].kind === 'resize' && resized[0].resize.width === 500, "a resize arrives as the root's onResize message, its size in `resize`"],
  [app.model.count === -1, 'clicks by quad, a reset, and a decrement proposed in the slider\'s own message'],
  [app.model.note === 'hello from jsx' && app.ctx.editText('note') === 'hello from jsx', 'typing, and a word-wise backspace, the model and the editor one text'],
  [imageQuads === 1, 'an image is one image quad'],
  [p?.key.code === 'x' && p?.key.ctrl === true && p?.tool === 'brush', 'a key sink hears the chord in its own message'],
  [p?.key.phase === 'down' && up?.key.phase === 'up' && up?.key.text === null, 'both halves of the key, with keyUp'],
  [tokened?.rect.w === 132 && tokened?.bg === 0xffcc99ff && tokened?.borderWidth === 6, 'a $name resolves in a length and a colour slot'],
  [tokened?.borderColor === 0xeeeeeeff && resolved.colors.ink === 0xeeeeeeff, 'a themed token takes the dark half on the dark base'],
  [tokened?.radius[0] === app.ctx.metrics().radius, '$radius is the metric'],
  [app.ctx.warnings().every((w) => w.code !== 'unknown-token' && w.code !== 'reserved-token'), 'no token warned'],
];
let ok = true;
for (const [cond, what] of checks) {
  console.log(`  ${cond ? 'ok  ' : 'FAIL'} ${what}`);
  ok &&= cond;
}
console.log(ok ? 'types: headless drive OK' : 'types: FAILED');
process.exit(ok ? 0 : 1);
