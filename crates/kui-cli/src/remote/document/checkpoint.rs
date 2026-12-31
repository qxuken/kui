//! Prototype checkpoint deltas. Offsets refer to the immutable base. The
//! writer computes its own changes against the last *written* state, since
//! intermediate saves may have been coalesced by the viewer.
use super::{PACKED, invalid, packed, unpack};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Seek, SeekFrom, Write},
    path::Path,
};

#[derive(Serialize, Deserialize)]
struct Change {
    at: usize,
    end: usize,
    #[serde(with = "serde_bytes")]
    data: Vec<u8>,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Delta(Vec<Change>);

pub(super) fn edges(a: &[u8], b: &[u8]) -> (usize, usize) {
    let front = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let back = a[front..]
        .iter()
        .rev()
        .zip(b[front..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    (front, back)
}
impl Delta {
    pub fn between(a: &[u8], b: &[u8]) -> Self {
        let (front, back) = edges(a, b);
        let (end, new_end) = (a.len() - back, b.len() - back);
        if front == end && front == new_end {
            return Self(vec![]);
        }
        // A length-prefixed blob often changes in two places: its length
        // word and the edit. Keep the longest aligned island between them.
        let (mut run, mut best, mut stop) = (0, 0, 0);
        for i in front..end.min(new_end) {
            if a[i] == b[i] {
                run += 1;
            } else {
                run = 0;
            }
            if run > best {
                best = run;
                stop = i + 1;
            }
        }
        if best >= 24 {
            let start = stop - best;
            Self(vec![
                Change {
                    at: front,
                    end: start,
                    data: b[front..start].to_vec(),
                },
                Change {
                    at: stop,
                    end,
                    data: b[stop..new_end].to_vec(),
                },
            ])
        } else {
            Self(vec![Change {
                at: front,
                end,
                data: b[front..new_end].to_vec(),
            }])
        }
    }
    pub fn apply(self, base: &[u8], limit: usize) -> io::Result<Vec<u8>> {
        let mut out = Vec::with_capacity(base.len());
        let mut pos = 0;
        for c in self.0 {
            if c.at < pos || c.at > c.end || c.end > base.len() {
                return Err(invalid("bad checkpoint range"));
            }
            out.extend(&base[pos..c.at]);
            out.extend(c.data);
            pos = c.end;
        }
        out.extend(&base[pos..]);
        if out.len() > limit {
            return Err(invalid("checkpoint too large"));
        }
        Ok(out)
    }
}
const MAGIC: &[u8] = b"KED3";
#[derive(Serialize, Deserialize)]
struct Record {
    base: u64,
    pending: bool,
    draft: Delta,
    text: Delta,
}
#[derive(Default)]
pub(super) struct Journal {
    count: u64,
    offset: usize,
    pending: bool,
    draft: Vec<u8>,
    text: Vec<u8>,
}
impl Journal {
    pub fn open(raw: &[u8]) -> io::Result<Self> {
        let mut state = Self {
            offset: MAGIC.len(),
            ..Default::default()
        };
        let mut rest = raw
            .strip_prefix(MAGIC)
            .ok_or_else(|| invalid("bad journal"))?;
        // A killed writer may leave a partial final record. Only complete
        // revisions participate in replay. The next append drops that tail.
        while rest.len() >= 4 {
            let n = u32::from_le_bytes(rest[..4].try_into().unwrap()) as usize;
            if n > 512 << 10 {
                return Err(invalid("journal record too large"));
            }
            if rest.len() < 4 + n {
                break;
            }
            let change: Record = unpack(
                rest[4..4 + n]
                    .strip_prefix(PACKED)
                    .ok_or_else(|| invalid("unknown checkpoint encoding"))?,
            )?;
            if change.base != state.count {
                return Err(invalid("wrong checkpoint revision"));
            }
            state.draft = change.draft.apply(&state.draft, 262144)?;
            state.text = change.text.apply(&state.text, 131072)?;
            state.pending = change.pending;
            state.count += 1;
            state.offset += 4 + n;
            rest = &rest[4 + n..];
        }
        if state.count == 0 {
            return Err(invalid("missing journal seed"));
        }
        Ok(state)
    }
    pub fn recovery(&self) -> Vec<u8> {
        let mut raw = b"KED2".to_vec();
        raw.push(self.pending.into());
        for part in [&self.draft, &self.text] {
            raw.extend((part.len() as u32).to_le_bytes());
            raw.extend(part);
        }
        raw
    }
    pub fn write(&mut self, path: &Path, data: &[u8]) -> io::Result<usize> {
        let offset = self.offset;
        self.append(data, |index, bytes| {
            if index == 0 {
                let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
                tmp.write_all(bytes)?;
                tmp.persist(path)?;
            } else {
                // Windows append-only handles cannot truncate a partial tail.
                let mut f = fs::OpenOptions::new().write(true).open(path)?;
                if f.metadata()?.len() < offset as u64 {
                    return Err(invalid("journal truncated"));
                }
                f.set_len(offset as u64)?;
                f.seek(SeekFrom::Start(offset as u64))?;
                f.write_all(bytes)?;
            }
            Ok(())
        })
    }
    pub fn append(
        &mut self,
        data: &[u8],
        commit: impl FnOnce(u32, &[u8]) -> io::Result<()>,
    ) -> io::Result<usize> {
        let mut data = data
            .strip_prefix(b"KED2")
            .ok_or_else(|| invalid("missing recovery state"))?;
        let pending = super::reducer::take(&mut data, 1)?[0] != 0;
        let draft = super::reducer::blob(&mut data, 262144)?;
        let text = super::reducer::blob(&mut data, 131072)?;
        if !data.is_empty() {
            return Err(invalid("trailing recovery state"));
        }
        let reset = self.count == 0 || self.count >= 128 || self.offset >= 1024 * 1024;
        let empty = Self::default();
        let old = if reset { &empty } else { &*self };
        let record = packed(&Record {
            base: old.count,
            pending,
            draft: Delta::between(&old.draft, draft),
            text: Delta::between(&old.text, text),
        })?;
        let mut bytes = if reset { MAGIC.to_vec() } else { Vec::new() };
        bytes.extend((record.len() as u32).to_le_bytes());
        bytes.extend(record);
        commit(old.count as u32, &bytes)?;
        *self = Self {
            count: old.count + 1,
            offset: old.offset + bytes.len(),
            pending,
            draft: draft.to_vec(),
            text: text.to_vec(),
        };
        Ok(bytes.len())
    }
}

impl super::shared::Store {
    pub fn segment(&mut self, index: u32, record: &[u8]) -> io::Result<()> {
        let mut data = index.to_le_bytes().to_vec();
        data.extend_from_slice(record);
        self.save(&data).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_compaction_and_incomplete_append() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("draft");
        let mut journal = Journal::default();
        for i in 0..260 {
            let new = Journal {
                draft: vec![42; i],
                text: "écho".repeat(260 - i).into_bytes(),
                pending: i % 2 == 0,
                ..Default::default()
            }
            .recovery();
            journal.write(&path, &new).unwrap();
            let mut raw = fs::read(&path).unwrap();
            raw.extend([8, 0, 0, 0, 1, 2]);
            fs::write(&path, &raw).unwrap();
            journal = Journal::open(&raw).unwrap();
            assert_eq!(journal.recovery(), new);
            assert_eq!(journal.count, (i % 128 + 1) as u64);
        }
    }
}

// Throwaway comparison. Use actual journal encoding, commit barrier and recovery.
#[test]
#[ignore = "run scripts/bench-shared-store.py --incremental"]
fn checkpoint_storage_probe() -> io::Result<()> {
    use super::shared::Store;
    use std::time::Instant;
    let helper = std::env::var_os("KUI_STORE_HELPER").unwrap();
    let mut engines = ["weekend", "wal", "weekend-delta", "wal-delta"];
    for size in [2048, 59000] {
        for trial in 1..=3 {
            for engine in engines {
                let incremental = engine.ends_with("-delta");
                let dir = tempfile::tempdir()?;
                let path = dir.path().join("state");
                let spawn = || Store::spawn(&helper, engine, &path);
                let mut store = spawn()?;
                assert!(store.read()?.is_none());
                let mut journal = Journal::default();
                let mut text = vec![b'x'; size];
                let mut saves = Vec::new();
                let mut reopened = Vec::new();
                let mut payload = 0;
                let mut crash_size = 0;
                for step in 1..=160 {
                    // One insert into an offline overlay. The reducer checkpoint remains stable.
                    text.insert(size / 2, b'A' + (step % 26) as u8);
                    let raw = Journal {
                        draft: vec![b'x'; size],
                        text: text.clone(),
                        pending: true,
                        ..Default::default()
                    }
                    .recovery();
                    let t = Instant::now();
                    payload += if incremental {
                        journal.append(&raw, |i, v| store.segment(i, v))? + 4
                    } else {
                        store.save(&raw)?
                    };
                    saves.push(t.elapsed().as_micros());
                    if [128, 129, 160].contains(&step) {
                        store.0.kill()?;
                        drop(store);
                        crash_size = fs::read_dir(dir.path())?
                            .map(|p| p.unwrap().metadata().unwrap().len())
                            .sum::<u64>();
                        let t = Instant::now();
                        store = spawn()?;
                        let saved = store.read()?.unwrap();
                        if incremental {
                            journal = Journal::open(&saved)?;
                            assert_eq!(journal.recovery(), raw);
                        } else {
                            assert_eq!(saved, raw)
                        }
                        reopened.push(t.elapsed().as_micros());
                    }
                }
                drop(store);
                let closed = fs::metadata(&path)?.len();
                assert!(
                    std::process::Command::new(&helper)
                        .arg(engine)
                        .arg(&path)
                        .arg("compact")
                        .status()?
                        .success()
                );
                let compact = fs::metadata(&path)?.len();
                let saved = spawn()?.read()?.unwrap();
                let bytes = if incremental {
                    Journal::open(&saved)?.recovery()
                } else {
                    saved
                };
                assert_eq!(
                    bytes,
                    Journal {
                        draft: vec![b'x'; size],
                        text,
                        pending: true,
                        ..Default::default()
                    }
                    .recovery()
                );
                saves.sort_unstable();
                println!(
                    "{}",
                    serde_json::json!({"engine":engine,"draft_bytes":size,"trial":trial,"saves":160,"payload":payload,"p50_us":saves[80],"p95_us":saves[152],"crash_bytes":crash_size,"closed_bytes":closed,"compact_bytes":compact,"restart_us":reopened,"recovered":true})
                );
            }
            engines.rotate_left(1);
        }
    }
    Ok(())
}
