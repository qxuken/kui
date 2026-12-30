//! Folio 1, ABI 2. No host imports. A tick is a proposed transition, never
//! a side effect. Only the viewer can commit a draft or transmit a record.
use std::str;

const LIMIT: usize = 512 << 10;
static mut IN: [u8; LIMIT] = [0; LIMIT];
static mut OUT: [u8; LIMIT] = [0; LIMIT];

#[unsafe(no_mangle)]
pub extern "C" fn surface_abi() -> u32 {
    0x20000
}
#[unsafe(no_mangle)]
pub extern "C" fn inbox() -> *mut u8 {
    (&raw mut IN).cast()
}
#[unsafe(no_mangle)]
pub extern "C" fn outbox() -> *mut u8 {
    (&raw mut OUT).cast()
}

struct Read<'a>(&'a [u8]);
impl<'a> Read<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        a
    }
    fn byte(&mut self) -> u8 {
        self.take(1)[0]
    }
    fn int(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn number(&mut self) -> f64 {
        f64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    fn small(&mut self) -> &'a str {
        let n = self.byte();
        str::from_utf8(self.take(n as usize)).unwrap()
    }
    fn blob(&mut self) -> &'a [u8] {
        let n = self.int();
        self.take(n as usize)
    }
    fn text(&mut self) -> &'a str {
        str::from_utf8(self.blob()).unwrap()
    }
}
fn small(v: &mut Vec<u8>, s: &str) {
    v.push(s.len().try_into().unwrap());
    v.extend(s.as_bytes())
}
fn blob(v: &mut Vec<u8>, s: &[u8]) {
    v.extend((s.len() as u32).to_le_bytes());
    v.extend(s)
}
fn merge(old: &str, a: &str, b: &str) -> Option<String> {
    if a == old || a == b {
        return Some(b.to_owned());
    }
    if b == old {
        return Some(a.to_owned());
    }
    let (mut mine, mut theirs) = (a.split('\n'), b.split('\n'));
    let mut merged = String::new();
    for (i, x) in old.split('\n').enumerate() {
        let (y, z) = (mine.next()?, theirs.next()?);
        if i > 0 {
            merged.push('\n')
        }
        if y == x {
            merged.push_str(z)
        } else if z == x || y == z {
            merged.push_str(y)
        } else {
            return None;
        }
    }
    (mine.next().is_none() && theirs.next().is_none()).then_some(merged)
}
fn propose(mut input: Read) -> Vec<u8> {
    let (event, now, flags) = (input.byte(), input.number(), input.byte());
    let user = input.small();
    let mut saved = Read(input.blob());
    let mut session = Read(input.blob());
    let value = input.text();
    let mut record = Read(input.blob());
    let (action, version) = (input.small(), input.int());
    let (mut rev, mut base, mut mine, mut sent, mut conflict, mut author) =
        (0u32, "", String::new(), None, false, "");
    if !saved.0.is_empty() {
        rev = saved.int();
        base = saved.text();
        mine = saved.text().to_owned();
        let submitted = saved.text();
        let flag = saved.byte();
        conflict = flag == 1;
        if flag == 2 {
            sent = Some(submitted)
        }
        author = saved.small();
    }
    let (mut ready, mut pending, mut due) = (false, false, 0.);
    if !session.0.is_empty() {
        ready = session.byte() != 0;
        pending = session.byte() != 0;
        due = session.number();
    }
    if flags & 2 == 0 || event == b'O' {
        ready = false;
        pending = false
    }
    if flags & 4 != 0 {
        mine = value.to_owned();
        due = now + 0.32;
    }
    if conflict && version == rev && matches!(action, "use" | "both" | "keep") {
        match action {
            "use" => mine = base.to_owned(),
            "both" => mine = format!("{base}\n\n{mine}"),
            _ => (),
        }
        conflict = false;
        due = now;
    }
    let mut out = Vec::new();
    if event == b'O' {
        out.extend(b"FOLIO/01");
        small(&mut out, user)
    }
    if event == b'D' {
        let (kind, r, writer, other) = (record.byte(), record.int(), record.small(), record.text());
        if r >= rev && !(pending && kind == b'S') {
            if kind == b'A' || (sent == Some(other) && r == rev + 1 && writer == user) {
                conflict = false
            } else if conflict {
                conflict = mine != other
            } else if let Some(v) = merge(base, &mine, other) {
                mine = v
            } else {
                conflict = true
            }
            ready = true;
            rev = r;
            base = other;
            author = writer;
            sent = None;
            pending = false;
        }
    }
    let mut wake = 0.0_f64;
    if ready && !pending && !conflict && mine != base && mine.len() <= 60000 {
        if now < due {
            wake = due
        } else {
            out.push(b'W');
            out.extend(rev.to_le_bytes());
            blob(&mut out, mine.as_bytes());
            sent = Some(&mine);
            pending = true;
        }
    }
    let status = if mine.len() > 60000 {
        "Too large to share"
    } else if conflict {
        "Review changes"
    } else if flags & 1 == 0 {
        "Private draft"
    } else if !ready {
        "Waiting to reconnect"
    } else if pending {
        "Sending…"
    } else if mine != base {
        "Pending changes"
    } else {
        "In sync"
    };
    let count = mine
        .split(|c: char| c.is_ascii_whitespace() || c == '\u{b}')
        .filter(|s| !s.is_empty())
        .count();
    let mut detail = format!("{count} words   ·   v{rev}");
    if !author.is_empty() {
        detail.push_str("  /  ");
        detail.push_str(author)
    }
    let heading = if conflict {
        format!("Also edited by {author}  ·  Shared version {rev}")
    } else {
        String::new()
    };
    let shared = if !conflict {
        ""
    } else if base.is_empty() {
        "(empty)"
    } else {
        base
    };
    let mut draft = rev.to_le_bytes().to_vec();
    for s in [base, &mine, sent.unwrap_or("")] {
        blob(&mut draft, s.as_bytes())
    }
    draft.push(if sent.is_some() { 2 } else { conflict as u8 });
    small(&mut draft, author);
    let mut state = vec![ready as u8, pending as u8];
    state.extend(due.to_le_bytes());
    let mut reply = wake.to_le_bytes().to_vec();
    for bytes in [&draft, &state, &out] {
        blob(&mut reply, bytes)
    }
    reply.extend(rev.to_le_bytes());
    for (key, v) in [
        ("value", mine.as_str()),
        ("status", status),
        ("detail", &detail),
        ("conflict", &heading),
        ("shared", shared),
    ] {
        small(&mut reply, key);
        blob(&mut reply, v.as_bytes());
    }
    reply
}
#[unsafe(no_mangle)]
pub extern "C" fn tick(n: usize) -> usize {
    // The worker calls one instance serially with no host callbacks.
    assert!(n <= LIMIT);
    let reply = propose(Read(unsafe { std::slice::from_raw_parts(inbox(), n) }));
    assert!(reply.len() <= LIMIT);
    unsafe { std::ptr::copy_nonoverlapping(reply.as_ptr(), outbox(), reply.len()) }
    reply.len()
}
