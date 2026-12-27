// cargo build -p kui-web --target wasm32-unknown-unknown --example canvas_clip
// node examples/web/canvas-smoke.mjs [path/to/canvas_clip.wasm]
import assert from "node:assert/strict";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
const { chromium } = await import(process.env.KUI_PLAYWRIGHT ?? "playwright");
const wasm = process.argv[2] ?? resolve(process.env.CARGO_TARGET_DIR ?? "target",
  "wasm32-unknown-unknown/debug/examples/canvas_clip.wasm");
const browser = await chromium.launch(process.env.KUI_CHROME_CHANNEL
  ? { channel: process.env.KUI_CHROME_CHANNEL } : {});
try {
  const page = await browser.newPage({ deviceScaleFactor: 1.5 });
  await page.route("http://kui.test/*", route => {
    const name = new URL(route.request().url()).pathname.slice(1);
    if (!name) return route.fulfill({
      contentType: "text/html", body: '<canvas style="width:96px;height:64px"></canvas>',
    });
    if (name === "app.wasm") return route.fulfill({ path: wasm });
    if (name === "canvas.js" || name === "editor.js") {
      return route.fulfill({ path: fileURLToPath(new URL(`../../crates/kui-web/${name}`, import.meta.url)) });
    }
    return route.abort();
  });
  await page.goto("http://kui.test/");
  const [before, after] = await page.evaluate(async () => {
    const { startCanvas } = await import("/canvas.js");
    const canvas = document.querySelector("canvas");
    let app;
    await startCanvas(canvas, "/app.wasm", { renderer: "canvas", initialize: wasm => app = wasm });
    const ctx = canvas.getContext("2d");
    const pixel = (x, y) => {
      const [r, g, b] = ctx.getImageData(x * devicePixelRatio, y * devicePixelRatio, 1, 1).data;
      return (r << 16) | (g << 8) | b;
    };
    const sample = () => ({
      oldMarker: pixel(26, 10), newMarker: pixel(34, 10),
      inside: pixel(38, 10), outside: pixel(48, 10), corner: pixel(1, 1),
      parentCut: pixel(38, 30), sibling: pixel(2, 42), pastSibling: pixel(12, 42),
    });
    const before = sample();
    app.move_marker();
    app.frame(96, 64, devicePixelRatio, performance.now() / 1000, 0);
    return [before, sample()];
  });
  const fixed = {
    inside: 0x0000ff, outside: 0, corner: 0,
    parentCut: 0, sibling: 0xffffff, pastSibling: 0,
  };
  assert.deepEqual(before, { ...fixed, oldMarker: 0xff0000, newMarker: 0x0000ff });
  assert.deepEqual(after, { ...fixed, oldMarker: 0x0000ff, newMarker: 0xff0000 });
  console.log("Canvas 2D transformed clipping and partial repaint passed");
} finally {
  await browser.close();
}
