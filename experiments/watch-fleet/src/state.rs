//! Single-writer operator state. Private keys are generated on their owner.
use super::{auth, watch};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Write},
    os::unix::fs::MetadataExt,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::NamedTempFile;

pub fn wall() -> io::Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_millis() as u64)
}
pub fn lock() -> io::Result<File> {
    let dir = File::open(".")?;
    let meta = dir.metadata()?;
    // SAFETY: no inputs or preconditions.
    if meta.mode() & 0o077 != 0 || meta.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::other(
            "run in a dedicated, owned mode 0700 directory",
        ));
    }
    dir.try_lock().map_err(io::Error::other)?;
    // Complete any interrupted rename before trusting this role’s files.
    dir.sync_all()?;
    Ok(dir)
}
pub fn persist(path: &str, data: &[u8], replace: bool) -> io::Result<()> {
    let mut file = NamedTempFile::new_in(".")?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    if replace {
        file.persist(path)?;
    } else {
        file.persist_noclobber(path)?;
    }
    File::open(".")?.sync_all()
}
pub fn read(path: &str) -> io::Result<Vec<u8>> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_file() || m.len() > 65536 || m.mode() & 0o077 != 0 {
        return Err(io::Error::other(format!(
            "expected private regular file {path}"
        )));
    }
    fs::read(path)
}
pub fn generate() -> io::Result<()> {
    let pair =
        rcgen::generate_simple_self_signed(vec!["localhost".into()]).map_err(io::Error::other)?;
    persist("local.pk8", &pair.signing_key.serialize_der(), false)?;
    persist("local.der", pair.cert.der(), false)
}
pub fn identity() -> io::Result<auth::Identity> {
    auth::Identity::from_parts(read("local.der")?, read("local.pk8")?)
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
enum Stage {
    Original,
    Renewed,
    Revoked,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Book {
    issuer: Vec<u8>,
    certificates: [Vec<u8>; 3],
    stage: Stage,
    recorded: u64,
    alice_until: u64,
    bob_until: u64,
}
const BOOK: &str = "sessions.json";
const HORIZON: u64 = 840_000;
fn duration(s: u64) -> io::Result<u64> {
    if !(1..=840).contains(&s) {
        return Err(io::Error::other("expected 1..840 seconds"));
    }
    Ok(s * 1000)
}
pub fn enroll(seconds: u64) -> io::Result<()> {
    let recorded = wall()?;
    let book = Book {
        issuer: read("local.der")?,
        certificates: [read("alice.der")?, read("next.der")?, read("bob.der")?],
        stage: Stage::Original,
        recorded,
        alice_until: recorded + duration(seconds)?,
        bob_until: recorded + HORIZON,
    };
    book.validate(recorded)?;
    persist(BOOK, &serde_json::to_vec(&book)?, false)
}
impl Book {
    fn validate(&self, t: u64) -> io::Result<()> {
        if self.issuer != read("local.der")?
            || self.recorded > t
            || self.alice_until > self.recorded + HORIZON
            || self.bob_until > self.recorded + HORIZON
            || self.certificates.iter().enumerate().any(|(i, c)| {
                c.is_empty()
                    || c.len() > 2048
                    || c == &self.issuer
                    || self.certificates[..i].contains(c)
            })
        {
            return Err(io::Error::other("invalid issuer state or clock rollback"));
        }
        Ok(())
    }
    fn cutoffs(&self, t: u64, tick: u64) -> [u64; 3] {
        let local = |expiry: u64| if expiry <= t { 0 } else { tick + (expiry - t) };
        let a = local(self.alice_until);
        [
            if self.stage == Stage::Original { a } else { 0 },
            if self.stage == Stage::Renewed { a } else { 0 },
            local(self.bob_until),
        ]
    }
}
#[derive(Clone)]
pub struct Registry {
    book: Book,
    gates: [Arc<AtomicU64>; 3],
    epoch: u64,
    boot: u64,
}
impl Registry {
    pub fn load() -> io::Result<Self> {
        let book: Book = serde_json::from_slice(&read(BOOK)?)?;
        let boot = watch::now();
        let epoch = wall()?;
        book.validate(epoch)?;
        let gates = book
            .cutoffs(epoch, boot)
            .map(|v| Arc::new(AtomicU64::new(v)));
        let mut r = Self {
            book,
            gates,
            epoch,
            boot,
        };
        r.checkpoint(epoch)?;
        Ok(r)
    }
    fn checkpoint(&mut self, t: u64) -> io::Result<()> {
        self.book.recorded = t;
        persist(BOOK, &serde_json::to_vec(&self.book)?, true)
    }
    pub fn peers(&self) -> Vec<auth::Peer> {
        self.gates
            .iter()
            .enumerate()
            .map(|(i, gate)| auth::Peer {
                der: self.book.certificates[i].clone(),
                sources: if i == 2 { vec![1] } else { vec![1, 2] },
                deadline: gate.clone(),
            })
            .collect()
    }
    pub fn check(&self) -> io::Result<u64> {
        let t = wall()?;
        if t < self.book.recorded || t.abs_diff(self.epoch + (watch::now() - self.boot)) > 1000 {
            return Err(io::Error::other("issuer clock discontinuity"));
        }
        Ok(t)
    }
    pub fn expiry(&self) -> u64 {
        self.book.alice_until
    }
    pub fn revoked(&self) -> bool {
        self.book.stage == Stage::Revoked
    }
    pub fn active_cert(&self) -> &[u8] {
        &self.book.certificates[usize::from(self.book.stage == Stage::Renewed)]
    }
    pub fn transition(&mut self, renew: Option<u64>) -> io::Result<Vec<u8>> {
        let tick = watch::now();
        let t = self.check()?;
        let old = match self.book.stage {
            Stage::Original => 0,
            Stage::Renewed => 1,
            Stage::Revoked => return Err(io::Error::other("already revoked")),
        };
        let mut candidate = self.book.clone();
        match renew {
            Some(s)
                if old == 0
                    && t < self.book.alice_until
                    && tick < self.gates[0].load(Ordering::Acquire) =>
            {
                candidate.stage = Stage::Renewed;
                candidate.alice_until = t + duration(s)?;
            }
            Some(_) => return Err(io::Error::other("renewal unavailable")),
            None => candidate.stage = Stage::Revoked,
        }
        // One durable decision precedes the in-memory cutover and operator ACK.
        candidate.recorded = t;
        if std::env::var_os("KUI_LAB_SLOW_DISK").is_some() {
            std::thread::sleep(std::time::Duration::from_millis(2600));
        }
        persist(BOOK, &serde_json::to_vec(&candidate)?, true)?;
        self.book = candidate;
        self.gates[old].store(0, Ordering::Release);
        if self.book.stage == Stage::Renewed {
            self.gates[1].store(self.book.cutoffs(t, tick)[1], Ordering::Release);
        }
        Ok(self.book.certificates[old].clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_transitions_leave_the_original_in_place() {
        let boot = watch::now();
        let epoch = wall().unwrap();
        let book = Book {
            issuer: vec![4],
            certificates: [vec![1], vec![2], vec![3]],
            recorded: epoch,
            alice_until: epoch + 30000,
            bob_until: epoch + 60000,
            stage: Stage::Original,
        };
        let gates = book
            .cutoffs(epoch, boot)
            .map(|n| Arc::new(AtomicU64::new(n)));
        let mut registry = Registry {
            book,
            gates,
            epoch,
            boot,
        };
        for ttl in [0, 841] {
            assert!(registry.transition(Some(ttl)).is_err());
            assert_eq!(registry.active_cert(), &[1]);
            assert_eq!(registry.gates[0].load(Ordering::Acquire), boot + 30000);
            assert_eq!(registry.gates[1].load(Ordering::Acquire), 0);
        }
        registry.gates[0].store(boot, Ordering::Release);
        assert!(registry.transition(Some(30)).is_err());
        assert_eq!(registry.book.stage, Stage::Original);
        assert_eq!(registry.book.cutoffs(epoch + 30001, 1), [0, 0, 30000]);
        registry.book.recorded = epoch + 5000;
        assert!(registry.check().is_err());
    }
}
