//! Instance-owned one-shot messages. A fill visits its timers even on
//! replay, without replaying the calls that would restart them.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Owner {
    window: WindowId,
    origin: OriginId,
    // The placement key alone can be reused by another component.
    instance: Option<fills::Placement>,
}

pub(super) struct Timer {
    owner: Owner,
    id: Box<str>,
    message: Value,
    deadline: Option<f64>,
    armed: u64,
    input: DeferredInput,
    seen: u64,
    ready: bool,
}

// A lazy builder can replace or cancel an existing timer. Keep the
// original deadline until layout decides which operations to commit.
pub(super) struct Change {
    pub(super) site: when::RetrySite,
    operation: Operation,
}

enum Operation {
    Arm(Timer),
    Cancel(Owner, Box<str>),
}

impl Operation {
    fn key(&self) -> (Owner, &str) {
        match self {
            Self::Arm(t) => (t.owner, &t.id),
            Self::Cancel(owner, id) => (*owner, id),
        }
    }

    fn apply(self, timers: &mut Vec<Timer>) {
        let key = self.key();
        timers.retain(|t| (t.owner, &*t.id) != key);
        if let Self::Arm(timer) = self {
            timers.push(timer);
        }
    }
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
        let prior = self
            .timer_changes
            .iter()
            .rev()
            .find(|c| self.build_pass == BuildPass::First && c.operation.key() == (owner, id));
        let active = prior.map_or_else(
            || self.timers.iter().any(|t| t.owner == owner && &*t.id == id),
            |c| matches!(c.operation, Operation::Arm(_)),
        );
        // A memo can cancel a timer that only the final lazy branch
        // arms. Keep the cancellation in draw order even when this
        // pass has nothing to cancel. The return value is for this call.
        if active || (self.build_pass == BuildPass::First && self.building) {
            self.change_timer(Operation::Cancel(owner, id.into()));
        }
        active
    }

    fn timer_owner(&self) -> Owner {
        let instance = self.current_placement();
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
        self.change_timer(Operation::Arm(Timer {
            owner: self.timer_owner(),
            id: id.into(),
            message,
            deadline,
            armed: self.output_no,
            input: self.fill_input(),
            seen: self.frame_no,
            ready: false,
        }));
        true
    }

    fn change_timer(&mut self, operation: Operation) {
        // Keep the first pass in order until layout settles. On a retry
        // each surviving scope reclaims its own operations, including
        // a memo nested inside a child of the switching lazy builder.
        if self.build_pass == BuildPass::First && self.building {
            self.timer_changes.push(Change {
                site: self.retry_site(),
                operation,
            });
        } else {
            operation.apply(&mut self.timers);
        }
    }

    pub(super) fn restore_timer_changes(&mut self, site: when::RetrySite) {
        for mut change in self.timer_changes.extract_if(.., |c| site.resumes(c.site)) {
            if let Operation::Arm(t) = &mut change.operation {
                t.seen = self.frame_no;
            }
            change.operation.apply(&mut self.timers);
        }
    }

    pub(super) fn commit_timer_changes(&mut self) {
        if self.build_pass == BuildPass::Retry {
            // These scopes were never reentered.
            self.timer_changes.clear();
        } else if !self.provisional() {
            for change in self.timer_changes.drain(..) {
                change.operation.apply(&mut self.timers);
            }
        }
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
            let instance = t.owner.instance.map(|p| p.key);
            let mut event = UiEvent::declared(
                EventKind::Timer,
                t.owner.origin,
                instance.unwrap_or(Key::ROOT),
                Some(&t.message),
                Value::Null,
            );
            event.instance = instance;
            // A delayed child emit can reach a newer handler on its parent.
            // Replay does not change which input started the timer.
            if instance.is_some() {
                t.input.stamp(&mut event);
            }
            event.window = t.owner.window;
            self.pending.push(event);
            false
        });
    }
}
