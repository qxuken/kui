//! Schedule complete records in order. Propagation overlaps across records,
//! serialization at the bottleneck does not. A cut closes the real socket.
use super::{MAX_FRAME, MAX_INPUT, Request, VERSION, invalid, packet, read_packet, scene::Frame};
use std::{
    io::{self, Write},
    net::SocketAddr,
    sync::mpsc::{self, SyncSender},
    time::Instant,
};
use winit::event_loop::EventLoopProxy;

pub(super) use crate::simulator::{Lane, Profile};

pub(super) enum Event<T = Frame> {
    Connected(u64, Link),
    Frame(u64, Instant, usize, Box<T>),
    Closed(u64, io::Error),
}

pub(super) struct Link {
    pub path: Option<&'static str>,
    socket: super::channel::Socket,
    out: SyncSender<(Instant, Vec<u8>)>,
    upload: Lane,
    _cancel: mpsc::Sender<()>,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.socket.close();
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
    open_with(
        addr,
        None,
        generation,
        VERSION,
        None,
        Frame::decode,
        move |e| proxy.send_event(e).is_ok(),
    )
}

pub(super) fn open_with<T: Send + 'static>(
    addr: SocketAddr,
    client: Option<super::channel::Client>,
    generation: u64,
    version: &'static [u8],
    join: Option<super::channel::GuestJoin>,
    mut decode: impl FnMut(&[u8]) -> io::Result<T> + Send + 'static,
    notify: impl Fn(Event<T>) -> bool + Send + 'static,
) {
    std::thread::spawn(move || {
        let run = || -> io::Result<()> {
            let demo = !version.is_empty() && std::env::var_os("KUI_DEMO_UDP").is_some();
            let (mut socket, path) = super::channel::dial(addr, client, demo, version, join)?;
            let mut writer = socket.duplicate()?;
            let (out, rx) = mpsc::sync_channel::<(Instant, Vec<u8>)>(256);
            let (cancel, stop) = mpsc::channel();
            let link = Link {
                _cancel: cancel,
                path,
                socket: socket.duplicate()?,
                out,
                upload: Lane::default(),
            };
            std::thread::spawn(move || {
                for (due, msg) in rx {
                    if !matches!(
                        stop.recv_timeout(due.saturating_duration_since(Instant::now())),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                    if writer.write_all(&msg).is_err() {
                        break;
                    }
                }
                writer.close();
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
            notify(Event::Closed(generation, e));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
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
