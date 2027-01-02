//! Size the next flight from application delivery time. This runs above
//! transport congestion control and never changes the number of credits.
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub(super) const WINDOW: u64 = 4;
const MIN: usize = 1024;
const MAX: usize = 16 * MIN;

/// One local hint per physical connection. Never copy credits, sequence
/// numbers, queued data or the previous foreground budget to a new asset.
pub(super) struct Estimate {
    observed: Instant,
    chunk: usize,
}

pub(super) struct Controller {
    pub chunk: usize,
    flight: VecDeque<(u64, Instant, usize)>,
    arrivals: VecDeque<(u64, Instant, usize)>,
    peak: usize,
    sample_at: u64,
    ignore_through: u64,
    recent: Duration,
    floor: Duration,
    input: Option<Instant>,
    steady: u8,
    hint: Option<Estimate>,
}

impl Default for Controller {
    fn default() -> Self {
        Self {
            chunk: 3 * MIN,
            flight: VecDeque::with_capacity(WINDOW as usize),
            arrivals: VecDeque::with_capacity(WINDOW as usize),
            peak: 0,
            sample_at: WINDOW,
            ignore_through: 0,
            recent: Duration::MAX,
            floor: Duration::MAX,
            input: None,
            steady: 0,
            hint: None,
        }
    }
}

impl Controller {
    pub fn estimate(&self, applied: u64, observed: Instant) -> Option<Estimate> {
        (applied >= 3 * WINDOW && self.peak > 3 * MIN).then_some(Estimate {
            observed,
            chunk: self.peak,
        })
    }

    pub fn resume(&mut self, hint: Estimate, now: Instant) {
        if now.duration_since(hint.observed) < Duration::from_secs(15) {
            self.hint = Some(hint);
        }
    }

    pub fn active(&mut self, now: Instant) {
        self.input = Some(now);
    }

    pub fn sent(&mut self, id: u64, now: Instant) {
        debug_assert!(self.flight.len() < WINDOW as usize);
        self.flight.push_back((id, now, self.chunk));
    }

    // Four individually acknowledged blocks arriving together are evidence
    // of fast delivery despite a noisy round trip. Never count skipped IDs,
    // small recovery probes or one lone compressed ACK as a whole flight.
    fn observe(&mut self, id: u64, now: Instant, size: usize, receiver_burst: bool) -> bool {
        if self.arrivals.len() == WINDOW as usize {
            self.arrivals.pop_front();
        }
        self.arrivals.push_back((id, now, size));
        let (first, start, _) = self.arrivals[0];
        if !receiver_burst
            || first <= self.ignore_through
            || id + 1 != first + WINDOW
            || self.arrivals.len() != WINDOW as usize
            || now.duration_since(start) > Duration::from_millis(40)
        {
            return false;
        }
        let smallest = self.arrivals.iter().map(|a| a.2).min().unwrap();
        self.peak = self.peak.max(smallest);
        smallest >= 3 * MIN
    }

    // Applied is cumulative. Only the last covered block gives a sample.
    // Tune on a full new flight, with an early brake for severe delays.
    // Exclude blocks already queued at a cut from triggering another one.
    pub fn applied(&mut self, id: u64, now: Instant, receiver_burst: bool) {
        while let Some((seq, sent, size)) = self.flight.pop_front() {
            if seq != id {
                continue;
            }
            let burst = self.observe(id, now, size, receiver_burst);
            let delay = now.duration_since(sent);
            self.floor = self.floor.min(delay);
            // Hold the foreground budget through at least the next decision,
            // even on a path where the flight itself takes over a second.
            let active = self.input.is_some();
            // A long feedback path needs more slack for delivery jitter.
            let slack = if active {
                (self.floor / 3).clamp(Duration::from_millis(85), Duration::from_millis(160))
            } else {
                (self.floor / 2).clamp(Duration::from_millis(155), Duration::from_millis(260))
            };
            let target = self.floor + slack;
            let urgent = self.chunk > MIN && id > self.ignore_through && delay > target * 2;
            // Ignore a lone jitter spike on the decision block. Skip the
            // initial fill and measure the last two blocks of the new flight.
            if id + 1 >= self.sample_at {
                self.recent = self.recent.min(delay);
            }
            if id >= self.sample_at || urgent {
                let delay = if urgent { delay } else { self.recent };
                self.recent = Duration::MAX;
                if self
                    .input
                    .is_some_and(|t| now.duration_since(t) >= Duration::from_secs(1))
                {
                    self.input = None;
                }
                let last = self.flight.back().map_or(id, |&(last, _, _)| last);
                self.resize(delay, target, last);
                self.sample_at = last + WINDOW;
            }
            // Opening credit stays at 12 KiB. A fresh burst can restore
            // a previously demonstrated size, even after an isolated late
            // reply. Spaced replies immediately fall back to delay control.
            if let Some(hint) = &self.hint
                && burst
                && id >= self.ignore_through + WINDOW
                && now.duration_since(hint.observed) < Duration::from_secs(15)
            {
                self.chunk = self.chunk.max(hint.chunk);
            }
            return;
        }
        unreachable!("Applied validated against the outstanding window")
    }

    fn resize(&mut self, delay: Duration, target: Duration, last: u64) {
        const MARGIN: Duration = Duration::from_millis(35);
        if delay > target + MARGIN {
            if self.chunk == MIN {
                // Relearn a higher path delay only after a minimum-size
                // flight. Never age a standing queue into the baseline.
                self.floor = delay;
            }
            self.chunk =
                ((self.chunk as u128 * target.as_micros() / delay.as_micros()) as usize).max(MIN);
            self.ignore_through = last;
        } else if delay + MARGIN < target {
            let step = if delay < Duration::from_millis(160) {
                self.chunk
            } else {
                (self.chunk / 3).max(MIN / 2)
            };
            self.chunk = (self.chunk + step).min(MAX);
        } else {
            // Occasionally probe for unused capacity without moving the floor.
            self.steady += 1;
            if self.steady < 4 {
                return;
            }
            self.chunk = (self.chunk + MIN / 2).min(MAX);
        }
        self.steady = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimates_expire_and_do_not_carry_credit_or_mask_a_slowdown() {
        let mut prior = Controller::default();
        let start = Instant::now();
        for i in 1..=16 {
            prior.sent(i, start);
            prior.applied(i, start + Duration::from_millis(20), true);
        }
        assert!(prior.estimate(11, start).is_none());
        let mut expired = Controller::default();
        expired.resume(
            prior.estimate(16, start).unwrap(),
            start + Duration::from_secs(15),
        );
        assert!(expired.hint.is_none());
        for (spacing, expected) in [(5, MAX), (100, 3 * MIN)] {
            let mut c = Controller::default();
            let reopen = start + Duration::from_secs(1);
            c.resume(prior.estimate(16, start).unwrap(), reopen);
            assert_eq!(c.chunk, 3 * MIN);
            assert!(c.flight.is_empty());
            for id in 1..=WINDOW {
                c.sent(id, reopen);
            }
            for id in 1..=WINDOW {
                c.applied(id, reopen + Duration::from_millis(300 + spacing * id), true);
            }
            if spacing == 5 {
                assert_eq!(c.chunk, expected);
            } else {
                assert!(c.chunk <= expected);
            }
            assert_eq!(c.floor, Duration::from_millis(300 + spacing));
        }
    }

    #[test]
    fn delayed_or_compressed_replies_cannot_restore_the_old_window() {
        let start = Instant::now();
        for confirmed in [false, true] {
            let mut c = Controller::default();
            c.resume(
                Estimate {
                    chunk: MAX,
                    observed: start,
                },
                start,
            );
            for id in 1..=4 {
                c.sent(id, start);
            }
            let ack = start + Duration::from_millis(20);
            for id in 1..=4 {
                c.applied(id, ack, confirmed);
            }
            assert_eq!(c.chunk, if confirmed { MAX } else { 6 * MIN });
            for id in 5..=8 {
                c.sent(id, ack);
            }
            for id in 5..=8 {
                c.applied(id, start + Duration::from_secs(1), true);
            }
            assert!(c.chunk < 4 * MIN);
        }
    }

    #[test]
    fn a_cumulative_reply_is_not_a_fast_flight() {
        let mut c = Controller::default();
        let start = Instant::now();
        c.resume(
            Estimate {
                chunk: MAX,
                observed: start,
            },
            start,
        );
        for id in 1..=WINDOW {
            c.sent(id, start);
        }
        c.applied(WINDOW, start + Duration::from_millis(200), true);
        assert_eq!(c.chunk, 4 * MIN);
        assert_eq!(c.peak, 0);
    }

    #[test]
    fn a_standing_queue_cannot_raise_the_path_floor() {
        // Deterministic FIFO, 32,000 bytes/s, 200 ms propagation round trip.
        for busy in [false, true] {
            let mut c = Controller::default();
            let mut now = Instant::now();
            let mut free = now;
            let mut replies = VecDeque::new();
            let mut bytes = 0;
            let mut id = 0;
            while bytes < 4 << 20 {
                if replies.len() == WINDOW as usize {
                    let (seq, arrival) = replies.pop_front().unwrap();
                    now = arrival;
                    if busy {
                        c.active(now);
                    }
                    c.applied(seq, now, true);
                }
                id += 1;
                c.sent(id, now);
                free = free.max(now) + Duration::from_nanos(c.chunk as u64 * 31_250);
                replies.push_back((id, free + Duration::from_millis(200)));
                bytes += c.chunk;
            }
            assert!(c.floor < Duration::from_millis(350), "{:?}", c.floor);
            assert!(free.duration_since(now) <= Duration::from_millis(600));
        }
    }

    #[test]
    fn isolated_late_ack_does_not_force_an_ordinary_cut() {
        let mut c = Controller::default();
        let start = Instant::now();
        for id in 1..=WINDOW {
            c.sent(id, start);
        }
        c.applied(3, start + Duration::from_millis(400), true);
        c.applied(4, start + Duration::from_millis(790), true);
        assert!(c.chunk > 3 * MIN);
    }

    #[test]
    fn sudden_slowdown_cuts_before_the_next_full_flight() {
        let mut c = Controller::default();
        let start = Instant::now();
        for id in 1..=4 {
            c.sent(id, start);
        }
        for id in 1..=4 {
            let ack = start + Duration::from_millis(15);
            c.applied(id, ack, true);
            c.sent(id + 4, ack);
        }
        let grown = c.chunk;
        assert!(grown > 3 * MIN);
        c.active(start + Duration::from_millis(20));
        c.applied(5, start + Duration::from_millis(600), true);
        let cut = c.chunk;
        assert!(cut < grown);
        c.sent(9, start + Duration::from_millis(600));
        c.applied(8, start + Duration::from_millis(1200), true);
        assert_eq!(c.chunk, cut);
        assert_eq!(c.flight.front().unwrap().0, 9);
    }

    #[test]
    fn feedback_survives_cumulative_acks_and_path_changes() {
        let mut c = Controller::default();
        let start = Instant::now();
        let mut id = 0;
        let mut flight = |ms, input| {
            let now = start + Duration::from_secs(id);
            for _ in 0..WINDOW {
                id += 1;
                c.sent(id, now);
            }
            if input {
                c.active(now);
            }
            c.applied(id, now + Duration::from_millis(ms), true);
            assert!(c.flight.is_empty());
            c.chunk
        };
        for _ in 0..4 {
            flight(20, false);
        }
        assert_eq!(flight(20, false), MAX);
        assert_eq!(flight(170, false), MAX);
        assert!(flight(170, true) < MAX);
        for _ in 0..8 {
            flight(700, true);
        }
        assert!(flight(700, true) > MIN);
        for _ in 0..5 {
            flight(20, false);
        }
        assert_eq!(flight(20, false), MAX);
    }
}
