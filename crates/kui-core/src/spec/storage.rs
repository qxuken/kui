//! A builder receives its properties before it knows its node or Core.
//! Take boxes from the discarded tree, and share its short, immutable names
//! by exact text during the next build. Neither node order nor identity is
//! required. Interleaved builds can displace one another's spare storage.

use super::{AccessSpec, AnimSpec, EventSpec, InteractSpec, Label, NodeSpec};
use std::cell::RefCell;

// Carry a thousand-row frame across the rebuild. Idle windows keep only
// the original small pool, even after a large view disappears.
const MAX_BOXES: usize = 1024;
const IDLE_BOXES: usize = 256;
const MAX_NAMES: usize = 1024;
const BUCKETS: usize = 8;
const SEARCH: usize = 32;
const MAX_BYTES: usize = 256;

#[derive(Default)]
#[allow(clippy::vec_box)] // NodeSpec needs the individual allocations back.
pub(super) struct Spare {
    pub(super) access: Vec<Box<AccessSpec>>,
    pub(super) events: Vec<Box<EventSpec>>,
    pub(super) interact: Vec<Box<InteractSpec>>,
    pub(super) anim: Vec<Box<AnimSpec>>,
    names: [Vec<Label>; BUCKETS],
    requested: bool,
}

thread_local! {
    static SPARE: RefCell<Spare> = RefCell::default();
}

// Drop handlers (including their message buffers), rules and animation
// data at the normal tree boundary. Only an empty group can outlive it.
fn save<T: Default>(pool: &mut Vec<Box<T>>, slot: &mut Option<Box<T>>) {
    if let Some(mut group) = slot.take()
        && pool.len() < MAX_BOXES
    {
        *group = T::default();
        pool.push(group);
    }
}

pub(crate) fn recycle(specs: &mut [NodeSpec]) {
    let _ = SPARE.try_with(|cell| {
        let mut spare = cell.borrow_mut();
        // Clones and replay can populate a tree without ever asking for
        // spare boxes. Skip the walk in that case. This is just a demand
        // hint: interleaved windows can miss a chance to reuse storage.
        if !std::mem::take(&mut spare.requested) {
            return;
        }
        spare.names.iter_mut().for_each(Vec::clear);
        // Reverse both orders so the usual declaration takes the last
        // string and the last box without hashing or cloning an Arc.
        let mut remaining = MAX_NAMES;
        for spec in specs.iter_mut().rev() {
            save(&mut spare.events, &mut spec.events);
            save(&mut spare.interact, &mut spec.interact);
            save(&mut spare.anim, &mut spec.anim);
            if spare.access.len() == MAX_BOXES {
                continue;
            }
            let Some(mut access) = spec.access.take() else {
                continue;
            };
            for name in [
                access.value_text.take(),
                access.description.take(),
                access.label.take(),
            ]
            .into_iter()
            .flatten()
            {
                let bucket = &mut spare.names[name.len() % BUCKETS];
                if name.len() <= MAX_BYTES && remaining > 0 {
                    remaining -= 1;
                    bucket.push(name);
                }
            }
            // Drop virtual editor lines too. No semantic state belongs to
            // the next owner, even when it only sets a single flag.
            *access = AccessSpec::EMPTY;
            spare.access.push(access);
        }
    });
}

pub(crate) fn finish() {
    let _ = SPARE.try_with(|cell| {
        let mut spare = cell.borrow_mut();
        spare.names.iter_mut().for_each(Vec::clear);
        spare.events.truncate(IDLE_BOXES);
        spare.interact.truncate(IDLE_BOXES);
        spare.anim.truncate(IDLE_BOXES);
        spare.access.truncate(IDLE_BOXES);
    });
}

pub(super) fn take<T: Default>(pop: impl FnOnce(&mut Spare) -> Option<Box<T>>) -> Box<T> {
    SPARE
        .try_with(|cell| {
            let mut spare = cell.borrow_mut();
            spare.requested = true;
            pop(&mut spare)
        })
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub(super) fn label(text: impl AsRef<str> + Into<Label>) -> Label {
    let name = text.as_ref();
    if name.len() <= MAX_BYTES
        && let Ok(Some(shared)) = SPARE.try_with(|cell| {
            let names = &mut cell.borrow_mut().names[name.len() % BUCKETS];
            // A moved row or an omitted field may change the order. Bound
            // the search even when every name in a large list changes.
            let start = names.len().saturating_sub(SEARCH);
            let i = start + names[start..].iter().rposition(|old| &**old == name)?;
            Some(names.swap_remove(i))
        })
    {
        return shared;
    }
    text.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_discard_is_bounded_and_shrinks_when_the_next_build_finishes() {
        let mut specs: Vec<_> = (0..MAX_BOXES + 100)
            .map(|_| {
                NodeSpec::row()
                    .label("temporary")
                    .hover_bg(crate::Color::WHITE)
            })
            .collect();
        recycle(&mut specs);
        SPARE.with(|spare| {
            let spare = spare.borrow();
            assert_eq!(spare.interact.len(), MAX_BOXES);
            assert_eq!(spare.access.len(), MAX_BOXES);
            assert_eq!(spare.names.iter().map(Vec::len).sum::<usize>(), MAX_NAMES);
        });
        finish();
        SPARE.with(|spare| {
            let spare = spare.borrow();
            assert_eq!(spare.interact.len(), IDLE_BOXES);
            assert_eq!(spare.access.len(), IDLE_BOXES);
            assert!(spare.names.iter().all(Vec::is_empty));
        });
    }

    #[test]
    fn cloned_specs_skip_collection_until_a_builder_requests_storage() {
        let template = NodeSpec::row().hover_bg(crate::Color::WHITE);
        // Finish the frame that built the template. Subsequent frames
        // only clone it, without requesting a box from the builder pool.
        let mut tree = [template.clone()];
        recycle(&mut tree);
        let mut cloned = [template.clone()];
        recycle(&mut cloned);
        assert!(cloned[0].interact.is_some());

        let mut built = [NodeSpec::row().hover_bg(crate::Color::WHITE)];
        recycle(&mut built);
        assert!(built[0].interact.is_none());
    }
}
