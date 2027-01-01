use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Profile {
    pub latency: u64,
    pub jitter: u64,
    pub kbps: u64,
}

impl Profile {
    pub fn adjust(&mut self, n: u8) {
        match n {
            1 => self.latency = self.latency.saturating_sub(25),
            2 => self.latency = (self.latency + 25).min(2000),
            3 => {
                *self = match self.kbps {
                    0 => Self {
                        latency: 40,
                        jitter: 10,
                        kbps: 5000,
                    },
                    5000 => Self {
                        latency: 100,
                        jitter: 35,
                        kbps: 256,
                    },
                    _ => Profile::default(),
                }
            }
            _ => (),
        }
    }
}

#[derive(Default)]
pub(crate) struct Lane {
    free: Option<Instant>,
    last: Option<Instant>,
    seed: u32,
}
impl Lane {
    pub fn available(&self, now: Instant) -> Instant {
        self.free.unwrap_or(now).max(now)
    }

    pub fn due(&mut self, now: Instant, bytes: usize, p: Profile) -> Instant {
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let travel = (p.latency + (self.seed as u64) % (2 * p.jitter + 1)).saturating_sub(p.jitter);
        let serialization = (bytes as u64 * 8000).checked_div(p.kbps).unwrap_or(0);
        let free = self.available(now) + Duration::from_micros(serialization);
        self.free = Some(free);
        let due = (free + Duration::from_millis(travel)).max(self.last.unwrap_or(now));
        self.last = Some(due);
        due
    }
}
