//! Independent, single-writer checkpoint. The registrar has no write role.
use super::{
    Key, care, state,
    wire::{self, Answer, Request},
};
use serde::{Deserialize, Serialize};
use serde_bytes::ByteBuf;
use std::{
    io::{self, Read, Write},
    net::SocketAddr,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Head {
    pub seq: u64,
    pub registrar: u64,
    pub leaf: ByteBuf,
    pub epoch: u64,
    pub issuer: ByteBuf,
    pub emergency: u64,
    pub digest: [u8; 32],
}

impl Head {
    fn follows(&self, old: &Head) -> bool {
        if self.seq <= old.seq {
            return self == old;
        }
        let span = self.seq - old.seq;
        let advances =
            |before: u64, after: u64| (before..=before.saturating_add(span)).contains(&after);
        advances(old.registrar, self.registrar)
            && advances(old.epoch, self.epoch)
            && advances(old.emergency, self.emergency)
            && self.emergency - old.emergency
                <= (self.registrar - old.registrar).min(self.epoch - old.epoch)
            && self.registrar - old.registrar - (self.emergency - old.emergency)
                <= span - (self.epoch - old.epoch)
            && (self.registrar == old.registrar) == (self.leaf == old.leaf)
            && (self.epoch == old.epoch) == (self.issuer == old.issuer)
            && self.digest != old.digest
    }
    fn successor(&self, prev: [u8; 32], next: &Head) -> bool {
        prev == self.digest && self.seq.checked_add(1) == Some(next.seq) && next.follows(self)
    }
    pub fn remember(&self) -> io::Result<bool> {
        let path = "observed.json";
        if std::path::Path::new(path).try_exists()? {
            let previous = serde_json::from_slice(&state::read(path)?)?;
            if !self.follows(&previous) {
                return Ok(false);
            }
            if self == &previous {
                return Ok(true);
            }
        }
        state::persist(path, &serde_json::to_vec(self)?, true)?;
        println!(
            "observed {} {} {} {}",
            self.seq, self.registrar, self.epoch, self.emergency
        );
        Ok(true)
    }
}

#[derive(Clone, Copy)]
pub struct Witness {
    pub addr: SocketAddr,
    pub link: u8,
}
impl Witness {
    fn address(self) -> io::Result<SocketAddr> {
        if !super::auth::lan(self.addr) || self.addr.port() > 65533 || self.link > 2 {
            return Err(care("invalid witness port or link"));
        }
        Ok(self.addr)
    }
    fn call(self, offset: i64, req: Request) -> io::Result<Head> {
        match wire::exchange(
            self.address()?,
            self.link,
            offset,
            req,
            &state::read("witness.der")?,
        )? {
            Answer::Observed(h) => Ok(h),
            _ => Err(care("checkpoint refused")),
        }
    }
    pub fn observe(self, offset: i64) -> io::Result<Head> {
        self.call(offset, Request::Observe)
    }
    pub fn commit(self, prev: [u8; 32], next: Head) -> io::Result<()> {
        if self.call(0, Request::Commit(prev, next.clone()))? != next {
            return Err(care("checkpoint mismatch"));
        }
        Ok(())
    }
}

pub fn serve(addr: SocketAddr, link: u8) -> super::Result<()> {
    let addr = Witness { addr, link }.address()?;
    let writer = state::read("writer.der")?;
    let path = "head.json";
    let mut head: Head = serde_json::from_slice(&state::read(path)?)?;
    let (tx, rx) = mpsc::sync_channel(8);
    let ports = wire::Listeners::new(addr, link, &Key::local()?, Some(writer.clone()), tx)?;
    let (stop, quit) = mpsc::channel();
    thread::spawn(move || {
        let _ = io::stdin().lock().read(&mut [0]);
        let _ = stop.send(());
    });
    println!("ready witness {}", head.seq);
    io::stdout().flush()?;
    while quit.try_recv().is_err() {
        ports.accept()?;
        if let Ok(call) = rx.recv_timeout(Duration::from_millis(10)) {
            if Instant::now() >= call.expires {
                continue;
            }
            let answer = match call.request {
                Request::Observe => Answer::Observed(head.clone()),
                Request::Commit(prev, next)
                    if call.device.as_ref() == Some(&writer) && head.successor(prev, &next) =>
                {
                    state::persist(path, &serde_json::to_vec(&next)?, true)?;
                    head = next;
                    println!("checkpoint {}", head.seq);
                    Answer::Observed(head.clone())
                }
                _ => Answer::Denied,
            };
            let _ = call.reply.send(answer);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restored_pair_is_only_detectable_to_readers_with_newer_evidence() {
        // A reader offline since checkpoint 5 cannot distinguish a restored
        // checkpoint 6 from a history that genuinely stopped at 6.
        let offline = Head {
            seq: 5,
            registrar: 3,
            epoch: 2,
            emergency: 1,
            leaf: vec![3].into(),
            issuer: vec![2].into(),
            digest: [5; 32],
        };
        let restored = Head {
            seq: 6,
            registrar: 4,
            leaf: vec![4].into(),
            digest: [6; 32],
            ..offline.clone()
        };
        let informed = Head {
            seq: 7,
            digest: [7; 32],
            ..restored.clone()
        };
        assert!(restored.follows(&offline));
        assert!(restored.follows(&restored));
        assert!(!restored.follows(&informed));
    }
    #[test]
    fn offline_jump_and_exact_compare_exchange() {
        let a = Head {
            seq: 2,
            registrar: 1,
            epoch: 1,
            emergency: 0,
            leaf: vec![1].into(),
            issuer: vec![2].into(),
            digest: [1; 32],
        };
        let b = Head {
            seq: 5,
            registrar: 3,
            epoch: 2,
            emergency: 1,
            leaf: vec![3].into(),
            issuer: vec![4].into(),
            digest: [2; 32],
        };
        assert!(a.follows(&a));
        assert!(
            !Head {
                seq: 3,
                ..b.clone()
            }
            .follows(&a)
        );
        assert!(
            !Head {
                seq: 3,
                registrar: 2,
                emergency: 0,
                ..b.clone()
            }
            .follows(&a)
        );
        assert!(
            !Head {
                leaf: b.leaf.clone(),
                ..a.clone()
            }
            .follows(&a)
        );
        assert!(
            !Head {
                seq: 3,
                ..a.clone()
            }
            .follows(&a)
        );
        assert!(b.follows(&a));
        assert!(!a.follows(&b));
        assert!(!a.successor(a.digest, &b));
        let revoked = Head {
            seq: 3,
            digest: [3; 32],
            ..a.clone()
        };
        assert!(a.successor(a.digest, &revoked));
        assert!(!a.successor(b.digest, &revoked));
        assert!(
            !Head {
                digest: a.digest,
                ..revoked.clone()
            }
            .follows(&revoked)
        );
        assert!(
            !Head {
                epoch: 1,
                issuer: a.issuer.clone(),
                ..b.clone()
            }
            .follows(&a)
        );
        assert!(
            !Head {
                leaf: a.leaf.clone(),
                ..b
            }
            .follows(&a)
        );
    }
}
