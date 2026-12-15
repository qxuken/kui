//! Storage shared by the derive and discarded UI declarations.
//!
//! `Into<Value>` runs before a handler knows its node or even its Core.
//! Reuse only the owned map and name buffers, local to the calling thread.
//! There is no reference back to a frame and live Values never share storage.

use crate::Value;
use std::cell::RefCell;

type Map = Vec<(String, Value)>;

// Unit variants through three fields. Bound the number of maps *and* the
// capacities of all retained buffers, including those from hand-built maps.
const WIDTH: usize = 4;
const PER_WIDTH: usize = 64;
const MAX_NAME: usize = 64;
type Spare = [Vec<Map>; WIDTH];

thread_local! {
    static SPARE: RefCell<Option<Spare>> = const { RefCell::new(None) };
}

/// Encode exactly the ordered map used by Message, including the leading
/// kind. Field conversions have finished before we touch thread-local state.
pub fn encode<const N: usize>(kind: &'static str, fields: [(&'static str, Value); N]) -> Value {
    let spare = if N < WIDTH {
        SPARE
            .try_with(|cell| {
                let mut slots = cell.try_borrow_mut().ok()?;
                slots.get_or_insert_default()[N].pop()
            })
            .ok()
            .flatten()
    } else {
        None
    };
    if let Some(mut map) = spare {
        let Value::Str(tag) = &mut map[0].1 else {
            unreachable!()
        };
        kind.clone_into(tag);
        for ((key, value), (name, field)) in map[1..].iter_mut().zip(fields) {
            name.clone_into(key);
            *value = field;
        }
        Value::Map(map)
    } else {
        let mut map = Vec::with_capacity(N + 1);
        map.push(("kind".to_owned(), Value::str(kind)));
        map.extend(
            fields
                .into_iter()
                .map(|(name, field)| (name.to_owned(), field)),
        );
        Value::Map(map)
    }
}

/// Called only when discarding a declaration. Ignore threads that have
/// never encoded a message and fall back to ordinary drop during teardown.
pub fn recycle(value: &mut Value) {
    let Value::Map(map) = value else { return };
    if map.is_empty() || map.capacity() > WIDTH {
        return;
    }
    let _ = SPARE.try_with(|cell| {
        let Ok(mut slots) = cell.try_borrow_mut() else {
            return;
        };
        let Some(slots) = slots.as_mut() else { return };
        let bucket = &mut slots[map.len() - 1];
        if bucket.len() == PER_WIDTH || map.iter().any(|(k, _)| k.capacity() > MAX_NAME) {
            return;
        }
        let (key, Value::Str(tag)) = &mut map[0] else {
            return;
        };
        if key != "kind" || tag.capacity() > MAX_NAME {
            return;
        }
        tag.clear();
        for (name, field) in &mut map[1..] {
            name.clear();
            *field = Value::Null;
        }
        bucket.push(std::mem::take(map));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_only_bounded_empty_storage() {
        let mut batch: Vec<_> = (0..PER_WIDTH + 1)
            .map(|_| {
                encode(
                    "action",
                    [("body", Value::List(vec![Value::str("private")]))],
                )
            })
            .collect();
        for value in &mut batch {
            recycle(value);
        }
        SPARE.with_borrow(|slots| {
            let bucket = &slots.as_ref().unwrap()[1];
            assert_eq!(bucket.len(), PER_WIDTH);
            for map in bucket {
                assert_eq!(map[0].0, "kind");
                assert_eq!(map[0].1.as_str(), Some(""));
                assert!(map[1].0.is_empty());
                assert_eq!(map[1].1, Value::Null);
            }
        });
    }

    #[test]
    fn ignores_malformed_or_oversized_maps_and_handles_reentry() {
        let original = encode("save", []);
        let mut large = Vec::with_capacity(WIDTH + 1);
        large.push(("kind".to_owned(), Value::str("save")));
        for mut value in [
            Value::Map(large),
            Value::map([("kind", Value::str("x".repeat(MAX_NAME + 1)))]),
            Value::map([("kind", Value::Int(42))]),
            Value::map([("other", Value::str("save"))]),
            Value::Map(Vec::new()),
        ] {
            let copy = value.clone();
            recycle(&mut value);
            assert_eq!(value, copy);
        }
        SPARE.with_borrow_mut(|_| {
            let mut fresh = encode("save", []);
            recycle(&mut fresh);
            assert_eq!(fresh, original);
        });
    }
}
