//! Instance-owned one-shot messages. A fill visits its timers even on
//! replay, without replaying the calls that would restart them.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Owner {
    window: WindowId,
    origin: OriginId,
    // The placement key alone can be reused by another component.
    instance: Option<(Key, Key)>,
}

pub(super) struct Timer {
    owner: Owner,
    id: Box<str>,
    message: Value,
    deadline: Option<f64>,
    armed: u64,
    seen: u64,
    ready: bool,
}

impl Core {
    /// Schedule a one-shot `timer` message for the current fill, or the
    /// host of this window outside a fill. Reusing an id replaces the
    /// deadline and message. Returns false for an empty id, negative
    /// delay or non-finite time. The delay is in milliseconds.
    pub fn after(&mut self, id: &str, ms: f64, message: Value) -> bool {
        ms >= 0.0 && self.at(id, self.anim.time().unwrap_or(0.0) + ms / 1000.0, message)
    }

    /// Like [`Core::after`], at an absolute frame-clock time in seconds.
    /// Delivery follows the first completed frame at or past the deadline.
    pub fn at(&mut self, id: &str, at: f64, message: Value) -> bool {
        at.is_finite() && self.schedule_timer(id, Some(at), message)
    }

    /// Like [`Core::after`], following the next frame. A frame currently
    /// being built does not count. This asks the driver for that frame.
    pub fn next_frame(&mut self, id: &str, message: Value) -> bool {
        self.schedule_timer(id, None, message)
    }

    /// Cancel this owner's timer, returning true if it had yet to be drained.
    pub fn cancel_timer(&mut self, id: &str) -> bool {
        let owner = self.timer_owner();
        let before = self.timers.len();
        self.timers.retain(|t| t.owner != owner || &*t.id != id);
        self.timers.len() != before
    }

    fn timer_owner(&self) -> Owner {
        let instance = self
            .fill_frames
            .last()
            .and_then(fills::FillFrame::timer_instance);
        Owner {
            window: self.env.window.id,
            origin: if instance.is_some() {
                self.origin
            } else {
                OriginId::HOST
            },
            instance,
        }
    }

    fn schedule_timer(&mut self, id: &str, deadline: Option<f64>, message: Value) -> bool {
        if id.is_empty() {
            return false;
        }
        self.cancel_timer(id);
        self.timers.push(Timer {
            owner: self.timer_owner(),
            id: id.into(),
            message,
            deadline,
            armed: self.output_no,
            seen: self.frame_no,
            ready: false,
        });
        true
    }

    /// A message needs the next frame even when the window is hidden
    /// and the driver has suspended ordinary animation.
    pub fn has_next_frame_timer(&self) -> bool {
        self.timers.iter().any(|t| !t.ready && t.deadline.is_none())
    }

    pub(super) fn timer_deadline(&self) -> Option<f64> {
        self.timers
            .iter()
            .filter(|t| !t.ready)
            .filter_map(|t| t.deadline)
            .reduce(f64::min)
    }

    pub(super) fn timer_owed(&self) -> bool {
        self.timers.iter().any(|t| {
            !t.ready
                && t.deadline
                    .is_none_or(|d| d <= self.anim.time().unwrap_or(0.0))
        })
    }

    pub(super) fn visit_timers(&mut self) {
        if !self.timers.is_empty() {
            let owner = self.timer_owner();
            for t in &mut self.timers {
                if t.owner == owner {
                    t.seen = self.frame_no;
                }
            }
        }
    }

    pub(super) fn finish_timers(&mut self) {
        // A whole-tree reframe advances output_no but keeps frame_no:
        // all fills from the build are still mounted.
        self.timers.retain_mut(|t| {
            if t.owner.window != self.env.window.id
                || (t.owner.instance.is_some() && t.seen != self.frame_no)
            {
                return false;
            }
            t.ready |= match t.deadline {
                Some(at) => at <= self.anim.time().unwrap_or(0.0),
                None => t.armed != self.output_no,
            };
            true
        });
    }

    pub(super) fn drain_timers(&mut self) {
        // Keep even a ready timer with its owner until the drain. Another
        // build may have unmounted that owner before events are collected.
        self.timers.retain(|t| {
            if !t.ready {
                return true;
            }
            let instance = t.owner.instance.map(|(key, _)| key);
            let mut event = UiEvent::declared(
                EventKind::Timer,
                t.owner.origin,
                instance.unwrap_or(Key::ROOT),
                Some(&t.message),
                Value::Null,
            );
            event.instance = instance;
            event.window = t.owner.window;
            self.pending.push(event);
            false
        });
    }
}
