//! Opt-in deltas for ordered document streams. A negotiated first frame can
//! reference the last applied guest root. Patches refer to the preceding published revision, never to
//! client-side drafts or a frame skipped by the host's credit limit.
use super::{MAX_DOCUMENT, Snapshot, invalid};
use kui_document::Node;
use serde::{Deserialize, Serialize};
use std::io;

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Body {
    Full(Node),
    Delta { base: u64, edit: Edit },
    Resume { from: u64, change: Option<Edit> },
}

#[derive(Serialize, Deserialize)]
pub(super) enum Edit {
    Replace(Node),
    Properties(std::collections::BTreeMap<String, serde_json::Value>),
    Children(Vec<(usize, Edit)>),
    Slots(Vec<(String, usize, Edit)>),
    // A rolling log adds one row at the front and may expire its oldest.
    Prepend { row: Node, trim: bool },
}

impl Edit {
    fn between(old: &Node, new: &Node, slots: bool) -> Self {
        // A collection reply usually changes only one property. Keep its
        // card template, immutable descriptors and action IDs on the peer.
        if old.kind == new.kind
            && old.events == new.events
            && old.props != new.props
            && old.props.keys().eq(new.props.keys())
            && old.groups == new.groups
        {
            return Self::Properties(
                new.props
                    .iter()
                    .filter(|(key, value)| old.props.get(*key) != Some(*value))
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            );
        }
        if old.kind == new.kind
            && old.props == new.props
            && old.events == new.events
            && old.groups.len() == 1
            && new.groups.len() == 1
            && let (Some(a), Some(b)) = (old.groups.get(""), new.groups.get(""))
        {
            if let Some((row, rest)) = b.split_first()
                && (b.len() == a.len() || rest.len() == a.len())
                && a.starts_with(rest)
                && !rest.is_empty()
            {
                return Self::Prepend {
                    row: row.clone(),
                    trim: a.len() == b.len(),
                };
            }
            if a.len() == b.len() {
                return Self::Children(
                    a.iter()
                        .zip(b)
                        .enumerate()
                        .filter(|(_, (before, after))| before != after)
                        .map(|(i, (before, after))| (i, Self::between(before, after, slots)))
                        .collect(),
                );
            }
        }
        // Named slots (e.g. both panes of a split) used to force a
        // replacement of the entire component on every text edit.
        if slots
            && old.kind == new.kind
            && old.props == new.props
            && old.events == new.events
            && !old.groups.is_empty()
            && old.groups.keys().eq(new.groups.keys())
        {
            let mut changes = Vec::new();
            for (name, a) in &old.groups {
                let b = &new.groups[name];
                if a.len() != b.len() {
                    return Self::Replace(new.clone());
                }
                for (index, (before, after)) in a.iter().zip(b).enumerate() {
                    if before != after {
                        changes.push((name.clone(), index, Self::between(before, after, slots)));
                    }
                }
            }
            return Self::Slots(changes);
        }
        Self::Replace(new.clone())
    }

    fn apply(self, target: &mut Node) -> io::Result<()> {
        match self {
            Self::Replace(n) => *target = n,
            Self::Properties(changes) => {
                for (key, value) in changes {
                    *target
                        .props
                        .get_mut(&key)
                        .ok_or_else(|| invalid("missing property"))? = value;
                }
            }
            Self::Slots(changes) => {
                for (slot, index, edit) in changes {
                    let child = target
                        .groups
                        .get_mut(&slot)
                        .and_then(|rows| rows.get_mut(index))
                        .ok_or_else(|| invalid("missing slot child"))?;
                    edit.apply(child)?;
                }
            }
            Self::Children(changes) => {
                let rows = target
                    .groups
                    .get_mut("")
                    .ok_or_else(|| invalid("missing children"))?;
                for (index, edit) in changes {
                    edit.apply(
                        rows.get_mut(index)
                            .ok_or_else(|| invalid("missing child"))?,
                    )?;
                }
            }
            Self::Prepend { row, trim } => {
                let rows = target
                    .groups
                    .get_mut("")
                    .ok_or_else(|| invalid("missing list"))?;
                if trim {
                    rows.pop().ok_or_else(|| invalid("empty list"))?;
                }
                rows.insert(0, row);
            }
        }
        Ok(())
    }
}

impl Body {
    pub(super) fn resume(from: u64, old: &Node, new: &Node) -> Option<Self> {
        let edit = Edit::between(old, new, true);
        if matches!(edit, Edit::Replace(_)) {
            return None;
        }
        Some(Self::Resume {
            from,
            change: Some(edit),
        })
    }

    pub(super) fn next(previous: Option<&Node>, root: &Node, base: u64, slots: bool) -> Self {
        match previous {
            None => Self::Full(root.clone()),
            Some(old) => Self::Delta {
                base,
                edit: Edit::between(old, root, slots),
            },
        }
    }
}

impl Snapshot<Body> {
    pub(super) fn expand(self, previous: Option<Snapshot>) -> io::Result<Snapshot> {
        self.expand_with(previous, None)
    }
    fn expand_with(
        self,
        previous: Option<Snapshot>,
        retained: Option<std::sync::Arc<Snapshot>>,
    ) -> io::Result<Snapshot> {
        let root = match self.root {
            Body::Resume { from, change } => {
                let old = retained
                    .filter(|old| {
                        previous.is_none()
                            && self.id == 1
                            && self.ack == 0
                            && old.session == self.session
                            && old.revision == Some(from)
                            && self.revision.is_some_and(|to| {
                                if change.is_none() {
                                    to == from
                                } else {
                                    to > from
                                }
                            })
                    })
                    .ok_or_else(|| invalid("wrong retained document base"))?;
                let mut root = old.root.clone();
                if let Some(edit) = change {
                    edit.apply(&mut root)?;
                }
                root
            }
            Body::Full(root) => root,
            Body::Delta { base, edit } => {
                let old = previous
                    .filter(|p| p.id == base && p.session == self.session)
                    .ok_or_else(|| invalid("wrong patch base"))?;
                let mut root = old.root;
                edit.apply(&mut root)?;
                root
            }
        };
        // A full MessagePack root can grow when serialized to JSON.
        // It must fit the same reconstruction budget as the next edit.
        if serde_json::to_vec(&root).map_err(invalid)?.len() > MAX_DOCUMENT {
            return Err(invalid("expanded document too large"));
        }
        Ok(Snapshot {
            revision: self.revision,
            session: self.session,
            offer: self.offer,
            id: self.id,
            ack: self.ack,
            last_rejected: self.last_rejected,
            stamp: self.stamp,
            root,
        })
    }
}

// One base per socket, owned by its decoder thread. The UI only sees
// complete authoritative documents after the simulated network delay.
pub(super) fn decoder(
    mut retained: Option<std::sync::Arc<Snapshot>>,
) -> impl FnMut(&[u8]) -> io::Result<Snapshot> {
    let mut previous = None;
    move |bytes| {
        let frame =
            Snapshot::<Body>::decode(bytes)?.expand_with(previous.take(), retained.take())?;
        previous = Some(frame.clone());
        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_cursor_only_seeds_the_first_frame_and_never_mutates_the_displayed_base() {
        let node = |value: &str| {
            serde_json::from_value::<Node>(json!({"kind":"Text","props":{"value":value}})).unwrap()
        };
        let frame = |id, revision, root| Snapshot {
            session: u64::MAX,
            id,
            revision: Some(revision),
            ack: 0,
            stamp: 0,
            last_rejected: None,
            offer: None,
            root,
        };
        let old = std::sync::Arc::new(frame(19, 7, Body::Full(node("old"))).expand(None).unwrap());
        let changed = frame(1, 8, Body::resume(7, &old.root, &node("new")).unwrap())
            .encode()
            .unwrap();
        let same = frame(
            1,
            7,
            Body::Resume {
                from: 7,
                change: None,
            },
        )
        .encode()
        .unwrap();
        let fresh = || decoder(Some(old.clone()));
        assert_eq!(fresh()(&same[4..]).unwrap().root, old.root);
        assert!(decoder(None)(&changed[4..]).is_err());
        let mut stream = fresh();
        let root = stream(&changed[4..]).unwrap().root;
        assert_eq!(root, node("new"));
        let next = frame(2, 9, Body::next(Some(&root), &node("third"), 1, false))
            .encode()
            .unwrap();
        assert_eq!(stream(&next[4..]).unwrap().root, node("third"));
        assert!(stream(&same[4..]).is_err());
        assert_eq!(old.root, node("old"));
        for (epoch, id, from, to, ack) in [
            (1, 1, 7, 7, 0),
            (u64::MAX, 2, 7, 7, 0),
            (u64::MAX, 1, 6, 6, 0),
            (u64::MAX, 1, 7, 8, 0),
            (u64::MAX, 1, 7, 7, 1),
        ] {
            let mut bad = frame(id, to, Body::Resume { from, change: None });
            bad.session = epoch;
            bad.ack = ack;
            assert!(fresh()(&bad.encode().unwrap()[4..]).is_err());
        }
        let reset = frame(1, 1, Body::Full(node("reset"))).encode().unwrap();
        assert_eq!(fresh()(&reset[4..]).unwrap().root, node("reset"));
    }

    #[test]
    fn binary_roots_and_edits_share_the_expanded_budget() {
        let node = |text: String| -> Node {
            serde_json::from_value(json!({"kind":"Text","props":{"text":text}})).unwrap()
        };
        let frame = |root| Snapshot {
            revision: None,
            session: 1,
            id: 2,
            ack: 0,
            last_rejected: None,
            stamp: 0,
            offer: None,
            root,
        };
        let overhead = serde_json::to_vec(&node(String::new())).unwrap().len();
        // Each escaped backslash saves one byte in MessagePack.
        // Leave room for the snapshot header while hitting the root limit.
        let exact = node("\\".repeat(1024) + &"a".repeat(MAX_DOCUMENT - overhead - 2048));
        assert_eq!(serde_json::to_vec(&exact).unwrap().len(), MAX_DOCUMENT);
        let wire = frame(Body::Full(exact)).binary(false).unwrap();
        let payload =
            crate::remote::read_packet(&mut wire.as_slice(), super::super::PACKED_LIMIT).unwrap();
        let previous = decoder(None)(&payload).unwrap();
        let large = node("\\".repeat(MAX_DOCUMENT / 2));
        let wire = frame(Body::Full(large.clone())).binary(false).unwrap();
        assert!(decoder(None)(&wire[4..]).is_err());
        let delta = frame(Body::Delta {
            base: 2,
            edit: Edit::Replace(large),
        });
        assert!(delta.expand(Some(previous)).is_err());
        let oversized = frame(Body::Full(node("a".repeat(MAX_DOCUMENT))));
        assert!(oversized.binary(false).is_err());
        assert!(oversized.binary(true).is_err());
        use super::super::resources::Frame;
        let reset = Frame::Routed(7, Some(Box::new(Frame::View(oversized))))
            .encode()
            .unwrap();
        assert_eq!(&reset[4..], b"KMX1\x07\0\0\0");
    }

    #[test]
    fn nested_slot_edits_round_trip_over_socket_and_worker() {
        let tree = |name: &str| -> Node {
            serde_json::from_value(json!({
                "kind":{"Component":"kit/split"},
                "groups":{"first":[{"kind":"Text","props":{"text":"unchanged"}}],
                    "second":[{"kind":{"Component":"kit/text_field"},
                        "events":{"change":{"id":5,"binding":{"property":"value","field":"text","draft":true}}},
                        "props":{"value":name}}]}
            })).unwrap()
        };
        let first = tree("Home");
        let last = tree("Voyage 🌊");
        assert!(matches!(
            Edit::between(&first, &last, false),
            Edit::Replace(_)
        ));
        assert!(matches!(Edit::between(&first, &last, true), Edit::Slots(_)));
        for compress in [false, true] {
            let mut read = decoder(None);
            for (base, node, old) in [(0, &first, None), (1, &last, Some(&first))] {
                let wire = Snapshot {
                    revision: None,
                    session: u64::MAX,
                    id: base + 1,
                    ack: base,
                    last_rejected: None,
                    stamp: 0,
                    offer: None,
                    root: Body::next(old, node, base, true),
                }
                .binary(compress)
                .unwrap();
                let data = &wire[4..];
                if base == 1 {
                    assert!(decoder(None)(data).is_err());
                }
                assert_eq!(read(data).unwrap().root, *node);
            }
        }
        let invalid = Edit::Slots(vec![("missing".to_owned(), 0, Edit::Replace(last))]);
        assert!(invalid.apply(&mut first.clone()).is_err());
    }

    #[test]
    fn changing_a_reply_keeps_the_item_template() {
        let mut before: Node = serde_json::from_value(json!({
            "kind":{"Component":"kui/collection"},
            "props":{"key":"records","reply":{"count":5}},
            "groups":{"item":[{"kind":"Text","props":{"bind":"text"}}]}
        }))
        .unwrap();
        let mut after = before.clone();
        after.props.insert("reply".into(), json!({"count":6}));
        let edit = Edit::between(&before, &after, false);
        assert_eq!(
            serde_json::to_value(&edit).unwrap(),
            json!({"Properties":{"reply":{"count":6}}})
        );
        edit.apply(&mut before).unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn rolling_log_survives_wire_round_trip_and_requires_its_base() {
        let log = |values: &[u32]| -> Node {
            let rows: Vec<_> = values
                .iter()
                .map(|v| json!({"kind":"Text","props":{"value":v}}))
                .collect();
            serde_json::from_value(json!({"kind":"Column","groups":{"":rows}})).unwrap()
        };
        let mut read = decoder(None);
        let mut previous = None;
        for (base, rows) in [
            (0, vec![1]),
            (1, vec![2, 1]),
            (2, vec![3, 2]),
            (3, vec![3, 4]),
            (4, vec![]),
        ] {
            let root = log(&rows);
            let body = Body::next(previous.as_ref(), &root, base, false);
            if base == 1 || base == 2 {
                assert!(matches!(
                    body,
                    Body::Delta {
                        edit: Edit::Prepend { .. },
                        ..
                    }
                ));
            }
            let packet = Snapshot {
                revision: None,
                session: 7,
                offer: None,
                id: base + 1,
                ack: base,
                last_rejected: None,
                stamp: 0,
                root: body,
            }
            .encode()
            .unwrap();
            let rebuilt = read(&packet[4..]).unwrap();
            assert_eq!(rebuilt.root, root);
            assert_eq!(rebuilt.ack, base);
            if base > 0 {
                assert!(decoder(None)(&packet[4..]).is_err());
            }
            previous = Some(root);
        }
    }
}
