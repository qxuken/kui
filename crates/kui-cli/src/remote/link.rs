//! Schedule complete records in order. Propagation overlaps across records,
//! serialization at the bottleneck does not. A cut closes the real socket.
use super::{MAX_FRAME, MAX_INPUT, Request, VERSION, invalid, packet, read_packet, scene::Frame};
use std::{
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpStream},
    sync::mpsc::{self, SyncSender},
    time::{Duration, Instant},
};
use winit::event_loop::EventLoopProxy;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Profile {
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
pub(super) struct Lane {
    free: Option<Instant>,
    last: Option<Instant>,
    seed: u32,
}
impl Lane {
    pub fn due(&mut self, now: Instant, bytes: usize, p: Profile) -> Instant {
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let travel = (p.latency + (self.seed as u64) % (2 * p.jitter + 1)).saturating_sub(p.jitter);
        let serialization = (bytes as u64 * 8000).checked_div(p.kbps).unwrap_or(0);
        let free = self.free.unwrap_or(now).max(now) + Duration::from_micros(serialization);
        self.free = Some(free);
        let due = (free + Duration::from_millis(travel)).max(self.last.unwrap_or(now));
        self.last = Some(due);
        due
    }
}

pub(super) enum Event<T = Frame> {
    Connected(u64, Link),
    Frame(u64, Instant, usize, Box<T>),
    Closed(u64, String),
}

pub(super) struct Link {
    pub path: Option<&'static str>,
    socket: TcpStream,
    out: SyncSender<(Instant, Vec<u8>)>,
    upload: Lane,
}
impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}
impl Link {
    pub fn send(&mut self, r: Request, p: Profile) -> io::Result<()> {
        let msg = packet(
            &postcard::to_extend(&r, Vec::new()).map_err(invalid)?,
            MAX_INPUT,
        )?;
        self.send_packet(msg, p)
    }
    pub fn send_packet(&mut self, msg: Vec<u8>, p: Profile) -> io::Result<()> {
        let due = self.upload.due(Instant::now(), msg.len(), p);
        self.out
            .try_send((due, msg))
            .map_err(|_| invalid("input backlog"))
    }
}

pub(super) fn open(addr: SocketAddr, generation: u64, proxy: EventLoopProxy<Event>) {
    open_with(addr, generation, VERSION, Frame::decode, move |e| {
        proxy.send_event(e).is_ok()
    })
}

pub(super) fn open_with<T: Send + 'static>(
    addr: SocketAddr,
    generation: u64,
    version: &'static [u8],
    mut decode: impl FnMut(&[u8]) -> io::Result<T> + Send + 'static,
    notify: impl Fn(Event<T>) -> bool + Send + 'static,
) {
    std::thread::spawn(move || {
        let mut run = || -> io::Result<()> {
            let mut socket = TcpStream::connect_timeout(&addr, Duration::from_secs(2))?;
            socket.set_nodelay(true)?;
            socket.write_all(version)?;
            // A private, local adapter reports the selected path outside DOC1.
            let path = if !version.is_empty() && std::env::var_os("KUI_DEMO_UDP").is_some() {
                let mut tag = [0];
                socket.set_read_timeout(Some(Duration::from_secs(5)))?;
                socket.read_exact(&mut tag)?;
                socket.set_read_timeout(None)?;
                Some(match tag[0] {
                    b'Q' => "QUIC",
                    b'T' => "TCP + TLS",
                    _ => return Err(invalid("unknown demo path")),
                })
            } else {
                None
            };
            let mut writer = socket.try_clone()?;
            let (out, rx) = mpsc::sync_channel::<(Instant, Vec<u8>)>(256);
            let link = Link {
                path,
                socket: socket.try_clone()?,
                out,
                upload: Lane::default(),
            };
            std::thread::spawn(move || {
                for (due, msg) in rx {
                    std::thread::sleep(due.saturating_duration_since(Instant::now()));
                    if writer.write_all(&msg).is_err() {
                        break;
                    }
                }
                let _ = writer.shutdown(Shutdown::Both);
            });
            if !notify(Event::Connected(generation, link)) {
                return Ok(());
            }
            loop {
                let bytes = read_packet(&mut socket, MAX_FRAME)?;
                let frame = decode(&bytes)?;
                if !notify(Event::Frame(
                    generation,
                    Instant::now(),
                    bytes.len() + 4,
                    Box::new(frame),
                )) {
                    return Ok(());
                }
            }
        };
        if let Err(e) = run() {
            notify(Event::Closed(generation, e.to_string()));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn propagation_overlaps_but_bandwidth_and_order_are_preserved() {
        let now = Instant::now();
        let mut link = Lane::default();
        let p = Profile {
            latency: 100,
            jitter: 0,
            kbps: 256,
        };
        assert_eq!(link.due(now, 3200, p) - now, Duration::from_millis(200));
        assert_eq!(link.due(now, 3200, p) - now, Duration::from_millis(300));
        // Reducing latency cannot reorder an input that has already left.
        assert_eq!(
            link.due(now, 1, Profile::default()) - now,
            Duration::from_millis(300)
        );
        let mut jittered = Lane::default();
        let mut last = now;
        for ms in 0..100 {
            let t = now + Duration::from_millis(ms);
            let due = jittered.due(
                t,
                100,
                Profile {
                    jitter: 20,
                    kbps: 0,
                    ..p
                },
            );
            assert!((80..=120).contains(&(due - t).as_millis()));
            assert!(due >= last);
            last = due;
        }
    }
}
