//! Display-free DOC1 chat client. Same admission and link profiles as kui.
//! Timings cover one completed exchange at a time, excluding rendering.
use super::{
    Result, session,
    simulator::{Lane, Profile},
};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Default)]
struct Transfer {
    duration: Duration,
    // Cumulative bytes and time at each delivered block in the 1 MiB trial.
    blocks: Vec<(u64, u128)>,
}

struct Probe {
    socket: UnixStream,
    received: usize,
    profile: Profile,
    up: Lane,
    down: Lane,
}
impl Probe {
    fn logical(
        origin: &session::origin::Origin,
        target: &str,
        cursor: Option<[u64; 2]>,
    ) -> Result<Self> {
        let socket = origin.open(target, cursor)?.socket;
        socket.set_read_timeout(Some(Duration::from_secs(12)))?;
        Ok(Self {
            socket,
            received: 0,
            profile: Profile::default(),
            up: Lane::default(),
            down: Lane::default(),
        })
    }
    fn send(&mut self, data: Value) -> Result<()> {
        let bytes = serde_json::to_vec(&data)?;
        wait(&mut self.up, bytes.len() + 4, self.profile);
        self.socket.write_all(&(bytes.len() as u32).to_le_bytes())?;
        self.socket.write_all(&bytes)?;
        Ok(())
    }
    fn probe(&mut self, heartbeat: u64) -> Result<()> {
        self.send(json!({"Probe":heartbeat}))?;
        let mut echo = [0; 16];
        self.socket.read_exact(&mut echo)?;
        wait(&mut self.down, echo.len(), self.profile);
        if echo[..4] != 12u32.to_le_bytes()
            || &echo[4..8] != b"KPE1"
            || echo[8..] != heartbeat.to_le_bytes()
        {
            return Err("unexpected probe reply".into());
        }
        Ok(())
    }
    fn receive(&mut self) -> Result<Value> {
        let mut length = [0; 4];
        self.socket.read_exact(&mut length)?;
        let len = u32::from_le_bytes(length) as usize;
        if !(1..=16 << 20).contains(&len) {
            return Err("bad DOC1 size".into());
        }
        let mut data = vec![0; len];
        self.socket.read_exact(&mut data)?;
        self.received = len + 4;
        wait(&mut self.down, self.received, self.profile);
        if let Some(value) = data.strip_prefix(b"KVS1") {
            return Ok(serde_json::from_slice(value)?);
        }
        let snapshot: Value = serde_json::from_reader(
            flate2::read::ZlibDecoder::new(data.as_slice()).take(16 << 20),
        )?;
        Ok(snapshot)
    }
}
fn wait(lane: &mut Lane, size: usize, p: Profile) {
    let due = lane.due(Instant::now(), size, p);
    std::thread::sleep(due.saturating_duration_since(Instant::now()));
}
pub(super) fn run(args: &[String]) -> Result<()> {
    let [name, level, mode] = args else {
        return Err("document NAME 0|1|2 watch|hold|silent|write|recover".into());
    };
    let client = session::Client::load(name)?;
    let actor = client.actor.clone();
    let mut profile = Profile::default();
    for _ in 0..level.parse::<u8>()? {
        profile.adjust(3)
    }
    if let Some(code) = mode.strip_prefix("browser:") {
        if std::io::IsTerminal::is_terminal(&std::io::stdout()) {
            return Err("requires private stdout".into());
        }
        println!("{}", client.browser_link(code, profile)?);
        return Ok(());
    }
    let connect = |client: &session::Client, batch: bool, cursor: Option<[u64; 2]>| -> Result<_> {
        let start = Instant::now();
        let (conn, hs) = client
            .clone()
            .connect_document(batch.then_some(session::GuestJoin { profile, cursor }))?;
        let dial = start.elapsed();
        let socket = conn.socket;
        socket.set_read_timeout(Some(Duration::from_secs(12)))?;
        let mut p = Probe {
            socket,
            received: 0,
            profile,
            up: Lane::default(),
            down: Lane::default(),
        };
        if !batch {
            p.socket.write_all(b"KUI-DOC1")?;
            p.send(json!({"Join":{"client":actor}}))?;
        }
        let frame = p.receive()?;
        Ok((p, frame, start.elapsed(), hs, dial))
    };
    let shared = mode == "origin";
    let controls = mode == "controls" || shared;
    let mut pool = None;
    let mut siblings = std::collections::BTreeMap::<String, (Probe, u64)>::new();
    let (mut p, first, ready, mut hs, dial) = if shared {
        let start = Instant::now();
        let origin = session::origin::Origin::connect(&client, profile)?;
        let hs = origin.handshake;
        let mut p = Probe::logical(&origin, "doc/main", None)?;
        let first = p.receive()?;
        pool = Some(Arc::new(origin));
        (p, first, start.elapsed(), hs, Duration::ZERO)
    } else {
        connect(&client, controls && client.is_guest(), None)?
    };
    let mut group = Value::Null;
    let mut generation = 1u64;
    if controls {
        // Never emit a browser handle to an interactive terminal.
        let mut frame = first;
        let mut elapsed = ready;
        let mut seq = 0;
        let mut serial = 0u64;
        let mut heartbeat = 0u64;
        let progress = Arc::new(AtomicU64::new(0));
        let mut download: Option<std::thread::JoinHandle<std::io::Result<Transfer>>> = None;
        let mut before = 0;
        let mut both = Duration::ZERO;
        loop {
            println!(
                "{}",
                json!({"start_bytes":before,"end_bytes":progress.load(Ordering::Relaxed),"both":both.as_micros(),"generation":generation,"group":group,"bytes":p.received,"frame":frame,"us":elapsed.as_micros(),"edge":hs.edge,"document":hs.document})
            );
            std::io::stdout().flush()?;
            group = Value::Null;
            let event = loop {
                let mut line = String::new();
                if std::io::stdin().read_line(&mut line)? == 0 {
                    return Ok(());
                }
                let event: Value = serde_json::from_str(&line)?;
                if let Some(action) = event["transfer"].as_str() {
                    let origin = pool.as_ref().ok_or("expected workspace")?.clone();
                    if action == "finish" {
                        p.send(json!({"Applied":frame["id"]}))?;
                        let (basket, id) =
                            siblings.get_mut("doc/basket").ok_or("missing basket")?;
                        basket.send(json!({"Applied":*id}))?;
                        let transfer = match download.take() {
                            Some(worker) => {
                                worker.join().map_err(|_| "transfer worker failed")??
                            }
                            None => Transfer::default(),
                        };
                        // Keep the original sockets past the short test lease.
                        let limit = Instant::now() + Duration::from_secs(12);
                        while origin.renewals() < 2 && Instant::now() < limit {
                            std::thread::sleep(Duration::from_millis(75));
                        }
                        p.probe(1)?;
                        basket.probe(1)?;
                        println!(
                            "{}",
                            json!({"bulk_dials":origin.bulk_dials(),"renewals":origin.renewals(),"us":transfer.duration.as_micros(),"blocks":transfer.blocks,"bytes":progress.load(Ordering::Relaxed)})
                        );
                        return Ok(());
                    }
                    if download.is_some()
                        || !matches!(
                            action,
                            "wide" | "scheduled" | "adaptive" | "cold" | "split" | "fifo"
                        )
                    {
                        return Err("unexpected transfer command".into());
                    }
                    let mut poor = Profile::default();
                    poor.adjust(3);
                    poor.adjust(3);
                    let mut primer_us = 0;
                    if event["prime"] == true {
                        let start = Instant::now();
                        let primer = match action {
                            "split" => "split",
                            "fifo" => "fifo",
                            _ => "adaptive",
                        };
                        origin.download("demo", primer, |_, _| true)?;
                        primer_us = start.elapsed().as_micros();
                        if event["drop"] == true {
                            origin.set_profile(poor);
                        }
                    }
                    let changing = event["changing"] == true;
                    let schedule = match action {
                        "split" => "split",
                        "fifo" => "fifo",
                        "adaptive" => "adaptive",
                        "cold" => "cold",
                        "wide" => "wide",
                        _ if (1..=1024).contains(&profile.kbps) => "limited",
                        _ => "normal",
                    };
                    let count = progress.clone();
                    let (first, rx) = std::sync::mpsc::sync_channel(1);
                    download = Some(std::thread::spawn(move || {
                        let started = Instant::now();
                        let mut blocks = Vec::new();
                        origin.download("demo", schedule, |n, _| {
                            if n == 0 {
                                return true;
                            }
                            let prev = count.load(Ordering::Relaxed);
                            if blocks.len() < 1024 {
                                blocks.push((n, started.elapsed().as_micros()));
                            }
                            if changing {
                                if prev < 128 << 10 && n >= 128 << 10 {
                                    origin.set_profile(poor);
                                } else if prev < 640 << 10 && n >= 640 << 10 {
                                    origin.set_profile(Profile::default());
                                }
                            }
                            count.store(n, Ordering::Relaxed);
                            if prev == 0 {
                                let _ = first.send(n);
                            }
                            true
                        })?;
                        Ok(Transfer {
                            duration: started.elapsed(),
                            blocks,
                        })
                    }));
                    let received = rx.recv_timeout(Duration::from_secs(15))?;
                    println!("{}", json!({"received":received,"primer_us":primer_us}));
                    std::io::stdout().flush()?;
                    continue;
                }
                if let Some(target) = event.get("side").and_then(Value::as_str) {
                    let origin = pool.as_ref().ok_or("no origin")?;
                    let action = event["action"].as_str().ok_or("missing action")?;
                    let start = Instant::now();
                    let result = match action {
                        "open" | "deny" => {
                            let mut side = Probe::logical(
                                origin,
                                target,
                                serde_json::from_value(event["cursor"].clone())?,
                            )?;
                            if action == "deny" {
                                let mut rejection = [0; 8];
                                side.socket.read_exact(&mut rejection)?;
                                if &rejection != b"\x04\0\0\0KNO1" {
                                    return Err("unexpected stream access".into());
                                }
                                Value::Null
                            } else {
                                let reply = side.receive()?;
                                siblings.insert(
                                    target.into(),
                                    (side, reply["id"].as_u64().ok_or("missing side id")?),
                                );
                                reply
                            }
                        }
                        "next" => {
                            let (side, id) = siblings.get_mut(target).ok_or("missing side")?;
                            side.send(json!({"Applied":*id}))?;
                            let reply = side.receive()?;
                            *id = reply["id"].as_u64().ok_or("missing update id")?;
                            reply
                        }
                        "probe" => {
                            let (side, _) = siblings.get_mut(target).ok_or("missing side")?;
                            heartbeat += 1;
                            side.probe(heartbeat)?;
                            Value::Null
                        }
                        "close" => {
                            siblings.remove(target);
                            Value::Null
                        }
                        _ => return Err("unknown side command".into()),
                    };
                    println!(
                        "{}",
                        json!({"side":result,"us":start.elapsed().as_micros(),"generation":generation})
                    );
                    std::io::stdout().flush()?;
                    continue;
                }
                let Some(code) = event.get("browser").and_then(Value::as_str) else {
                    break event;
                };
                if !client.is_guest() || std::io::IsTerminal::is_terminal(&std::io::stdout()) {
                    return Err("private guest control required".into());
                }
                // Leave this view outstanding. The browser reply does not
                // depend on Applied and cannot advance the patch base.
                // Refresh the eight-second lease outside the timed interval.
                heartbeat += 1;
                p.probe(heartbeat)?;
                // A separate dial starts with idle lanes. Shared origins
                // retain shaping history across opens and heartbeats.
                p.up = Lane::default();
                p.down = Lane::default();
                let started = Instant::now();
                let url = if event["separate"] == true {
                    // A declined launch is expected in the cross-visitor check.
                    // Report only the error category, never a URL or handle.
                    let result = client.browser_link(code, profile);
                    if let Err(error) = &result {
                        eprintln!("separate handoff unavailable ({:?})", error.kind());
                    }
                    result.ok()
                } else {
                    serial += 1;
                    p.send(json!({"Browser":{"serial":serial,"code":code}}))?;
                    let mut size = [0; 4];
                    p.socket.read_exact(&mut size)?;
                    let len = u32::from_le_bytes(size) as usize;
                    if !matches!(len, 12 | 76) {
                        return Err("unexpected launch frame size".into());
                    }
                    let mut payload = [0; 76];
                    p.socket.read_exact(&mut payload[..len])?;
                    wait(&mut p.down, len + 4, p.profile);
                    if &payload[..4] != b"KBL1" || payload[4..12] != serial.to_le_bytes() {
                        return Err("unexpected launch reply".into());
                    }
                    if len == 12 {
                        None
                    } else {
                        Some(client.browser_url(std::str::from_utf8(&payload[12..])?)?)
                    }
                };
                println!("{}", json!({"url":url,"us":started.elapsed().as_micros()}));
                std::io::stdout().flush()?;
            };
            if let Some(kind) = event.get("reconnect").and_then(Value::as_str) {
                drop(p);
                let cursor = serde_json::from_value(event["cursor"].clone())?;
                let reuse = kind == "keep";
                if !reuse {
                    siblings.clear();
                    drop(pool.take());
                    std::thread::sleep(Duration::from_millis(350));
                    generation += 1;
                }
                if shared && kind != "single" {
                    let start = Instant::now();
                    if !reuse {
                        pool = Some(Arc::new(session::origin::Origin::connect(
                            &client, profile,
                        )?));
                    }
                    let origin = pool.as_ref().ok_or("no live origin")?;
                    hs = origin.handshake;
                    p = Probe::logical(origin, "doc/main", cursor)?;
                    if let Some(group_open) = event["group"].as_object() {
                        for (target, cursor) in group_open {
                            let side = Probe::logical(
                                origin,
                                target,
                                serde_json::from_value(cursor.clone())?,
                            )?;
                            siblings.insert(target.clone(), (side, 0));
                        }
                    }
                    frame = p.receive()?;
                    if event["group"].is_object() {
                        for (target, (side, id)) in &mut siblings {
                            let data = side.receive()?;
                            *id = data["id"].as_u64().ok_or("missing side id")?;
                            group[target] = data;
                        }
                    }
                    elapsed = start.elapsed();
                } else {
                    let candidate = match kind {
                        "resume" | "single" => client.clone(),
                        "cold" | "serial" => session::Client::load(name)?,
                        _ => return Err("unknown reconnect mode".into()),
                    };
                    (p, frame, elapsed, hs, _) = connect(&candidate, kind != "serial", cursor)?;
                }
                seq = 0;
                heartbeat = 0;
                continue;
            }
            let paired = event["pair"] == true;
            if let Some(target) = event["after_bytes"].as_u64() {
                let deadline = Instant::now() + Duration::from_secs(30);
                while progress.load(Ordering::Relaxed) < target {
                    if Instant::now() >= deadline
                        || download.as_ref().is_none_or(|d| d.is_finished())
                    {
                        if progress.load(Ordering::Relaxed) >= target {
                            break;
                        }
                        return Err("transfer stopped before next sample".into());
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            before = progress.load(Ordering::Relaxed);
            let started = Instant::now();
            if paired {
                let (basket, id) = siblings.get_mut("doc/basket").ok_or("missing basket")?;
                basket.send(json!({"Applied":*id}))?;
            }
            let hold = shared && event["before_applied"] == true;
            if !hold {
                p.send(json!({"Applied":frame["id"]}))?;
            }
            if paired && event["from_basket"] == true {
                let (basket, _) = siblings.get_mut("doc/basket").unwrap();
                // The lab sends this once on a fresh secondary stream.
                basket.send(
                    json!({"Invoke":{"seq":1,"id":event["id"],"data":event["data"],"stamp":1}}),
                )?;
            } else if !event.is_null() {
                seq += 1;
                p.send(
                    json!({"Invoke":{"seq":seq,"id":event["id"],"data":event["data"],"stamp":seq}}),
                )?;
            }
            if hold {
                p.send(json!({"Applied":frame["id"]}))?;
            }
            frame = p.receive()?;
            elapsed = started.elapsed();
            if paired {
                let (basket, id) = siblings.get_mut("doc/basket").unwrap();
                let side = basket.receive()?;
                *id = side["id"].as_u64().ok_or("missing basket id")?;
                group["doc/basket"] = side;
                both = started.elapsed();
            }
        }
    }
    if first["root"]["props"]["client"] != actor {
        return Err("wrong principal".into());
    }
    let id = first["root"]["events"]["collection"]["id"]
        .as_u64()
        .ok_or("no collection")?;
    p.send(json!({"Applied":first["id"]}))?;
    let action = match mode.as_str() {
        "write" => {
            json!({"kind":"set","source":"studio","id":1,"field":"body","op":"test-edit","base":0,"value":"hello"})
        }
        "recover" => json!({"kind":"recover","source":"studio","op":"test-edit"}),
        "watch" | "hold" | "silent" => {
            json!({"kind":"watch","op":"observe","source":"studio","since":0,"starts":[1]})
        }
        _ => return Err("unknown probe".into()),
    };
    let request = Instant::now();
    p.send(json!({"Invoke":{"id":id,"seq":1,"stamp":1,"data":action}}))?;
    let next = p.receive()?;
    let elapsed = request.elapsed();
    let reply = &next["root"]["edit"]["Properties"]["reply"];
    if next["ack"] != 1 || !reply.is_object() {
        return Err("no action response".into());
    }
    p.send(json!({"Applied":next["id"]}))?;
    println!(
        "{}",
        json!({"actor":actor,"dial_us":dial.as_micros(),"ready_us":ready.as_micros(),"action_us":elapsed.as_micros(),"clock":reply["clock"],"decision":reply["receipt"]["decision"],"revision":reply["receipt"]["revision"],"missing":reply["missing"]})
    );
    std::io::stdout().flush()?;
    if mode == "silent" {
        if p.socket.read(&mut [0])? != 0 {
            return Err("expected lease cutoff".into());
        }
        println!("expired");
    }
    if mode == "hold" {
        for seq in 1..=20u64 {
            std::thread::sleep(Duration::from_millis(500));
            p.send(json!({"Probe":seq}))?;
            let mut echo = [0; 16];
            p.socket.read_exact(&mut echo)?;
            wait(&mut p.down, echo.len(), p.profile);
            if &echo[..8] != b"\x0c\0\0\0KPE1" || echo[8..] != seq.to_le_bytes() {
                return Err("bad echo".into());
            }
            println!("echo {seq}");
            std::io::stdout().flush()?;
        }
    }
    Ok(())
}
