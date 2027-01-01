// Throwaway local persistence adapter and independent loopback witness mailbox.
mod simulator;
use rusqlite::{Connection, OptionalExtension};
use std::{
    env,
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};
#[cfg(feature = "weekend")]
use weekend_db::{Database, Limits};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn open(path: &Path, wal: bool) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(2))?;
    db.pragma_update(None, "journal_mode", if wal { "WAL" } else { "DELETE" })?;
    db.execute_batch("PRAGMA fullfsync=ON; PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS local(k INTEGER PRIMARY KEY,v BLOB NOT NULL);")?;
    Ok(db)
}

fn position(data: &[u8]) -> u64 {
    u64::from_le_bytes(data[..8].try_into().unwrap())
}

fn profile() -> simulator::Profile {
    let mut p = simulator::Profile::default();
    p.adjust(3);
    p.adjust(3);
    p.latency = 350;
    p
}
fn delay(bytes: usize) {
    let due = simulator::Lane::default().due(Instant::now(), bytes, profile());
    thread::sleep(due.saturating_duration_since(Instant::now()));
}

// A separate durability domain per demo service. Only the freshest published
// point is retained. Freeze on conflicting claims at the same height.
type Signal = Arc<(Mutex<u64>, Condvar)>;

// One watch per authorized viewer. Send changes and a bounded heartbeat.
fn watch(mut sock: TcpStream, db: &Connection, signal: &Signal, path: &Path) -> Result<()> {
    sock.set_write_timeout(Some(Duration::from_secs(2)))?;
    sock.set_read_timeout(Some(Duration::from_millis(25)))?;
    // Propagation overlaps across records, just like the app link. Never make
    // a new observation wait for an in-flight heartbeat to reach the client.
    let mut lane = simulator::Lane::default();
    let mut queue = std::collections::VecDeque::new();
    let mut last = None;
    let mut heartbeat = Instant::now();
    loop {
        let generation = *signal.0.lock().unwrap();
        let now = Instant::now();
        if (last != Some(generation) || now >= heartbeat) && queue.len() < 16 {
            let point: Vec<u8> = db.query_row("SELECT v FROM local WHERE k=1", [], |r| r.get(0))?;
            if point.len() != 24 {
                return Err("conflict while watching".into());
            }
            queue.push_back((lane.due(now, 24, profile()), point));
            last = Some(generation);
            heartbeat = now + Duration::from_millis(650);
        }
        if queue.front().is_some_and(|(due, _)| *due <= now) {
            // Skip delivery during the outage probe. Keep polling for disconnects.
            if path.with_added_extension("hold-watch").exists() {
                // The watch is one-way after registration. A timeout keeps
                // the stream parked, EOF releases its database and thread.
                match sock.peek(&mut [0]) {
                    Ok(_) => return Ok(()),
                    Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => continue,
                    Err(e) => return Err(e.into()),
                }
            }
            let (_, point) = queue.pop_front().unwrap();
            if let Err(e) = sock.write_all(&point) {
                if matches!(
                    e.kind(),
                    io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
                ) {
                    return Ok(());
                }
                return Err(e.into());
            }
            continue;
        }
        let next = queue
            .front()
            .map_or(heartbeat, |(due, _)| (*due).min(heartbeat));
        let guard = signal.0.lock().unwrap();
        let _wait = signal
            .1
            .wait_timeout_while(guard, next.saturating_duration_since(Instant::now()), |n| {
                *n == generation
            })
            .unwrap();
    }
}

fn exchange(mut sock: TcpStream, path: &Path, signal: &Signal) -> Result<()> {
    sock.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut request = [0; 24];
    sock.read_exact(&mut request)?;
    delay(24);
    if path.with_added_extension("cut").exists() {
        return Ok(());
    }
    let mut db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(2))?;
    db.execute_batch("PRAGMA fullfsync=ON; PRAGMA synchronous=FULL;")?;
    if request == [255; 24] {
        return watch(sock, &db, signal, path);
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut tip: Vec<u8> = tx.query_row("SELECT v FROM local WHERE k=1", [], |r| r.get(0))?;
    if tip.len() != 24 {
        return Err("ambiguous shared history".into());
    }
    let changed = position(&request) > position(&tip);
    if changed {
        tip = request.to_vec();
        tx.execute("UPDATE local SET v=?1 WHERE k=1", [&tip])?;
    } else if request != [0; 24] && position(&request) == position(&tip) && tip != request {
        tx.execute("UPDATE local SET v=x'' WHERE k=1", [])?;
        tx.commit()?;
        return Err("conflicting observations".into());
    }
    tx.commit()?;
    if changed {
        *signal.0.lock().unwrap() += 1;
        signal.1.notify_all();
    }
    // One-shot loss of the independent acknowledgement, after its commit.
    if changed && std::fs::remove_file(path.with_added_extension("drop-ack")).is_ok() {
        return Ok(());
    }
    delay(24);
    sock.write_all(&tip)?;
    Ok(())
}

// Segment zero atomically replaces the previous generation. Keys 1..=128
// hold the existing KED3 bytes. A zero-based index must match the last commit.
fn segment(data: &[u8], count: u32) -> Result<(u32, &[u8])> {
    if data.len() <= 4 {
        return Err("missing checkpoint record".into());
    }
    let index = u32::from_le_bytes(data[..4].try_into()?);
    let bytes = &data[4..];
    if index >= 128 || (index != 0 && index != count) || (index == 0) != bytes.starts_with(b"KED3")
    {
        return Err("out of sequence checkpoint".into());
    }
    Ok((index + 1, bytes))
}

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let engine = args.next().unwrap();
    let file = args.next().unwrap();
    let path = Path::new(&file);
    let compact = args.next().as_deref() == Some("compact");
    let delta = engine.ends_with("-delta");
    let engine = engine.strip_suffix("-delta").unwrap_or(&engine);
    match engine {
        "relay" => {
            let fresh = !path.exists();
            let db = open(path, false)?;
            if fresh {
                db.execute("INSERT INTO local VALUES(1,zeroblob(24))", [])?;
            }
            let listener = TcpListener::bind("127.0.0.1:0")?;
            println!("{}", listener.local_addr()?);
            let signal = Signal::default();
            for stream in listener.incoming() {
                let signal = signal.clone();
                let socket = stream?;
                let path = path.to_owned();
                thread::spawn(move || {
                    if let Err(e) = exchange(socket, &path, &signal) {
                        eprintln!("mailbox: {e}")
                    }
                });
            }
            Ok(())
        }
        #[cfg(feature = "weekend")]
        "weekend" => {
            if compact {
                Database::compact_file(path, Limits::default())?;
                return Ok(());
            }
            let db = if path.exists() {
                Database::open_file(path, Limits::default())?
            } else {
                let db = Database::create_file(path, Limits::default())?;
                db.create_collection()?;
                db
            };
            let actor = db.collection_id(1);
            if delta {
                let mut count = match db.snapshot().get(actor, b"head")? {
                    Some(value) => u32::from_le_bytes(value.as_bytes()?.try_into()?),
                    None => 0,
                };
                if count > 128 {
                    return Err("invalid segment count".into());
                }
                return serve(|bytes| {
                    if let Some(data) = bytes {
                        let (next, part) = segment(data, count)?;
                        let mut tx = db.begin();
                        if next == 1 {
                            for i in 2..=count {
                                tx.delete(actor, &i.to_le_bytes())?;
                            }
                        }
                        tx.put(actor, &next.to_le_bytes(), &db.bytes(part)?)?;
                        tx.put(actor, b"head", &db.bytes(&next.to_le_bytes())?)?;
                        tx.commit()?;
                        count = next;
                        Ok(vec![])
                    } else {
                        let snap = db.snapshot();
                        let mut journal = Vec::new();
                        for i in 1..=count {
                            let v = snap
                                .get(actor, &i.to_le_bytes())?
                                .ok_or("missing checkpoint segment")?;
                            journal.extend_from_slice(v.as_bytes()?);
                        }
                        Ok(journal)
                    }
                });
            }
            serve(|bytes| {
                if let Some(data) = bytes {
                    let mut tx = db.begin();
                    tx.put(actor, b"state", &db.bytes(data)?)?;
                    tx.commit()?;
                    Ok(vec![])
                } else {
                    match db.snapshot().get(actor, b"state")? {
                        Some(value) => Ok(value.as_bytes()?.to_vec()),
                        None => Ok(vec![]),
                    }
                }
            })
        }
        "sqlite" | "wal" => {
            let mut db = open(path, engine == "wal")?;
            if compact {
                db.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
                return Ok(());
            }
            if delta {
                return serve(|bytes| {
                    if let Some(data) = bytes {
                        let tx = db.transaction()?;
                        let count: u32 =
                            tx.query_row("SELECT count(*) FROM local", [], |r| r.get(0))?;
                        let (next, part) = segment(data, count)?;
                        if next == 1 {
                            tx.execute("DELETE FROM local", [])?;
                        }
                        tx.execute(
                            "INSERT INTO local VALUES(?1,?2)",
                            rusqlite::params![next, part],
                        )?;
                        tx.commit()?;
                        Ok(vec![])
                    } else {
                        let mut stmt = db.prepare("SELECT k,v FROM local ORDER BY k")?;
                        let mut rows = stmt.query([])?;
                        let mut journal = Vec::new();
                        let mut next = 1u32;
                        while let Some(row) = rows.next()? {
                            if row.get::<_, u32>(0)? != next {
                                return Err("missing checkpoint segment".into());
                            }
                            journal.extend(row.get::<_, Vec<u8>>(1)?);
                            next += 1;
                        }
                        Ok(journal)
                    }
                });
            }
            serve(|bytes| {
                if let Some(data) = bytes {
                    db.execute(
                        "INSERT INTO local VALUES(1,?1) ON CONFLICT(k) DO UPDATE SET v=excluded.v",
                        [data],
                    )?;
                    Ok(vec![])
                } else {
                    Ok(db
                        .query_row("SELECT v FROM local WHERE k=1", [], |r| r.get(0))
                        .optional()?
                        .unwrap_or_default())
                }
            })
        }
        _ => Err("unknown store".into()),
    }
}

// Each actor owns one atomic opaque snapshot. Zero length reads it.
fn serve(mut apply: impl FnMut(Option<&[u8]>) -> Result<Vec<u8>>) -> Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut size = [0; 4];
    while input.read_exact(&mut size).is_ok() {
        let n = u32::from_le_bytes(size) as usize;
        if n > 16 << 20 {
            return Err("snapshot too large".into());
        }
        let mut buf = vec![0; n];
        input.read_exact(&mut buf)?;
        let value = apply((n != 0).then_some(&buf))?;
        output.write_all(&(value.len() as u32).to_le_bytes())?;
        output.write_all(&value)?;
        output.flush()?;
    }
    Ok(())
}
