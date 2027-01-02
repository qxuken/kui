//! Retained worker protocol. The next turn either accepts the last proposal
//! by naming its revision, or names the older committed revision to discard it.
use super::{
    Body, Effects, Node, Reply, Request, Snapshot, Turn, Value, invalid, io, packed, unpack,
};
use crate::remote::document::{
    PACKED,
    checkpoint::{Delta, edges},
};
use serde::{Deserialize, Serialize};

pub(crate) const FAULT: &[u8] = b"KUI-FAULT-BEFORE-REPLY";

#[derive(Serialize, Deserialize)]
struct Range {
    start: usize,
    end: usize,
    insert: String,
}
impl Range {
    fn between(a: &str, b: &str) -> Self {
        let (mut start, mut back) = edges(a.as_bytes(), b.as_bytes());
        while !a.is_char_boundary(start) {
            start -= 1;
        }
        while !a.is_char_boundary(a.len() - back) {
            back -= 1;
        }
        Self {
            start,
            end: a.len() - back,
            insert: b[start..b.len() - back].to_owned(),
        }
    }
    fn apply(self, mut text: String) -> io::Result<String> {
        if self.start > self.end
            || !text.is_char_boundary(self.start)
            || !text.is_char_boundary(self.end)
        {
            return Err(invalid("bad UTF-8 edit range"));
        }
        text.replace_range(self.start..self.end, &self.insert);
        if text.len() > 131072 {
            return Err(invalid("edit exceeds recovery limit"));
        }
        Ok(text)
    }
}
fn editor(node: &Node) -> Option<&Value> {
    if node.kind == kui_document::Kind::Edit {
        return node.props.get("value");
    }
    node.groups.values().flatten().find_map(editor)
}
fn project(node: &mut Node, text: &str) -> bool {
    if node.kind == kui_document::Kind::Edit {
        node.props
            .insert("value".into(), Value::String(text.to_owned()));
        return true;
    }
    node.groups
        .values_mut()
        .flatten()
        .any(|child| project(child, text))
}
pub(super) fn edit(old: &Node, new: &str) -> io::Result<Value> {
    let before = editor(old)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("no editor"))?;
    serde_json::to_value(Range::between(before, new)).map_err(invalid)
}

#[derive(Serialize, Deserialize)]
struct Proposal {
    base: u64,
    view: Snapshot<Body>,
    changes: Delta,
    wake: f64,
    version: u32,
    #[serde(with = "serde_bytes")]
    send: Vec<u8>,
}
struct Revision {
    id: u64,
    root: Node,
    checkpoint: Vec<u8>,
    session: Vec<u8>,
}
#[derive(Default)]
pub(super) struct WorkerState {
    accepted: Option<Revision>,
    proposed: Option<Revision>,
    seed: Vec<u8>,
    projection: Option<String>,
    fault: bool,
}
impl WorkerState {
    pub fn prepare(&mut self, t: &mut Turn, editor_id: u32) -> io::Result<()> {
        self.fault = t.retain == 2;
        self.projection = None;
        if t.base == 0 {
            self.accepted = None;
            self.proposed = None;
            self.seed = t.draft.clone();
            return Ok(());
        }
        if let Some(p) = self.proposed.take()
            && p.id == t.base
        {
            self.accepted = Some(p);
        }
        let prev = self
            .accepted
            .as_ref()
            .filter(|r| r.id == t.base)
            .ok_or_else(|| invalid("unknown retained revision"))?;
        if !t.draft.is_empty() || !t.session.is_empty() {
            return Err(invalid("unexpected seed"));
        }
        t.draft = prev.checkpoint.clone();
        if t.event != b'C' {
            t.session = prev.session.clone();
        }
        if let Some(Request::Invoke { id, data, .. }) = &mut t.request
            && *id == editor_id
        {
            let old = editor(&prev.root)
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("no editor"))?;
            let change: Range = serde_json::from_value(data.take()).map_err(invalid)?;
            let new = change.apply(old.to_owned())?;
            *data = serde_json::json!({"text":new});
            self.projection = Some(new);
        }
        Ok(())
    }
    pub fn propose(&mut self, id: u64, root: Node, effects: Effects) -> io::Result<Vec<u8>> {
        let prev = self.accepted.as_ref();
        let base = prev.map_or(0, |r| r.id);
        // The viewer already owns the submitted text. Patch relative to
        // that projection so only a correction needs to echo the string.
        let mut projected;
        let old = if let (Some(p), Some(text)) = (prev, self.projection.take()) {
            projected = p.root.clone();
            project(&mut projected, &text);
            Some(&projected)
        } else {
            prev.map(|r| &r.root)
        };
        let body = Body::next(old, &root, base, true);
        let changes = Delta::between(prev.map_or(&self.seed, |p| &p.checkpoint), &effects.save);
        let reply = Proposal {
            base,
            view: Snapshot {
                revision: None,
                session: 1,
                id,
                ack: id,
                last_rejected: None,
                stamp: 0,
                offer: None,
                root: body,
            },
            changes,
            wake: effects.wake,
            version: effects.version,
            send: effects.send,
        };
        self.proposed = Some(Revision {
            id,
            root,
            checkpoint: effects.save,
            session: effects.session,
        });
        self.seed.clear();
        // The pump kills this process before any proposal reaches the viewer.
        if self.fault {
            return Ok(FAULT.to_vec());
        }
        packed(&reply)
    }
}

pub(super) fn receive(
    bytes: &[u8],
    base: u64,
    draft: &[u8],
    old: &mut Option<Snapshot>,
    edited: Option<&str>,
) -> io::Result<Reply> {
    let r: Proposal = unpack(
        bytes
            .strip_prefix(PACKED)
            .ok_or_else(|| invalid("bad retained reply"))?,
    )?;
    if r.base != base || (base == 0 && !matches!(r.view.root, Body::Full(_))) {
        return Err(invalid("wrong retained base"));
    }
    if let (Some(old), Some(text)) = (old, edited) {
        project(&mut old.root, text);
    }
    Ok(Reply {
        view: r.view,
        effects: Effects {
            save: r.changes.apply(draft, 262144)?,
            session: Vec::new(),
            send: r.send,
            wake: r.wake,
            version: r.version,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_boundaries_are_valid_even_for_shared_utf8_bytes() {
        for a in ["", "🙂", "A 🌊 B", "A 🌋 B", "café", "e\u{301}", "織"] {
            for b in ["", "🙃", "A 🌋 B", "A 🌊 B", "cafè", "e", "識"] {
                assert_eq!(Range::between(a, b).apply(a.into()).unwrap(), b);
            }
        }
        let split = Range {
            start: 1,
            end: 2,
            insert: String::new(),
        };
        assert!(split.apply("🌊".into()).is_err());
    }
}
