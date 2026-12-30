// Throwaway local persistence adapter and independent loopback witness mailbox.
mod simulator;
use rusqlite::{Connection, OptionalExtension};
use std::{
    env,
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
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

fn delay(bytes: usize) {
    let mut p = simulator::Profile::default();
    p.adjust(3);
    p.adjust(3);
    p.latency = 350;
    let due = simulator::Lane::default().due(Instant::now(), bytes, p);
    thread::sleep(due.saturating_duration_since(Instant::now()));
}

// A separate durability domain per demo service. Only the freshest published
// point is retained. Freeze on conflicting claims at the same height.
fn exchange(mut sock: TcpStream, path: &Path) -> Result<()> {
    sock.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut request = [0; 24];
    sock.read_exact(&mut request)?;
    delay(24);
    let mut db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(2))?;
    db.execute_batch("PRAGMA fullfsync=ON; PRAGMA synchronous=FULL;")?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut tip: Vec<u8> = tx.query_row("SELECT v FROM local WHERE k=1", [], |r| r.get(0))?;
    if tip.len() != 24 {
        return Err("ambiguous shared history".into());
    }
    if position(&request) > position(&tip) {
        tip = request.to_vec();
        tx.execute("UPDATE local SET v=?1 WHERE k=1", [&tip])?;
    } else if request != [0; 24] && position(&request) == position(&tip) && tip != request {
        tx.execute("UPDATE local SET v=x'' WHERE k=1", [])?;
        tx.commit()?;
        return Err("conflicting observations".into());
    }
    tx.commit()?;
    delay(24);
    sock.write_all(&tip)?;
    Ok(())
}

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let engine = args.next().unwrap();
    let file = args.next().unwrap();
    let path = Path::new(&file);
    let compact = args.next().as_deref() == Some("compact");
    match engine.as_str() {
        "relay" => {
            let fresh = !path.exists();
            let db = open(path, false)?;
            if fresh {
                db.execute("INSERT INTO local VALUES(1,zeroblob(24))", [])?;
            }
            let listener = TcpListener::bind("127.0.0.1:0")?;
            println!("{}", listener.local_addr()?);
            for stream in listener.incoming() {
                let socket = stream?;
                let path = path.to_owned();
                thread::spawn(move || {
                    if let Err(e) = exchange(socket, &path) {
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
            let db = open(path, engine == "wal")?;
            if compact {
                db.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
                return Ok(());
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
