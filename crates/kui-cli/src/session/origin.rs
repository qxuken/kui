//! A caller-owned pool of logical DOC1 sockets. One guest, one app, one TLS
//! connection plus an optional asset-only socket. Dropping the pool cuts
//! every socket. Closing a port does not tear down the pool. No reconnect
//! ever replays a command or a browser gesture.
use super::*;
use crate::simulator::{Lane, Profile};
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Instant};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::mpsc as queue,
};

const INPUT: usize = 16 << 10;
const OUTPUT: usize = 16 << 20;
const WRITER: usize = 64;
// After the last accepted replacement, allow for 20 data commands,
// five closes, 16 heartbeat ticks and both replacement frames.
const OPEN_RESERVE: usize = 43;
const QUIET: Duration = Duration::from_secs(15);

type Permit = tokio::sync::OwnedSemaphorePermit;
type Scheduled = (Instant, Vec<u8>, Option<Permit>);
type Command = (u32, Option<(Value, Permit)>);

#[derive(Default)]
struct Controls {
    transfer: Mutex<Option<Stop>>,
    link: Arc<Link>,
    packetize: bool,
    bulk: bool,
    renewals: std::sync::atomic::AtomicU64,
    stop: tokio::sync::Notify,
}
// The two sockets share serialization time in each direction. Propagation
// and ordered delivery are per socket. In the packet-interleaving trial
// only reserve a quantum ahead on the bulk socket. With FIFO, reserve the
// full frame immediately, including any backlog ahead of new edits.
#[derive(Default)]
struct Link {
    profile: Mutex<Profile>,
    up: Mutex<Lane>,
    down: Mutex<Lane>,
}

impl Link {
    fn due(&self, lane: &Mutex<Lane>, flow: &mut Lane, bytes: usize) -> Instant {
        let p = *self.profile.lock().unwrap();
        let end = lane.lock().unwrap().due(
            Instant::now(),
            bytes,
            Profile {
                kbps: p.kbps,
                ..Default::default()
            },
        );
        flow.due(end, 0, p)
    }
}

async fn packet(
    reader: &mut (impl AsyncRead + Unpin),
    controls: &Controls,
    down: &mut Lane,
) -> io::Result<(Instant, Vec<u8>)> {
    let limit = if controls.bulk {
        (32 << 10) + 52
    } else {
        OUTPUT
    };
    let data = read(reader, limit).await?;
    let link = &controls.link;
    let mut remaining = data.len() + 4;
    let mut start = Instant::now();
    while controls.packetize && remaining > 1200 {
        let kbps = link.profile.lock().unwrap().kbps;
        // Keep at least 4 ms per timer at faster rates. Use absolute
        // serialization times so timer oversleep does not accumulate.
        let quantum = 1200.max((kbps / 2) as usize);
        if kbps == 0 || remaining <= quantum {
            break;
        }
        start = link.down.lock().unwrap().due(
            start,
            quantum,
            Profile {
                kbps,
                ..Default::default()
            },
        );
        remaining -= quantum;
        tokio::time::sleep_until(start.into()).await;
    }
    Ok((link.due(&link.down, down, remaining), data))
}

struct Open {
    schedule: Option<&'static str>,
    target: String,
    cursor: Option<[u64; 2]>,
    reply: mpsc::SyncSender<io::Result<Connection>>,
}
// Permit at most four queued data frames per logical port. Give tiny
// heartbeat replies their own allowance without reordering delivery.
type Delivery = (Instant, Vec<u8>, Option<Permit>);
struct Downlink {
    send: queue::Sender<Delivery>,
    data: Arc<tokio::sync::Semaphore>,
}
impl Downlink {
    fn new() -> (Self, queue::Receiver<Delivery>) {
        let (send, rx) = queue::channel(4 + QUIET.as_secs() as usize + 1);
        (
            Self {
                send,
                data: Arc::new(tokio::sync::Semaphore::new(4)),
            },
            rx,
        )
    }

    fn push(&self, due: Instant, bytes: Vec<u8>) -> Result<(), ()> {
        let echo = bytes.len() == 12 && bytes.starts_with(b"KPE1");
        let permit = if echo {
            None
        } else {
            Some(self.data.clone().try_acquire_owned().map_err(|_| ())?)
        };
        self.send.try_send((due, bytes, permit)).map_err(|_| ())
    }
}

struct Port {
    target: String,
    down: Downlink,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Port {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub struct Origin {
    controls: Arc<Controls>,
    opens: queue::Sender<Open>,
    pub handshake: Handshake,
    dialer: Option<Client>,
    bulk: Mutex<Option<Box<Origin>>>,
    dials: std::sync::atomic::AtomicU64,
}
impl Drop for Origin {
    fn drop(&mut self) {
        self.disconnect();
    }
}
impl Origin {
    pub fn connect(client: &Client, profile: Profile) -> io::Result<Self> {
        Self::connect_cancellable(client, profile, Stop::default())
    }

    pub(super) fn connect_cancellable(
        client: &Client,
        profile: Profile,
        cancel: Stop,
    ) -> io::Result<Self> {
        if !client.is_guest() {
            return Err(bad("expected visitor origin"));
        }
        Self::connect_socket(
            client.detached(),
            Arc::new(Link {
                profile: Mutex::new(profile),
                ..Default::default()
            }),
            None,
            false,
            cancel,
        )
    }

    fn connect_socket(
        client: Client,
        link: Arc<Link>,
        parent: Option<queue::Sender<Open>>,
        packetize: bool,
        cancel: Stop,
    ) -> io::Result<Self> {
        let rt = runtime()?;
        let bulk = parent.is_some();
        let dialer = (!bulk).then(|| client.clone());
        let (ready, wait) = mpsc::sync_channel(1);
        let (opens, rx) = queue::channel(8);
        let controls = Arc::new(Controls {
            link,
            bulk,
            packetize,
            ..Default::default()
        });
        let driver = controls.clone();
        std::thread::spawn(move || {
            rt.block_on(async move {
                let start = async {
                    let (mut tls, hs) = client.dial_for(None, bulk).await?;
                    tls.write_all(b"KUI-DOC1").await?;
                    write(&mut tls, b"\"Origin\"").await?;
                    Ok::<_, io::Error>((tls, hs))
                };
                let disconnected = async {
                    match parent {
                        Some(parent) => parent.closed().await,
                        None => std::future::pending::<()>().await,
                    }
                };
                tokio::pin!(disconnected);
                let result = match tokio::select! {
                    _ = cancel.notified() => {
                        let _ = ready.send(Err(io::ErrorKind::Interrupted.into()));
                        return;
                    }
                    _ = &mut disconnected => return,
                    result = timeout(client.dial_budget(), start) => result,
                } {
                    Ok(result) => result,
                    Err(e) => Err(e.into()),
                };
                drop(client);
                match result {
                    Ok((tls, hs)) => {
                        if ready.send(Ok(hs)).is_ok() {
                            let (read, mut output) = tokio::io::split(tls);
                            let (tx, mut writes) = queue::channel::<Scheduled>(WRITER);
                            let writer = async {
                                while let Some((due, msg, permit)) = writes.recv().await {
                                    if due > Instant::now() {
                                        tokio::time::sleep_until(due.into()).await;
                                    }
                                    write(&mut output, &msg).await?;
                                    drop(permit);
                                }
                                Ok::<_, io::Error>(())
                            };
                            tokio::select! {
                                _=writer=>{},
                                _=&mut disconnected=>{},
                                _=drive(read,rx,tx,driver)=>{},
                            }
                        }
                    }
                    Err(e) => {
                        let _ = ready.send(Err(e));
                    }
                }
            })
        });
        Ok(Self {
            controls,
            opens,
            handshake: wait.recv().map_err(bad)??,
            dialer,
            bulk: Mutex::new(None),
            dials: Default::default(),
        })
    }

    pub fn open(&self, target: &str, cursor: Option<[u64; 2]>) -> io::Result<Connection> {
        self.open_with(target, cursor, None)
    }
    fn open_with(
        &self,
        target: &str,
        cursor: Option<[u64; 2]>,
        schedule: Option<&'static str>,
    ) -> io::Result<Connection> {
        if target.len() > 32 {
            return Err(bad("target too long"));
        }
        let (reply, rx) = mpsc::sync_channel(1);
        self.opens
            .try_send(Open {
                schedule,
                target: target.into(),
                cursor,
                reply,
            })
            .map_err(|_| bad("origin unavailable"))?;
        rx.recv_timeout(WAIT).map_err(bad)?
    }
    pub fn disconnect(&self) {
        self.controls.stop.notify_one();
    }
    pub fn renewals(&self) -> u64 {
        self.controls.renewals.load(Ordering::Relaxed)
    }
    pub fn set_profile(&self, profile: Profile) {
        *self.controls.link.profile.lock().unwrap() = profile;
    }

    pub fn cancel_transfer(&self) {
        if let Some(stop) = self.controls.transfer.lock().unwrap().take() {
            stop.notify_one();
        }
    }

    pub fn transfer(&self, progress: impl FnMut(u64, u64) -> bool) -> io::Result<()> {
        let schedule = if std::env::var("KUI_SPLIT_BULK").as_deref() == Ok("1") {
            "prefer-split"
        } else {
            "adaptive"
        };
        self.download("demo", schedule, progress)
    }

    pub fn bulk_dials(&self) -> u64 {
        self.dials.load(Ordering::Relaxed)
    }

    // Called only on a download thread. Never hold this lock in the UI,
    // cancellation path, or primary connection driver.
    fn ensure_bulk(&self, packetize: bool, cancel: Stop) -> io::Result<()> {
        let mut slot = self.bulk.lock().unwrap();
        if let Some(o) = slot.as_ref().filter(|o| !o.closed()) {
            if o.controls.packetize != packetize {
                return Err(bad("cannot switch bottleneck on an active connection"));
            }
        } else {
            let client = self
                .dialer
                .as_ref()
                .ok_or_else(|| bad("expected primary origin"))?;
            let socket = Self::connect_socket(
                client.clone(),
                self.controls.link.clone(),
                Some(self.opens.clone()),
                packetize,
                cancel,
            )?;
            self.dials.fetch_add(1, Ordering::Relaxed);
            *slot = Some(Box::new(socket));
        }
        Ok(())
    }

    pub fn download(
        &self,
        name: &str,
        schedule: &'static str,
        mut progress: impl FnMut(u64, u64) -> bool,
    ) -> io::Result<()> {
        let target = format!("asset/{name}");
        let cancel = Stop::default();
        *self.controls.transfer.lock().unwrap() = Some(cancel.clone());
        if !progress(0, 0) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let mut schedule = schedule;
        if matches!(schedule, "prefer-split" | "split" | "fifo") {
            match self.ensure_bulk(schedule != "fifo", cancel) {
                Ok(()) => (),
                Err(e)
                    if schedule == "prefer-split"
                        && e.kind() != io::ErrorKind::Interrupted
                        && !self.closed() =>
                {
                    schedule = "adaptive"
                }
                Err(e) => return Err(e),
            }
        }
        if !progress(0, 0) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let mut connection = match schedule {
            "prefer-split" | "split" | "fifo" => {
                self.bulk.lock().unwrap().as_ref().unwrap().open_with(
                    &target,
                    None,
                    Some("normal"),
                )?
            }
            _ => self.open_with(&target, None, Some(schedule))?,
        };
        *self.controls.transfer.lock().unwrap() = Some(connection.stop.clone());
        if !progress(0, 0) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        receive_asset(&mut connection.socket, progress)
    }

    pub fn closed(&self) -> bool {
        self.opens.is_closed()
    }
}

// This trial verifies and discards the bytes. A production cache must
// publish only the completed object, after checking a trusted manifest.
fn receive_asset(
    socket: &mut (impl io::Read + io::Write),
    mut progress: impl FnMut(u64, u64) -> bool,
) -> io::Result<()> {
    let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
    let mut header = None;
    let mut done = 0usize;
    let mut block = 0u64;
    let mut deliveries = std::collections::VecDeque::with_capacity(4);
    loop {
        let mut size = [0; 4];
        socket.read_exact(&mut size)?;
        let size = u32::from_le_bytes(size) as usize;
        if !(45..=(32 << 10) + 44).contains(&size) {
            return Err(bad("transfer unavailable"));
        }
        let mut frame = vec![0; size];
        socket.read_exact(&mut frame)?;
        let offset = u32::from_le_bytes(frame[4..8].try_into().unwrap()) as usize;
        let total = u32::from_le_bytes(frame[8..12].try_into().unwrap()) as usize;
        let hash: [u8; 32] = frame[12..44].try_into().unwrap();
        if &frame[..4] != b"KAT1"
            || done != offset
            || total > 4 << 20
            || size - 44 > total.saturating_sub(done)
            || *header.get_or_insert((total, hash)) != (total, hash)
        {
            return Err(bad("invalid transfer block"));
        }
        digest.update(&frame[44..]);
        done += size - 44;
        block += 1;
        if done == total {
            if digest.finish().as_ref() != hash {
                return Err(bad("transfer digest mismatch"));
            }
            progress(done as u64, total as u64);
            return Ok(());
        }
        if !progress(done as u64, total as u64) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        // Measure delivery here, before the local bridge or network can
        // coalesce replies. Only a yes/no indication leaves the client.
        let now = Instant::now();
        if deliveries.len() == 4 {
            deliveries.pop_front();
        }
        deliveries.push_back(now);
        let mut ack = json!({"Applied":block});
        if deliveries.len() == 4 && now.duration_since(deliveries[0]) <= Duration::from_millis(40) {
            ack["burst"] = Value::Bool(true);
        }
        let applied = serde_json::to_vec(&ack).map_err(bad)?;
        socket.write_all(&(applied.len() as u32).to_le_bytes())?;
        socket.write_all(&applied)?;
    }
}

async fn write(w: &mut (impl AsyncWrite + Unpin), msg: &[u8]) -> io::Result<()> {
    w.write_u32_le(msg.len() as u32).await?;
    w.write_all(msg).await?;
    w.flush().await
}

async fn read(r: &mut (impl AsyncRead + Unpin), limit: usize) -> io::Result<Vec<u8>> {
    let n = r.read_u32_le().await? as usize;
    if !(1..=limit).contains(&n) {
        return Err(bad("origin frame size"));
    }
    let mut data = vec![0; n];
    r.read_exact(&mut data).await?;
    Ok(data)
}

fn port(target: String, id: u32, local: Bridge, stop: Stop, tx: queue::Sender<Command>) -> Port {
    let (mut input, mut output) = tokio::io::split(local);
    let (down, mut rx) = Downlink::new();
    let timed = target.starts_with("asset/") || target.starts_with("call/");
    let task = tokio::spawn(async move {
        let send = async {
            // Keep room in the writer queue for control traffic. A slow
            // uplink backpressures this port through the local socket.
            let window = std::sync::Arc::new(tokio::sync::Semaphore::new(4));
            while let Ok(data) = read(&mut input, INPUT).await {
                let Ok(command) = serde_json::from_slice(&data) else {
                    break;
                };
                let Ok(permit) = window.clone().acquire_owned().await else {
                    break;
                };
                if tx.send((id, Some((command, permit)))).await.is_err() {
                    break;
                }
            }
        };
        let receive = async {
            while let Some((due, data, permit)) = if timed {
                timeout(Duration::from_secs(30), rx.recv())
                    .await
                    .ok()
                    .flatten()
            } else {
                rx.recv().await
            } {
                drop(permit);
                if due > Instant::now() {
                    tokio::time::sleep_until(due.into()).await;
                }
                if write(&mut output, &data).await.is_err() {
                    break;
                }
            }
        };
        tokio::select! {_=stop.notified()=>{},_=send=>{},_=receive=>{}}
        let _ = tx.send((id, None)).await;
    });
    Port { target, down, task }
}

async fn drive(
    mut reader: impl AsyncRead + Unpin,
    mut opens: queue::Receiver<Open>,
    writes: queue::Sender<Scheduled>,
    controls: Arc<Controls>,
) -> io::Result<()> {
    let mut up = Lane::default();
    let mut down = Lane::default();
    let mut send = |msg: Value, permit: Option<Permit>| -> io::Result<()> {
        let bytes = serde_json::to_vec(&msg).map_err(bad)?;
        if bytes.len() > INPUT + 128 {
            return Err(bad("origin input too large"));
        }
        let due = controls
            .link
            .due(&controls.link.up, &mut up, bytes.len() + 4);
        writes
            .try_send((due, bytes, permit))
            .map_err(|_| bad("origin writer stalled"))
    };
    let (commands, mut rx) = queue::channel(32);
    let mut ports = BTreeMap::<u32, Port>::new();
    let mut high = 0u32;
    let mut pulse = tokio::time::interval(Duration::from_secs(1));
    pulse.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut seq = 0u64;
    let mut echoed = 0u64;
    let mut echoes = std::collections::VecDeque::<(Instant, bool)>::new();
    let mut last = Instant::now();
    let mut idle = Instant::now();
    // read_exact is not cancellation safe. Keep this future until complete.
    let mut frame = Box::pin(packet(&mut reader, &controls, &mut down));
    enum Event {
        Open(Option<Open>),
        Command(Command),
        Pulse,
        Packet(io::Result<(Instant, Vec<u8>)>),
    }
    loop {
        let event = tokio::select! {
            _ = controls.stop.notified()=>return Ok(()),
            open = opens.recv() => Event::Open(open),
            Some(cmd) = rx.recv() => Event::Command(cmd),
            _ = pulse.tick() => Event::Pulse,
            packet = &mut frame => Event::Packet(packet),
        };
        // Heartbeat replies travel behind already serialized blocks on
        // the shared simulated downlink, without blocking the reader.
        while echoes
            .front()
            .is_some_and(|(due, _)| *due <= Instant::now())
        {
            let (due, renewed) = echoes.pop_front().unwrap();
            last = due;
            if renewed {
                controls.renewals.fetch_add(1, Ordering::Relaxed);
            }
        }
        if !ports.is_empty() {
            idle = Instant::now();
        }
        match event {
            Event::Open(open) => {
                let Some(Open {
                    schedule,
                    target,
                    cursor,
                    reply,
                }) = open
                else {
                    return Ok(());
                };
                if writes.capacity() < OPEN_RESERVE {
                    let _ = reply.send(Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "origin busy",
                    )));
                    continue;
                }
                // Replacement is explicit by target. Late frames from the old
                // incarnation cannot reach a new socket.
                if let Some((&old, _)) = ports.iter().find(|(_, p)| p.target == target) {
                    ports.remove(&old);
                    send(json!({"Pipe":{"stream":old,"command":"Close"}}), None)?;
                }
                if ports.len() >= 5 {
                    let _ = reply.send(Err(bad("origin full")));
                    continue;
                }
                high = high
                    .checked_add(1)
                    .ok_or_else(|| bad("stream ID exhausted"))?;
                let (conn, local, stop) = pair()?;
                send(
                    json!({"Pipe":{"stream":high,"command":{"Open":{"target":target,"cursor":cursor,"schedule":schedule}}}}),
                    None,
                )?;
                ports.insert(high, port(target, high, local, stop, commands.clone()));
                let _ = reply.send(Ok(conn));
            }
            Event::Command((id, cmd)) => {
                let Some(port) = ports.get(&id) else { continue };
                if let Some((mut value, permit)) = cmd {
                    // The optional hint belongs to the outer envelope.
                    // Older servers still receive an ordinary Applied.
                    let burst = port.target.starts_with("asset/")
                        && value.as_object_mut().and_then(|ack| ack.remove("burst"))
                            == Some(Value::Bool(true));
                    let mut message = json!({"Pipe":{"stream":id,"command":value}});
                    if burst {
                        message["Pipe"]["burst"] = Value::Bool(true);
                    }
                    send(message, Some(permit))?;
                } else {
                    ports.remove(&id);
                    send(json!({"Pipe":{"stream":id,"command":"Close"}}), None)?;
                }
            }
            Event::Pulse => {
                if controls.bulk && ports.is_empty() && idle.elapsed() >= QUIET {
                    return Ok(());
                }
                if last.elapsed() > QUIET {
                    return Err(bad("origin heartbeat expired"));
                }
                seq += 1;
                send(json!({"Renew":seq}), None)?;
            }
            Event::Packet(result) => {
                let (due, mut bytes) = result?;
                drop(frame);
                frame = Box::pin(packet(&mut reader, &controls, &mut down));
                if bytes.len() == 12 && (bytes.starts_with(b"KPE1") || bytes.starts_with(b"KRN1")) {
                    let n = u64::from_le_bytes(bytes[4..].try_into().unwrap());
                    if n <= echoed || n > seq {
                        return Err(bad("bad origin heartbeat"));
                    }

                    echoes.push_back((due, bytes.starts_with(b"KRN1")));
                    echoed = n;
                    continue;
                }
                if bytes.len() < 8 || !bytes.starts_with(b"KMX1") {
                    return Err(bad("expected origin frame"));
                }
                let id = u32::from_le_bytes(bytes[4..8].try_into().unwrap());

                if id == 0 || id > high {
                    return Err(bad("unknown stream"));
                }
                if bytes.len() == 8 {
                    if ports.remove(&id).is_some() {
                        send(json!({"Pipe":{"stream":id,"command":"Close"}}), None)?;
                    }
                    continue;
                }
                if let Some(p) = ports.get(&id) {
                    bytes.drain(..8);
                    if p.down.push(due, bytes).is_err() {
                        ports.remove(&id);
                        send(json!({"Pipe":{"stream":id,"command":"Close"}}), None)?;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_stops_a_bulk_dial_waiting_for_the_server() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = visitor::test_guest(listener.local_addr().unwrap());
        let (parent, _rx) = queue::channel(1);
        let cancel = Stop::default();
        let signal = cancel.clone();
        let (done, result) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let dial = Origin::connect_socket(client, Arc::default(), Some(parent), true, signal);
            let _ = done.send(dial.err().map(|e| e.kind()));
        });
        listener.set_nonblocking(true).unwrap();
        let start = Instant::now();
        let _socket = loop {
            if let Ok((socket, _)) = listener.accept() {
                break socket;
            }
            assert!(start.elapsed() < Duration::from_secs(2));
            std::thread::sleep(Duration::from_millis(5));
        };
        cancel.notify_one();
        assert_eq!(
            result.recv_timeout(Duration::from_secs(1)).unwrap(),
            Some(io::ErrorKind::Interrupted)
        );
    }

    #[test]
    fn sockets_share_bandwidth_but_not_ordered_propagation() {
        let link = Link::default();
        *link.profile.lock().unwrap() = Profile {
            latency: 1000,
            kbps: 256,
            jitter: 0,
        };
        let mut bulk = Lane::default();
        let mut primary = Lane::default();
        let first = link.due(&link.down, &mut bulk, 16_000);
        link.profile.lock().unwrap().latency = 0;
        let next = link.due(&link.down, &mut primary, 800);
        // 800 bytes add 25 ms on the same clock. No one-second propagation
        // delay leaks from one connection to the other.
        assert_eq!(first.duration_since(next), Duration::from_millis(975));
        assert_eq!(link.due(&link.down, &mut bulk, 800), first);
        assert!(link.due(&link.up, &mut primary, 800) < first);
    }

    #[test]
    fn bulk_frame_limit_is_checked_before_payload() {
        runtime().unwrap().block_on(async {
            let controls = Controls {
                bulk: true,
                ..Default::default()
            };
            let n = (32u32 << 10) + 53;
            let bytes = n.to_le_bytes();
            let err = packet(&mut &bytes[..], &controls, &mut Lane::default())
                .await
                .unwrap_err();
            assert_eq!(err.to_string(), "origin frame size");
        });
    }

    #[test]
    fn delayed_data_keeps_bounded_room_for_heartbeats() {
        let (down, mut rx) = Downlink::new();
        let now = Instant::now();
        for _ in 0..4 {
            down.push(now, vec![1; 4096]).unwrap();
        }
        for _ in 0..16 {
            down.push(now, b"KPE100000000".to_vec()).unwrap();
        }
        assert!(down.push(now, vec![2; 4096]).is_err());
        assert_eq!(rx.try_recv().unwrap().1[0], 1);
        down.push(now, vec![2; 4096]).unwrap();
        assert!(down.push(now, b"KPE100000000".to_vec()).is_err());
    }

    #[test]
    fn block_offsets_total_and_digest_are_checked_before_completion() {
        let hash = ring::digest::digest(&ring::digest::SHA256, b"abcdef");
        let packet = |offset: u32, total: u32, data: &[u8]| {
            [
                &((44 + data.len()) as u32).to_le_bytes()[..],
                b"KAT1",
                &offset.to_le_bytes(),
                &total.to_le_bytes(),
                hash.as_ref(),
                data,
            ]
            .concat()
        };
        let first = packet(0, 6, b"abc");
        let verify = |last: Vec<u8>| {
            // Cursor would overwrite its read half on the first ACK.
            struct Duplex(io::Cursor<Vec<u8>>);
            impl io::Read for Duplex {
                fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
                    io::Read::read(&mut self.0, b)
                }
            }
            impl io::Write for Duplex {
                fn write(&mut self, b: &[u8]) -> io::Result<usize> {
                    Ok(b.len())
                }
                fn flush(&mut self) -> io::Result<()> {
                    Ok(())
                }
            }
            let mut socket = Duplex(io::Cursor::new([first.clone(), last].concat()));
            let mut done = 0;
            let ok = receive_asset(&mut socket, |n, _| {
                done = n;
                true
            })
            .is_ok();
            (ok, done)
        };
        assert_eq!(verify(packet(3, 6, b"def")), (true, 6));
        for bad in [
            packet(0, 6, b"def"),
            packet(3, 7, b"def"),
            packet(3, 6, b"dea"),
            packet(3, 6, b"defg"),
        ] {
            assert_eq!(verify(bad), (false, 3));
        }
    }

    #[test]
    fn rapid_replacements_preserve_the_quiet_reader() {
        runtime().unwrap().block_on(async {
            let (opens, rx) = queue::channel(8);
            let (tx, _paused) = queue::channel(WRITER);
            let (mut server, wire) = tokio::io::duplex(64);
            let driver = tokio::spawn(drive(wire, rx, tx, Arc::default()));
            let open = |name: &str| {
                let (reply, wait) = mpsc::sync_channel(1);
                opens
                    .try_send(Open {
                        schedule: None,
                        target: name.into(),
                        cursor: None,
                        reply,
                    })
                    .unwrap();
                async move {
                    tokio::task::spawn_blocking(move || {
                        wait.recv_timeout(Duration::from_secs(2)).unwrap()
                    })
                    .await
                    .unwrap()
                }
            };
            let mut quiet = open("watch/total").await.unwrap();
            let mut newest = open("doc/main").await.unwrap();
            let mut busy = false;
            for _ in 0..40 {
                match open("doc/main").await {
                    Ok(next) => newest = next,
                    Err(e) => {
                        assert_eq!(e.kind(), io::ErrorKind::WouldBlock);
                        busy = true;
                    }
                }
            }
            assert!(busy);
            write(&mut server, b"KMX1\x01\0\0\0ok").await.unwrap();
            timeout(
                Duration::from_secs(2),
                tokio::task::spawn_blocking(move || {
                    let mut bytes = [0; 6];
                    std::io::Read::read_exact(&mut quiet.socket, &mut bytes).unwrap();
                    assert_eq!(&bytes, b"\x02\0\0\0ok");
                }),
            )
            .await
            .unwrap()
            .unwrap();
            drop(newest);
            drop(opens);
            driver.await.unwrap().unwrap();
        });
    }

    #[test]
    fn stalled_writer_retains_one_ports_credit_and_allows_full_sized_commands() {
        runtime().unwrap().block_on(async {
            let (conn, local, stop) = pair().unwrap();
            let (tx, mut rx) = queue::channel(32);
            let _port = port("doc/main".into(), 1, local, stop, tx);
            let producer = tokio::task::spawn_blocking(move || {
                let mut socket = conn.socket;
                let data = format!("\"{}\"", "a".repeat(INPUT - 2));
                for _ in 0..5 {
                    socket.write_all(&(INPUT as u32).to_le_bytes()).unwrap();
                    socket.write_all(data.as_bytes()).unwrap();
                }
            });
            let mut held = Vec::new();
            for _ in 0..4 {
                let (id, cmd) = timeout(Duration::from_secs(2), rx.recv())
                    .await
                    .unwrap()
                    .unwrap();
                let (value, permit) = cmd.unwrap();
                let bytes =
                    serde_json::to_vec(&json!({"Pipe":{"stream":id,"command":value}})).unwrap();
                assert!(bytes.len() > INPUT && bytes.len() <= INPUT + 128);
                held.push(permit);
            }
            assert!(timeout(Duration::from_millis(20), rx.recv()).await.is_err());
            drop(held);
            assert_eq!(
                timeout(Duration::from_secs(2), rx.recv())
                    .await
                    .unwrap()
                    .unwrap()
                    .0,
                1
            );
            producer.await.unwrap();
        })
    }
}
