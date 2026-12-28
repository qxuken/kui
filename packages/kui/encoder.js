// Flat binary IR encoder: turns a jsx-runtime tree into one Float64Array
// instruction stream + one UTF-8 string table, matching the decoder in
// crates/kui-node/src/binary.rs. All opcode/prop ids come from the addon's
// protocol() at construction, so the two sides cannot drift. Buffers are
// reused across frames (no per-frame GC churn); encode() returns subarray
// views that are valid until the next encode() on the same encoder.
//
// This is also the only place a view is validated: a malformed tree is
// rejected here, in JS, before anything crosses the boundary — so the
// messages name the element or the prop and what it would have accepted.

// Turns a protocol name list into its name -> wire index map.
const indexOf = (names) => Object.fromEntries(names.map((n, i) => [n, i]));

export function createEncoder(P) {
  const OP = P.op;
  const PR = P.prop;
  const VERSION = P.version;
  // Value tables come from the addon too, so "below" cannot mean one thing
  // here and another in kui-core.
  const ALIGN = indexOf(P.align);
  const FLOAT_PRESET = indexOf(P.floatPreset);
  const IMAGE_SAMPLING = indexOf(P.imageSampling);
  const IMAGE_FIT = indexOf(P.imageFit);
  const SVG_MODE = indexOf(P.svgMode);
  const SVG_FIT = indexOf(P.svgFit);
  const PRESET_NAMES = P.floatPreset.join(' | ');
  const OPTION_AS_ALT = P.optionAsAlt;

  // The allow-list a view is checked against, straight off the protocol: the
  // schema rows, every JSX spelling of every composite, and — per element —
  // the props the element lowers itself (`<edit initial>`, `<image src>`).
  // A name outside it has no id, so the encoder would silently drop it; it
  // collects those instead, and encode() hands them back for the addon to
  // warn about.
  const KNOWN = new Set();
  for (const [name, def] of Object.entries(PR)) {
    // A composite's row name is its identity on the wire, not a prop a view
    // writes (`overflow` is `clip` / `scrollX` / `scrollY`), so those rows
    // contribute their spellings and nothing else.
    if (def.kind === 'custom') for (const n of def.names) KNOWN.add(n);
    else KNOWN.add(name);
  }
  const OWN = new Map((P.elements ?? []).map((e) => [e.name, new Set(e.own ?? [])]));
  // An element that reads only some rows names them (`ElementDef::jsx_rows`):
  // the check admits those and its own, and the lowering writes only those,
  // so a row it would drop — `radius` on the stock button — is warned about
  // rather than silently lost, and never crosses the wire either. `null` is
  // every row.
  const ROWS = new Map((P.elements ?? []).map((e) => [e.name, e.rows ? new Set(e.rows) : null]));
  // The stock button's prop list: its admitted rows less the click, which
  // rides beside the list as its own field.
  const BUTTON_ROWS = new Set([...(ROWS.get('button') ?? [])].filter((k) => k !== 'onClick'));
  // The stock toggles' (ADR 0034) the same way, the click beside the list
  // and `key` riding as the op's own field; the slider's less its key.
  const TOGGLE_ROWS = new Set([...(ROWS.get('checkbox') ?? [])].filter((k) => k !== 'onClick' && k !== 'key'));
  const SLIDER_ROWS = new Set([...(ROWS.get('slider') ?? [])].filter((k) => k !== 'key'));
  const PROGRESS_ROWS = new Set([...(ROWS.get('progress') ?? [])].filter((k) => k !== 'key'));
  const TOGGLE_KIND = { checkbox: 0, radio: 1, switch: 2 };
  // The text an editor op carries: its `value` when it declares one,
  // which wins (bit 32 says so, bit 64 that `initial` was declared
  // beside it, for the core's `edit-value-and-initial`), else its seed.
  function editText(p, tag) {
    const text = p.value ?? p.initial ?? '';
    if (typeof text !== 'string') {
      throw new Error(`<${tag}> ${p.value != null ? 'value' : 'initial'} must be a string, got ${JSON.stringify(text)}`);
    }
    return text;
  }
  const valueFlags = (p) => (p.value != null ? 32 | (p.initial != null ? 64 : 0) : 0);
  // `<span>` is part of the text element (its props are read by collectSpans),
  // and the hud is the graph's other spelling.
  // `<input>` is the stock field around an `edit` (`widgets::text_input`),
  // the same two fields Lua's `input { }` takes (backlog B1a).
  const ELEMENT_OF = { span: 'text', latencyHud: 'latencyGraph', input: 'edit' };
  // A menu row's keys (`MenuItem::KEYS`), for the option objects a
  // `<select>` takes: a key outside them is dropped by the core's reader,
  // so it is reported like an unknown prop, under the row's own name
  // (backlog RG10: `disabled` for `enabled: false`).
  const MENU_ITEM = P.menuItem?.name ?? 'menuItem';
  const MENU_ITEM_KEYS = new Set(P.menuItem?.keys ?? []);
  let unknown = [];
  let layers;
  // A `$name` in a colour or length slot rides as the prop's id with this
  // bit set and the token's index in the value slot (ADR 0027, decision
  // 4). The roles come first in each index space — `$surface` is index 1
  // of the colours whatever the app declared — then the app's own, in the
  // order `setTokens` declared them; `index.js` builds that map and hands
  // it to every encode, since one encoder serves every surface.
  const TOKEN_TAG = P.tokenTag;
  const ROLE_TOKENS = new Map();
  (P.tokenRoles?.colors ?? []).forEach((name, i) => ROLE_TOKENS.set(name, { kind: 'color', index: i }));
  (P.tokenRoles?.lengths ?? []).forEach((name, i) => ROLE_TOKENS.set(name, { kind: 'length', index: i }));
  // The core takes a role under either spelling (`border_strong`,
  // `borderStrong`), so the encoder does too: a snake name it did not know
  // as a role took an index in `setTokens` the core never gave it, and
  // every token declared after it read the next one's slot (backlog RG159).
  for (const [name, role] of [...ROLE_TOKENS]) {
    const snake = name.replace(/[A-Z0-9]/g, (c) => '_' + c.toLowerCase());
    if (snake !== name) ROLE_TOKENS.set(snake, role);
  }
  const COLOR_ROLES = (P.tokenRoles?.colors ?? []).length;
  const LENGTH_ROLES = (P.tokenRoles?.lengths ?? []).length;
  let tokens = null;
  let unknownTokens = [];

  // Whether a prop value is a reference: a string starting with `$`.
  const isRef = (v) => typeof v === 'string' && v.length > 1 && v.charCodeAt(0) === 36;

  // A stroke's `dash` and `dashOffset` as the five floats the stream
  // carries — a mark, a gap, a mark, a gap, the offset — or null for a
  // solid stroke. `dash` is one length (marks and gaps alike), a
  // [mark, gap] pair, or four lengths for a dash-dot (backlog V2).
  function dashOf(p, tag) {
    const d = p.dash;
    const finite = (n) => typeof n === 'number' && Number.isFinite(n);
    if (p.dashOffset !== undefined && !finite(p.dashOffset)) throw new Error(`bad dashOffset ${JSON.stringify(p.dashOffset)} for <${tag}> (px, a number)`);
    if (d == null) return null;
    const l = typeof d === 'number' ? [d] : d;
    if (!Array.isArray(l) || !(l.length === 1 || l.length === 2 || l.length === 4) || !l.every(finite)) {
      throw new Error(`bad dash ${JSON.stringify(d)} for <${tag}> (a length, [mark, gap] or [mark, gap, mark, gap], in px)`);
    }
    const [a, b = a, c = a, e = b] = l;
    return [a, b, c, e, p.dashOffset ?? 0];
  }

  // What a `$name` writes in the `kind` space: its wire index when the
  // roles or the surface's map hold it; `undefined` for a name they hold
  // as the other kind — reported like an unknown prop, and the slot is
  // left out so the core keeps its default; and a by-name reference for a
  // name they do not hold at all.
  //
  // That last is the core's to resolve, in its own order — the running
  // origin's table, the host's, then every extension's exported one — so
  // an add-on's palette (`$kitPanel`, `Tokens::exported`) reaches a Node
  // view without the encoder copying tables it does not own, and a name
  // nothing declared misses there, raised by its name (backlog F207). It
  // rides in the same one slot as an index, negative, packing where the
  // name sits in the strings: -(1 + offset + len·2^32), the name written
  // once an encode however many slots spell it.
  function tokenRef(v, kind) {
    const name = v.slice(1);
    const hit = ROLE_TOKENS.get(name) ?? tokens?.get(name);
    if (hit === undefined) return nameRef(name);
    if (hit.kind !== kind) {
      unknownTokens.push([name, kind]);
      return undefined;
    }
    return hit.index;
  }

  const NAME_LEN = 2 ** 32;
  let names = new Map();
  function nameRef(name) {
    let ref = names.get(name);
    if (ref === undefined) {
      const [at, len] = utf8(name);
      ref = -(1 + at + len * NAME_LEN);
      names.set(name, ref);
    }
    return ref;
  }

  function checkProps(type, p) {
    const element = ELEMENT_OF[type] ?? type;
    const own = OWN.get(element);
    if (own === undefined) return; // a JSX <>…</>, or an element that already threw
    const rows = ROWS.get(element) ?? KNOWN;
    for (const k in p) {
      if (rows.has(k) || own.has(k)) continue;
      unknown.push([element, k]);
    }
  }

  let f = new Float64Array(1 << 14);
  let u = new Uint8Array(1 << 16);
  let shownTab = null;
  // What the last layout decided for each `<Lazy>` of the last view, by
  // position (`lazyChoices()`, ADR 0069), and how many this view has met.
  let lazyChoices = null;
  let lazyAt = 0;
  let fi = 0;
  let ui = 0;
  const textEncoder = new TextEncoder();
  const colorCache = new Map();

  function reserve(n) {
    if (fi + n <= f.length) return;
    let len = f.length;
    while (fi + n > len) len *= 2;
    const next = new Float64Array(len);
    next.set(f);
    f = next;
  }

  // The element and the prop being written, for an error that says where
  // (backlog RG139): a number where a string goes reached TextEncoder,
  // whose message — `The "src" argument must be of type string` — named
  // nothing of the app's.
  let curTag = '';
  let curProp = '';

  // A key label: a number is its spelling, as `jsx()` makes one.
  const keyText = (k) => (typeof k === 'number' && Number.isFinite(k) ? String(k) : k);

  // Writes a (offset, len) string ref; null/undefined = absent.
  function strRef(s) {
    if (s == null) {
      f[fi++] = -1;
      f[fi++] = 0;
      return;
    }
    if (typeof s !== 'string') {
      const where = `<${curTag || '?'}>${curProp ? ` ${curProp}` : ''}`;
      throw new TypeError(`${where} must be a string, got ${typeof s === 'object' ? JSON.stringify(s) : String(s)}`);
    }
    const [at, len] = utf8(s);
    f[fi++] = at;
    f[fi++] = len;
  }

  // Writes `s` into the strings and answers where: [offset, len].
  function utf8(s) {
    for (;;) {
      const r = textEncoder.encodeInto(s, u.subarray(ui));
      if (r.read === s.length) {
        const at = ui;
        ui += r.written;
        return [at, r.written];
      }
      const next = new Uint8Array(u.length * 2);
      next.set(u);
      u = next;
    }
  }

  function color(v) {
    if (typeof v === 'number') return v >>> 0;
    let c = colorCache.get(v);
    if (c !== undefined) return c;
    const hex = typeof v === 'string' && v.startsWith('#') ? v.slice(1) : null;
    let expanded;
    if (hex && hex.length === 3) expanded = hex[0] + hex[0] + hex[1] + hex[1] + hex[2] + hex[2] + 'ff';
    else if (hex && hex.length === 6) expanded = hex + 'ff';
    else if (hex && hex.length === 8) expanded = hex;
    else throw new Error(`bad color ${JSON.stringify(v)}`);
    c = parseInt(expanded, 16) >>> 0;
    if (Number.isNaN(c)) throw new Error(`bad color ${JSON.stringify(v)}`);
    colorCache.set(v, c);
    return c;
  }

  // A size expression as data (backlog F109): `{ clamp: [400, "80%",
  // 1000] }`, `{ min: [...] }`, `{ max: [...] }`, `{ percent: 80 }`,
  // `{ px: 12 }`, a number, or a string — into prefix code
  // (`calc::from_code`: 1 px, 2 fraction, 3 n… min, 4 n… max, 5 a b c
  // clamp), so the addon reads numbers and parses no text. A string is
  // read by `parseSize`, the core's grammar, so `"max(1px, 2%)"` nested in
  // data is taken as the core takes it (backlog RG94). A table names one
  // function or unit, as the core's `from_value` has it; a percentage is
  // `{ percent }` here, the word JS spells (Lua's is `pct`).
  function sizeCode(v, out) {
    if (typeof v === 'number') {
      out.push(1, v);
    } else if (typeof v === 'string') {
      parseSize(v, out);
    } else if (v && typeof v === 'object' && !Array.isArray(v)) {
      const keys = Object.keys(v);
      if (keys.length !== 1) {
        throw new Error(`bad size ${JSON.stringify(v)}: a table names one of percent, px, min, max, clamp`);
      }
      const [k] = keys;
      const arg = v[k];
      if (k === 'percent' || k === 'px') {
        if (typeof arg !== 'number') throw new Error(`bad size: ${k} takes a number`);
        out.push(k === 'px' ? 1 : 2, k === 'px' ? arg : arg / 100);
      } else if (k === 'clamp' || k === 'min' || k === 'max') {
        if (!Array.isArray(arg)) throw new Error(`bad size: ${k} takes a list`);
        if (k === 'clamp') {
          if (arg.length !== 3) throw new Error('bad size: clamp takes three: clamp(MIN, TARGET, MAX)');
          out.push(5);
        } else {
          if (arg.length === 0) throw new Error(`bad size: ${k} takes at least one`);
          out.push(k === 'min' ? 3 : 4, arg.length);
        }
        for (const a of arg) sizeCode(a, out);
      } else if (k === 'pct') {
        throw new Error('bad size: a percentage is { percent: n } in JS');
      } else {
        throw new Error(`bad size: no ${JSON.stringify(k)} (percent, px, min, max, clamp)`);
      }
    } else {
      throw new Error(`bad size ${JSON.stringify(v)} (a number, "N%", "Npx", { percent }, { px }, { min | max | clamp: [...] })`);
    }
    return out;
  }

  // The core's size grammar (`calc::parse`) into prefix code: a number
  // with no sign or exponent, `%` or `px` straight after it, `min`, `max`
  // and `clamp` in any case with `(` straight after the name, whitespace
  // free around the commas. What it refuses the core refuses; the table
  // both are run through is `crates/kui-core/tests/fixtures/
  // size_spellings.json` (backlog RG94).
  function parseSize(s, out) {
    let at = 0;
    const ws = () => {
      while (at < s.length && ' \t\n\f\r'.includes(s[at])) at++;
    };
    const bad = (what) => {
      const rest = s.slice(at);
      return new Error(rest ? `bad size: ${what} expected at ${JSON.stringify(rest)}` : `bad size: ${what} expected at the end`);
    };
    const expr = (depth) => {
      if (depth > 32) throw new Error('bad size: nested past 32');
      ws();
      const fn = /^(clamp|min|max)\(/i.exec(s.slice(at));
      if (fn) {
        at += fn[0].length;
        const name = fn[1].toLowerCase();
        const head = out.length;
        out.push(name === 'clamp' ? 5 : name === 'min' ? 3 : 4);
        if (name !== 'clamp') out.push(0);
        let n = 0;
        for (;;) {
          expr(depth + 1);
          n++;
          ws();
          if (s[at] === ',') {
            at++;
          } else if (s[at] === ')') {
            at++;
            break;
          } else {
            throw bad('"," or ")"');
          }
        }
        if (name === 'clamp' && n !== 3) throw new Error('bad size: clamp takes three: clamp(MIN, TARGET, MAX)');
        if (name !== 'clamp') out[head + 1] = n;
        return;
      }
      const num = /^(\d+\.?\d*|\.\d+)/.exec(s.slice(at));
      if (!num) throw bad('a number, "N%", "Npx", min(…), max(…) or clamp(…)');
      at += num[0].length;
      const n = parseFloat(num[0]);
      if (s[at] === '%') {
        at++;
        out.push(2, n / 100);
      } else {
        if (s.slice(at, at + 2).toLowerCase() === 'px') at += 2;
        out.push(1, n);
      }
    };
    expr(0);
    ws();
    if (at < s.length) throw bad('the end');
    return out;
  }

  const PERCENT = /^[ \t\n\f\r]*(\d+\.?\d*|\.\d+)%[ \t\n\f\r]*$/;

  // A size expression that is not one of the plain forms: a string rides
  // as its spelling (mode 4, a strref), data as prefix code (mode 5, a
  // count and the slots). True when it wrote one.
  function sizeExpr(v) {
    if (typeof v === 'string') {
      f[fi++] = 4;
      strRef(v);
      return true;
    }
    if (v && typeof v === 'object' && !Array.isArray(v)) {
      const code = sizeCode(v, []);
      reserve(code.length + 2);
      f[fi++] = 5;
      f[fi++] = code.length;
      for (const x of code) f[fi++] = x;
      return true;
    }
    return false;
  }

  // Writes (mode, value) for a sizing prop.
  function sizing(v) {
    if (typeof v === 'number') {
      f[fi++] = 0;
      f[fi++] = v;
    } else if (v === 'fit') {
      f[fi++] = 1;
      f[fi++] = 0;
    } else if (v === 'grow') {
      f[fi++] = 2;
      f[fi++] = 1;
    } else if (typeof v === 'string' && PERCENT.test(v)) {
      // A bare percentage in the core's grammar; anything else ending in
      // `%` (`"50px%"`, which this read as 50%) is the core's to refuse
      // (backlog RG94).
      f[fi++] = 3;
      f[fi++] = parseFloat(v) / 100;
    } else if (v && typeof v === 'object' && typeof v.grow === 'number') {
      f[fi++] = 2;
      f[fi++] = v.grow;
    } else if (v && typeof v === 'object' && typeof v.percent === 'number' && Object.keys(v).length === 1) {
      // The same number `"50%"` spells: a percentage, which the core
      // reads as a fraction (AR25: written raw, `{ percent: 50 }` was
      // 5000%).
      f[fi++] = 3;
      f[fi++] = v.percent / 100;
    } else if (!sizeExpr(v)) {
      throw new Error(`bad sizing ${JSON.stringify(v)} (fit | grow | number | "N%" | a size expression)`);
    }
  }

  // Writes (mode, value) for a min prop: a number, or "fit" for the node's
  // own fit size on that axis.
  function min(v) {
    if (typeof v === 'number') {
      f[fi++] = 0;
      f[fi++] = v;
    } else if (v === 'fit') {
      f[fi++] = 1;
      f[fi++] = 0;
    } else if (!sizeExpr(v)) {
      throw new Error(`bad min ${JSON.stringify(v)} (number | "fit" | a size expression)`);
    }
  }

  // Writes (mode, value) for a max prop (v19: two slots): a number, or a
  // size expression.
  function max(v) {
    if (typeof v === 'number') {
      f[fi++] = 0;
      f[fi++] = v;
    } else if (!sizeExpr(v)) {
      throw new Error(`bad max ${JSON.stringify(v)} (number | a size expression)`);
    }
  }

  function alignOf(v) {
    const a = ALIGN[v];
    if (a === undefined) throw new Error(`align must be ${P.align.join(' | ')}`);
    return a;
  }

  function presetOf(v) {
    const p = FLOAT_PRESET[v];
    if (p === undefined) throw new Error(`bad float preset ${JSON.stringify(v)} (${PRESET_NAMES})`);
    return p;
  }

  // Writes the "declared" flag and the two align indices of a float attach
  // point; a missing one still writes three slots so the stream is fixed-width.
  function attach(v) {
    const ok = Array.isArray(v) && v.length === 2;
    f[fi++] = ok ? 1 : 0;
    f[fi++] = ok ? alignOf(v[0]) : 0;
    f[fi++] = ok ? alignOf(v[1]) : 0;
  }

  // One float offset component, with its own flag: dx and dy are declared
  // separately, so `{ anchor: 'below', dx }` keeps the preset's dy.
  function offset(v) {
    f[fi++] = v === undefined ? 0 : 1;
    f[fi++] = v ?? 0;
  }

  // Encodes a prop list, schema-driven: generic props are written by their
  // protocol kind (no names or shapes hardcoded here); only composites (the
  // pad family, border, overflow bits, float) and the constructor-ordering
  // specials (dir, size) have hand-written stanzas, mirroring binary.rs.
  // `key` rides along as P_KEY; `isRoot` admits `title`, `alwaysOnTop`, `secureInput`, `optionAsAlt`, `imeOff` and `windows` (and drops `key`);
  // `windowEvents` is written anywhere, for the core to refuse off the root;
  // `admit`, when given, is the only names written (a closed composite's
  // rows — the rest were already reported by checkProps).
  function props(p, key, isRoot, admit) {
    const np = fi++;
    let n = 0;
    // dir and size first: the decoder constructs spec/style from them.
    // `!= null`: a null dir is absent, as every other null prop is.
    if (p.dir != null && p.dir !== 'column') {
      // `table` is a column whose rows' cells line up (ADR 0033).
      const dir = p.dir === 'row' ? 1 : p.dir === 'table' ? 2 : undefined;
      if (dir === undefined) throw new Error(`bad dir ${JSON.stringify(p.dir)} (row | column | table)`);
      f[fi++] = PR.dir.id;
      f[fi++] = dir;
      n++;
    }
    if (p.size != null) {
      if (isRef(p.size)) {
        const i = tokenRef(p.size, 'length');
        if (i !== undefined) {
          f[fi++] = PR.size.id | TOKEN_TAG;
          f[fi++] = i;
          n++;
        }
      } else {
        f[fi++] = PR.size.id;
        f[fi++] = p.size;
        n++;
      }
    }
    if (key != null && !isRoot) {
      f[fi++] = PR.key.id;
      curProp = 'key';
      strRef(keyText(key));
      n++;
    }
    let pad, padX, padY, padL, padR, padT, padB;
    let borderW, borderColor;
    let overflow = 0;
    for (const k in p) {
      // Enough for the widest single stanza (float writes 12 slots).
      reserve(16);
      curProp = k;
      const v = p[k];
      if (v === undefined) continue;
      if (admit !== undefined && !admit.has(k)) continue;
      if (v === null) {
        // A null handler (onKey / onDrag / onHover / onLayout / …) still
        // declares the behaviour, its events arriving as their field alone
        // (`{drag: {…}}`, ADR 0047); every other null means absent.
        const def = PR[k];
        if (def === undefined || def.kind !== 'handler') continue;
      }
      switch (k) {
        case 'dir':
        case 'size':
          break; // handled above
        // A data index rather than a name: `open_indexed` on the other
        // side, and the row above's `key` loses to it there.
        case 'index':
          if (isRoot) break;
          f[fi++] = PR.index.id;
          f[fi++] = v;
          n++;
          break;
        // How many indexed rows the node's virtual list has, built or not:
        // what Select All in a `selectable` list spans (ADR 0017, tier 3).
        case 'rowCount':
          f[fi++] = PR.rowCount.id;
          f[fi++] = v;
          n++;
          break;
        case 'pad': pad = v; break;
        case 'padX': padX = v; break;
        case 'padY': padY = v; break;
        case 'padL': padL = v; break;
        case 'padR': padR = v; break;
        case 'padT': padT = v; break;
        case 'padB': padB = v; break;
        case 'borderW': borderW = v; break;
        case 'borderColor': borderColor = v; break;
        case 'clip': if (v) overflow |= 1; break;
        case 'scrollX': if (v) overflow |= 2; break;
        case 'scrollY': if (v) overflow |= 4; break;
        case 'float': {
          // The preset and each override as declared; what a preset attaches
          // to, and what an absent override falls back to, is the decoder's
          // call (FloatConfig::build).
          f[fi++] = PR.float.id;
          if (typeof v === 'string') {
            f[fi++] = presetOf(v);
            attach(null);
            attach(null);
            offset(undefined);
            offset(undefined);
            f[fi++] = 0; // fit, escape
          } else {
            f[fi++] = v.anchor === undefined ? 0 : presetOf(v.anchor);
            attach(v.at);
            attach(v.self);
            offset(v.dx);
            offset(v.dy);
            // Flags: 1 fit, 4 escape (leaves every ancestor's clip, ADR
            // 0074). 2 was `clip` (F90), the default now: not sent.
            f[fi++] = (v.fit ? 1 : 0) | (v.escape ? 4 : 0);
          }
          n++;
          break;
        }
        case 'keyFocus':
          if (v) {
            f[fi++] = PR.keyFocus.id;
            n++;
          }
          break;
        case 'title':
          if (isRoot) {
            f[fi++] = PR.title.id;
            strRef(v);
            n++;
          }
          break;
        case 'alwaysOnTop':
          // Root only, like `title`; a flag, like `keyFocus`.
          if (isRoot && v) {
            f[fi++] = PR.alwaysOnTop.id;
            n++;
          }
          break;
        case 'secureInput':
          // The same shape (backlog F85).
          if (isRoot && v) {
            f[fi++] = PR.secureInput.id;
            n++;
          }
          break;
        case 'imeOff':
          // And again (backlog F125).
          if (isRoot && v) {
            f[fi++] = PR.imeOff.id;
            n++;
          }
          break;
        case 'optionAsAlt': {
          // Root only; a side by its number, `OptionAsAlt::index` (backlog
          // F113). "none" is the default and writes nothing, as `false`
          // does for the flags above.
          if (!isRoot) break;
          const side = OPTION_AS_ALT.indexOf(v);
          if (side < 0) {
            throw new Error(`bad optionAsAlt ${JSON.stringify(v)} (${OPTION_AS_ALT.join(' | ')})`);
          }
          if (side > 0) {
            f[fi++] = PR.optionAsAlt.id;
            f[fi++] = side;
            n++;
          }
          break;
        }
        case 'windows':
          // Root only, like `title`. The list rides as one JSON blob, the
          // way `menuBar`'s does (v12, backlog AR43): the addon hands each
          // entry to `WindowConfig::from_value`, the reader Lua's list goes
          // through, so a name, `{ name, kind?, width?, height?,
          // activates?, anchor? }` and the refusal of a kind kui does not
          // have are one rule in the core and not a second stanza here.
          if (isRoot && Array.isArray(v)) {
            f[fi++] = PR.windows.id;
            strRef(JSON.stringify(v));
            n++;
          }
          break;
        case 'windowEvents':
          // The root's group of window-event messages (ADR 0048), one JSON
          // blob the addon hands to `WindowEvents::from_value`, the reader
          // Lua's table goes through. Unlike `title` it is written off the
          // root too: the core ignores it there and says so
          // (`window-events-off-root`), which a dropped prop could not. A
          // value that is not a map of those keys is the reader's to refuse.
          f[fi++] = PR.windowEvents.id;
          strRef(JSON.stringify(v));
          n++;
          break;
        case 'tooltip':
          f[fi++] = PR.tooltip.id;
          strRef(String(v));
          n++;
          break;
        default: {
          // Schema-driven: unknown names (element-level props included) are
          // ignored — an element's own props live beside the node's.
          const def = PR[k];
          if (def === undefined || def.kind === 'custom') break;
          if (def.kind === 'flag') {
            // Only checked distinguishes false from omission on the wire.
            if (k === 'checked' && v === false && P.unchecked !== undefined) {
              f[fi++] = P.unchecked;
              n++;
            } else if (v) {
              f[fi++] = def.id;
              n++;
            }
            break;
          }
          // A reference on a colour, length, sizing or min row: the
          // tagged id and the index (or the name, for the core to
          // resolve), or nothing at all for a name of the other kind
          // (reported through `unknownTokens`), so the core keeps the
          // row's default (AR14).
          if (isRef(v) && (def.kind === 'f32' || def.kind === 'color' || def.kind === 'sizing' || def.kind === 'min' || def.kind === 'max')) {
            const i = tokenRef(v, def.kind === 'color' ? 'color' : 'length');
            if (i !== undefined) {
              f[fi++] = def.id | TOKEN_TAG;
              f[fi++] = i;
              n++;
            }
            break;
          }
          f[fi++] = def.id;
          switch (def.kind) {
            case 'f32':
              f[fi++] = v;
              break;
            case 'color':
              f[fi++] = color(v);
              break;
            case 'enum': {
              const i = def.values.indexOf(v);
              if (i < 0)
                throw new Error(`bad value ${JSON.stringify(v)} for ${k} (one of ${def.values.join(' | ')})`);
              f[fi++] = i;
              break;
            }
            case 'sizing':
              sizing(v);
              break;
            case 'min':
              min(v);
              break;
            case 'max':
              max(v);
              break;
            case 'msg':
            case 'handler':
            case 'keyframes':
            case 'enter':
            case 'gradient':
            case 'rules':
              strRef(JSON.stringify(v));
              break;
            case 'str':
            case 'family':
            case 'resource':
              strRef(String(v));
              break;
            default:
              throw new Error(`unhandled schema kind ${def.kind} for ${k}`);
          }
          n++;
          break;
        }
      }
    }
    // The shorthand family as declared: a set mask then the seven values in
    // the same order. What an absent edge falls back to is PadShorthand's
    // call in kui-core, not this encoder's.
    reserve(16);
    const padded = [pad, padX, padY, padL, padR, padT, padB];
    let padSet = 0;
    let padRefs = 0;
    for (let i = 0; i < padded.length; i++) {
      if (padded[i] === undefined) continue;
      if (isRef(padded[i])) {
        // An edge naming a token: its index rides in the value slot and a
        // second mask says so; one that did not resolve is left unset.
        const t = tokenRef(padded[i], 'length');
        if (t === undefined) {
          padded[i] = undefined;
          continue;
        }
        padded[i] = t;
        padRefs |= 1 << i;
      }
      padSet |= 1 << i;
    }
    if (padSet) {
      f[fi++] = padRefs ? PR.pad.id | TOKEN_TAG : PR.pad.id;
      f[fi++] = padSet;
      if (padRefs) f[fi++] = padRefs;
      for (const v of padded) f[fi++] = v ?? 0;
      n++;
    }
    if (borderW !== undefined) {
      // Tagged when either half is a reference: a flags word (1 the
      // width, 2 the colour) then the two slots.
      let flags = 0;
      let w = borderW;
      let c = borderColor != null ? borderColor : 0;
      if (isRef(w)) {
        const t = tokenRef(w, 'length');
        w = t ?? 0;
        if (t !== undefined) flags |= 1;
      }
      if (isRef(c)) {
        const t = tokenRef(c, 'color');
        c = t ?? 0;
        if (t !== undefined) flags |= 2;
      } else if (c !== 0) {
        c = color(c);
      }
      f[fi++] = flags ? PR.border.id | TOKEN_TAG : PR.border.id;
      if (flags) f[fi++] = flags;
      f[fi++] = w;
      f[fi++] = c;
      n++;
    }
    if (overflow) {
      f[fi++] = PR.overflow.id;
      f[fi++] = overflow;
      n++;
    }
    f[np] = n;
  }

  function collectText(node, out) {
    if (node == null || typeof node === 'boolean') return out;
    if (typeof node === 'string') return out + node;
    if (typeof node === 'number') return out + String(node);
    if (Array.isArray(node)) {
      for (const c of node) out = collectText(c, out);
      return out;
    }
    return collectText(node.children, out);
  }

  function hasSpan(node) {
    if (Array.isArray(node)) return node.some(hasSpan);
    return node != null && typeof node === 'object' && node.type === 'span';
  }

  // A span colour as the wire carries it: `{ v, ref }` — the `u32`, or a
  // token index with `ref` set; `undefined` for none (a reference that
  // did not resolve inherits, like no colour at all).
  function spanColor(v, inherited) {
    if (v == null) return inherited;
    if (isRef(v)) {
      const i = tokenRef(v, 'color');
      return i === undefined ? inherited : { v: i, ref: true };
    }
    return { v: color(v), ref: false };
  }

  // Flattens <span> nesting into (text, flags, color, bg, underline colour)
  // records, inheritance matching the Rust collect_spans. Flags: 1 bold,
  // 2 italic, 4 has color, 8 underline, 16 strikethrough, 32 has bg, 64
  // the colour is a token index, 128 the bg is, 256 has an underline
  // colour, 512 it is a token index, 1024 the underline is wavy, 2048
  // dotted (v13, backlog K4). A span's own underline colour and style
  // beat the enclosing span's; either implies the underline. Then the
  // background's radius (v17, backlog F101), 0 for a square one; a span's
  // own beats the enclosing span's. Then the span's own face — `family`
  // by name, `font` by handle, which wins — and `size` (v22); a span's
  // own beats the enclosing span's.
  function collectSpans(node, st, out) {
    if (node == null || typeof node === 'boolean') return;
    if (typeof node === 'string' || typeof node === 'number') {
      const flags =
        (st.bold ? 1 : 0) |
        (st.italic ? 2 : 0) |
        (st.color !== undefined ? 4 : 0) |
        (st.underline ? 8 : 0) |
        (st.strikethrough ? 16 : 0) |
        (st.bg !== undefined ? 32 : 0) |
        (st.color?.ref ? 64 : 0) |
        (st.bg?.ref ? 128 : 0) |
        (st.ul !== undefined ? 256 : 0) |
        (st.ul?.ref ? 512 : 0) |
        (st.ulStyle === 'wavy' ? 1024 : 0) |
        (st.ulStyle === 'dotted' ? 2048 : 0);
      out.push([String(node), flags, st.color?.v ?? 0, st.bg?.v ?? 0, st.ul?.v ?? 0, st.bgRadius ?? 0, st.family ?? null, st.font ?? null, st.size ?? 0, st.bgPad ?? 0]);
      return;
    }
    if (Array.isArray(node)) {
      for (const c of node) collectSpans(c, st, out);
      return;
    }
    if (node.type !== 'span') throw new Error('only strings and <span> may nest inside rich <text>');
    const p = node.props ?? {};
    if (p.underlineStyle != null && !P.underlineStyles.includes(p.underlineStyle)) {
      throw new Error(`bad underlineStyle ${JSON.stringify(p.underlineStyle)} on <span> (${P.underlineStyles.join(' | ')})`);
    }
    if (p.bgRadius != null && !(typeof p.bgRadius === 'number' && p.bgRadius >= 0)) {
      throw new Error(`bad bgRadius ${JSON.stringify(p.bgRadius)} on <span> (a number of logical px, 0 or more)`);
    }
    if (p.bgPad != null && !(typeof p.bgPad === 'number' && p.bgPad >= 0)) {
      throw new Error(`bad bgPad ${JSON.stringify(p.bgPad)} on <span> (a number of logical px, 0 or more)`);
    }
    if (p.family != null && typeof p.family !== 'string') {
      throw new Error(`bad family ${JSON.stringify(p.family)} on <span> (sans, serif, mono or an installed family's name)`);
    }
    if (p.size != null && !(typeof p.size === 'number' && p.size > 0)) {
      throw new Error(`bad size ${JSON.stringify(p.size)} on <span> (a number of logical px, above 0)`);
    }
    collectSpans(
      node.children,
      {
        bold: st.bold || !!p.bold,
        italic: st.italic || !!p.italic,
        color: spanColor(p.color, st.color),
        underline: st.underline || !!p.underline || p.underlineColor !== undefined || p.underlineStyle != null,
        strikethrough: st.strikethrough || !!p.strikethrough,
        bg: spanColor(p.bg, st.bg),
        ul: spanColor(p.underlineColor, st.ul),
        ulStyle: p.underlineStyle ?? st.ulStyle,
        bgRadius: p.bgRadius ?? st.bgRadius,
        bgPad: p.bgPad ?? st.bgPad,
        family: p.family ?? st.family,
        // A span naming a family drops the handle it inherited, which
        // would otherwise win over it.
        font: p.font != null ? String(p.font) : p.family != null ? null : st.font,
        size: p.size ?? st.size,
      },
      out,
    );
  }

  function children(node) {
    curProp = '';
    if (node == null || typeof node === 'boolean') return;
    if (typeof node === 'string' || typeof node === 'number') {
      // Bare text child: a default-styled text node.
      reserve(8);
      f[fi++] = OP.text;
      strRef(String(node));
      f[fi++] = 0;
      return;
    }
    if (Array.isArray(node)) {
      for (const c of node) children(c);
      return;
    }
    element(node);
  }

  // A JSX <>…</> that reached here as an object rather than being spliced
  // by jsx(): splice it now. Keyed on the runtime's own sentinel, which is
  // a symbol — the kui element named `fragment` is a different thing and is
  // handled in the switch below.
  const JSX_FRAGMENT = Symbol.for('kui.jsx.fragment');

  // A branch built only when it can be shown (ADR 0069): the encoder
  // calls `render` or `fallback` as the last layout decided for the
  // `<Lazy>` at this position, and neither before any layout has; the
  // core checks the choice against this frame's layout and asks for the
  // view again when it disagrees (`rerunOwed()`).
  function lazy(el) {
    const p = el.props ?? {};
    for (const k of Object.keys(p)) {
      if (!['needs', 'query', 'render', 'fallback', 'onQuery', 'key'].includes(k)) {
        throw new Error(`<Lazy> takes needs or query, render, fallback and onQuery, not ${JSON.stringify(k)}`);
      }
    }
    if ((p.needs == null) === (p.query == null)) throw new Error('<Lazy> takes needs ({ w, h }) or query, one of the two');
    if (typeof p.render !== 'function') throw new Error('<Lazy> needs a render function');
    if (p.fallback != null && typeof p.fallback !== 'function') throw new Error('<Lazy> fallback must be a function');
    const needs = p.needs ?? {};
    for (const a of ['w', 'h']) {
      if (needs[a] != null && (typeof needs[a] !== 'number' || !(needs[a] > 0))) {
        throw new Error(`<Lazy> needs.${a} must be a positive number`);
      }
    }
    const choice = lazyChoices ? lazyChoices[lazyAt] : null;
    lazyAt++;
    const built = choice === true ? 1 : choice === false ? 0 : -1;
    const branch = built === 1 ? p.render() : built === 0 && p.fallback ? p.fallback() : null;
    reserve(10);
    f[fi++] = OP.lazy;
    f[fi++] = needs.w ?? 0;
    f[fi++] = needs.h ?? 0;
    strRef(p.query != null ? JSON.stringify(p.query) : null);
    strRef(p.onQuery !== undefined ? JSON.stringify(p.onQuery) : null);
    strRef(el.key != null ? String(el.key) : null);
    f[fi++] = built;
    const at = fi++;
    children(branch);
    f[at] = fi - at - 1;
  }

  function element(el) {
    if (el.type === JSX_FRAGMENT) {
      children(el.children);
      return;
    }
    if (el.type === 'lazy') {
      lazy(el);
      return;
    }
    curTag = typeof el.type === 'string' ? el.type : '?';
    curProp = '';
    const p = el.props ?? {};
    checkProps(el.type, p);
    reserve(96);
    switch (el.type) {
      case 'box':
        f[fi++] = OP.open;
        props(p, el.key, false);
        children(el.children);
        reserve(4);
        f[fi++] = OP.close;
        return;
      case 'text':
        if (hasSpan(el.children)) {
          const spans = [];
          collectSpans(el.children, {}, spans);
          f[fi++] = OP.richText;
          props(p, null, false);
          reserve(8 + spans.length * 15);
          f[fi++] = spans.length;
          for (const [text, flags, c, bg, ul, radius, family, font, size, pad] of spans) {
            strRef(text);
            f[fi++] = flags;
            f[fi++] = c;
            f[fi++] = bg;
            f[fi++] = ul;
            f[fi++] = radius;
            strRef(family);
            strRef(font);
            f[fi++] = size;
            f[fi++] = pad;
          }
        } else {
          f[fi++] = OP.text;
          strRef(collectText(el.children, ''));
          props(p, null, false);
        }
        return;
      case 'slot': {
        // A contribution slot (ADR 0067): every component the loaded
        // extensions contribute to `name` lands here as siblings, each
        // with `props` — the `on*` ones the messages their events arrive
        // as, with `from` naming who raised them. Any string names one,
        // by the convention `owner.place`.
        if (typeof p.name !== 'string' || p.name === '') throw new Error('<slot> needs a name, "owner.place"');
        if (p.params != null || p.keep != null || p.replay != null) {
          throw new Error('<slot> is a contribution slot since ADR 0067: place one extension\'s component with <component name="ns/name" props={…}/>');
        }
        if (p.props != null && (typeof p.props !== 'object' || Array.isArray(p.props))) throw new Error('<slot> props must be an object');
        for (const k of Object.keys(p)) {
          if (k !== 'name' && k !== 'props' && k !== 'children') {
            throw new Error(`<slot> takes name and props, not ${JSON.stringify(k)} (put it in props)`);
          }
        }
        const kids = el.children;
        if (kids != null && !(Array.isArray(kids) && kids.length === 0)) throw new Error('<slot> takes no children: every contributor gets the props');
        const props = { ...(p.props ?? {}) };
        if (el.key != null) props.key = String(el.key);
        reserve(6);
        f[fi++] = OP.slot;
        strRef(p.name);
        strRef(Object.keys(props).length ? JSON.stringify(props) : null);
        return;
      }
      case 'devtoolsTab': {
        // A tab in the core's devtools panel (ADR 0032, 0067). `name` is
        // the tab's identity, `label` what the strip shows. Two forms:
        // `component` names a component an extension provides, placed in
        // the tab's body with `props` and the panel's facts while the tab
        // is on show; a *function child* is the app's own content, called
        // only while the tab is on show — the driver reads which tab that
        // is once a frame (`shownTab`) — so a tab nobody looks at costs its
        // declaration and nothing else. Both is neither.
        if (typeof p.name !== 'string' || p.name === '') {
          throw new Error('<devtoolsTab> needs a name (its identity)');
        }
        const label = p.label == null ? p.name : String(p.label);
        const kids = el.children;
        const hasKids = kids != null && !(Array.isArray(kids) && kids.length === 0);
        const fn = Array.isArray(kids) && kids.length === 1 ? kids[0] : kids;
        if (p.slot != null) {
          throw new Error(`<devtoolsTab name=${JSON.stringify(p.name)}> takes component, not slot (ADR 0067)`);
        }
        for (const k of Object.keys(p)) {
          if (k !== 'name' && k !== 'label' && k !== 'component' && k !== 'props' && k !== 'children') {
            throw new Error(`<devtoolsTab> takes name, label, component and props (or a function child), not ${JSON.stringify(k)}`);
          }
        }
        if (p.component != null) {
          if (typeof p.component !== 'string' || !p.component.includes('/')) {
            throw new Error(`bad devtoolsTab component ${JSON.stringify(p.component)} (a full "namespace/component")`);
          }
          if (p.props != null && (typeof p.props !== 'object' || Array.isArray(p.props))) {
            throw new Error('<devtoolsTab> props must be an object');
          }
          if (hasKids) throw new Error(`<devtoolsTab name=${JSON.stringify(p.name)}> takes a component or a function child, not both`);
          reserve(9);
          f[fi++] = OP.devtoolsTab;
          strRef(p.name);
          strRef(label);
          strRef(p.component);
          strRef(p.props != null ? JSON.stringify(p.props) : null);
          f[fi++] = 0;
          return;
        }
        if (p.props != null) {
          throw new Error(`<devtoolsTab name=${JSON.stringify(p.name)}> takes props only with a component`);
        }
        if (!hasKids || typeof fn !== 'function') {
          throw new Error(`<devtoolsTab name=${JSON.stringify(p.name)}> needs a component or one function child, {() => …}`);
        }
        reserve(9);
        f[fi++] = OP.devtoolsTab;
        strRef(p.name);
        strRef(label);
        strRef(null);
        strRef(null);
        if (shownTab === p.name) {
          f[fi++] = 1;
          children(fn());
          reserve(4);
          f[fi++] = OP.close;
        } else {
          f[fi++] = 0;
        }
        return;
      }
      case 'span':
        throw new Error('<span> only works inside <text>');
      case 'button':
        f[fi++] = OP.button;
        strRef(collectText(el.children, ''));
        strRef(keyText(el.key));
        strRef(p.onClick != null ? JSON.stringify(p.onClick) : null);
        // The access rows the stock button admits, and only those: the
        // decoder reads them over `widgets::button_spec`, so the button
        // keeps its look and takes its name, description, tooltip and
        // disabled state from the view.
        props(p, null, false, BUTTON_ROWS);
        return;
      case 'checkbox':
      case 'radio':
      case 'switch': {
        // The stock toggles (ADR 0034) in the button's shape: the text
        // from the children, the key, the click, then only the rows a
        // toggle admits, read over `widgets::toggle_spec`.
        f[fi++] = OP.toggle;
        f[fi++] = TOGGLE_KIND[el.type];
        strRef(collectText(el.children, ''));
        strRef(keyText(el.key));
        strRef(p.onClick != null ? JSON.stringify(p.onClick) : null);
        props(p, null, false, TOGGLE_ROWS);
        return;
      }
      case 'slider': {
        // The stock slider (ADR 0034): `label` names it and keys it unless
        // `key` does; the value rows, `onChange` and its width ride over
        // `widgets::slider_spec`.
        const label = p.label ?? el.key;
        if (label == null) throw new Error('<slider> needs a label (its accessible name)');
        f[fi++] = OP.slider;
        strRef(String(label));
        strRef(keyText(el.key));
        props(p, null, false, SLIDER_ROWS);
        return;
      }
      case 'progress': {
        // The stock progress bar (backlog F267): the slider's door,
        // read-only — the value rows, its width and `role` (a meter) ride
        // over `widgets::progress_spec`.
        const label = p.label ?? el.key;
        if (label == null) throw new Error('<progress> needs a label (its accessible name)');
        f[fi++] = OP.progress;
        strRef(String(label));
        strRef(keyText(el.key));
        props(p, null, false, PROGRESS_ROWS);
        return;
      }
      case 'radioGroup': {
        // A container of radios (ADR 0034): every box row, the role and
        // the name the group's own, children until CLOSE.
        const label = p.label ?? el.key;
        if (label == null) throw new Error('<radioGroup> needs a label (its accessible name)');
        f[fi++] = OP.radioGroup;
        strRef(String(label));
        props(p, null, false);
        children(el.children);
        reserve(4);
        f[fi++] = OP.close;
        return;
      }
      case 'edit': {
        const label = el.key ?? p.id;
        if (label == null) throw new Error('<edit> needs a key or id prop (state is retained by key)');
        f[fi++] = OP.edit;
        strRef(label);
        strRef(editText(p, 'edit'));
        f[fi++] =
          (p.multiline ? 1 : 0) | (p.autofocus ? 2 : 0) | (p.keepTab ? 8 : 0) | (p.secure ? 16 : 0) | (p.tabMovesFocus ? 128 : 0) | (p.spellcheck ? 256 : 0) | valueFlags(p);
        strRef(p.placeholder ?? null);
        props(p, null, false);
        return;
      }
      case 'input': {
        // The stock single-line field with its chrome (`widgets::text_input`):
        // `label` is the key and the accessible name both, `initial` the
        // seed or `value` the value, and `onChange` / `onSubmit` /
        // `onCancel` the messages it reports in — the same door Lua's
        // `input { label = }` and C's `kui_text_input` are (backlog B1a,
        // ADR 0047). Flag bit 4 on the edit op says so; the prop list
        // carries the three handler rows and nothing else.
        const label = p.label ?? el.key;
        if (label == null) throw new Error('<input> needs a label (its key and accessible name)');
        f[fi++] = OP.edit;
        strRef(String(label));
        strRef(editText(p, 'input'));
        f[fi++] = 4 | valueFlags(p);
        strRef(null);
        props({ onChange: p.onChange, onSubmit: p.onSubmit, onCancel: p.onCancel }, null, false);
        return;
      }
      case 'select': {
        // The stock select (`widgets::select_items`, backlog F73): `label`
        // is the key and the accessible name, `options` the rows — strings,
        // or the item objects `openMenu` takes — and `current` the index in
        // force. Nothing else is read: the field's look is its own, as the
        // button's is, and the prop list is empty. The options ride as one
        // JSON blob, read by the same item reader `openMenu`'s go through.
        const label = p.label ?? el.key;
        if (label == null) throw new Error('<select> needs a label (its key and accessible name)');
        if (!Array.isArray(p.options)) throw new Error('<select> needs options, an array of strings or menu items');
        for (const o of p.options) {
          const ok = (typeof o === 'string' && o.length > 0) || (o !== null && typeof o === 'object' && !Array.isArray(o));
          if (!ok) throw new Error('<select> options are non-empty strings or menu item objects { label, id, enabled }');
          // An option is chosen, never opened: its `items` are dropped,
          // so they are reported as any key no option reads (RG150).
          if (typeof o === 'object') for (const k in o) if (!MENU_ITEM_KEYS.has(k) || k === 'items') unknown.push([MENU_ITEM, k]);
        }
        const current = p.current;
        if (current != null && (!Number.isInteger(current) || current < 0)) {
          throw new Error('<select> current is an option index, counted from 0, or undefined');
        }
        f[fi++] = OP.select;
        strRef(String(label));
        strRef(JSON.stringify(p.options));
        f[fi++] = current == null ? 0 : current + 1;
        // The message a choice arrives as, `menu: {role, item}` in it
        // (ADR 0047); none (or null) is the field alone, `{menu: …}`.
        strRef(p.onMenu == null ? null : JSON.stringify(p.onMenu));
        return;
      }
      case 'tooltip': {
        // The node form of a tooltip (`widgets::tooltip` / `tooltip_with`):
        // always drawn, where the `tooltip` prop is hover-gated — for a
        // hint the view gates itself. `value` alone is the text; children
        // are the float's content.
        const kids = el.children;
        const empty = kids == null || (Array.isArray(kids) && kids.length === 0);
        if (empty && typeof p.value !== 'string') throw new Error('<tooltip> needs a value or children');
        f[fi++] = OP.tooltip;
        strRef(empty ? p.value : null);
        f[fi++] = empty ? 0 : 1;
        if (!empty) {
          children(kids);
          reserve(4);
          f[fi++] = OP.close;
        }
        return;
      }
      case 'image': {
        if (typeof p.src !== 'string') throw new Error('<image> needs a src (an id from addImage)');
        const id = BigInt('0x' + p.src);
        // The two rows that say how the pixels meet the box
        // (docs/adr/0025-the-image-is-the-canvas.md, decision 4); absent
        // is the first entry of each table.
        const sampling = p.sampling == null ? 0 : IMAGE_SAMPLING[p.sampling];
        if (sampling === undefined) throw new Error(`sampling must be ${P.imageSampling.join(' | ')}`);
        const fit = p.fit == null ? 0 : IMAGE_FIT[p.fit];
        if (fit === undefined) throw new Error(`fit must be ${P.imageFit.join(' | ')}`);
        reserve(6);
        f[fi++] = OP.image;
        f[fi++] = Number(id >> 32n);
        f[fi++] = Number(id & 0xffffffffn);
        f[fi++] = sampling;
        f[fi++] = fit;
        props(p, null, false);
        return;
      }
      case 'polygon': {
        // Up to eight [x, y] pairs; the fill is `bg`, a schema row the
        // props pass writes into the style, and the core decides the box
        // (docs/adr/0025-the-image-is-the-canvas.md, decision 6). More
        // than eight are sent and dropped by the core with its warning.
        const pts = p.points;
        if (!Array.isArray(pts) || pts.length < 3) throw new Error('<polygon> needs at least three points');
        reserve(4 + pts.length * 2);
        f[fi++] = OP.polygon;
        f[fi++] = pts.length;
        for (const pt of pts) {
          if (!Array.isArray(pt) || pt.length !== 2 || typeof pt[0] !== 'number' || typeof pt[1] !== 'number') {
            throw new Error(`bad point ${JSON.stringify(pt)} for <polygon> (an [x, y] pair)`);
          }
          f[fi++] = pt[0];
          f[fi++] = pt[1];
        }
        props(p, el.key, false);
        return;
      }
      case 'canvas': {
        if (!Array.isArray(p.layers)) throw new TypeError('<canvas> needs an array of drawing layers');
        layers ??= [];
        reserve(3);
        f[fi++] = OP.canvas;
        f[fi++] = layers.length;
        f[fi++] = p.layers.length;
        for (const layer of p.layers) layers.push(layer);
        props(p, el.key, false);
        return;
      }
      case 'fragment': {
        // A box the registered WGSL `src` paints. An open node, so its
        // children paint over it and it closes like any parent
        // (docs/adr/0015-a-fragment-element-and-the-painter-it-is-not.md).
        if (typeof p.src !== 'string') throw new Error('<fragment> needs a src (an id from addFragment)');
        const params = p.params ?? [];
        if (!Array.isArray(params)) throw new Error('<fragment> params must be an array of numbers');
        for (const n of params) {
          if (typeof n !== 'number' || !Number.isFinite(n)) throw new Error(`<fragment> bad param ${JSON.stringify(n)}`);
        }
        const id = BigInt('0x' + p.src);
        // The image the function samples through `kui_sample` (backlog V1,
        // docs/adr/0025-the-image-is-the-canvas.md decision 7); absent is
        // two zero words.
        if (p.image != null && typeof p.image !== 'string') throw new Error('<fragment> image must be an id from addImage');
        const image = p.image == null ? 0n : BigInt('0x' + p.image);
        reserve(6 + params.length);
        f[fi++] = OP.fragment;
        f[fi++] = Number(id >> 32n);
        f[fi++] = Number(id & 0xffffffffn);
        f[fi++] = Number(image >> 32n);
        f[fi++] = Number(image & 0xffffffffn);
        f[fi++] = params.length;
        for (const n of params) f[fi++] = n;
        props(p, el.key, false);
        children(el.children);
        reserve(4);
        f[fi++] = OP.close;
        return;
      }
      case 'path': {
        // `d` as SVG path data (parsed in the core) or a flat number array
        // of op codes and operands; `bg` is the fill, a schema row the
        // props pass writes into the style, `fillRule` its rule; `width`
        // and `color` are the stroke's, as a line's, and no `width` is no
        // stroke (docs/adr/0040-a-path-is-a-mask-in-the-atlas.md).
        const d = p.d;
        const flat = Array.isArray(d) ? d : null;
        if (typeof d !== 'string' && flat == null) throw new Error('<path> needs a d (SVG path data, or a flat array of ops)');
        if (flat != null) {
          for (const n of flat) {
            if (typeof n !== 'number' || !Number.isFinite(n)) throw new Error(`<path> bad op value ${JSON.stringify(n)}`);
          }
        }
        if (p.fillRule !== undefined && p.fillRule !== 'nonzero' && p.fillRule !== 'evenodd') throw new Error(`bad fillRule ${JSON.stringify(p.fillRule)} for <path> ('nonzero' or 'evenodd')`);
        const widthRef = isRef(p.width) ? tokenRef(p.width, 'length') : undefined;
        if (p.width !== undefined && typeof p.width !== 'number' && !isRef(p.width)) throw new Error(`bad width ${JSON.stringify(p.width)} for <path> (a stroke width in px, or a "$length")`);
        // `rotate` in turns and `pivot` as [x, y]: the turn is the quad's,
        // and either prop asks for the box the turn sweeps
        // (docs/adr/0041-a-mask-turns-about-its-centre.md).
        if (p.rotate !== undefined && (typeof p.rotate !== 'number' || !Number.isFinite(p.rotate))) throw new Error(`bad rotate ${JSON.stringify(p.rotate)} for <path> (turns, a number)`);
        const pivot = p.pivot;
        if (pivot !== undefined && !(Array.isArray(pivot) && pivot.length === 2 && pivot.every((n) => typeof n === 'number' && Number.isFinite(n)))) throw new Error(`bad pivot ${JSON.stringify(pivot)} for <path> ([x, y])`);
        const pathDash = dashOf(p, 'path');
        reserve(15 + (flat ? flat.length : 0));
        f[fi++] = OP.path;
        strRef(flat ? null : d);
        f[fi++] = flat ? flat.length : 0;
        if (flat) for (const n of flat) f[fi++] = n;
        f[fi++] = widthRef !== undefined ? widthRef : typeof p.width === 'number' ? p.width : 0;
        f[fi++] = (widthRef !== undefined ? 1 : 0) | (p.fillRule === 'evenodd' ? 2 : 0) | (p.rotate !== undefined ? 4 : 0) | (pivot !== undefined ? 8 : 0) | (pathDash ? 16 : 0);
        f[fi++] = p.rotate ?? 0;
        f[fi++] = pivot ? pivot[0] : 0;
        f[fi++] = pivot ? pivot[1] : 0;
        if (pathDash) for (const n of pathDash) f[fi++] = n;
        // A path's `rotate` is its own turn (ADR 0041), carried above; the
        // node's `rotate` row (ADR 0043) is another thing, so it is kept
        // off the rows here, as Lua's `path` arm does.
        const { rotate: _ownTurn, ...rows } = p;
        props(rows, el.key, false);
        return;
      }
      case 'component': {
        // A component an extension provides (docs/adr/0060), placed here
        // and keyed by where it is or by its `key`. `props` is what its
        // fill reads — and, in its `on*` props, the messages its events
        // arrive as; it rides as one JSON string. The children are the
        // host's own: the unnamed group, and `groups` by name, each a
        // length-prefixed run of ops the core builds only where the fill
        // asks for it.
        if (typeof p.name !== 'string' || !p.name.includes('/')) throw new Error('<component> needs a name, "namespace/component"');
        if (p.props != null && (typeof p.props !== 'object' || Array.isArray(p.props))) throw new Error('<component> props must be an object');
        const groups = p.groups ?? {};
        if (typeof groups !== 'object' || Array.isArray(groups)) throw new Error('<component> groups must be an object of child lists by name');
        for (const k of Object.keys(p)) {
          if (k !== 'name' && k !== 'props' && k !== 'groups' && k !== 'fresh' && k !== 'children') {
            throw new Error(`<component> takes name, props, groups and fresh, not ${JSON.stringify(k)} (put it in props)`);
          }
        }
        const props = { ...(p.props ?? {}) };
        if (el.key != null) props.key = String(el.key);
        if (p.fresh) props.fresh = true;
        const kids = el.children;
        const hasKids = kids != null && !(Array.isArray(kids) && kids.length === 0);
        const names = Object.keys(groups);
        reserve(8);
        f[fi++] = OP.component;
        strRef(p.name);
        strRef(JSON.stringify(props));
        f[fi++] = names.length + (hasKids ? 1 : 0);
        const group = (name, nodes) => {
          reserve(4);
          strRef(name);
          const at = fi++;
          children(nodes);
          f[at] = fi - at - 1;
        };
        if (hasKids) group('', kids);
        for (const n of names) group(n, groups[n]);
        return;
      }
      case 'svg': {
        // The markup as `data` or a file as `src`, the two rows by name;
        // `color` is a schema row the props pass writes into the style,
        // and what `currentColor` paints (docs/adr/0063-an-svg-element.md).
        const data = p.data;
        const src = p.src;
        if (data != null && typeof data !== 'string') throw new Error('<svg> data must be the markup, a string');
        if (src != null && typeof src !== 'string') throw new Error('<svg> src must be a file path, a string');
        if (data == null && src == null) throw new Error('<svg> needs data (the markup) or src (a file)');
        const mode = p.mode == null ? 0 : SVG_MODE[p.mode];
        if (mode === undefined) throw new Error(`<svg> mode must be ${P.svgMode.join(' | ')}`);
        const fit = p.fit == null ? 0 : SVG_FIT[p.fit];
        if (fit === undefined) throw new Error(`<svg> fit must be ${P.svgFit.join(' | ')}`);
        reserve(8);
        f[fi++] = OP.svg;
        strRef(data ?? null);
        strRef(data == null ? src : null);
        f[fi++] = mode;
        f[fi++] = fit;
        props(p, el.key, false);
        return;
      }
      case 'line': {
        // `from`/`to` or `points`, each an [x, y] pair; `width` is the
        // stroke width and `color` the stroke colour, the latter a schema
        // row the props pass writes into the style. `width` also rides
        // the props pass as a sizing, harmlessly: the core sizes a line
        // to its own box (docs/adr/0010-a-segment-primitive.md).
        let pts = p.points;
        if (pts == null) {
          if (!Array.isArray(p.from) || !Array.isArray(p.to)) throw new Error('<line> needs from and to, or points');
          pts = [p.from, p.to];
        }
        if (!Array.isArray(pts) || pts.length < 2) throw new Error('<line> needs at least two points');
        // A `$name` width rides as its index with flag bit 2 set (v11);
        // one that does not resolve is left out, the default stroke.
        const widthRef = isRef(p.width) ? tokenRef(p.width, 'length') : undefined;
        if (p.width !== undefined && typeof p.width !== 'number' && !isRef(p.width)) throw new Error(`bad width ${JSON.stringify(p.width)} for <line> (a stroke width in px, or a "$length")`);
        const lineDash = dashOf(p, 'line');
        reserve(11 + pts.length * 2);
        f[fi++] = OP.line;
        f[fi++] = pts.length;
        for (const pt of pts) {
          if (!Array.isArray(pt) || pt.length !== 2 || typeof pt[0] !== 'number' || typeof pt[1] !== 'number') {
            throw new Error(`bad point ${JSON.stringify(pt)} for <line> (an [x, y] pair)`);
          }
          f[fi++] = pt[0];
          f[fi++] = pt[1];
        }
        f[fi++] = widthRef !== undefined ? widthRef : typeof p.width === 'number' ? p.width : 1;
        f[fi++] = (p.curve ? 1 : 0) | (widthRef !== undefined ? 2 : 0) | (lineDash ? 4 : 0);
        if (lineDash) for (const n of lineDash) f[fi++] = n;
        props(p, el.key, false);
        return;
      }
      case 'cells': {
        // rows × cols cells as four entries each — codepoint, fg, bg,
        // flags — or five, with the underline's own colour (0 = fg,
        // backlog K4), in a Uint32Array or a plain array, row-major; the
        // stream carries four slots a cell (codepoint | flags << 21, fg,
        // bg, underline colour). The style rows ride the props pass; the
        // cursor names a cell to paint under its glyph.
        // A count of 0 — `rows = Math.floor(roomH / lineH)` in a pane
        // shorter than a line — is an empty grid, declared under its key
        // like any other; only a count left out (or not a number) is
        // refused (backlog RG160). A count reads as Lua's does: floored,
        // below 0 or NaN as 0, capped where the stream's slot is.
        const count = (v) => (typeof v !== 'number' ? null : v > 0 ? Math.min(Math.floor(v), 0xffffffff) : 0);
        const rows = count(p.rows);
        const cols = count(p.cols);
        if (rows == null || cols == null) throw new Error('<cells> needs rows and cols');
        const n = rows * cols;
        const cells = p.cells ?? (n === 0 ? [] : null);
        const per = cells != null && cells.length === n * 5 ? 5 : 4;
        if (cells == null || cells.length !== n * per) {
          throw new Error(`<cells> needs a cells array of ${n * 4} entries (four per cell) or ${n * 5} (five, with an underline colour) for ${rows}×${cols}, got ${cells?.length}`);
        }
        reserve(13 + n * 4);
        f[fi++] = OP.cells;
        f[fi++] = rows;
        f[fi++] = cols;
        const cur = Array.isArray(p.cursorAt) && p.cursorAt.length === 2 ? p.cursorAt : null;
        f[fi++] = cur ? 1 : 0;
        f[fi++] = cur ? cur[0] | 0 : 0;
        f[fi++] = cur ? cur[1] | 0 : 0;
        // The shape names come from the addon (`CellCursor::NAMES`), like
        // every other value table here; the literal that stood in for them
        // could drift (backlog AR40).
        const shape = p.cursorShape == null ? 0 : P.cellCursors.indexOf(p.cursorShape);
        if (shape < 0) throw new Error(`bad cursorShape ${JSON.stringify(p.cursorShape)} for <cells> (${P.cellCursors.join(' | ')})`);
        // A `$name` cursor colour rides as its index with shape bit 4 set
        // (v11); one that does not resolve is left out, the default.
        const cursorRef = isRef(p.cursorColor) ? tokenRef(p.cursorColor, 'color') : undefined;
        f[fi++] = shape | (cursorRef !== undefined ? 4 : 0);
        f[fi++] = cursorRef !== undefined ? cursorRef : p.cursorColor != null && !isRef(p.cursorColor) ? color(p.cursorColor) : 0xffffffff;
        // The absolute line row 0 is: what makes a selection in a
        // scrolling terminal keep its ends (ADR 0017, decision 4).
        f[fi++] = typeof p.originLine === 'number' ? p.originLine : 0;
        f[fi++] = n;
        for (let i = 0; i < n; i++) {
          const ch = cells[i * per] >>> 0;
          const flags = cells[i * per + 3] & 0xff;
          f[fi++] = (ch & 0x1fffff) + flags * 0x200000;
          f[fi++] = cells[i * per + 1] >>> 0;
          f[fi++] = cells[i * per + 2] >>> 0;
          f[fi++] = per === 5 ? cells[i * per + 4] >>> 0 : 0;
        }
        props(p, el.key, false);
        return;
      }
      case 'audio': {
        if (typeof p.src !== 'string') throw new Error('<audio> needs a src (an id from addSound)');
        const id = BigInt('0x' + p.src);
        f[fi++] = OP.audio;
        strRef(el.key == null ? null : String(el.key));
        f[fi++] = Number(id >> 32n);
        f[fi++] = Number(id & 0xffffffffn);
        // 4 is `finish`: removal releases the playback instead of stopping it.
        f[fi++] = (p.loop ? 1 : 0) | (p.paused ? 2 : 0) | (p.finish ? 4 : 0);
        f[fi++] = typeof p.volume === 'number' ? p.volume : -1;
        strRef(p.tag !== undefined ? JSON.stringify(p.tag) : null);
        return;
      }
      case 'titlebar': {
        const kids = el.children;
        const empty = kids == null || (Array.isArray(kids) && kids.length === 0);
        f[fi++] = OP.titlebar;
        strRef(p.title);
        f[fi++] = empty ? 0 : 1;
        if (!empty) {
          children(kids);
          reserve(4);
          f[fi++] = OP.close;
        }
        return;
      }
      case 'windowButtons':
        f[fi++] = OP.windowButtons;
        return;
      case 'menuBar':
        // The menu rides on the element, as one JSON blob: it nests, and
        // every row has five optional fields, so the addon parses it with
        // the same reader `openMenu`'s items go through rather than a
        // second hand-written stanza that could disagree with it.
        f[fi++] = OP.menuBar;
        strRef(JSON.stringify(p.menu ?? []));
        // The message a choice from the bar arrives as, `menu: {role,
        // item}` in it (ADR 0048); none (or null) and the bar posts nothing.
        strRef(p.onMenu == null ? null : JSON.stringify(p.onMenu));
        // A flags word (v25): 1 keeps the platform's standard menus
        // around these (`standardMenus`, ADR 0052).
        reserve(1);
        f[fi++] = p.standardMenus ? 1 : 0;
        return;
      case 'latencyGraph':
        f[fi++] = OP.latencyGraph;
        return;
      case 'latencyHud': {
        const at = Array.isArray(p.at) && p.at.length === 2 ? p.at : ['end', 'end'];
        f[fi++] = OP.latencyHud;
        f[fi++] = alignOf(at[0]);
        f[fi++] = alignOf(at[1]);
        return;
      }

      case undefined:
        throw new Error('element without a type — did it come from kui/jsx-runtime?');
      default:
        throw new Error(`unknown element <${el.type}>`);
    }
  }

  return {
    // `tokenMap` is the surface's `Map<name, { kind, index }>` from its
    // `setTokens` (`index.js`), or nothing for a surface that declared none
    // — the roles still resolve.
    //
    // `opts.shownTab` is the name of the declared devtools tab on show, or
    // nothing (ADR 0032): the one reading the driver takes before a
    // frame, so a `<devtoolsTab>`'s function child is called only then.
    encode(tree, tokenMap, opts) {
      fi = 0;
      ui = 0;
      layers = undefined;
      unknown = [];
      unknownTokens = [];
      names = new Map();
      tokens = tokenMap ?? null;
      shownTab = opts?.shownTab ?? null;
      lazyChoices = opts?.lazy ?? null;
      lazyAt = 0;
      reserve(96);
      f[fi++] = VERSION;
      f[fi++] = OP.root;
      try {
        if (tree != null && typeof tree === 'object' && !Array.isArray(tree) && tree.type === 'box') {
          checkProps('box', tree.props ?? {});
          props(tree.props ?? {}, null, true);
          children(tree.children);
        } else {
          f[fi++] = 0; // default column root, no props
          children(tree);
        }
        reserve(4);
        f[fi++] = OP.end;
        // `unknown` is the names this pass had no id for — `[element, name]`
        // pairs the caller hands to `warnUnknownProps` — and `unknownTokens`
        // the `$name`s the encoder's map holds as the other kind, `[name,
        // kind]` pairs for `warnUnknownTokens` (a name it does not hold
        // crosses by name, and the core raises its miss). Like the buffers,
        // both are valid until the next encode().
        return { stream: f.subarray(0, fi), strings: u.subarray(0, ui), layers, unknown, unknownTokens };
      } finally {
        // A later sibling can throw after a large drawing was collected.
        layers = undefined;
      }
    },
    // One `<text>` element and nothing else — what `measureText` sends, so
    // a measured label is flattened and its style read by the same code
    // that lowers the drawn one. `content` is what a `<text>` would hold
    // (strings, numbers, `<span>`s), `style` its props.
    encodeText(content, style, tokenMap) {
      fi = 0;
      ui = 0;
      unknown = [];
      unknownTokens = [];
      names = new Map();
      tokens = tokenMap ?? null;
      reserve(96);
      f[fi++] = VERSION;
      element({ type: 'text', props: style ?? {}, children: content });
      return { stream: f.subarray(0, fi), strings: u.subarray(0, ui), unknown, unknownTokens };
    },
    // How many role indices sit in front of the app's own, per kind: what
    // `index.js` adds to a declaration's position to get its wire index.
    roleCounts: { colors: COLOR_ROLES, lengths: LENGTH_ROLES },
    // Whether a name is a role's, under Node's spelling: what the core
    // refuses in a declaration (`reserved-token`), so `index.js` gives it
    // no index either — an index it took would shift every name after it.
    isRole: (name) => ROLE_TOKENS.has(name),
    // The kind a role is, or `undefined` for a name that is none: what a
    // derived token's source may be besides an earlier colour (ADR 0028).
    roleKind: (name) => ROLE_TOKENS.get(name)?.kind,
  };
}
