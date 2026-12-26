// CPU cost of a noninteractive 120-column, seven-phase history strip.
// Check the pixels first. No GPU calls in the measured frame construction.
import { Ctx, drawing } from '@qxuken/kui';
import { strict as assert } from 'node:assert';

const palette = [0x4598f6ff, 0x67ebc2ff, 0xc697edff, 0x94a8baff, 0xffa356ff, 0xfc7575ff, 0xffcb66ff];
const columns = 120,
  stride = 6,
  width = columns * stride,
  height = 160;
const values = Array.from({ length: columns }, (_, i) => palette.map((_, j) => 4 + ((i * 17 + j * 23) % 16)));
const box = (props, children) => ({ type: 'box', props, children });
const nodes = box(
  { width, height, dir: 'row' },
  values.map((v) =>
    box(
      { width: stride, height, dir: 'column', mainAlign: 'end' },
      v.map((h, j) => box({ width: stride, height: h, bg: palette[j] }, [])),
    ),
  ),
);
function draw() {
  return drawing((p) => {
    values.forEach((v, i) => {
      let y = height;
      for (let j = v.length - 1; j >= 0; j--) {
        y -= v[j];
        p.rect(i * stride, y, stride, v[j], palette[j]);
      }
    });
  });
}
const layer = draw();
const canvas = (d) => ({ type: 'canvas', props: { width, height, layers: [d] } });
const cases = [
  ['reused nodes', () => nodes],
  ['record every frame', () => canvas(draw())],
  ['cached layer', () => canvas(layer)],
].map(([name, view]) => ({ name, view, ctx: new Ctx(), samples: [] }));
const frame = (c) => c.ctx.frame(width, height, 1, c.view());
let first;
for (const c of cases) {
  frame(c);
  const pixels = c.ctx.capture().rgba;
  first ??= pixels;
  assert(pixels.equals(first), c.name + ' pixels differ');
  assert.equal(c.ctx.warnings().length, 0);
}
for (let pass = 0; pass < 330; pass++) {
  for (let i = 0; i < cases.length; i++) {
    const c = cases[(pass + i) % cases.length];
    const t = performance.now();
    frame(c);
    const ms = performance.now() - t;
    if (pass >= 30) c.samples.push(ms);
  }
}
for (const { name, samples } of cases) {
  samples.sort((a, b) => a - b);
  console.log(
    name,
    'p50',
    ((samples[149] + samples[150]) / 2).toFixed(3),
    'ms, p95',
    samples[284].toFixed(3),
    'ms',
  );
}
