use super::{
    Key, auth, care,
    recovery::{Head, Witness},
    state, watch,
    wire::{Answer, Call, Listeners, Request},
};
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use std::{
    io,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
};

const PATH: &str = "authority.json";
const PENDING: &str = "authority.next";
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Rotation {
    key: Key,
    generation: u64,
    emergency: u64,
    seq: u64,
    previous: [u8; 32],
}
const LEASE_MS: u64 = 16000;
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Device {
    ticket: Vec<u8>,
    cert: Option<Vec<u8>>,
    revoked: bool,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Book {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rotation: Option<Rotation>,
    #[serde(skip)]
    digest: [u8; 32],
    // Retain the legacy on-disk field name. In protected mode this is
    // the dedicated checkpoint writer, never the serving key.
    #[serde(rename = "registrar")]
    owner: Vec<u8>,
    issuer: Key,
    epoch: u64,
    recorded: u64,
    expires: u64,
    devices: [Device; 2],
}
fn hash(ticket: &[u8]) -> Vec<u8> {
    digest::digest(&digest::SHA256, ticket).as_ref().to_vec()
}
fn valid(der: &[u8]) -> bool {
    (1..=1024).contains(&der.len())
        && rustls::RootCertStore::empty()
            .add(der.to_vec().into())
            .is_ok()
}
pub fn setup(protected: bool) -> io::Result<()> {
    let now = state::wall()?;
    let invite = |i: usize| -> io::Result<Device> {
        let mut ticket = [0; 32];
        SystemRandom::new()
            .fill(&mut ticket)
            .map_err(|_| care("random source"))?;
        state::persist(&format!("ticket-{i}"), &ticket, false)?;
        Ok(Device {
            ticket: hash(&ticket),
            cert: None,
            revoked: false,
        })
    };
    let mut book = Book {
        digest: [0; 32],
        rotation: if protected {
            Some(Rotation {
                key: Key::new()?,
                generation: 1,
                emergency: 0,
                seq: 1,
                previous: [0; 32],
            })
        } else {
            None
        },
        owner: state::read("local.der")?,
        issuer: Key::new()?,
        epoch: 1,
        recorded: now,
        expires: now + 840000,
        devices: [invite(0)?, invite(1)?],
    };
    let data = serde_json::to_vec(&book)?;
    state::persist(PATH, &data, false)?;
    if protected {
        book.digest = commitment(&data);
        state::persist("bootstrap.json", &serde_json::to_vec(&book.head()?)?, false)?;
    }
    Ok(())
}
fn commitment(bytes: &[u8]) -> [u8; 32] {
    digest::digest(&digest::SHA256, bytes)
        .as_ref()
        .try_into()
        .unwrap()
}
fn promote() -> io::Result<()> {
    std::fs::rename(PENDING, PATH)?;
    std::fs::File::open(".")?.sync_all()
}
impl Book {
    fn head(&self) -> io::Result<Head> {
        let r = self
            .rotation
            .as_ref()
            .ok_or_else(|| care("no checkpoint"))?;
        Ok(Head {
            seq: r.seq,
            registrar: r.generation,
            leaf: r.key.cert.clone().into(),
            emergency: r.emergency,
            epoch: self.epoch,
            issuer: self.issuer.cert.clone().into(),
            digest: self.digest,
        })
    }
    fn load(key: &Key, witness: Option<Witness>) -> io::Result<Self> {
        let mut book = Self::read(key, PATH)?;
        if witness.is_some() != book.rotation.is_some() {
            return Err(care("wrong authority mode"));
        }
        if let Some(w) = witness {
            let head = w.observe(0)?;
            if std::path::Path::new(PENDING).try_exists()? {
                let pending = Self::read(key, PENDING)?;
                let next = pending.head()?;
                let prev = pending.rotation.as_ref().unwrap().previous;
                if head != next {
                    if head != book.head()? || prev != head.digest {
                        return Err(care("registry rollback"));
                    }
                    w.commit(prev, next)?;
                }
                promote()?;
                println!("recovered checkpoint {}", pending.head()?.seq);
                book = pending;
            } else if head != book.head()? {
                return Err(care("registry rollback"));
            }
        }
        Ok(book)
    }
    fn read(key: &Key, path: &str) -> io::Result<Self> {
        let bytes = state::read(path)?;
        let mut book: Book = serde_json::from_slice(&bytes)?;
        book.digest = commitment(&bytes);
        let wall = state::wall()?;
        if book.owner != key.cert
            || book.recorded > wall
            || book.expires <= wall
            || book.expires - wall > 840000
            || book.epoch == 0
            || book
                .devices
                .iter()
                .any(|d| d.ticket.len() != 32 || d.cert.as_ref().is_some_and(|c| !valid(c)))
            || book.devices[0].ticket == book.devices[1].ticket
            || book.devices[0].cert.is_some() && book.devices[0].cert == book.devices[1].cert
        {
            return Err(care("invalid or expired authority"));
        }
        if let Some(r) = &book.rotation {
            r.key.identity()?;
        }
        book.issuer.identity()?;
        Ok(book)
    }
    fn device(&self, leaf: &[u8]) -> Option<usize> {
        self.devices
            .iter()
            .position(|d| !d.revoked && d.cert.as_deref() == Some(leaf))
    }
    fn pair(&mut self, ticket: &[u8], der: &[u8]) -> Option<(usize, bool)> {
        if ticket.len() != 32 || !valid(der) || der == self.owner || der == self.issuer.cert {
            return None;
        }
        let id = hash(ticket);
        let i = self
            .devices
            .iter()
            .position(|d| d.ticket == id && !d.revoked)?;
        if let Some(old) = &self.devices[i].cert {
            return (old == der).then_some((i, false));
        }
        if self
            .rotation
            .as_ref()
            .is_some_and(|r| r.emergency > 0 || der == r.key.cert)
        {
            return None;
        }
        if self.devices.iter().any(|d| d.cert.as_deref() == Some(der)) {
            return None;
        }
        self.devices[i].cert = Some(der.to_vec());
        Some((i, true))
    }
    fn save(mut self, witness: Option<Witness>, crash: bool) -> io::Result<Self> {
        self.recorded = state::wall()?;
        if std::env::var_os("KUI_LAB_SLOW_DISK").is_some() {
            thread::sleep(std::time::Duration::from_millis(2600));
        }
        if let Some(w) = witness {
            let r = self.rotation.as_mut().ok_or_else(|| care("wrong mode"))?;
            r.previous = self.digest;
            r.seq = r
                .seq
                .checked_add(1)
                .ok_or_else(|| care("checkpoint limit"))?;
            let data = serde_json::to_vec(&self)?;
            state::persist(PENDING, &data, false)?;
            let prev = self.digest;
            self.digest = commitment(&data);
            w.commit(prev, self.head()?)?;
            if crash {
                std::process::exit(86)
            }
            promote()?;
        } else {
            state::persist(PATH, &serde_json::to_vec(&self)?, true)?;
        }
        Ok(self)
    }
}
struct Lease {
    slot: usize,
    leaf: Vec<u8>,
    gate: Arc<AtomicU64>,
}
enum Change {
    Pair(usize, mpsc::SyncSender<Answer>),
    Rotate,
    Registrar,
    Recover,
    Interrupt,
    Revoke,
}
type Commit = thread::JoinHandle<io::Result<Book>>;
pub struct Server {
    key: Key,
    book: Book,
    ports: Listeners,
    incoming: mpsc::Receiver<Call>,
    live: auth::Live,
    leases: Vec<Lease>,
    pending: Option<(Commit, Change)>,
    serial: u64,
    instance: String,
    boot: u64,
    wall: u64,
    interval: u64,
    rotate_at: u64,
    suspended: bool,
    lose_reply: bool,
    witness: Option<Witness>,
    fences: u8,
}
impl Drop for Server {
    fn drop(&mut self) {
        for l in &self.leases {
            l.gate.store(0, Ordering::Release);
        }
        self.live.clear();
        if let Some((job, _)) = self.pending.take() {
            let _ = job.join();
        }
    }
}
impl Server {
    pub fn new(
        addr: SocketAddr,
        link: u8,
        live: auth::Live,
        seconds: u64,
        instance: String,
        witness: Option<Witness>,
    ) -> io::Result<Self> {
        if !(5..=120).contains(&seconds) {
            return Err(care("rotation interval 5..120 s"));
        }
        let boot = watch::now();
        let wall = state::wall()?;
        let key = Key::local()?;
        let book = Book::load(&key, witness)?;
        let key = book.rotation.as_ref().map(|r| r.key.clone()).unwrap_or(key);
        let (tx, incoming) = mpsc::sync_channel(8);
        let ports = Listeners::new(addr, link, &key, None, tx)?;
        let mut s = Self {
            key,
            book,
            ports,
            incoming,
            live,
            leases: vec![],
            pending: None,
            serial: 0,
            instance,
            boot,
            wall,
            interval: seconds * 1000,
            rotate_at: boot + seconds * 1000,
            suspended: false,
            lose_reply: false,
            witness,
            fences: 0,
        };
        s.refresh()?;
        println!("authority {}", s.book.epoch);
        Ok(s)
    }
    fn refresh(&mut self) -> io::Result<()> {
        if let Some(r) = &self.book.rotation {
            self.key = r.key.clone();
        }
        let devices: Vec<_> = self
            .book
            .devices
            .iter()
            .filter_map(|d| d.cert.clone())
            .collect();
        self.ports.pins(&self.key, &devices)?;
        self.publish()
    }
    fn publish(&self) -> io::Result<()> {
        let peers = self
            .leases
            .iter()
            .filter(|l| l.gate.load(Ordering::Acquire) > watch::now())
            .map(|l| auth::Peer {
                der: l.leaf.clone(),
                deadline: l.gate.clone(),
                sources: if l.slot == 0 { vec![1, 2] } else { vec![1] },
            })
            .collect();
        self.live.publish(self.book.issuer.identity()?, peers)
    }
    fn begin(&mut self, candidate: Book, change: Change) {
        let witness = self.witness;
        let crash = matches!(change, Change::Interrupt);
        self.pending = Some((
            thread::spawn(move || candidate.save(witness, crash)),
            change,
        ));
    }
    fn issue(&mut self, device: &[u8], leaf: Vec<u8>) -> io::Result<Answer> {
        let Some(slot) = self.book.device(device) else {
            return Ok(Answer::Denied);
        };
        if (slot == 0 && self.suspended)
            || !valid(&leaf)
            || self
                .book
                .devices
                .iter()
                .any(|d| d.cert.as_ref() == Some(&leaf))
            || leaf == self.book.issuer.cert
            || leaf == self.key.cert
            || self.leases.iter().any(|l| l.leaf == leaf)
        {
            return Ok(Answer::Denied);
        }
        if self.leases.iter().filter(|l| l.slot == slot).count() >= 4 {
            return Ok(Answer::Busy);
        }
        let deadline = (watch::now() + LEASE_MS).min(self.boot + (self.book.expires - self.wall));
        if deadline <= watch::now() {
            return Ok(Answer::Denied);
        }
        self.leases.push(Lease {
            slot,
            leaf,
            gate: Arc::new(AtomicU64::new(deadline)),
        });
        self.publish()?;
        self.serial += 1;
        println!("issued {} {} {}", slot, self.book.epoch, self.serial);
        Ok(Answer::Granted {
            issuer: self.book.issuer.cert.clone().into(),
            epoch: self.book.epoch,
            serial: self.serial,
            instance: self.instance.clone(),
            sources: if slot == 0 { 2 } else { 1 },
        })
    }
    fn dispatch(&mut self, call: Call, operator_waiting: bool) -> io::Result<()> {
        if std::time::Instant::now() >= call.expires {
            return Ok(());
        }
        if self.fences > 0 || (self.witness.is_some() && !self.ports.current(&call)) {
            let _ = call.reply.send(Answer::Busy);
            return Ok(());
        }
        let answer = match call.request {
            Request::Observe | Request::Commit(..) => Answer::Denied,
            Request::Pair(ticket, cert) => {
                if operator_waiting || self.pending.is_some() {
                    Answer::Busy
                } else {
                    let mut next = self.book.clone();
                    match next.pair(&ticket, &cert) {
                        None => Answer::Denied,
                        Some((_, false)) => Answer::Paired,
                        Some((i, true)) => {
                            self.begin(next, Change::Pair(i, call.reply));
                            return Ok(());
                        }
                    }
                }
            }
            Request::Issue(leaf) => {
                let result =
                    self.issue(call.device.as_deref().unwrap_or_default(), leaf.into_vec())?;
                if self.lose_reply && matches!(result, Answer::Granted { .. }) {
                    println!("dropped issuance reply");
                    self.lose_reply = false;
                    return Ok(());
                }
                result
            }
        };
        let _ = call.reply.send(answer);
        Ok(())
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn fence(&mut self) {
        self.fences += 1;
        for l in self.leases.drain(..) {
            l.gate.store(0, Ordering::Release);
        }
        self.live.clear();
        println!("fenced {}", self.fences);
    }
    pub fn suspend(&mut self) -> io::Result<()> {
        self.suspended = true;
        for l in self.leases.iter().filter(|l| l.slot == 0) {
            l.gate.store(0, Ordering::Release);
        }
        self.publish()
    }
    pub fn command(&mut self, cmd: &str) -> io::Result<()> {
        if self.busy() {
            return Err(care("state transition pending"));
        }
        let mut next = self.book.clone();
        match cmd {
            "registrar" | "recover" | "interrupt" => {
                let r = next.rotation.as_mut().ok_or_else(|| care("no witness"))?;
                r.key = Key::new()?;
                r.generation = r
                    .generation
                    .checked_add(1)
                    .ok_or_else(|| care("generation limit"))?;
                let change = match cmd {
                    "recover" => {
                        if self.fences == 0 {
                            return Err(care("recovery requires a fence"));
                        }
                        r.emergency = r
                            .emergency
                            .checked_add(1)
                            .ok_or_else(|| care("recovery limit"))?;
                        next.epoch = next
                            .epoch
                            .checked_add(1)
                            .ok_or_else(|| care("epoch limit"))?;
                        next.issuer = Key::new()?;
                        Change::Recover
                    }
                    "interrupt" => Change::Interrupt,
                    _ => Change::Registrar,
                };
                self.begin(next, change);
            }
            "rotate" => {
                next.epoch = next
                    .epoch
                    .checked_add(1)
                    .ok_or_else(|| care("issuer epochs exhausted"))?;
                next.issuer = Key::new()?;
                self.begin(next, Change::Rotate);
            }
            "revoke" => {
                self.suspend()?;
                next.devices[0].revoked = true;
                self.begin(next, Change::Revoke);
            }
            "drop" => {
                self.live.disconnect();
                println!("applied drop 0");
            }
            "lose" => {
                self.lose_reply = true;
                println!("applied lose 0");
            }
            "crash" => std::process::exit(86),
            _ => return Err(care("unknown authority command")),
        }
        Ok(())
    }
    pub fn tick(&mut self, operator_waiting: bool) -> io::Result<()> {
        let now = watch::now();
        let wall = state::wall()?;
        if wall < self.book.recorded
            || wall.abs_diff(self.wall + (now - self.boot)) > 1000
            || wall >= self.book.expires
        {
            return Err(care("authority expired or clock discontinuity"));
        }
        self.leases.retain(|l| l.gate.load(Ordering::Acquire) > now);
        if self
            .pending
            .as_ref()
            .is_some_and(|(job, _)| job.is_finished())
        {
            let (job, event) = self.pending.take().unwrap();
            self.book = job.join().map_err(|_| care("storage worker failed"))??;
            self.refresh()?;
            match event {
                Change::Pair(i, reply) => {
                    println!("paired {i}");
                    let _ = reply.send(Answer::Paired);
                }
                Change::Recover => {
                    self.fences -= 1;
                    println!("applied recover {}", self.book.head()?.registrar);
                }
                Change::Registrar => println!("applied registrar {}", self.book.head()?.registrar),
                Change::Interrupt => return Err(care("missed crash point")),
                Change::Rotate => {
                    self.rotate_at = now + self.interval;
                    println!("applied rotate {}", self.book.epoch);
                }
                Change::Revoke => println!("applied revoke {}", self.book.epoch),
            }
        }
        if now >= self.rotate_at && !self.busy() && !operator_waiting {
            self.command("rotate")?;
        }
        self.ports.accept()?;
        while let Ok(c) = self.incoming.try_recv() {
            self.dispatch(c, operator_waiting)?
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_is_idempotent_and_bound_to_one_device() {
        let slots = [1, 2].map(|n| Device {
            ticket: hash(&[n; 32]),
            cert: None,
            revoked: false,
        });
        let mut book = Book {
            digest: [0; 32],
            rotation: None,
            owner: Key::new().unwrap().cert,
            issuer: Key::new().unwrap(),
            epoch: 1,
            recorded: 0,
            expires: 10000,
            devices: slots,
        };
        let a = Key::new().unwrap().cert;
        let b = Key::new().unwrap().cert;
        assert_eq!(book.pair(&[1; 32], &a), Some((0, true)));
        // A lost reply and restart must not consume a second slot.
        let mut saved: Book = serde_json::from_slice(&serde_json::to_vec(&book).unwrap()).unwrap();
        assert_eq!(saved.pair(&[1; 32], &a), Some((0, false)));
        assert_eq!(saved.pair(&[2; 32], &a), None);
        assert_eq!(saved.pair(&[1; 32], &b), None);
        assert_eq!(saved.pair(&[2; 32], &b), Some((1, true)));
        book.rotation = Some(Rotation {
            key: Key::new().unwrap(),
            generation: 2,
            emergency: 1,
            seq: 3,
            previous: [0; 32],
        });
        // A lost pairing reply may still be acknowledged for a known device,
        // but an unused ticket no longer binds anyone after an incident.
        assert_eq!(book.pair(&[1; 32], &a), Some((0, false)));
        assert_eq!(book.pair(&[2; 32], &b), None);
        saved.devices[0].revoked = true;
        assert_eq!(saved.device(&a), None);
        assert_eq!(saved.pair(&[1; 32], &a), None);
        assert_eq!(saved.device(&b), Some(1));
    }
}
