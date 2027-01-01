//! Data-only UI declarations. No binding runtime, transport, or app callbacks.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Row,
    Column,
    Text,
    Edit,
    MenuBar,
    Component(String),
}

pub type ActionId = u32;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Action {
    pub id: ActionId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding: Option<Binding>,
}

/// Write the named event field into the component property before the next
/// local layout. Only drafts can survive a disconnection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    pub property: String,
    pub field: String,
    pub draft: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub props: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub events: BTreeMap<String, Action>,
    /// The empty name holds ordinary children.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub groups: BTreeMap<String, Vec<Node>>,
}

/// Speculative property values are separate from the last host document.
/// The sequence number is the viewer's, echoed after reducing the action.
#[derive(Default)]
pub struct LocalState {
    values: BTreeMap<ActionId, Edit>,
}
struct Edit {
    base: Value,
    value: Value,
    seq: u64,
    draft: bool,
    // At most one value in transit per binding. Coalesce intermediate edits.
    sent: Option<(u64, Value)>,
}

impl LocalState {
    pub fn write(
        &mut self,
        action: &Action,
        base: &Value,
        data: &Value,
        seq: u64,
        online: bool,
    ) -> bool {
        let Some(b) = &action.binding else {
            return false;
        };
        let Some(next) = data.get(&b.field) else {
            return false;
        };
        if (!online && !b.draft) || !(next.is_string() || next.is_number() || next.is_boolean()) {
            return false;
        }
        self.values
            .entry(action.id)
            .and_modify(|v| {
                v.seq = seq;
                v.value = next.clone();
            })
            .or_insert_with(|| Edit {
                seq,
                value: next.clone(),
                base: base.clone(),
                draft: b.draft,
                sent: None,
            });
        true
    }

    pub fn get(&self, id: ActionId) -> Option<&Value> {
        self.values.get(&id).map(|e| &e.value)
    }
    pub fn pending(&self) -> usize {
        self.values.len()
    }

    /// Flush before a dependent action such as Save, even if a previous
    /// edit is awaiting its reply. The host consumes operations in order.
    pub fn outgoing(&mut self, force: bool) -> Vec<(ActionId, u64, Value)> {
        let mut events = Vec::new();
        for (&id, e) in &mut self.values {
            if e.sent.as_ref().is_some_and(|(s, _)| !force || *s == e.seq) {
                continue;
            }
            e.sent = Some((e.seq, e.value.clone()));
            events.push((id, e.seq, e.value.clone()));
        }
        events.sort_by_key(|e| e.1);
        events
    }

    pub fn disconnect(&mut self) {
        self.values.retain(|_, e| e.draft);
    }

    /// Called on an authoritative snapshot. An acknowledgement for an
    /// earlier edit can advance the base, never the current draft.
    pub fn reconcile(
        &mut self,
        values: &BTreeMap<ActionId, Value>,
        ack: u64,
        reconnect: bool,
    ) -> Vec<ActionId> {
        let mut rejected = Vec::new();
        self.values.retain(|id, e| {
            let Some(value) = values.get(id) else {
                // An earlier replayed edit (e.g. a search filter) can
                // remove a later field after the first reconnect snapshot.
                if reconnect || (e.draft && e.seq > ack) {
                    rejected.push(*id);
                }
                return false;
            };
            if reconnect {
                if *value == e.value {
                    return false;
                }
                if *value != e.base && !e.sent.as_ref().is_some_and(|(_, v)| v == value) {
                    rejected.push(*id);
                    return false;
                }
                e.sent = None;
            } else if let Some((seq, _)) = &e.sent
                && *seq <= ack
            {
                if *seq == e.seq {
                    return false;
                }
                e.sent = None;
            }
            e.base = value.clone();
            true
        });
        rejected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn field(id: ActionId, draft: bool) -> Action {
        Action {
            id,
            binding: Some(Binding {
                property: "value".into(),
                field: "text".into(),
                draft,
            }),
        }
    }

    #[test]
    fn earlier_reply_does_not_overwrite_new_typing() {
        let mut s = LocalState::default();
        let query = field(3, true);
        let base = json!("");
        s.write(&query, &base, &json!({"text":"s"}), 1, true);
        assert_eq!(s.outgoing(false), vec![(3, 1, json!("s"))]);
        for (i, v) in ["sy", "syn", "sync"].iter().enumerate() {
            s.write(&query, &base, &json!({"text":v}), i as u64 + 2, true);
        }
        assert!(s.outgoing(false).is_empty());
        s.reconcile(&BTreeMap::from([(3, json!("s"))]), 1, false);
        assert_eq!(s.get(3), Some(&json!("sync")));
        assert_eq!(s.outgoing(false), vec![(3, 4, json!("sync"))]);
        s.reconcile(&BTreeMap::from([(3, json!("sync"))]), 4, false);
        assert_eq!(s.pending(), 0);
    }

    #[test]
    fn reconnect_does_not_repeat_an_accepted_draft_or_override_another_writer() {
        for (remote, expected, conflict) in [
            ("old", true, false),
            ("sent", true, false),
            ("offline", false, false),
            ("other", false, true),
        ] {
            let mut s = LocalState::default();
            let f = field(5, true);
            s.write(&f, &json!("old"), &json!({"text":"sent"}), 1, true);
            s.outgoing(false);
            s.disconnect();
            assert!(s.write(&f, &json!("old"), &json!({"text":"offline"}), 2, false));
            assert!(!s.write(
                &field(6, false),
                &json!("old"),
                &json!({"text":"ignored"}),
                3,
                false
            ));
            let conflicts = s.reconcile(&BTreeMap::from([(5, json!(remote))]), 0, true);
            assert_eq!(!conflicts.is_empty(), conflict);
            assert_eq!(!s.outgoing(false).is_empty(), expected);
        }
    }

    #[test]
    fn missing_field_reports_an_unrecoverable_offline_draft() {
        let mut s = LocalState::default();
        s.write(
            &field(7, true),
            &json!(""),
            &json!({"text":"edit"}),
            1,
            false,
        );
        assert_eq!(s.reconcile(&BTreeMap::new(), 0, true), [7]);
        assert_eq!(s.pending(), 0);
    }

    #[test]
    fn an_earlier_replayed_filter_can_hide_an_unconfirmed_edit() {
        let mut state = LocalState::default();
        for id in [1, 2] {
            state.write(
                &field(id, true),
                &json!(""),
                &json!({"text":"edit"}),
                u64::from(id),
                false,
            );
        }
        let before = BTreeMap::from([(1, json!("")), (2, json!(""))]);
        assert!(state.reconcile(&before, 0, true).is_empty());
        assert_eq!(state.outgoing(true).len(), 2);
        assert_eq!(state.reconcile(&BTreeMap::new(), 1, false), [2]);
        assert_eq!(state.pending(), 0);
    }

    #[test]
    fn save_flushes_edits_in_sequence_and_detach_discards_transient_controls() {
        let mut s = LocalState::default();
        let f = field(2, true);
        s.write(&f, &json!(""), &json!({"text":"first"}), 1, true);
        s.outgoing(false);
        s.write(&f, &json!(""), &json!({"text":"final"}), 2, true);
        s.write(
            &field(1, false),
            &json!(""),
            &json!({"text":"other"}),
            3,
            true,
        );
        assert_eq!(
            s.outgoing(true),
            vec![(2, 2, json!("final")), (1, 3, json!("other"))]
        );
        assert!(s.outgoing(true).is_empty());
        s.disconnect();
        assert_eq!(s.pending(), 1);
        s.reconcile(&BTreeMap::new(), 0, true);
        assert_eq!(s.pending(), 0);
    }
}
