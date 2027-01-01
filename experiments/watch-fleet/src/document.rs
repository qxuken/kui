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
    time::{Duration, Instant},
};

struct Probe {
    socket: UnixStream,
    profile: Profile,
    up: Lane,
    down: Lane,
}
impl Probe {
    fn send(&mut self, data: Value) -> Result<()> {
        let bytes = serde_json::to_vec(&data)?;
        wait(&mut self.up, bytes.len() + 4, self.profile);
        self.socket.write_all(&(bytes.len() as u32).to_le_bytes())?;
        self.socket.write_all(&bytes)?;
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
        wait(&mut self.down, len + 4, self.profile);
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
    let start = Instant::now();
    if let Some(code) = mode.strip_prefix("browser:") {
        if std::io::IsTerminal::is_terminal(&std::io::stdout()) {
            return Err("requires private stdout".into());
        }
        println!("{}", client.browser_link(code, profile)?);
        return Ok(());
    }
    let socket = client.connect()?.socket;
    let dial = start.elapsed();
    socket.set_read_timeout(Some(Duration::from_secs(12)))?;
    let mut p = Probe {
        socket,
        profile,
        up: Lane::default(),
        down: Lane::default(),
    };
    p.socket.write_all(b"KUI-DOC1")?;
    p.send(json!({"Join":{"client":actor}}))?;
    let first = p.receive()?;
    let ready = start.elapsed();
    if mode == "controls" {
        // Headless generic document driver. The coordinator chooses actions.
        let mut frame = first;
        let mut elapsed = ready;
        let mut seq = 0;
        loop {
            println!("{}", json!({"frame":frame,"us":elapsed.as_micros()}));
            std::io::stdout().flush()?;
            let mut line = String::new();
            if std::io::stdin().read_line(&mut line)? == 0 {
                return Ok(());
            }
            let event: Value = serde_json::from_str(&line)?;
            let started = Instant::now();
            p.send(json!({"Applied":frame["id"]}))?;
            if !event.is_null() {
                seq += 1;
                p.send(
                    json!({"Invoke":{"seq":seq,"id":event["id"],"data":event["data"],"stamp":seq}}),
                )?;
            }
            frame = p.receive()?;
            elapsed = started.elapsed();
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
