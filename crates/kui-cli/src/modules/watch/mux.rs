//! KM01. A single viewer to one authority. One credit per
//! registration; the scheduler interleaves fragments, never app values.
use super::*;
pub(crate) mod auth;
use std::collections::BTreeMap;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener as Listener, TcpStream as Socket},
    sync::{mpsc as queue, oneshot, watch},
    time::{sleep_until, timeout},
};
use tokio_rustls::{TlsAcceptor, TlsConnector};

const LIMIT: usize = 64;
const CHUNK: usize = 1024;
const FRAME: usize = 2048;
const MAGIC: &[u8; 4] = b"KM01";
type Id = i64;

#[derive(Serialize, Deserialize)]
enum Request {
    Open(Id, Grant),
    Next(Id, u64),
    Close(Id),
}
#[derive(Serialize, Deserialize)]
enum End {
    Denied,
    Incompatible,
    Withdrawn,
    Invalid,
}
#[derive(Serialize, Deserialize)]
enum Response {
    End(Id, End),
    Confirm(Id, u64, u64),
    Part(Id, u64, u64, usize, usize, ByteBuf),
}

fn profile(link: u8) -> io::Result<Profile> {
    if link > 2 {
        return Err(invalid("unknown profile"));
    }
    let mut p = Profile::default();
    for _ in 0..link {
        p.adjust(3);
    }
    Ok(p)
}

fn runtime() -> io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

// One bounded FIFO of records in flight per direction. As in KW02, charge
// application frames. TLS negotiation and TCP overhead are outside the model.
struct Link {
    out: queue::Sender<(Instant, Vec<u8>)>,
    lane: Lane,
    profile: Profile,
    free: Instant,
}
impl Link {
    async fn send(&mut self, msg: impl Serialize) -> io::Result<()> {
        let bytes = frame(MAGIC, &msg, FRAME)?;
        let t = Instant::now();
        // Recover at most one timer tick of pacing skew per fragment.
        let start = if t.saturating_duration_since(self.free) <= Duration::from_millis(2) {
            self.free.min(t)
        } else {
            t
        };
        let due = self.lane.due(start, bytes.len(), self.profile);
        self.free = self.lane.available(start);
        self.out
            .send((due, bytes))
            .await
            .map_err(|_| io::ErrorKind::BrokenPipe.into())
    }
}
async fn packet<T: serde::de::DeserializeOwned>(
    input: &mut (impl AsyncRead + Unpin),
) -> io::Result<(T, usize)> {
    let mut header = [0; 8];
    input.read_exact(&mut header).await?;
    let n = u32::from_be_bytes(header[4..].try_into().unwrap()) as usize;
    if &header[..4] != MAGIC || !(1..=FRAME).contains(&n) {
        return Err(invalid("mux header"));
    }
    let mut bytes = vec![0; n];
    input.read_exact(&mut bytes).await?;
    Ok((decode(&bytes)?, n + 8))
}
type Incoming<T> = queue::Receiver<io::Result<(T, usize)>>;
async fn duplex<T, S, F, Fut>(stream: S, profile: Profile, run: F) -> io::Result<()>
where
    T: serde::de::DeserializeOwned,
    S: AsyncRead + AsyncWrite + Unpin,
    F: FnOnce(Incoming<T>, Link) -> Fut,
    Fut: std::future::Future<Output = io::Result<()>>,
{
    let (mut input, mut output) = tokio::io::split(stream);
    let (tx, rx) = queue::channel(2 * LIMIT);
    let (out, mut outgoing) = queue::channel::<(Instant, Vec<u8>)>(4 * LIMIT);
    let receive = async {
        loop {
            // Keep EOF behind already received terminal records.
            let msg = packet(&mut input).await;
            let end = msg.is_err();
            if tx.send(msg).await.is_err() {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            if end {
                return std::future::pending().await;
            }
        }
    };
    let transmit = async {
        while let Some((due, bytes)) = outgoing.recv().await {
            if due > Instant::now() {
                sleep_until(due.into()).await;
            }
            timeout(TIMEOUT, async {
                output.write_all(&bytes).await?;
                output.flush().await
            })
            .await??;
        }
        Err(io::Error::from(io::ErrorKind::BrokenPipe))
    };
    tokio::select! {
        r=receive=>r,
        r=transmit=>r,
        r=run(rx,Link{out,lane:Lane::default(),profile,free:Instant::now()})=>r,
    }
}

struct Stream {
    grant: Grant,
    source: Option<Arc<Hub>>,
    ticket: u64,
    waiting: bool,
    seen: u64,
    sending: Option<(Arc<ByteBuf>, usize)>,
    confirm: Instant,
}
impl Stream {
    fn state(&self) -> Result<std::sync::MutexGuard<'_, State>, End> {
        let s = self
            .source
            .as_ref()
            .ok_or(End::Denied)?
            .state
            .lock()
            .unwrap();
        let g = s.grants.first().ok_or(End::Denied)?;
        if g.scope != self.grant.scope {
            return Err(End::Incompatible);
        }
        if now() >= g.scope.until {
            return Err(End::Denied);
        }
        if s.stopped || s.latest.is_none() || now() >= s.fresh_until {
            return Err(End::Withdrawn);
        }
        Ok(s)
    }
    fn packet(&mut self, id: Id) -> Result<Option<Response>, End> {
        let s = self.state()?;
        if self.waiting {
            return Ok(None);
        }
        if self.sending.is_none() {
            if self.seen == s.ordinal {
                if Instant::now() < self.confirm {
                    return Ok(None);
                }
                drop(s);
                self.waiting = true;
                return Ok(Some(Response::Confirm(id, self.ticket, self.seen)));
            }
            let cut = s.latest.clone().unwrap();
            let n = s.ordinal;
            drop(s);
            self.seen = n;
            self.sending = Some((cut, 0));
        } else {
            drop(s);
        }
        let (cut, offset) = self.sending.as_mut().unwrap();
        let end = (*offset + CHUNK).min(cut.len());
        let msg = Response::Part(
            id,
            self.ticket,
            self.seen,
            cut.len(),
            *offset,
            ByteBuf::from(&cut[*offset..end]),
        );
        *offset = end;
        if end == cut.len() {
            self.waiting = true;
            self.sending = None;
        }
        Ok(Some(msg))
    }
}
#[derive(Default)]
struct Scheduler {
    streams: BTreeMap<Id, Stream>,
    cursor: Id,
    round_end: Id,
    highest: Id,
    remote: bool,
}
impl Scheduler {
    fn request(&mut self, msg: Request, sources: &[Arc<Hub>]) -> io::Result<Option<Response>> {
        match msg {
            Request::Open(id, mut grant) => {
                if id <= self.highest {
                    return Err(invalid("reused stream"));
                }
                self.highest = id;
                if self.streams.len() >= LIMIT {
                    return Ok(Some(Response::End(id, End::Invalid)));
                }
                let source = sources
                    .iter()
                    .find(|h| {
                        h.state
                            .lock()
                            .unwrap()
                            .grants
                            .first()
                            .is_some_and(|g| g.secret == grant.secret)
                    })
                    .cloned();
                if self.remote {
                    // /2 carries only a selector and scope. The issuer supplies
                    // its own deadline, never the client's uptime.
                    if grant.scope.until != 0 {
                        return Ok(Some(Response::End(id, End::Invalid)));
                    }
                    if let Some(h) = &source
                        && let Some(g) = h.state.lock().unwrap().grants.first()
                    {
                        grant.scope.until = g.scope.until;
                    }
                }
                self.streams.insert(
                    id,
                    Stream {
                        grant,
                        source,
                        ticket: 1,
                        seen: 0,
                        waiting: false,
                        sending: None,
                        confirm: Instant::now(),
                    },
                );
            }
            Request::Next(id, ticket) => {
                if let Some(s) = self.streams.get_mut(&id) {
                    if !s.waiting || s.ticket.checked_add(1) != Some(ticket) {
                        self.streams.remove(&id);
                        return Ok(Some(Response::End(id, End::Invalid)));
                    }
                    s.ticket = ticket;
                    s.waiting = false;
                    s.confirm = Instant::now() + Duration::from_millis(900);
                }
            }
            Request::Close(id) => {
                self.streams.remove(&id);
            }
        }
        Ok(None)
    }
    // Check authority without credit, before scheduling any new data.
    fn terminal(&mut self) -> Option<Response> {
        let (id, status) = self
            .streams
            .iter()
            .find_map(|(&id, s)| s.state().err().map(|e| (id, e)))?;
        self.streams.remove(&id);
        Some(Response::End(id, status))
    }
    fn next(&mut self) -> Option<Response> {
        // Snapshot a round so churn at the tail cannot postpone wrap.
        let ready = |(&id, s): (&Id, &Stream)| {
            (!s.waiting
                && (s.sending.is_some()
                    || Instant::now() >= s.confirm
                    || !s.state().is_ok_and(|v| v.ordinal == s.seen)))
            .then_some(id)
        };
        let id = self
            .streams
            .range((
                std::ops::Bound::Excluded(self.cursor),
                std::ops::Bound::Included(self.round_end),
            ))
            .find_map(ready)
            .or_else(|| {
                self.round_end = self.highest;
                self.streams.iter().find_map(ready)
            })?;
        self.cursor = id;
        match self.streams.get_mut(&id).unwrap().packet(id) {
            Ok(msg) => msg,
            Err(status) => {
                self.streams.remove(&id);
                Some(Response::End(id, status))
            }
        }
    }
}
async fn serve(
    mut rx: Incoming<Request>,
    mut link: Link,
    access: auth::Access,
    mut changed: watch::Receiver<()>,
) -> io::Result<()> {
    let mut schedule = Scheduler {
        remote: access.session.as_ref().is_some_and(|s| s.remote()),
        ..Default::default()
    };
    let sources = &access.sources;
    let mut idle = Instant::now();
    loop {
        // Give control work a bounded turn even on an unshaped link.
        for _ in 0..8 {
            let Ok(msg) = rx.try_recv() else { break };
            if let Some(end) = schedule.request(msg?.0, sources)? {
                link.send(end).await?;
            }
        }
        if schedule.streams.values().any(|s| !s.waiting) {
            idle = Instant::now();
        } else if idle.elapsed() >= TIMEOUT {
            return Ok(());
        }

        if let Some(session) = &access.session
            && !session.active()
        {
            // Zero is connection control. Give queued denial a bounded drain.
            link.send(Response::End(0, End::Denied)).await?;
            tokio::time::sleep(Duration::from_secs(1)).await;
            return Ok(());
        }
        if let Some(end) = schedule.terminal() {
            link.send(end).await?;
            continue;
        }
        let mut wake = Instant::now() + Duration::from_millis(900);
        if let Some(session) = &access.session {
            wake = wake.min(Instant::now() + session.remaining());
        }
        if Instant::now() >= link.free {
            if let Some(msg) = schedule.next() {
                link.send(msg).await?;
                continue;
            }
            for s in schedule.streams.values().filter(|s| !s.waiting) {
                wake = wake.min(s.confirm);
            }
        } else {
            wake = wake.min(link.free);
        }
        tokio::select! {
            Some(msg)=rx.recv()=>if let Some(end)=schedule.request(msg?.0,sources)?{link.send(end).await?;},
            _=changed.changed()=>{},
            _=sleep_until(wake.into())=>{},
        }
    }
}

struct Server {
    stop: Option<oneshot::Sender<()>>,
    cut: watch::Sender<bool>,
    accepted: Arc<AtomicUsize>,
    policy: auth::Policy,
    changed: watch::Sender<()>,
}
impl UserData for Server {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("end_session", |_, this, der: mlua::LuaString| {
            let ended = this.policy.revoke(&der.as_bytes());
            if ended {
                this.changed.send_replace(());
            }
            Ok(ended)
        });
        m.add_method_mut("shutdown", |_, this, ()| {
            this.stop.take();
            Ok(())
        });
        m.add_method("disconnect", |_, this, ()| {
            this.cut.send_replace(false);
            Ok(())
        });
        m.add_method("stall", |_, this, ()| {
            this.cut.send_replace(true);
            Ok(())
        });
        m.add_method("accepted", |_, this, ()| {
            Ok(this.accepted.load(Ordering::Relaxed))
        });
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.take();
    }
}
type AdmissionConfig = (TlsAcceptor, auth::Policy);

fn configured(
    policy: auth::Policy,
    count: usize,
) -> io::Result<(AdmissionConfig, Vec<u8>, SocketAddr)> {
    let (mut config, cert, addr) = policy.listener(count)?;
    config.alpn_protocols = vec![policy.protocol().to_vec()];
    config.send_tls13_tickets = 0;
    Ok(((TlsAcceptor::from(Arc::new(config)), policy), cert, addr))
}

fn listen_many(
    grants: Vec<Grant>,
    link: u8,
    policy: auth::Policy,
    ready: Option<oneshot::Receiver<()>>,
) -> io::Result<(Server, Vec<Publisher>, SocketAddr, Vec<u8>)> {
    let (config, cert, bind) = configured(policy.clone(), grants.len())?;
    let (server, pubs, addr) = listen_bound(grants, link, bind, policy, ready, move || {
        Some(config.clone())
    })?;
    Ok((server, pubs, addr, cert))
}

// Snapshot the TLS config and its corresponding policy together on accept.
// Existing connections keep their original access and live revocation gates.
fn listen_bound(
    grants: Vec<Grant>,
    link: u8,
    bind: SocketAddr,
    policy: auth::Policy,
    ready: Option<oneshot::Receiver<()>>,
    snapshot: impl Fn() -> Option<AdmissionConfig> + Send + 'static,
) -> io::Result<(Server, Vec<Publisher>, SocketAddr)> {
    let p = profile(link)?;
    if !(1..=LIMIT).contains(&grants.len()) {
        return Err(invalid("bad watch count"));
    }
    for (i, g) in grants.iter().enumerate() {
        validate(std::slice::from_ref(g))?;
        if grants[..i].iter().any(|other| other.secret == g.secret) {
            return Err(invalid("duplicate grant"));
        }
    }
    let listener = TcpListener::bind(bind)?;
    listener.set_nonblocking(true)?;
    let addr = listener.local_addr()?;
    let (tx, changed) = watch::channel(());
    let sources = Arc::new(
        grants
            .into_iter()
            .map(|g| {
                Arc::new(Hub {
                    multiplex: Some(tx.clone()),
                    state: Mutex::new(State {
                        grants: vec![g],
                        ..Default::default()
                    }),
                    ..Default::default()
                })
            })
            .collect::<Vec<_>>(),
    );
    let publishers = sources.iter().map(|s| Publisher(s.clone(), addr)).collect();
    let (stop, mut done) = oneshot::channel();
    let (cut, epoch) = watch::channel(false);
    let accepted = Arc::new(AtomicUsize::default());
    let counter = accepted.clone();
    let rt = runtime()?;
    let listener = {
        let _guard = rt.enter();
        Listener::from_std(listener)?
    };
    thread::Builder::new().spawn(move || {
        rt.block_on(async move {
            if let Some(start) = ready
                && start.await.is_err()
            {
                return;
            }
            let slots = Arc::new(tokio::sync::Semaphore::new(8));
            loop {
                let incoming = tokio::select! {r=listener.accept()=>r,_=&mut done=>break};
                let Ok((socket, _)) = incoming else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                let Ok(permit) = slots.clone().try_acquire_owned() else {
                    continue;
                };
                let Some((accept, policy)) = snapshot() else {
                    continue;
                };
                let (sources, changed) = (sources.clone(), changed.clone());
                let mut disconnected = epoch.clone();
                disconnected.borrow_and_update();
                let count = counter.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let _ = socket.set_nodelay(true);
                    if let Ok(Ok(mut stream)) = timeout(TIMEOUT, accept.accept(socket)).await {
                        let Ok(allowed) = policy.bind(stream.get_ref().1, sources) else {
                            return;
                        };
                        if let Some(session) = &allowed.session {
                            let admission = session.admission();
                            let Ok(bytes) = frame(MAGIC, &admission, FRAME) else {
                                return;
                            };
                            let sent = timeout(TIMEOUT, async {
                                stream.write_all(&bytes).await?;
                                stream.flush().await
                            })
                            .await;
                            if !matches!(sent, Ok(Ok(())))
                                || matches!(admission, auth::Admission::Denied)
                            {
                                return;
                            }
                        }
                        count.fetch_add(1, Ordering::Relaxed);
                        let run = duplex(stream, p, |rx, link| serve(rx, link, allowed, changed));
                        tokio::pin!(run);
                        tokio::select! {
                            _=disconnected.changed()=>{
                                // Simulate a silent peer with TCP still open.
                                if *disconnected.borrow() {
                                    tokio::time::sleep(TIMEOUT*2).await;
                                }
                            },
                            _=&mut run=>{},
                        }
                    }
                });
            }
        })
    })?;
    Ok((
        Server {
            stop: Some(stop),
            cut,
            accepted,
            policy,
            changed: tx,
        },
        publishers,
        addr,
    ))
}

#[derive(Default)]
struct Assembly {
    partial: Option<(u64, usize, Vec<u8>)>,
    seen: u64,
}
impl Assembly {
    fn push(
        &mut self,
        n: u64,
        total: usize,
        offset: usize,
        data: ByteBuf,
    ) -> io::Result<Option<ByteBuf>> {
        if n <= self.seen
            || !(1..=MAX_VALUE).contains(&total)
            || data.is_empty()
            || data.len() > CHUNK
        {
            return Err(invalid("bad part"));
        }
        let (ordinal, size, bytes) = self
            .partial
            .get_or_insert_with(|| (n, total, Vec::with_capacity(total)));
        if *ordinal != n || *size != total || offset != bytes.len() || offset + data.len() > total {
            return Err(invalid("bad offset"));
        }
        bytes.extend_from_slice(&data);
        if bytes.len() != total {
            return Ok(None);
        }
        self.seen = n;
        Ok(Some(ByteBuf::from(self.partial.take().unwrap().2)))
    }
}
struct Reader {
    inbox: Arc<Inbox>,
    until: u64,
    expires: u64,
    deadline: u64,
    ticket: u64,
    delivered: bool,
    framed: usize,
    assembly: Assembly,
}
fn finish(inbox: &Inbox, status: &'static str) {
    inbox.put(Delivery {
        status,
        ticket: 0,
        ordinal: 0,
        expires: 0,
        limit: None,
        size: 0,
        cut: None,
    });
}
impl Reader {
    fn reply(&mut self, msg: Response, size: usize) -> Result<(), &'static str> {
        if let Response::End(_, reason) = msg {
            return Err(match reason {
                End::Invalid => "invalid",
                End::Withdrawn => "withdrawn",
                End::Denied => "denied",
                End::Incompatible => "incompatible",
            });
        }
        if now() >= self.deadline {
            return Err("expired");
        }
        if self.delivered {
            return Err("invalid");
        }
        self.framed += size;
        let cut = match msg {
            Response::Confirm(_, t, n)
                if t == self.ticket
                    && n == self.assembly.seen
                    && n > 0
                    && self.assembly.partial.is_none() =>
            {
                None
            }
            Response::Part(_, t, n, total, offset, data) if t == self.ticket => {
                let Some(cut) = self
                    .assembly
                    .push(n, total, offset, data)
                    .map_err(|_| "invalid")?
                else {
                    return Ok(());
                };
                Some(cut)
            }
            _ => return Err("invalid"),
        };
        self.delivered = true;
        self.inbox.put(Delivery {
            status: if cut.is_some() { "replace" } else { "confirm" },
            ticket: self.ticket,
            ordinal: self.assembly.seen,
            expires: self.expires,
            limit: Some(self.until),
            size: std::mem::take(&mut self.framed),
            cut,
        });
        Ok(())
    }
}

enum Command {
    Open(Id, Arc<Inbox>, Options),
    Ack(Id, u64),
    Close(Id),
}
struct Connection(queue::Sender<Command>, watch::Sender<bool>, Id);
pub(super) struct Port(queue::Sender<Command>, Id);
impl Port {
    pub(super) fn close(&self) {
        // A full queue also wakes the reaper. Never tear down siblings.
        let _ = self.0.try_send(Command::Close(self.1));
    }
    pub(super) fn ack(&self, t: u64) -> bool {
        self.0.try_send(Command::Ack(self.1, t)).is_ok()
    }
}

#[derive(Default)]
struct Clients {
    readers: BTreeMap<Id, Reader>,
    limit: Option<u64>,
    remote: bool,
}
impl Clients {
    fn failure_status(&self, reason: &'static str) -> &'static str {
        if self.limit.is_some_and(|until| now() >= until) {
            "denied"
        } else {
            reason
        }
    }
    fn retire(&mut self, id: Id, status: &'static str) {
        if let Some(s) = self.readers.remove(&id) {
            finish(&s.inbox, self.failure_status(status));
        }
    }
    fn command(&mut self, c: Command) -> Option<Request> {
        match c {
            Command::Open(id, inbox, opt) => {
                if inbox.closed.load(Ordering::Acquire) {
                    return None;
                }
                if self.readers.len() >= LIMIT {
                    finish(&inbox, "invalid");
                    return None;
                }
                let until = opt.grant.scope.until.min(self.limit.unwrap_or(u64::MAX));
                let expires = (opt.started + LEASE).min(until);
                if now() >= expires {
                    finish(&inbox, self.failure_status("expired"));
                    return None;
                }

                self.readers.insert(
                    id,
                    Reader {
                        inbox,
                        until,
                        expires,
                        deadline: expires,
                        ticket: 1,
                        delivered: false,
                        framed: 0,
                        assembly: Assembly::default(),
                    },
                );
                let mut grant = opt.grant;
                if self.remote {
                    grant.scope.until = 0;
                }
                Some(Request::Open(id, grant))
            }
            Command::Close(id) => self.readers.remove(&id).map(|_| Request::Close(id)),
            Command::Ack(id, t) => {
                let s = self.readers.get_mut(&id)?;
                if !s.delivered || t != s.ticket {
                    self.retire(id, "invalid");
                    return Some(Request::Close(id));
                }
                if now() >= s.deadline {
                    self.retire(id, "expired");
                    return Some(Request::Close(id));
                }
                s.delivered = false;
                s.ticket += 1;
                s.deadline = s.expires;
                s.expires = (now() + LEASE).min(s.until);
                Some(Request::Next(id, s.ticket))
            }
        }
    }
    async fn run(
        &mut self,
        commands: &mut queue::Receiver<Command>,
        mut responses: Incoming<Response>,
        mut link: Link,
    ) -> io::Result<()> {
        // One healthy sibling (even a fragment) proves link progress.
        // Without this watchdog retries keep attaching to a silent peer.
        let mut progress = now() + LEASE;
        loop {
            let t = now();
            if self.limit.is_some_and(|limit| t >= limit) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            if t >= progress {
                return Err(io::ErrorKind::TimedOut.into());
            }
            // Retire an unused pool early, leaving headroom for a
            // re-open just before the idle cutoff.
            let mut deadline = if self.readers.is_empty() {
                progress - LEASE / 2
            } else {
                progress
            };
            if t >= deadline {
                return Ok(());
            }
            deadline = deadline.min(self.limit.unwrap_or(u64::MAX));
            let mut ended = Vec::new();
            for (&id, s) in &self.readers {
                if s.inbox.closed.load(Ordering::Acquire) || t >= s.deadline {
                    ended.push(id);
                } else {
                    deadline = deadline.min(s.deadline);
                }
            }
            let reaped = !ended.is_empty();
            for id in ended {
                self.retire(id, "expired");
                link.send(Request::Close(id)).await?;
            }
            if reaped && self.readers.is_empty() {
                continue;
            }
            tokio::select! {
                Some(msg)=responses.recv()=>{
                    let (msg,size)=msg?;
                    if matches!(msg,Response::End(0,End::Denied)){return Err(io::ErrorKind::PermissionDenied.into());}
                    let id=match &msg{Response::End(i,_)|Response::Confirm(i,..)|Response::Part(i,..)=>*i};
                    if self.readers.contains_key(&id) {progress=now()+LEASE;}
                    if let Some(s)=self.readers.get_mut(&id) && let Err(status)=s.reply(msg,size){
                        self.retire(id,status);
                        link.send(Request::Close(id)).await?;
                    }
                }
                Some(cmd)=commands.recv()=>if let Some(req)=self.command(cmd){link.send(req).await?;},
                _=tokio::time::sleep(Duration::from_millis(deadline.saturating_sub(now())))=>{
                }
            }
        }
    }
}

struct Pool {
    pin: Option<Vec<u8>>,
    addr: SocketAddr,
    config: Arc<ClientConfig>,
    link: u8,
    current: Option<Connection>,
    connections: usize,
}
impl Pool {
    fn connect(&mut self) -> io::Result<Connection> {
        let (tx, mut rx) = queue::channel::<Command>(LIMIT * 4);
        let (cancel, mut cut) = watch::channel(false);
        let addr = self.addr;
        let pin = self.pin.clone();
        let expected = self.config.alpn_protocols[0].clone();
        let connector = TlsConnector::from(self.config.clone());
        let p = profile(self.link)?;
        let rt = runtime()?;
        thread::Builder::new().spawn(move || {
            rt.block_on(async move {
                let mut clients = Clients::default();
                let run = async {
                    let stream=timeout(TIMEOUT,async {
                        let start=now();
                        let socket=Socket::connect(addr).await?;
                        socket.set_nodelay(true)?;
                        let mut stream=connector.connect("localhost".try_into().unwrap(),socket).await?;
                        if stream.get_ref().1.alpn_protocol()!=Some(expected.as_slice()){
                            return Err(invalid("watch protocol mismatch"));
                        }
                        if let Some(pin)=pin {
                            auth::check_pin(&pin,stream.get_ref().1.peer_certificates())?;
                            clients.remote=true;
                        }
                        if clients.remote || expected==auth::protocol(true){
                            let (admission,_)=packet::<auth::Admission>(&mut stream).await?;
                            clients.limit=Some(auth::cutoff(admission,start,now(),clients.remote)?);
                        }
                        Ok(stream)
                    }).await??;
                    duplex(stream, p, |responses, link| {
                        clients.run(&mut rx, responses, link)
                    })
                    .await
                };
                let status = tokio::select! {
                    r=run=>match r {Err(e) if e.kind()==io::ErrorKind::PermissionDenied=>"denied",Err(e)=>failure(e),Ok(())=>"lost"},
                    _=cut.changed()=>"lost",
                };
                let status=clients.failure_status(status);
                rx.close();
                for s in clients.readers.values() {
                    finish(&s.inbox, status);
                }
                while let Some(cmd) = rx.recv().await {
                    if let Command::Open(_, inbox, _) = cmd {
                        finish(&inbox, status);
                    }
                }
            })
        })?;
        self.connections += 1;
        Ok(Connection(tx, cancel, 0))
    }
    fn open(&mut self, options: Options, ops: Ops) -> io::Result<Watch> {
        if options.started > now()
            || options.link != self.link
            || options.addr != self.addr.to_string()
            || !options.control
        {
            return Err(invalid("wrong pool"));
        }
        validate(std::slice::from_ref(&options.grant))?;
        let inbox = Arc::new(Inbox {
            registration: REGISTRATION.fetch_add(1, Ordering::Relaxed),
            slot: Mutex::default(),
            sockets: Mutex::default(),
            closed: AtomicBool::new(false),
            ops,
            generation: options.generation,
        });
        if self
            .current
            .as_ref()
            .is_none_or(|p| p.0.is_closed() || *p.1.borrow())
        {
            self.current = Some(self.connect()?);
        }
        let port = self.current.as_mut().unwrap();
        port.2 += 1;
        if port
            .0
            .try_send(Command::Open(port.2, inbox.clone(), options))
            .is_err()
        {
            finish(&inbox, "lost");
        }
        Ok(Watch(inbox, Endpoint::Shared(Port(port.0.clone(), port.2))))
    }
    fn cut(&mut self) {
        if let Some(port) = self.current.take() {
            port.1.send_replace(true);
        }
    }
}
impl Drop for Pool {
    fn drop(&mut self) {
        self.cut();
    }
}
impl UserData for Pool {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method_mut("open", |lua, this, v: mlua::Value| {
            Ok(this.open(lua.from_value(v)?, crate::modules::shared(lua).ops.clone())?)
        });
        m.add_method_mut("cut", |_, this, ()| {
            this.cut();
            Ok(())
        });
        m.add_method("connections", |_, this, ()| Ok(this.connections));
    }
}
fn listen_lua(
    lua: &Lua,
    v: mlua::Value,
    link: u8,
    policy: auth::Policy,
) -> mlua::Result<(Server, Table, String, mlua::LuaString)> {
    let (server, pubs, addr, cert) = listen_many(lua.from_value(v)?, link, policy, None)?;
    Ok((
        server,
        lua.create_sequence_from(pubs)?,
        addr.to_string(),
        lua.create_string(&cert)?,
    ))
}
pub(super) fn install(lua: &Lua, api: &Table) -> mlua::Result<()> {
    api.set(
        "listen_many",
        lua.create_function(|lua, (v, link): (mlua::Value, u8)| {
            listen_lua(lua, v, link, auth::Policy::default())
        })?,
    )?;
    api.set(
        "pool",
        lua.create_function(|_, (addr, der, link): (String, mlua::LuaString, u8)| {
            Ok(auth::pool(&addr, &der.as_bytes(), link, None)?)
        })?,
    )?;
    auth::install(lua, api)
}

#[cfg(test)]
mod tests;
