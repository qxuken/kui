// Standalone experiment. One authority, one local actor. Each input frame holds
// a real Folio checkpoint, a draft and the local outbox bytes.
use std::{
    env, fs,
    io::{self, Read},
    time::Instant,
};
use weekend_db::{Database, Limits};

fn main() -> weekend_db::Result<()> {
    let path = env::args_os().nth(1).unwrap();
    let mut data = Vec::new();
    io::stdin().read_to_end(&mut data).unwrap();
    let mut times = Vec::new();
    let mut offset = 0;
    let mut last = Vec::new();
    let db = Database::create_file(&path, Limits::default())?;
    let actor = db.create_collection()?;
    while offset < data.len() {
        let n = u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap()) as usize;
        offset += 4;
        let record = &data[offset..offset + n];
        offset += n;
        let start = Instant::now();
        let mut tx = db.begin();
        tx.put(actor, b"seen", &db.bytes(&record[..24])?)?;
        tx.put(actor, b"draft", &db.bytes(&record[24..])?)?;
        tx.commit()?;
        times.push(start.elapsed().as_micros());
        last = record.to_vec();
    }
    drop(db);
    let start = Instant::now();
    let db = Database::open_file(&path, Limits::default())?;
    let snap = db.snapshot();
    let read = |key: &[u8]| -> weekend_db::Result<Vec<u8>> {
        Ok(snap
            .get(db.collection_id(1), key)?
            .unwrap()
            .as_bytes()?
            .to_vec())
    };
    let seen = read(b"seen")?;
    assert_eq!(seen, last[..24]);
    assert_eq!(read(b"draft")?, last[24..]);
    let reopen = start.elapsed().as_micros();
    drop(snap);
    drop(db);
    let before = fs::metadata(&path).unwrap().len();
    let start = Instant::now();
    Database::compact_file(&path, Limits::default())?;
    let compact_us = start.elapsed().as_micros();
    let compact_bytes = fs::metadata(&path).unwrap().len();
    let db = Database::open_file(&path, Limits::default())?;
    assert_eq!(
        db.snapshot()
            .get(db.collection_id(1), b"seen")?
            .unwrap()
            .as_bytes()?,
        seen
    );
    times.sort();
    let n = times.len();
    let hex: String = seen.iter().map(|b| format!("{b:02x}")).collect();
    println!(
        "{{\"writes\":{n},\"p50_us\":{},\"p95_us\":{},\"reopen_us\":{reopen},\"file_bytes\":{before},\"compact_bytes\":{compact_bytes},\"compact_us\":{compact_us},\"point\":\"{hex}\"}}",
        times[n / 2],
        times[n * 95 / 100],
    );
    Ok(())
}
