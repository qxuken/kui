//! Drive the real demo hosts with the same record simulator as kui connect.
use super::{
    simulator::{Lane, Profile},
    *,
};
use serde_json::Value;
use std::{thread::sleep, time::Instant};

fn launch(app: &str, dir: &Path) -> (Server, SocketAddr) {
    with_limit(app, dir, 64)
}

fn with_limit(app: &str, dir: &Path, limit: usize) -> (Server, SocketAddr) {
    let sample = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../addons/kit/samples")
        .join(app);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kui"));
    cmd.env("KUI_RECEIPT_LIMIT", limit.to_string())
        .arg("serve")
        .arg(sample)
        .args(["--mode", "document", "--listen", "127.0.0.1:0"]);
    let db = dir.join("app.sqlite");
    if dir.join("client-witness").exists() {
        cmd.env("KUI_DEMO_HISTORY", &db);
    }
    if app == "chat" {
        cmd.env("KUI_DEMO_JOURNAL", db);
    } else {
        cmd.args(["--", "--db"])
            .arg(db)
            .arg("--fault")
            .arg(dir.join("fault"));
    }
    let mut host = Server(cmd.stderr(Stdio::piped()).spawn().unwrap());
    let mut lines = BufReader::new(host.0.stderr.take().unwrap())
        .lines()
        .map(Result::unwrap);
    let addr = lines
        .find_map(|line| {
            eprintln!("{line}");
            line.split_once("kui connect ")?
                .1
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
        .unwrap();
    std::thread::spawn(move || {
        for line in lines {
            eprintln!("{line}")
        }
    });
    (host, addr)
}

struct Peer {
    socket: TcpStream,
    up: Lane,
    down: Lane,
}
impl Peer {
    fn new(addr: SocketAddr) -> Self {
        let mut socket = TcpStream::connect(addr).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        socket.write_all(b"KUI-DOC1").unwrap();
        Self {
            socket,
            up: Lane::default(),
            down: Lane::default(),
        }
    }
    fn delay(lane: &mut Lane, n: usize) {
        let mut profile = Profile::default();
        profile.adjust(3);
        profile.adjust(3);
        profile.latency = 350;
        let now = Instant::now();
        sleep(lane.due(now, n, profile) - now);
    }
    fn send(&mut self, req: Value) {
        Self::delay(&mut self.up, 4 + serde_json::to_vec(&req).unwrap().len());
        send(&mut self.socket, req)
    }
    fn read(&mut self) -> Snapshot {
        let mut n = [0; 4];
        self.socket.read_exact(&mut n).unwrap();
        let mut raw = vec![0; u32::from_le_bytes(n) as usize];
        self.socket.read_exact(&mut raw).unwrap();
        Self::delay(&mut self.down, raw.len() + 4);
        let frame: Snapshot =
            serde_json::from_reader(flate2::read::ZlibDecoder::new(raw.as_slice())).unwrap();
        send(&mut self.socket, json!({"Applied":frame.id}));
        frame
    }
    fn until(&mut self, key: &str) -> Snapshot {
        loop {
            let s = self.read();
            assert!(find(&s.root, "check").is_none(), "ledger unavailable");
            if find(&s.root, key).is_some() {
                return s;
            }
        }
    }
    fn click(&mut self, s: &Snapshot, key: &str, data: Value) {
        let node = find(&s.root, key).unwrap();
        let id = node.events.values().next().unwrap().id;
        self.send(json!({"Invoke":{"seq":s.ack+1,"stamp":0,"id":id,"data":data}}));
    }
}

#[test]
fn durable_chat_resume_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (host, addr) = launch("chat", dir.path());
    let mut peer = Peer::new(addr);
    peer.send(json!({"Join":{"client":"Alice"}}));
    let first = peer.read();
    let epoch = first.root.props["journal"].as_str().unwrap();
    drop(peer);
    let op = "d767a5132a16403daabfb4c923cedeca";
    let write = json!({"kind":"append","source":"print","op":op,"values":{"body":"one copy"}});
    let resume = |addr, actor: &str, pending: Value| {
        let mut peer = Peer::new(addr);
        let now = Instant::now();
        peer.send(
            json!({"Resume":{"client":actor,"epoch":epoch,"pending":pending,
            "watch":{"kind":"watch","source":"print","op":"interest","since":0,"starts":[1]}}}),
        );
        let response = peer.read();
        eprintln!(
            "resume {:?} {}",
            now.elapsed(),
            response.root.props["reply"]["receipt"]
        );
        response.root.props["reply"].clone()
    };
    let mut lost = Peer::new(addr);
    lost.send(
        json!({"Resume":{"client":"Alice","epoch":epoch,"pending":write,
        "watch":{"kind":"watch","source":"print","op":"watch","since":0,"starts":[1]}}}),
    );
    lost.socket.read_exact(&mut [0; 4]).unwrap();
    drop(lost);
    drop(host);
    let (host, addr) = launch("chat", dir.path());
    let query = json!({"kind":"recover","source":"print","op":op});
    let restored = resume(addr, "Alice", query.clone());
    assert_eq!(restored["receipt"]["op"], op);
    assert_eq!(restored["receipt"]["id"], 13);
    assert_eq!(
        restored["catchup"]["changes"][0]["fields"]["body"],
        "one copy"
    );
    assert_eq!(resume(addr, "Bob", query)["missing"], true);
    let replay = resume(addr, "Alice", write);
    assert_eq!(replay["receipt"], restored["receipt"]);
    assert_eq!(replay["changed"], false);
    assert_eq!(replay["catchup"]["clock"], 1);
    let clash = resume(
        addr,
        "Alice",
        json!({"kind":"append","source":"print","op":op,"values":{"body":"different"}}),
    );
    assert_eq!(clash["mismatch"], true);
    assert_eq!(clash["receipt"], restored["receipt"]);
    let edit = |op: &str, body: &str| json!({"kind":"set","field":"body","id":13,"source":"print","op":op,"value":body,"base":0});
    let newer = resume(addr, "Bob", edit("change", "updated"));
    assert_eq!(newer["receipt"]["revision"], 1);
    let rejected = resume(addr, "Alice", edit("stale", "mine"));
    assert_eq!(rejected["receipt"]["decision"], "rejected");
    let invalid = resume(
        addr,
        "Alice",
        json!({"kind":"append","source":"print","op":"bad","values":{"body":"/reject"}}),
    );
    assert_eq!(invalid["receipt"]["decision"], "rejected");
    assert_eq!(invalid["receipt"]["revision"], 0);
    assert_eq!(invalid["catchup"]["clock"], 2);
    drop(host);
    let (_host, addr) = launch("chat", dir.path());
    let old = resume(
        addr,
        "Alice",
        json!({"kind":"recover","source":"print","op":op}),
    );
    assert_eq!(old["receipt"], restored["receipt"]);
    assert_eq!(old["row"]["fields"]["body"], "updated");
    let again = resume(
        addr,
        "Alice",
        json!({"kind":"recover","source":"print","op":"stale"}),
    );
    assert_eq!(again["receipt"], rejected["receipt"]);
}

#[test]
fn durable_shop_resume_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let fault = dir.path().join("fault");
    let db = dir.path().join("app.sqlite");
    let count = || {
        rusqlite::Connection::open(&db)
            .unwrap()
            .query_row(
                "SELECT (SELECT count(*) FROM orders), count(*) FROM operation_receipts",
                [],
                |r| Ok((r.get::<_, i32>(0)?, r.get::<_, i32>(1)?)),
            )
            .unwrap()
    };
    let mut op = Value::Null;
    for (point, after) in [("before", 0), ("after", 1)] {
        let (host, addr) = launch("shop", dir.path());
        let mut p = Peer::new(addr);
        p.send(json!("Attach"));
        if point == "before" {
            let s = p.until("qty-wake");
            p.click(&s, "qty-wake", json!({"value":"1"}));
            let s = p.until("review");
            p.click(&s, "review", Value::Null);
        }
        let s = p.until("confirm");
        let id = &s.root.props["reply"]["op"];
        assert_eq!(id.as_str().unwrap().len(), 32);
        if op.is_null() {
            op = id.clone();
        } else {
            assert_eq!(op, *id);
        }
        p.click(&s, point, Value::Null);
        let start = Instant::now();
        while !fault.exists() {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "missing {point} marker"
            );
            sleep(Duration::from_millis(10));
        }
        drop(host);
        std::fs::remove_file(&fault).unwrap();
        assert_eq!(count(), (after, after));
    }
    let (_host, addr) = launch("shop", dir.path());
    let mut p = Peer::new(addr);
    let now = Instant::now();
    p.send(json!("Attach"));
    let s = p.until("retry");
    eprintln!("checkout recovery {:?}", now.elapsed());
    assert_eq!(s.root.props["reply"]["receipt"]["op"], op);
    assert_eq!(s.root.props["reply"]["receipt"]["decision"], "accepted");
    p.click(&s, "retry", Value::Null);
    let receipt = p.until("retry");
    assert!(
        serde_json::to_string(&receipt.root)
            .unwrap()
            .contains("Retry matched")
    );
    assert_eq!(
        receipt.root.props["reply"]["receipt"],
        s.root.props["reply"]["receipt"]
    );
    assert_eq!(count(), (1, 1));
    p.click(&receipt, "again", Value::Null);
    let next = p.until("review");
    p.click(&next, "review", Value::Null);
    let second = p.until("confirm");
    assert_ne!(second.root.props["reply"]["op"], op);
    p.click(&second, "confirm", Value::Null);
    let done = p.until("retry");
    assert_eq!(done.root.props["reply"]["receipt"]["id"], 2);
    assert_eq!(count(), (2, 2));
}

fn receipt_count(dir: &Path) -> i64 {
    rusqlite::Connection::open(dir.join("app.sqlite"))
        .unwrap()
        .query_row("SELECT count(*) FROM operation_receipts", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn durable_chat_pruning_and_rollback() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let db = dir.join("app.sqlite");
    let backup = dir.join("backup");
    let (host, addr) = with_limit("chat", dir, 1);
    let mut p = Peer::new(addr);
    p.send(json!({"Join":{"client":"Alice"}}));
    let first = p.read();
    let epoch = &first.root.props["journal"];
    drop(p);
    let resume = |addr, pending: Value| {
        let mut p = Peer::new(addr);
        let now = Instant::now();
        p.send(
            json!({"Resume":{"client":"Alice","epoch":epoch,"pending":pending,
          "watch":{"kind":"watch","source":"print","op":"watch","since":0,"starts":[1]}}}),
        );
        let r = p.read().root.props["reply"].clone();
        eprintln!(
            "chat {:?} missing={} unknown={} head={} floor={}",
            now.elapsed(),
            r["missing"],
            r["unknown"],
            r["head"],
            r["floor"]
        );
        r
    };
    let query = |op: &str| json!({"kind":"recover","source":"print","op":op});
    let write =
        json!({"kind":"append","source":"print","op":"0.original","values":{"body":"once"}});
    let one = resume(addr, write.clone());
    assert_eq!(one["receipt"]["id"], 13);
    // Sequence 1 is safe until decision 2 itself has been discarded.
    assert_eq!(resume(addr, query("1.never"))["status"], "unseen");
    drop(host);
    std::fs::copy(&db, &backup).unwrap();
    let (host, addr) = with_limit("chat", dir, 1);
    let changed = resume(
        addr,
        json!({"kind":"set","source":"print","op":"1.vote","id":13,"field":"heart","value":true}),
    );
    assert_eq!(changed["floor"], 1);
    assert_eq!(receipt_count(dir), 1);
    drop(host);
    // Increasing the cap cannot recreate lost information.
    let (host, addr) = with_limit("chat", dir, 64);
    let expired = resume(addr, query("0.original"));
    assert_eq!(expired["unknown"], "expired");
    assert_eq!(expired["catchup"]["changes"][0]["fields"]["body"], "once");
    assert_eq!(expired["catchup"]["changes"][0]["fields"]["heart"], true);
    assert_eq!(resume(addr, query("0.never"))["unknown"], "expired");
    assert_eq!(resume(addr, query("1.never"))["status"], "unseen");
    assert_eq!(resume(addr, write)["unknown"], "expired");
    assert_eq!(resume(addr, query("1.vote"))["receipt"], changed["receipt"]);
    drop(host);
    std::fs::copy(backup, &db).unwrap();
    let (_host, addr) = with_limit("chat", dir, 1);
    assert_eq!(resume(addr, query("1.vote"))["unknown"], "rollback");
    let held = resume(
        addr,
        json!({"kind":"append","source":"print","op":"1.new","values":{"body":"stop"}}),
    );
    assert_eq!(held["unknown"], "rollback");
    assert_eq!(held["head"], 1);
    assert_eq!(held["catchup"]["counts"]["print"], 13);
}

#[test]
fn durable_checkout_expiry_and_rollback() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let db = dir.join("app.sqlite");
    let backup = dir.join("quote");
    let (host, addr) = with_limit("shop", dir, 0);
    let mut p = Peer::new(addr);
    p.send(json!("Attach"));
    let s = p.until("qty-wake");
    p.click(&s, "qty-wake", json!({"value":"1"}));
    let s = p.until("review");
    p.click(&s, "review", Value::Null);
    let s = p.until("confirm");
    assert_eq!(s.root.props["reply"]["status"], "unseen");
    std::fs::copy(&db, &backup).unwrap();
    p.click(&s, "confirm", Value::Null);
    let s = p.until("retry");
    drop(host);
    assert_eq!(receipt_count(dir), 0);
    let (host, addr) = with_limit("shop", dir, 0);
    let mut p = Peer::new(addr);
    let now = Instant::now();
    p.send(json!("Attach"));
    let rebuilt = p.until("retry");
    eprintln!("checkout rebuilt {:?}", now.elapsed());
    assert_eq!(rebuilt.root.props["reply"]["status"], "rebuilt");
    assert_eq!(
        rebuilt.root.props["reply"]["receipt"],
        s.root.props["reply"]["receipt"]
    );
    p.click(&rebuilt, "retry", Value::Null);
    assert_eq!(p.until("retry").root.props["reply"]["receipt"]["id"], 1);
    drop(host);
    std::fs::copy(backup, db).unwrap();
    let (_host, addr) = with_limit("shop", dir, 0);
    let mut p = Peer::new(addr);
    let now = Instant::now();
    p.send(json!("Attach"));
    loop {
        let s = p.read();
        assert!(find(&s.root, "confirm").is_none());
        assert!(find(&s.root, "check").is_none());
        if s.root.props["reply"]["unknown"] == "rollback" {
            break;
        }
    }
    eprintln!("checkout paused {:?}", now.elapsed());
}

// Each restore copies a consistent pair. A server-side stamp check alone passes.
fn copy_pair(from: &Path, to: &Path) {
    for name in ["app.sqlite", "app.sqlite.witness", "client-witness"] {
        std::fs::copy(from.join(name), to.join(name)).unwrap();
    }
    let db = rusqlite::Connection::open(to.join("app.sqlite")).unwrap();
    db.execute(
        "ATTACH ? AS witness",
        [to.join("app.sqlite.witness").to_str().unwrap()],
    )
    .unwrap();
    assert!(
        db.query_row(
            "SELECT receipt_head.stamp=observed_head.stamp FROM receipt_head,observed_head",
            [],
            |r| r.get::<_, bool>(0)
        )
        .unwrap()
    );
}

fn observed(addr: SocketAddr, point: &Value, join: Value) -> Snapshot {
    observed_points(addr, std::slice::from_ref(point), join)
}

fn observed_points(addr: SocketAddr, points: &[Value], join: Value) -> Snapshot {
    let mut p = Peer::new(addr);
    let start = Instant::now();
    // The viewer queues all evidence and the intent in one flight.
    let mut profile = Profile::default();
    profile.adjust(3);
    profile.adjust(3);
    profile.latency = 350;
    for frame in points
        .iter()
        .map(|point| json!({"Witness":point}))
        .chain([join])
    {
        let due = p.up.due(
            start,
            4 + serde_json::to_vec(&frame).unwrap().len(),
            profile,
        );
        sleep(due.saturating_duration_since(Instant::now()));
        send(&mut p.socket, frame);
    }
    let s = p.read();
    eprintln!(
        "client witness {:?} {:?}",
        start.elapsed(),
        s.root.props.get("witness_error")
    );
    s
}

#[test]
fn client_witness_chat_rejects_rollback_and_longer_fork() {
    let live = tempfile::tempdir().unwrap();
    let stale = tempfile::tempdir().unwrap();
    std::fs::write(live.path().join("client-witness"), "").unwrap();
    let (host, addr) = launch("chat", live.path());
    let mut p = Peer::new(addr);
    p.send(json!({"Join":{"client":"Alice"}}));
    let first = p.read();
    let epoch = &first.root.props["journal"];
    let initial = &first.root.props["witness_point"];
    drop(p);
    copy_pair(live.path(), stale.path());
    let write = |actor: &str, body: &str| {
        json!({"Resume":{"client":actor,"epoch":epoch,
        "pending":{"kind":"append","source":"print","op":body,"values":{"body":body}},
        "watch":{"kind":"watch","source":"print","op":"watch","since":0,"starts":[1]}}})
    };
    let s = observed(addr, initial, write("Alice", "original"));
    let seen = &s.root.props["witness_point"];
    assert_ne!(initial, seen);
    drop(host);
    let (host, addr) = launch("chat", stale.path());
    let blocked = observed(addr, seen, write("Alice", "queued"));
    assert_eq!(blocked.root.props["witness_error"], "rollback");
    assert_eq!(receipt_count(stale.path()), 0);
    // Bob only saw the common ancestor. He cannot detect the restore.
    let b = observed(addr, initial, write("Bob", "alternate"));
    assert_eq!(b.root.props["reply"]["changed"], true);
    let equal = observed(addr, seen, write("Alice", "queued"));
    assert_eq!(equal.root.props["witness_error"], "fork");
    observed(addr, &b.root.props["witness_point"], write("Bob", "next"));
    let ahead = observed(addr, seen, write("Alice", "queued"));
    assert_eq!(ahead.root.props["witness_error"], "fork");
    assert_eq!(receipt_count(stale.path()), 2);
    drop(host);
    let (_host, addr) = launch("chat", live.path());
    let ok = observed(addr, seen, write("Alice", "queued"));
    assert_eq!(ok.root.props["reply"]["changed"], true);
    assert_eq!(receipt_count(live.path()), 2);
}

#[test]
fn client_witness_shop_blocks_restored_quote() {
    let live = tempfile::tempdir().unwrap();
    let stale = tempfile::tempdir().unwrap();
    std::fs::write(live.path().join("client-witness"), "").unwrap();
    let (host, addr) = launch("shop", live.path());
    let mut p = Peer::new(addr);
    p.send(json!("Attach"));
    let s = p.until("qty-wake");
    p.click(&s, "qty-wake", json!({"value":"1"}));
    let s = p.until("review");
    p.click(&s, "review", Value::Null);
    let quote = p.until("confirm");
    copy_pair(live.path(), stale.path());
    p.click(&quote, "confirm", Value::Null);
    let done = p.until("retry");
    let seen = &done.root.props["witness_point"];
    assert_ne!(seen, &quote.root.props["witness_point"]);
    drop(host);
    let (_host, addr) = launch("shop", stale.path());
    let blocked = observed(addr, seen, json!("Attach"));
    assert_eq!(blocked.root.props["witness_error"], "rollback");
    assert_eq!(receipt_count(stale.path()), 0);
}

#[path = "sharing.rs"]
mod sharing;
