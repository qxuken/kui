// Three common canvas workloads. The shell, labels and controls stay in JSX.
// npm run canvas   or   node dist/apps/canvas.mjs --headless
import { drawing, SpriteBuffer, VertexShader, encodeImage } from '@qxuken/kui';
import type { Drawing, DragMsg, HoverMsg, ResizeMsg, KuiWindow } from '@qxuken/kui';
import { writeFileSync } from 'node:fs';
import { run } from '../devtools.js';

const tabs = ['Candles', 'Particles', 'Sketch'] as const;
type Point = { x: number; y: number };
type Model = { over: boolean; tab: number; strokes: Drawing[]; path: Point[] };
type Msg =
  | HoverMsg<{ kind: 'trackPlot' }>
  | ResizeMsg<{ kind: 'resize' }>
  | { kind: 'samplePointer' }
  | { kind: 'scene'; tab: number }
  | { kind: 'undoStroke' }
  | DragMsg<{ kind: 'ink' }>;
const ink = '#f5f7ff',
  faint = '#9bacc5',
  mint = '#69f0c6',
  paper = '#101829';
const { sin, cos, floor, abs, min, max } = Math;

// A static candlestick chart plus volume. Only the cursor overlay changes.
const price = (i: number) => 102 + i * 0.045 + 2 * sin(i * 0.13) + cos(i * 0.31) + sin(i * 1.67) * 0.67;
const bars = Array.from({ length: 112 }, (_, i) => ({
  open: price(i),
  close: price(i + 1),
  spread: 0.25 + 0.65 * abs(sin(i * 8)),
  volume: 0.18 + 0.65 * abs(sin(i * 3.71) * cos(i * 0.16)) + 0.15 * sin(i * 1.78),
}));
function candles(w: number, h: number) {
  const dx = w / bars.length;
  const y = (n: number) => h * (0.06 + (0.67 * (111 - n)) / 13);
  return drawing((p) => {
    for (let i = 1; i < 8; i++) p.segment((i * w) / 8, 0, (i * w) / 8, h, 1, 0x223046ff);
    for (let i = 1; i < 6; i++) p.segment(0, (i * h) / 6, w, (i * h) / 6, 1, 0x223046ff);
    bars.forEach(({ open, close, spread, volume }, i) => {
      const x = dx * (i + 0.5),
        a = min(open, close),
        b = max(open, close);
      const color = close > open ? 0x69f0c6ff : 0xff887fff;
      p.segment(x, y(a - spread), x, y(b + spread), 1, color);
      p.rect(x - 0.34 * dx, y(b), 0.68 * dx, max(1, y(a) - y(b)), color, 1);
      p.rect(x - 0.34 * dx, h * (1 - 0.19 * volume), 0.68 * dx, h * 0.19 * volume, color - 128, 1);
    });
  });
}

// One procedurally drawn, antialiased dot sheet. The vertex shader wraps
// the streams and bends them around the pointer. No per-frame JS point loop.
function particles(win: KuiWindow) {
  const pixels = Buffer.alloc(24 * 8 * 4);
  [0x69f0c6, 0xb59cff, 0x68bcff].forEach((rgb, i) => {
    for (let y = 0; y < 8; y++)
      for (let x = 0; x < 8; x++) {
        const alpha = floor(204 * min(1, max(0, 4 - Math.hypot(x - 3.5, y - 3.5))));
        pixels.writeUInt32BE(rgb * 256 + alpha, 4 * (24 * y + 8 * i + x));
      }
  });
  const sheet = win.addImage(24, 8, pixels);
  const points = new Float32Array(20000 * 3);
  for (let i = 0; i < 20000; i++) {
    points[i * 3] = i % 3;
    points[i * 3 + 1] = (i * 0.754877666) % 1;
    points[i * 3 + 2] = (i * 0.569840296) % 1;
  }
  const buffer = new SpriteBuffer(
    new Float32Array([0, 0, 8, 8, 3, 3, 8, 0, 8, 8, 2, 2, 16, 0, 8, 8, 1.5, 1.5]),
    points,
  );
  const shader = new VertexShader(`
    fn vertex(v: SpriteVertex, p: array<vec4<f32>,4>) -> SpriteVertex {
      var o = v;
      let t = v.time * 0.45;
      let seed = v.position.y;
      let band = floor(seed * 9.0);
      let x = fract(v.position.x + t*(0.08+0.008*band));
      let wave = 0.11 * sin(x*6.0+t+band*0.44) + 0.04*cos(x*12.0-t*2.0);
      let y = 0.15 + 0.085*band + 0.048*fract(seed*9.0) + wave;
      let at = vec2<f32>(x,y)*v.canvas;
      let delta = at - p[0].xy;
      o.position = at + delta * (13000.0 / (dot(delta,delta)+1800.0));
      return o;
    }`);
  return (x: number, y: number) => drawing((p) => p.buffer(sheet, buffer, shader, [x, y]));
}

// Freeze each completed stroke as a layer. Undo removes just that layer.
function stroke(path: Point[], index: number) {
  return drawing((p) => {
    const color = [0x69f0c6ff, 0xb59cffff, 0xffb976ff][index % 3];
    for (let i = 1; i < path.length; i++) {
      const a = path[i - 1],
        b = path[i];
      p.segment(a.x, a.y, b.x, b.y, 5, color);
    }
  });
}

let cached: { w: number; h: number; chart: Drawing; grid: Drawing } | undefined;
let flow: ReturnType<typeof particles> | undefined;
function view(m: Model, win: KuiWindow) {
  const size = win.size(),
    w = max(1, size.width - 64),
    h = max(1, size.height - 156);
  if (!cached || w !== cached.w || h !== cached.h) {
    cached = {
      w,
      h,
      chart: candles(w, h),
      grid: drawing((p) => {
        for (let x = 16; x < w; x += 24) for (let y = 16; y < h; y += 24) p.rect(x, y, 2, 2, 0x394963ff, 1);
      }),
    };
  }
  const pointer = m.over && m.tab !== 2 ? win.pointerIn('plot') : null;
  let layers: Drawing[], caption: string, detail: string;
  if (m.tab === 0) {
    const i = min(bars.length - 1, max(0, floor(((pointer?.x ?? w * 0.75) * bars.length) / w)));
    const x = (w * (i + 0.5)) / bars.length;
    layers = [
      cached.chart,
      drawing((p) => {
        p.rect(x - w / bars.length / 2, 0, w / bars.length, h, 0xffffff13);
        p.segment(x, 0, x, h, 1, 0xffffff88);
      }),
    ];
    caption = 'Move across the simulated series to inspect a candle';
    detail = '#' + (i + 1) + '    OPEN  ' + bars[i].open.toFixed(2) + '    CLOSE  ' + bars[i].close.toFixed(2);
  } else if (m.tab === 1) {
    flow ??= particles(win);
    layers = [flow(pointer?.x ?? w * 0.5, pointer?.y ?? h * 0.5)];
    caption = 'Move the pointer to bend the streams';
    detail = '20,000 DOTS    /    1 BUFFER';
  } else {
    layers = [cached.grid, ...m.strokes];
    if (m.path.length) layers.push(stroke(m.path, m.strokes.length));
    caption = 'Drag to draw a stroke';
    detail = m.strokes.length + ' STROKES';
  }
  return (
    <box width="grow" height="grow" dir="column" bg="#080e1b" padX={32}>
      <box dir="row" width="grow" height={88} crossAlign="center" gap={6}>
        <box width={12} height={12} radius={6} bg={mint} />
        <text size={20} bold color={ink}>
          Canvas lab
        </text>
        <box width="grow" />
        {tabs.map((label, i) => (
          <box
            key={label}
            radius={8}
            padX={14}
            padY={9}
            bg={m.tab === i ? '#243653' : '#080e1b'}
            hoverBg="#2c3c58"
            onClick={{ kind: 'scene', tab: i }}
          >
            <text size={14} color={m.tab === i ? ink : faint}>
              {label}
            </text>
          </box>
        ))}
      </box>
      <box width={w} height={h} radius={14} clip bg={paper}>
        <canvas
          key="plot"
          width={w}
          height={h}
          layers={layers}
          onHover={{ kind: 'trackPlot' }}
          hoverable
          animate={m.tab === 1}
          label={tabs[m.tab]}
          onDrag={m.tab === 2 ? { kind: 'ink' } : undefined}
        />
      </box>
      <box dir="row" height={68} width="grow" crossAlign="center" gap={16}>
        <text size={14} color={faint}>
          {caption}
        </text>
        <box width="grow" />
        <text size={13} family="mono" color={mint}>
          {detail}
        </text>
        {m.tab === 2 && (
          <box padX={14} padY={8} radius={8} bg="#243653" onClick={{ kind: 'undoStroke' }}>
            <text color={ink}>Undo</text>
          </box>
        )}
      </box>
    </box>
  );
}

await run<Model, Msg>({
  name: 'canvas',
  dock: 'off',
  window: { width: 960, height: 600, minWidth: 680, minHeight: 420 },
  init: { tab: 0, over: false, strokes: [], path: [] },
  // Native redraws advance v.time without calling JS. Keep the test clock
  // near zero for f32 precision. JS only needs ticks to sample the pointer.
  startTime: 0,
  windowEvents: () => ({ onResize: { kind: 'resize' } }),
  tick: { every: (m) => (m.over && m.tab !== 2 ? 16 : 0), msg: { kind: 'samplePointer' } },
  view,
  update(m, msg) {
    if (msg.kind === 'trackPlot') return { ...m, over: msg.hover.phase === 'enter' };
    if (msg.kind === 'samplePointer' || msg.kind === 'resize') return m;
    if (msg.kind === 'scene') return { ...m, tab: msg.tab, path: [] };
    if (msg.kind === 'undoStroke') return { ...m, strokes: m.strokes.slice(0, -1) };
    const { phase, parent, x, y } = msg.drag;
    const path = phase === 'start' ? [] : m.path.slice();
    path.push({ x: x - parent.x, y: y - parent.y });
    if (phase === 'end') return { ...m, path: [], strokes: [...m.strokes, stroke(path, m.strokes.length)] };
    return { ...m, path };
  },
  headless(app) {
    const save = (name: string) => {
      if (!process.env.KUI_SHOTS) return;
      const { width, height, rgba } = app.ctx.capture();
      writeFileSync(process.env.KUI_SHOTS + '/' + name + '.png', encodeImage('png', width, height, rgba));
    };
    app.render();
    save('candles');
    app.dispatch({ kind: 'scene', tab: 1 });
    app.render();
    save('particles');
    if (process.env.KUI_SHOTS || process.env.KUI_REQUIRE_GPU) {
      const before = app.ctx.capture();
      let visible = 0;
      for (let y = 100; y < 500; y++)
        for (let x = 40; x < 920; x++) {
          if (before.rgba[(y * before.width + x) * 4 + 1] > 100) visible++;
        }
      if (visible < 5000) throw new Error('particle field is missing');
      app.advance(100);
      app.render();
      if (before.rgba.equals(app.ctx.capture().rgba)) throw new Error('particles did not move');
    }
    app.dispatch({ kind: 'scene', tab: 2 });
    app.render();
    app.ctx.cursor(120, 180);
    app.ctx.mouse(true, 1);
    app.settle();
    for (let i = 0; i < 44; i++) {
      app.ctx.cursor(135 + 15 * i, 290 + 80 * sin(i * 0.28));
      app.settle();
    }
    app.ctx.mouse(false, 1);
    app.settle();
    save('sketch');
    if (app.model.strokes.length !== 1) throw new Error('expected a stroke');
    app.dispatch({ kind: 'undoStroke' });
    app.render();
    return !app.model.strokes.length && !app.ctx.warnings().length;
  },
});
