//! Folio prototype, ABI 2 and 3. No host imports. A tick is a proposed transition, never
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
// FOLIO/02 prototype. Keep UTF-8 boundaries even when code points share bytes.
const RESUME: bool = cfg!(resume_sync);
const EDITS: bool = cfg!(incremental_sync);
fn splice<'a>(a: &str, b: &'a str) -> (usize, usize, &'a str) {
    let mut i = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    while !a.is_char_boundary(i) {
        i -= 1;
    }
    let mut j = a[i..]
        .bytes()
        .rev()
        .zip(b[i..].bytes().rev())
        .take_while(|(x, y)| x == y)
        .count();
    while !a.is_char_boundary(a.len() - j) {
        j -= 1;
    }
    (i, a.len() - j, &b[i..b.len() - j])
}

fn diff(out: &mut Vec<u8>, base: &str, mine: &str) {
    let range = |out: &mut Vec<u8>, offset, (start, end, text): (usize, usize, &str)| {
        out.extend(((offset + start) as u32).to_le_bytes());
        out.extend(((offset + end) as u32).to_le_bytes());
        blob(out, text.as_bytes());
    };
    let one = splice(base, mine);
    let marker = out.len();
    out.push(0);
    // For distant edits, try a smaller set of ranges in base coordinates.
    if one.2.len() >= 256 {
        let (mut offset, mut lines) = (0, mine.split('\n'));
        let mut aligned = true;
        for old in base.split('\n') {
            let Some(new) = lines.next() else {
                aligned = false;
                break;
            };
            if old != new {
                if out[marker] == 32 {
                    aligned = false;
                    break;
                }
                range(out, offset, splice(old, new));
                out[marker] += 1;
            }
            offset += old.len() + 1;
        }
        if aligned && lines.next().is_none() && out.len() - marker < 13 + one.2.len() {
            return;
        }
    }
    out.truncate(marker + 1);
    out[marker] = 1;
    range(out, 0, one);
}

fn replay(
    record: &mut Read,
    base: &mut String,
    sent: Option<&str>,
    user: &str,
    rev: u32,
    token: &[u8],
    target: u32,
) -> String {
    let from = record.int();
    assert!(from == rev && record.take(16) == token && target > rev && target - rev <= 32);
    let mut other = base.clone();
    for step in from + 1..=target {
        let who = record.small();
        let count = record.byte();
        assert!((1..=32).contains(&count));
        let mut next = String::with_capacity(other.len());
        let mut cursor = 0;
        for _ in 0..count {
            let (start, end, text) = (record.int() as usize, record.int() as usize, record.text());
            assert!(cursor <= start && start <= end && other.is_char_boundary(end));
            next.push_str(&other[cursor..start]);
            next.push_str(text);
            cursor = end;
        }
        next.push_str(&other[cursor..]);
        assert!(next.len() <= 60000);
        other = next;
        // Lost ACK followed by later commits. Preserve edits made since submit.
        if !RESUME && step == from + 1 && who == user && sent == Some(&other) {
            base.clone_from(&other);
        }
    }
    other
}

fn merge(old: &str, a: &str, b: &str) -> Option<String> {
    if a == old || a == b {
        return Some(b.to_owned());
    }
    if b == old {
        return Some(a.to_owned());
    }
    if EDITS {
        let (i, j, left) = splice(old, a);
        let (k, l, right) = splice(old, b);
        if j < k {
            return Some([&old[..i], left, &old[j..k], right, &old[l..]].concat());
        }
        if l < i {
            return Some([&old[..k], right, &old[l..i], left, &old[j..]].concat());
        }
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
    let candidate: &[u8] = if RESUME { input.take(32) } else { &[] };
    let mut expired = false;
    let mut rollback = 0u8;
    let mut point: &[u8] = &[0; 24];
    let mut head: &[u8] = &[0; 8];
    let mut operation: &[u8] = &[];
    let mut token: &[u8] = &[0; 16];
    let (mut rev, mut base, mut mine, mut sent, mut conflict, mut author) =
        (0u32, String::new(), String::new(), None, false, "");
    if !saved.0.is_empty() {
        rev = saved.int();
        base = saved.text().to_owned();
        mine = saved.text().to_owned();
        let submitted = saved.text();
        let flag = saved.byte();
        expired = flag == 3;
        conflict = flag == 1 || expired;
        if flag == 2 {
            sent = Some(submitted)
        }
        author = saved.small();
        if EDITS {
            token = saved.take(16);
            if RESUME && sent.is_some() {
                operation = saved.take(32);
            }
            if RESUME && !saved.0.is_empty() {
                head = saved.take(8);
                if !saved.0.is_empty() {
                    point = saved.take(24);
                }
            }
        }
    }
    let (mut ready, mut pending, mut due) = (false, false, 0.);
    if !session.0.is_empty() {
        let state = session.byte();
        rollback = if state >= 2 { state } else { 0 };
        ready = state == 1;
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
    if conflict
        && version == rev
        && matches!(action, "use" | "both" | "keep")
        && (action != "both" || base.len() + 2 + mine.len() <= 131072)
    {
        match action {
            "use" => mine = base.to_owned(),
            "both" => mine = format!("{base}\n\n{mine}"),
            _ => (),
        }
        conflict = false;
        expired = false;
        due = now;
    }
    let mut out = Vec::new();
    if event == b'O' {
        out.extend(if RESUME {
            b"FOLIO/06"
        } else if EDITS {
            b"FOLIO/02"
        } else {
            b"FOLIO/01"
        });
        small(&mut out, user);
        if EDITS {
            out.extend(rev.to_le_bytes());
            out.extend(token);
        }
        if RESUME {
            out.extend(point);
            if sent.is_some() {
                out.push(b'?');
                out.extend(operation);
                if RESUME {
                    out.extend(head);
                }
            } else if rev > 0 && !conflict && mine != base && mine.len() <= 60000 {
                out.push(b'+');
                operation = candidate;
                out.extend(operation);
                if RESUME {
                    out.extend(head);
                }
                diff(&mut out, &base, &mine);
                sent = Some(&mine);
                pending = true;
            }
        }
    }
    if event == b'D' && RESUME && matches!(record.0, b"B" | b"C" | b"X") {
        rollback = match record.0 {
            b"C" => 3,
            b"X" => 4,
            _ => 2,
        };
        ready = false;
        pending = false;
    } else if event == b'D' {
        rollback = 0;
        let (kind, r) = (record.byte(), record.int());
        // A stale submission gets an ordered rejection with all missing edits.
        if (EDITS || r >= rev) && !(pending && kind == b'S') {
            let id = if EDITS { record.take(16) } else { token };
            let writer = record.small();
            let other = if EDITS {
                assert!(
                    matches!(kind, b'A' | b'R' | b'S')
                        || (RESUME && matches!(kind, b'K' | b'U' | b'E' | b'N'))
                );
                let text = match record.byte() {
                    b'=' if kind == b'A' => {
                        assert!(pending && r == rev + 1);
                        sent.unwrap().to_owned()
                    }
                    b'=' => {
                        assert!(r == rev && token == id);
                        base.clone()
                    }
                    b'F' => record.text().to_owned(),
                    b'P' => replay(&mut record, &mut base, sent, user, rev, token, r),
                    _ => unreachable!(),
                };
                if RESUME && kind != b'S' {
                    assert!(sent.is_some() && record.take(32) == operation && record.int() <= r);
                }
                if RESUME {
                    head = record.take(8);
                    point = record.take(24);
                }
                assert!(record.0.is_empty() && text.len() <= 60000);
                text
            } else {
                record.text().to_owned()
            };
            token = id;
            // An integrated proposal moves the merge base to the submitted
            // value. An expired receipt cannot safely resolve an uncertain write.
            if kind == b'K' {
                base = sent.unwrap().to_owned();
            }
            if kind == b'E' || expired {
                expired = true;
                conflict = true;
            } else if kind == b'U' {
                conflict = mine != other;
            } else if kind == b'A'
                || (!RESUME && sent == Some(&other) && r == rev + 1 && writer == user)
            {
                conflict = false
            } else if conflict {
                conflict = mine != other
            } else if let Some(v) = merge(&base, &mine, &other).filter(|v| v.len() <= 131072) {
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
            if EDITS {
                out.extend(token);
                operation = candidate;
                out.extend(operation);
                if RESUME {
                    out.extend(head);
                }
                diff(&mut out, &base, &mine);
            } else {
                blob(&mut out, mine.as_bytes());
            }
            sent = Some(&mine);
            pending = true;
        }
    }
    let status = if rollback == 3 {
        "Client saw newer or different history"
    } else if rollback == 4 {
        "History unavailable · Draft held"
    } else if rollback != 0 {
        "Database rollback · Draft held"
    } else if expired {
        "Receipt expired · Review"
    } else if mine.len() > 60000 {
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
    if rollback != 0 || expired {
        detail.push_str("  /  ");
        detail.push_str(status);
    }
    let heading = if conflict && base.len() + 2 + mine.len() > 131072 {
        "Shorten the draft to keep both (128 KiB limit)".to_owned()
    } else if expired {
        "Outcome unknown. Compare before sending again.".to_owned()
    } else if conflict {
        format!("Also edited by {author}  ·  Shared version {rev}")
    } else {
        String::new()
    };
    let shared = if !conflict {
        ""
    } else if base.is_empty() {
        "(empty)"
    } else {
        base.as_str()
    };
    let mut draft = rev.to_le_bytes().to_vec();
    for s in [base.as_str(), &mine, sent.unwrap_or("")] {
        blob(&mut draft, s.as_bytes())
    }
    draft.push(if sent.is_some() {
        2
    } else if expired {
        3
    } else {
        conflict as u8
    });
    small(&mut draft, author);
    if EDITS {
        draft.extend(token);
        if sent.is_some() {
            draft.extend(operation);
        }
    }
    if RESUME {
        draft.extend(head);
        draft.extend(point);
    }
    let mut state = vec![
        if rollback != 0 { rollback } else { ready as u8 },
        pending as u8,
    ];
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
