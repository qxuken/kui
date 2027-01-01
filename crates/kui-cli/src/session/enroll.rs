//! One-use invitation on the document port. A pinned TLS connection can
//! register only a public device certificate. Private DOC1 requires fresh mTLS.
use super::*;
use crate::simulator::{Lane, Profile as Link};
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    io::Read,
    sync::RwLock,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tokio_rustls::{LazyConfigAcceptor, server::TlsStream};

const PAIR: &[u8] = b"kui-document-enroll/1";
const LIMIT: usize = 16384;
const LIFETIME: u64 = 900;
type Stream = TlsStream<tokio::net::TcpStream>;

fn unix() -> io::Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(bad)?
        .as_secs())
}
fn hash(b: &[u8]) -> [u8; 32] {
    digest::digest(&digest::SHA256, b)
        .as_ref()
        .try_into()
        .unwrap()
}
pub(super) fn read<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<T> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    if !fs::metadata(path)?.is_file() {
        return Err(bad("expected a file"));
    }
    let mut options = fs::File::options();
    #[cfg(unix)]
    options.custom_flags(libc::O_NONBLOCK);
    let file = options.read(true).open(path)?;
    if !file.metadata()?.is_file() {
        return Err(bad("expected a file"));
    }
    let mut data = Vec::new();
    file.take(LIMIT as u64 + 1).read_to_end(&mut data)?;
    if data.len() > LIMIT {
        return Err(bad("oversize enrollment record"));
    }
    serde_json::from_slice(&data).map_err(|_| bad("invalid enrollment record"))
}
fn profile_file(dir: &Path) -> io::Result<fs::File> {
    fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("registration.lock"))
}
pub(super) fn lock(dir: &Path) -> io::Result<fs::File> {
    let file = profile_file(dir)?;
    file.lock()?;
    Ok(file)
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Invitation {
    version: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host: Option<String>,
    addr: SocketAddr,
    actor: String,
    server: Vec<u8>,
    token: [u8; 32],
}
#[derive(Serialize, Deserialize)]
struct Ticket {
    digest: [u8; 32],
    expires: u64,
    credential: Option<Vec<u8>>,
}
fn ticket(path: &Path, name: &str) -> PathBuf {
    path.join(format!("invite-{:x?}", name.as_bytes()))
}
fn replace(path: &Path, t: &Ticket) -> io::Result<()> {
    let dir = path.parent().unwrap();
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    f.write_all(&serde_json::to_vec(t)?)?;
    f.as_file().sync_all()?;
    f.persist(path).map_err(|e| e.error)?;
    sync_dir(dir)
}
pub(super) fn issue(dir: &Path, name: &str, out: &Path, dns: Option<&str>) -> io::Result<()> {
    let _guard = lock(dir)?;
    let Profile {
        addr,
        role:
            Role::Server {
                slots,
                visitors,
                pipe,
                ..
            },
    } = load(dir)?
    else {
        return Err(bad("expected server profile"));
    };
    if pipe.is_some_and(|p| !p.allow_device) {
        return Err(bad("device enrollment disabled"));
    }
    if !slots.iter().any(|n| n == name) || marker(dir, name).try_exists()? {
        return Err(bad("expected an unrevoked invitation slot"));
    }
    let path = ticket(dir, name);
    if path.try_exists()? && read::<Ticket>(&path)?.credential.is_some() {
        return Err(bad("already enrolled"));
    }
    let mut token = [0; 32];
    SystemRandom::new()
        .fill(&mut token)
        .map_err(|_| bad("random source failed"))?;
    let host = match dns {
        Some(h) => match Authority::parse(&format!("{h}:{}", addr.port()))? {
            Authority::Dns(host, _) => Some(host),
            _ => return Err(bad("expected a DNS name")),
        },
        None => None,
    };
    let target = host
        .as_ref()
        .map(|h| format!("{h}:{}", addr.port()))
        .unwrap_or_else(|| addr.to_string());
    let invite = Invitation {
        version: if host.is_some() { 2 } else { 1 },
        host,
        addr,
        actor: actor(name)?,
        server: fs::read(dir.join("cert.der"))?,
        token,
    };
    let url = if visitors {
        visitor::address(addr, invite.host.as_deref(), &invite.server)?
    } else {
        format!("kui://{target}")
    };
    let dest = std::path::absolute(out)?;
    if dest.extension().is_none_or(|s| s != "kui-invite") {
        return Err(bad("expected FILE.kui-invite"));
    }
    let filename = dest
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| bad("bad invitation file"))?;
    save(
        dest.parent().unwrap(),
        filename,
        &serde_json::to_vec(&invite)?,
    )?;
    replace(
        &path,
        &Ticket {
            digest: hash(&token),
            expires: unix()? + LIFETIME,
            credential: None,
        },
    )?;
    println!("{url} · {name} · private invitation valid for 15 minutes");
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Claim {
    actor: String,
    token: [u8; 32],
    der: Vec<u8>,
}
struct Snapshot {
    members: Arc<Vec<Member>>,
    config: Option<Arc<rustls::ServerConfig>>,
}
impl Snapshot {
    fn build(id: &auth::Identity, members: Vec<Member>) -> io::Result<Self> {
        let config = if members.is_empty() {
            None
        } else {
            let mut roots = rustls::RootCertStore::empty();
            for (i, m) in members.iter().enumerate() {
                if members[..i]
                    .iter()
                    .any(|n| n.der == m.der || n.name == m.name)
                {
                    return Err(bad("duplicate credential or actor"));
                }
                roots.add(m.der.clone().into()).map_err(bad)?;
            }
            let mut tls = auth::server_tls(id, auth::client_verifier(roots)?)?;
            tls.alpn_protocols = vec![ALPN.to_vec()];
            Some(Arc::new(tls))
        };
        Ok(Self {
            members: Arc::new(members),
            config,
        })
    }
}
fn member(path: &Path, name: String, der: Vec<u8>) -> Member {
    let m = Member {
        marker: marker(path, &name),
        name,
        der,
        revoked: Arc::default(),
    };
    m.refresh();
    m
}
pub(super) struct Registry {
    pub(super) site: Option<Arc<visitor::Site>>,
    path: PathBuf,
    slots: Vec<String>,
    id: auth::Identity,
    pair: Arc<rustls::ServerConfig>,
    current: RwLock<Snapshot>,
    _serving: fs::File,
    commits: Arc<tokio::sync::Semaphore>,
}
impl Registry {
    pub(super) fn new(
        path: PathBuf,
        slots: Vec<String>,
        peers: Vec<(String, Vec<u8>)>,
        visitors: bool,
        pipe: Option<visitor::Policy>,
    ) -> io::Result<Self> {
        let id = identity(&path)?;
        // Hold through the last pending commit, even during a restart.
        let serving = fs::File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.join("serving"))?;
        serving
            .try_lock()
            .map_err(|_| bad("session profile already in use"))?;
        let site = if visitors {
            let actors = slots
                .iter()
                .chain(peers.iter().map(|(n, _)| n))
                .cloned()
                .collect();
            Some(Arc::new(visitor::Site::new(&path, &id, actors, pipe)?))
        } else {
            None
        };
        let mut members: Vec<_> = peers
            .into_iter()
            .map(|(n, d)| member(&path, n, d))
            .collect();
        for name in &slots {
            let t = ticket(&path, name);
            if t.try_exists()?
                && let Some(der) = read::<Ticket>(&t)?.credential
            {
                members.push(member(&path, name.clone(), der))
            }
        }
        if let Some(v) = &site {
            if members.iter().any(|m| !v.valid_device(&m.der)) {
                return Err(bad("unexpected device identity"));
            }
            v.enrolled(&members);
        }
        Ok(Self {
            site,
            current: RwLock::new(Snapshot::build(&id, members)?),
            _serving: serving,
            commits: Arc::new(tokio::sync::Semaphore::new(4)),
            pair: Arc::new(auth::pairing_tls(&id, PAIR)?),
            id,
            path,
            slots,
        })
    }
    pub(super) fn refresh(&self) {
        let peers = self.current.read().unwrap().members.clone();
        for m in peers.iter() {
            m.refresh()
        }
    }
    // One file lock serializes issue, revoke and binding. The durable record
    // precedes publication, and the same device can retry a lost response.
    fn claim(&self, c: Claim, deadline: Instant) -> io::Result<()> {
        if self.site.as_ref().is_some_and(|v| !v.valid_device(&c.der))
            || !self.slots.contains(&c.actor)
            || !(1..=2048).contains(&c.der.len())
        {
            return Err(bad("invalid claim"));
        }
        let guard = profile_file(&self.path)?;
        loop {
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            match guard.try_lock() {
                Ok(()) => break,
                Err(fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(5)),
                Err(fs::TryLockError::Error(e)) => return Err(e),
            }
        }
        let path = ticket(&self.path, &c.actor);
        let mut t: Ticket = read(&path)?;
        if marker(&self.path, &c.actor).try_exists()?
            || t.digest != hash(&c.token)
            || (t.credential.is_none() && t.expires <= unix()?)
        {
            return Err(bad("invalid invitation"));
        }
        if t.credential.as_ref().is_some_and(|d| d != &c.der) {
            return Err(bad("invitation consumed"));
        }
        let mut members = self.current.read().unwrap().members.as_ref().clone();
        if let Some(m) = members.iter().find(|m| m.name == c.actor) {
            return if m.der == c.der && t.credential.is_some() {
                Ok(())
            } else {
                Err(bad("already enrolled"))
            };
        }
        t.credential = Some(c.der.clone());
        members.push(member(&self.path, c.actor, c.der));
        let snapshot = Snapshot::build(&self.id, members)?;
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        replace(&path, &t)?;
        if let Some(v) = &self.site {
            v.enrolled(&snapshot.members);
        }
        *self.current.write().unwrap() = snapshot;
        Ok(())
    }
    pub(super) async fn accept(
        self: Arc<Self>,
        tcp: tokio::net::TcpStream,
    ) -> io::Result<(Stream, Arc<Vec<Member>>)> {
        let deadline = Instant::now() + WAIT;
        let hello = LazyConfigAcceptor::new(Default::default(), tcp).await?;
        let pairing = hello
            .client_hello()
            .alpn()
            .is_some_and(|mut p| p.next() == Some(PAIR) && p.next().is_none());
        if pairing
            && !self.slots.is_empty()
            && self.site.as_ref().is_none_or(|s| s.devices_allowed())
        {
            let mut stream = hello.into_stream(self.pair.clone()).await?;
            let n = stream.read_u16().await? as usize;
            if !(1..=LIMIT).contains(&n) {
                return Err(bad("invalid enrollment size"));
            }
            let mut data = vec![0; n];
            stream.read_exact(&mut data).await?;
            let claim = serde_json::from_slice(&data).map_err(|_| bad("invalid claim"))?;
            // A cancelled async waiter cannot cancel a filesystem operation.
            // Keep its own permit in the blocking closure until it finishes.
            let permit = self.commits.clone().try_acquire_owned().map_err(bad)?;
            let accepted = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                self.claim(claim, deadline)
            })
            .await
            .map_err(bad)?
            .is_ok();
            stream.write_u8(u8::from(accepted)).await?;
            stream.shutdown().await?;
            return Err(bad("enrollment finished"));
        }
        if let Some(site) = &self.site {
            if hello
                .client_hello()
                .alpn()
                .is_some_and(|mut p| p.next() == Some(visitor::ASSERT) && p.next().is_none())
            {
                site.assertion(hello).await?;
            } else if site.devices_allowed()
                && hello
                    .client_hello()
                    .alpn()
                    .is_some_and(|mut p| p.next() == Some(visitor::APPROVE) && p.next().is_none())
            {
                let members = self.current.read().unwrap().members.clone();
                site.verify(hello, &self.id, members).await?;
            }
            return Err(bad("end of approval"));
        }
        let (cfg, members) = {
            let state = self.current.read().unwrap();
            (
                state
                    .config
                    .clone()
                    .ok_or_else(|| bad("no enrolled devices"))?,
                state.members.clone(),
            )
        };
        Ok((hello.into_stream(cfg).await?, members))
    }
}

// This namespace is disjoint from all user-named profiles. The address is
// routing information. Only an invitation can establish the original pin.
fn endpoint_dir(authority: &Authority) -> io::Result<PathBuf> {
    let id = match authority {
        Authority::Numeric(addr) => format!("{}-{}", addr.ip(), addr.port()),
        Authority::Dns(..) => format!(
            "dns-{}",
            hash(authority.name().as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        ),
    };
    Ok(root()?.join(".addresses").join(id))
}
fn device(dir: &Path, pin: &[u8], actor: &str) -> PathBuf {
    let mut key = pin.to_owned();
    key.extend(binding(actor));
    dir.join(format!("device-{:02x?}", hash(&key)))
}
pub(super) fn saved(authority: &Authority) -> io::Result<Client> {
    let path = endpoint_dir(authority)?;
    if !path.join("profile.json").try_exists()? {
        return Err(bad("invitation required"));
    }
    let Profile {
        addr,
        role: Role::Client {
            actor: name,
            pin,
            host,
        },
    } = load(&path)?
    else {
        return Err(bad("expected device"));
    };
    if !authority.matches(addr, host.as_deref()) {
        return Err(bad("wrong enrolled address"));
    }
    let tls = auth::client_tls(&pin, Some(&identity(&device(&path, &pin, &name))?), ALPN)?;
    Ok(Client {
        name: authority.name(),
        host,
        actor: name,
        addr,
        pin,
        route: Route::Private(Arc::new(tls).into()),
    })
}
fn prepare_device(path: &Path, server: &[u8], name: &str) -> io::Result<Vec<u8>> {
    let device = device(path, server, name);
    if !device.try_exists()? {
        #[cfg(unix)]
        let temp = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(path)?;
        #[cfg(windows)]
        let temp = tempfile::tempdir_in(path)?;
        let pair = rcgen::generate_simple_self_signed(vec!["localhost".into()]).map_err(bad)?;
        save(temp.path(), "key.der", &pair.signing_key.serialize_der())?;
        save(temp.path(), "cert.der", pair.cert.der())?;
        fs::rename(temp.path(), &device)?;
        sync_dir(path)?;
    }
    identity(&device)?;
    fs::read(device.join("cert.der"))
}
pub(super) fn profile(rest: &[String]) -> io::Result<Link> {
    let mut link = Link::default();
    let level = match rest {
        [] => 0,
        [n] if matches!(n.as_str(), "0" | "1" | "2") => n.parse::<u8>().unwrap(),
        _ => return Err(bad(HELP)),
    };
    for _ in 0..level {
        link.adjust(3)
    }
    Ok(link)
}
pub(super) async fn delay(link: Link, n: usize) {
    let now = Instant::now();
    let due = Lane::default().due(now, n, link);
    if due > now {
        tokio::time::sleep_until(due.into()).await
    }
}
async fn exchange(addr: SocketAddr, server: &[u8], claim: Claim, link: Link) -> io::Result<()> {
    let connector = TlsConnector::from(Arc::new(auth::client_tls(server, None, PAIR)?));
    let tcp = tokio::net::TcpStream::connect(addr).await?;
    tcp.set_nodelay(true)?;
    let mut stream = connector
        .connect("localhost".try_into().unwrap(), tcp)
        .await?;
    let conn = stream.get_ref().1;
    auth::check_pin(server, conn.peer_certificates())?;
    if conn.alpn_protocol() != Some(PAIR) {
        return Err(bad("enrollment not supported"));
    }
    let data = serde_json::to_vec(&claim)?;
    if data.len() > LIMIT {
        return Err(bad("oversize claim"));
    }
    delay(link, data.len() + 2).await;
    stream.write_u16(data.len() as u16).await?;
    stream.write_all(&data).await?;
    stream.flush().await?;
    let status = stream.read_u8().await?;
    delay(link, 1).await;
    if status != 1 {
        return Err(bad("invitation declined"));
    }
    Ok(())
}
pub(super) fn durable_dir(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    let parent = path
        .parent()
        .ok_or_else(|| bad("expected absolute session path"))?;
    durable_dir(parent)?;
    if let Err(e) = private_dir().create(path)
        && !(e.kind() == io::ErrorKind::AlreadyExists && path.is_dir())
    {
        return Err(e);
    }
    sync_dir(parent)
}
pub(super) fn client(url: &str, args: &[String]) -> io::Result<()> {
    let url = desktop_url(url).map_err(bad)?;
    let (authority, expected) = if url.contains('#') {
        let (a, pin) = visitor::parse(&url[6..])?;
        (a, Some(pin))
    } else {
        (Authority::parse(&url[6..])?, None)
    };
    let [file, rest @ ..] = args else {
        return Err(bad(HELP));
    };
    let link = profile(rest)?;
    let invite: Invitation = read(Path::new(file))?;
    let addr = invite.addr;
    if !authority.matches(addr, invite.host.as_deref())
        || invite.version != (if invite.host.is_some() { 2 } else { 1 })
        || expected.is_some_and(|pin| visitor::fingerprint(&invite.server) != pin)
        || invite.server.len() > 2048
    {
        return Err(bad("invitation address or version mismatch"));
    }
    let actor = actor(&invite.actor)?;
    let path = endpoint_dir(&authority)?;
    // Persist each newly created directory entry before the server can
    // consume an invitation for a key below it.
    durable_dir(&path)?;
    let guard = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.join("lock"))?;
    guard
        .try_lock()
        .map_err(|_| bad("enrollment in progress"))?;
    if path.join("profile.json").try_exists()? {
        let known = saved(&authority)?;
        if known.actor != actor || known.pin != invite.server {
            return Err(bad("existing enrollment differs"));
        }
        return Ok(());
    }
    let der = prepare_device(&path, &invite.server, &actor)?;
    let claim = Claim {
        actor: actor.clone(),
        token: invite.token,
        der,
    };
    runtime()?.block_on(async {
        timeout(WAIT, async {
            let target = authority::resolve(invite.host.as_deref(), addr)
                .await
                .map_err(|_| bad("cannot resolve enrolled host"))?;
            exchange(target, &invite.server, claim, link).await
        })
        .await
    })??;
    let profile = Profile {
        addr,
        role: Role::Client {
            host: invite.host,
            actor,
            pin: invite.server,
        },
    };
    save(&path, "profile.json", &serde_json::to_vec(&profile)?)?;
    println!("Enrolled {url}");
    Ok(())
}
