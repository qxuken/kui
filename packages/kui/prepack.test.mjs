import test from 'node:test';
import assert from 'node:assert/strict';
import { cpSync, mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

test('the npm book links to the published examples and carries only chapters', async (t) => {
  // Run prepack in a fresh tree, isolated from earlier npm pack outputs.
  const root = mkdtempSync(join(tmpdir(), 'kui-prepack-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  for (const path of [
    'packages/kui/prepack.mjs', 'CHANGELOG.md', 'docs/props.md', 'docs/howto.md',
    'docs/adr', 'docs/book/src', 'examples/book-web/playground',
    'examples/lua/tutorial', 'examples/rust/tutorial',
  ]) {
    cpSync(new URL(`../../${path}`, import.meta.url), join(root, path), { recursive: true });
  }
  await import(pathToFileURL(join(root, 'packages/kui/prepack.mjs')));
  const adr = readFileSync(join(root, 'packages/kui/docs/adr/0073-the-runner-carries-a-playground.md'), 'utf8');
  assert.ok(adr.includes('](../book/playground.md)'));
  const pkg = join(root, 'packages/kui');
  for (const file of ['props.md', 'howto.md', ...readdirSync(join(pkg, 'docs/adr')).map(f => `docs/adr/${f}`)]) {
    const text = readFileSync(join(pkg, file), 'utf8');
    for (const [, link] of text.matchAll(/\]\(([^)#?\s]+)/g)) {
      if (link.includes(':')) continue;
      const target = new URL(link, pathToFileURL(join(pkg, file)));
      assert.ok(target.href.startsWith(pathToFileURL(pkg + '/').href), `${file}: ${link}`);
      assert.ok(readFileSync(target).length > 0, `${file}: ${link}`);
    }
  }
  const source = join(root, 'docs/book/src');
  const bundled = join(root, 'packages/kui/docs/book');
  const chapters = readdirSync(source).filter(f => f.endsWith('.md'));
  assert.deepEqual(readdirSync(bundled).sort(), chapters.sort());
  for (const name of chapters) {
    const chapter = readFileSync(join(source, name), 'utf8');
    const text = readFileSync(join(bundled, name), 'utf8');
    for (const [, page, suffix] of chapter.matchAll(/\]\((examples\/[^)#?]+)\.md([^)]*)\)/g)) {
      const url = `https://kui-book.qxuken.dev/${page}.html${suffix}`;
      assert.ok(text.includes(`](${url})`), `${name}: ${url}`);
    }
    assert.ok(!text.includes('](examples/'), name);
    for (const [, demo] of chapter.matchAll(/href="(live\/[^"]+)"/g)) {
      const href = `href="https://kui-book.qxuken.dev/${demo}"`;
      assert.ok(text.includes(href), `${name}: ${href}`);
    }
    assert.ok(!text.includes('href="live/'), name);
  }
});
