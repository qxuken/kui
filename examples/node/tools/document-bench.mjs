// From the repo root: cargo build --release --locked -p kui-cli -p kui-node
// node examples/node/tools/document-bench.mjs
// Headless experiment for trusted local fixtures only. No public addon changes.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir, cpus } from 'node:os';
import { createConnection } from 'node:net';
import { once } from 'node:events';
import { resolve, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createInterface } from 'node:readline';
import { deflateSync, inflateSync } from 'node:zlib';

const root = fileURLToPath(new URL('../../../', import.meta.url));
const release = resolve(root, process.env.CARGO_TARGET_DIR || 'target', 'release');
const lib = { darwin: 'libkui_node.dylib', linux: 'libkui_node.so', win32: 'kui_node.dll' };
process.env.KUI_NODE_LIB ??= join(release, lib[process.platform]);
const { Ctx, createEncoder, protocol } = await import('../../../packages/kui/index.js');
const kit = await import('../../../packages/kui/kit/index.js');

// Start our own session with isolated preferences. Capture two genuine app
// revisions using the same action IDs and zlib records as the native viewer.
async function preferences() {
  const dir = mkdtempSync(join(tmpdir(), 'kui-node-bench-'));
  const child = spawn(join(release, process.platform === 'win32' ? 'kui.exe' : 'kui'),
    ['serve', 'addons/kit/samples/preferences', '--mode', 'document', '--listen',
      '127.0.0.1:0', '--', '--config', join(dir, 'tidewater.toml')], { cwd: root });
  const exited = once(child, 'exit');
  const timer = setTimeout(() => child.kill(), 15000);
  let socket;
  try {
    for await (const line of createInterface({ input: child.stderr })) {
      const port = line.match(/Open with kui connect 127\.0\.0\.1:(\d+) /)?.[1];
      if (!port) continue;
      socket = createConnection({ host: '127.0.0.1', port: Number(port) });
      socket.setNoDelay();
      socket.write('KUI-DOC1');
      const send = (req) => {
        const data = Buffer.from(JSON.stringify(req));
        const header = Buffer.alloc(4);
        header.writeUInt32LE(data.length);
        socket.write(Buffer.concat([header, data]));
      };
      send('Attach');
      let buffer = Buffer.alloc(0);
      const frames = [];
      for await (const chunk of socket) {
        buffer = Buffer.concat([buffer, chunk]);
        while (buffer.length >= 4 && buffer.length >= buffer.readUInt32LE(0) + 4) {
          const end = buffer.readUInt32LE(0) + 4;
          const bytes = buffer.subarray(4, end);
          buffer = buffer.subarray(end);
          const snap = decode(bytes);
          frames.push(bytes);
          send({ Applied: snap.id });
          if (frames.length === 2) {
            assert(find(snap.root, 'content.search'));
            return frames;
          }
          const c = context(true);
          c.frame(1040, 760, 1, lower(snap.root));
          const field = c.accessTree().nodes.find(n => n.name === 'Search the settings');
          c.cursor(field.rect.x + 4, field.rect.y + 4);
          c.mouse(true, 1);
          c.mouse(false, 1);
          c.text('sync');
          const { action, change } = c.pollEvents().find(e => e.payload?.change).payload;
          assert.equal(action, find(snap.root, 'query').events.change.id);
          assert.deepEqual(change, { text: 'sync' });
          send({ Invoke: { seq: 1, id: action, stamp: 1, data: change } });
        }
      }
    }
    throw new Error('Expected both Preferences documents');
  } finally {
    clearTimeout(timer);
    socket?.destroy();
    child.kill();
    await exited;
    rmSync(dir, { recursive: true, force: true });
  }
}

function find(n, key) {
  if (n.props?.key === key) return n;
  for (const group of Object.values(n.groups ?? {})) {
    for (const child of group) {
      const hit = find(child, key);
      if (hit) return hit;
    }
  }
}

// Only the subset exercised by these fixtures. Component props use the
// addon's snake_case contract. Built-in props use the JS binding's names.
const camel = (s) => s.replace(/_([a-z])/g, (_, c) => c.toUpperCase());
function lower({ kind, props = {}, groups = {}, events = {} }) {
  const { key, ...p } = props;
  for (const [event, action] of Object.entries(events)) {
    p['on_' + event] = { action: action.id };
  }
  const children = (groups[''] ?? []).map(lower);
  if (kind.Component) {
    const named = {};
    for (const [k, list] of Object.entries(groups)) if (k) named[k] = list.map(lower);
    return { type: 'component', key, props: { name: kind.Component, props: p, groups: named }, children };
  }
  const out = {};
  for (const [k, value] of Object.entries(p)) out[camel(k)] = value;
  if (out.pad && typeof out.pad === 'object') {
    out.padX = out.pad.x;
    out.padY = out.pad.y;
    delete out.pad;
  }
  if (kind === 'MenuBar') return { type: 'menuBar', key, props: out };
  if (kind === 'Text') {
    const { value, ...style } = out;
    return { type: 'text', props: style, children: [value] };
  }
  if (kind !== 'Row' && kind !== 'Column') throw new Error('Unsupported kind ' + kind);
  out.dir = kind.toLowerCase();
  return { type: 'box', key, props: out, children };
}

const decode = bytes => JSON.parse(inflateSync(bytes).toString());
const pack = obj => deflateSync(Buffer.from(JSON.stringify(obj)), { level: 1 });
const proto = protocol();
const [general, search] = await preferences();

function chat(count, edit) {
  const rows = Array.from({ length: count }, (_, i) => ({
    kind: 'Row',
    props: { key: 'm-' + i, gap: 8, height: 24, width: 'grow', bg: i % 2 ? '#182131' : '#121827' },
    groups: { '': [
      { kind: 'Text', props: { size: 14, color: '#58bffa', value: 'member ' + (i % 11) } },
      { kind: 'Text', props: { size: 14, color: '#eeeeee',
        value: 'Review ' + i + ' · ' + (edit && i === 0 ? 'Ready to ship' : 'Waiting for feedback') } },
    ] },
  }));
  return { id: edit ? 2 : 1, session: 1, ack: 0, stamp: 0,
    root: { kind: 'Column', props: { width: 'grow', height: 'grow', scroll_y: true },
      groups: { '': rows } } };
}

const iterations = Number(process.env.ITERS || 500);
assert(Number.isInteger(iterations) && iterations > 0);
const warm = 60;
function summary(samples) {
  const sorted = [...samples].sort((a, b) => a - b);
  const at = p => sorted[Math.ceil(p * sorted.length) - 1];
  return { mean: samples.reduce((x, y) => x + y, 0) / samples.length,
    p50: at(.5), p95: at(.95) };
}

function context(kitUI) {
  const c = new Ctx();
  if (kitUI) {
    kit.install(c);
    // Match the runner's Kit seed before any root references $kitBg.
    c.frame(1040, 760, 1, kit.Settings({ skin: 'ledger' }));
  }
  return c;
}

function bench(name, frames, kitUI) {
  const trees = frames.map(f => lower(decode(f).root));
  // Hypothetical chat data stream, separate from the real snapshot protocol.
  // Alternate one visible message edit and its inverse.
  const edits = kitUI ? null : trees.map((tree, i) => {
    const row = tree.children[0];
    return pack({ base: 2 - i, id: i + 1, key: row.key, body: row.children[1].children[0] });
  });
  const ctx = context(kitUI);
  const sizes = frames.map((f, i) => {
    const bin = createEncoder(proto).encode(trees[i]);
    assert.deepEqual(bin.unknown, []);
    assert.deepEqual(bin.unknownTokens, []);
    ctx.frame(1040, 760, 1, trees[i]);
    assert.deepEqual(ctx.warnings(), []);
    assert(ctx.stats().quadCount > 300, 'incomplete fixture');
    return { wire: f.length + 4, edit: edits ? edits[i].length + 4 : undefined,
      local: bin.stream.byteLength + bin.strings.byteLength,
      quads: ctx.stats().quadCount };
  });
  console.log(name, JSON.stringify(sizes));

  // Each renderer owns one encoder. Its typed arrays remain valid until
  // that encoder is used again. Never cache two encodes as aliases.
  function renderer(path) {
    const c = context(kitUI);
    const encoder = createEncoder(proto);
    const feed = path === 'patch' ? lower(decode(frames[0]).root) : null;
    const rows = feed && new Map(feed.children.map(row => [row.key, row]));
    let prev = -1, cached;
    function draw(i, w) {
      if (path === 'frame') return c.frame(w, 760, 1, trees[i]);
      if (i !== prev) {
        let tree = trees[i];
        if (path === 'wire') tree = lower(decode(frames[i]).root);
        if (feed) {
          if (prev !== -1) {
            const edit = decode(edits[i]);
            assert.equal(edit.base, prev + 1);
            rows.get(edit.key).children[1].children[0] = edit.body;
          }
          tree = feed;
        }
        cached = encoder.encode(tree);
        prev = i;
      }
      c.frameBinary(w, 760, 1, cached.stream, cached.strings, cached.layers);
    }
    return { c, draw, path, samples: [] };
  }
  const cases = ['frame', 'cache', 'wire'];
  if (edits) cases.push('patch');
  const renderers = cases.map(renderer);
  // Check the actual outputs, including a resize while the revision is held.
  for (const [i, w] of [[0, 1040], [0, 910], [1, 1040], [1, 910], [0, 1040]]) {
    let expected;
    for (const { c, draw, path } of renderers) {
      draw(i, w);
      const { rgba } = c.capture();
      expected ??= rgba;
      assert(rgba.equals(expected), name + ' ' + path + ' pixels differ');
      assert.deepEqual(c.warnings(), []);
    }
  }
  for (const period of [0, 10, 1]) {
    for (const test of renderers) test.samples = [];
    const changed = [];
    for (let j = 0; j < iterations + warm; j++) {
      const i = period ? Math.floor(j / period) % 2 : 0;
      const width = 1040 - (j % 8) * 12;
      for (let n = 0; n < cases.length; n++) {
        const test = renderers[(j + n) % cases.length];
        const start = performance.now();
        test.draw(i, width);
        const ms = performance.now() - start;
        if (j >= warm) {
          test.samples.push(ms);
          if (period && !(j % period) && test.path === 'wire') changed.push(ms);
        }
      }
    }
    const row = { name, period, ...Object.fromEntries(renderers.map(t => [t.path, summary(t.samples)])) };
    if (changed.length) row.received = summary(changed);
    console.log(JSON.stringify(row, (_, v) => typeof v === 'number' ? +v.toFixed(4) : v));
  }
}

console.log(process.version, process.platform, process.arch, cpus()[0].model, iterations, 'samples/path, ms');
bench('Preferences', [general, search], true);
for (const count of [40, 200]) bench('Chat' + count, [pack(chat(count, false)), pack(chat(count, true))], false);
