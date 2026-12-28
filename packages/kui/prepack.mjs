// What the tarball carries from the repository besides the code: the prop
// reference the README points at, the task index beside it, the changelog,
// the ADRs the doc comments in `index.d.ts` / `jsx-runtime.d.ts` cite as
// `docs/adr/...` — copied under the same paths, so a citation read out of
// `node_modules` resolves where it points (backlog F18) — and the book's
// chapters as text under `docs/book/` (ADR 0071; Kit's component reference
// is `kit/reference.md`, which cargo xtask gen copies). `npm pack` and
// `npm publish` run this; the copies are git-ignored.
import { cpSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = (p) => fileURLToPath(new URL(p, import.meta.url));
const root = (p) => fileURLToPath(new URL(`../../${p}`, import.meta.url));

// Source files are outside the package. Point at the checkout on GitHub
// while keeping references between bundled documents usable offline.
function sourceLinks(text, prefix) {
  const repo = 'https://github.com/qxuken/kui';
  for (const dir of ['packages/lua', 'addons/kit', 'crates/kui-dx11']) {
    text = text.replaceAll(`](${prefix}${dir})`, `](${repo}/tree/main/${dir})`);
  }
  return text.replaceAll(`](${prefix}`, `](${repo}/blob/main/`);
}

writeFileSync(here('props.md'), readFileSync(root('docs/props.md'), 'utf8')
  .replaceAll('](adr/', '](docs/adr/'));
cpSync(root('CHANGELOG.md'), here('CHANGELOG.md'));
// `howto.md` links its three targets, and the two trees put them in
// different places: it lives in `docs/` in the repository (so `props.md` is
// a sibling, the changelog is up one and the ADRs are under `adr/`) and at
// the package root here (so the changelog is a sibling and the ADRs are
// under `docs/adr/`). One rewrite at copy time, rather than a set of links
// that resolves in only one of the two (backlog F31).
writeFileSync(
  here('howto.md'),
  sourceLinks(readFileSync(root('docs/howto.md'), 'utf8')
    .replaceAll('](../CHANGELOG.md', '](CHANGELOG.md')
    .replaceAll('](adr/', '](docs/adr/')
    .replaceAll('](book/src/', '](docs/book/'), '../'),
);
mkdirSync(here('docs/adr'), { recursive: true });
for (const f of readdirSync(root('docs/adr'))) {
  if (!f.endsWith('.md')) continue;
  const text = sourceLinks(readFileSync(root(`docs/adr/${f}`), 'utf8'), '../../')
    .replaceAll('](../book/src/', '](../book/')
    .replaceAll('](../howto.md', '](../../howto.md')
    .replaceAll('](../props.md', '](../../props.md');
  writeFileSync(here(`docs/adr/${f}`), text);
}

// The book's chapters, text only: each mdBook `{{#include file:anchor}}`
// (or `rustdoc_include`) replaced by the lines it names, so a chapter reads
// whole without the examples beside it — what the runner carries, too
// (crates/kui-cli/build.rs).
const book = root('docs/book/src');
mkdirSync(here('docs/book'), { recursive: true });
for (const f of readdirSync(book)) {
  if (!f.endsWith('.md')) continue;
  // The interactive Examples part stays on the book site (ADR 0071).
  const chapter = readFileSync(join(book, f), 'utf8')
    .replaceAll('href="live/', 'href="https://kui-book.qxuken.dev/live/')
    .replace(/\]\((examples\/[^)#?]+)\.md(?=[)#?])/g, '](https://kui-book.qxuken.dev/$1.html');
  const text = chapter.replace(
    /\{\{#(?:rustdoc_)?include ([^}]+)\}\}/g,
    (_, arg) => {
      const [file, anchor] = arg.trim().split(':');
      const lines = readFileSync(join(book, file), 'utf8').split('\n');
      let picked = lines;
      if (anchor) {
        const start = lines.findIndex((l) => l.includes(`ANCHOR: ${anchor}`));
        const end = lines.findIndex((l, i) => i > start && l.includes(`ANCHOR_END: ${anchor}`));
        picked = start < 0 ? [] : lines.slice(start + 1, end < 0 ? undefined : end);
      }
      return picked.filter((l) => !l.includes('ANCHOR')).join('\n');
    },
  );
  writeFileSync(here(`docs/book/${f}`), text);
}
