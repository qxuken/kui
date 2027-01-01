// Throwaway socket probe, run via scripts/probe-shared-witness.py.
use super::*;
fn invalid(e: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

#[path = "../../src/remote/document/shared.rs"]
mod shared;
#[path = "../../src/remote/document/witness.rs"]
mod witness;

#[test]
#[ignore = "requires a disposable mailbox per authority"]
fn shared_witness_handoff() {
    let app = std::env::var("KUI_PROBE_APP").unwrap();
    let cache = shared::Prefetch::start(shared::DOC);
    let mut checkout_ms = None;
    let live = tempfile::tempdir().unwrap();
    let stale = tempfile::tempdir().unwrap();
    let alice = tempfile::tempdir().unwrap();
    let bob = tempfile::tempdir().unwrap();
    std::fs::write(live.path().join("client-witness"), "").unwrap();
    let (host, addr) = launch(&app, live.path());
    let mut p = Peer::new(addr);
    let write = |epoch: &Value, user: &str| {
        json!({"Resume":{"client":user,"epoch":epoch,
        "pending":{"kind":"append","source":"print","op":user,"values":{"body":user}},
        "watch":{"kind":"watch","source":"print","op":"watch","since":0,"starts":[1]}}})
    };
    let (initial, done, request) = if app == "chat" {
        p.send(json!({"Join":{"client":"Bob"}}));
        let first = p.read();
        drop(p);
        copy_pair(live.path(), stale.path());
        let epoch = &first.root.props["journal"];
        let done = observed(
            addr,
            &first.root.props["witness_point"],
            write(epoch, "Alice"),
        );
        let next = write(epoch, "Bob");
        (first, done, next)
    } else {
        p.send(json!("Attach"));
        let s = p.until("qty-wake");
        p.click(&s, "qty-wake", json!({"value":"1"}));
        let s = p.until("review");
        p.click(&s, "review", Value::Null);
        let quote = p.until("confirm");
        copy_pair(live.path(), stale.path());
        let (done, elapsed) = timed_checkout(&mut p, &quote);
        checkout_ms = Some(elapsed.as_millis());
        drop(p);
        (quote, done, json!("Attach"))
    };
    let mut old = witness::Pin::open(bob.path()).unwrap();
    old.accept(&initial.root.props).unwrap();
    let local = old.seen().unwrap();
    drop(old);
    let stale_db = stale.path().join("app.sqlite");
    assert!(witness::check(&stale_db, &local).unwrap().is_none());
    // Negative control. The mailbox has only the shared ancestor. Alice
    // has committed but her newer observation has not left her device.
    let control = tempfile::tempdir().unwrap();
    copy_pair(stale.path(), control.path());
    let (unprotected, port) = launch(&app, control.path());
    let mut baseline = None;
    for _ in 0..3 {
        let raw = shared::fetch(shared::DOC).unwrap().unwrap();
        if raw != [0; 24] {
            baseline = Some(witness::Point::decode(&raw).unwrap());
            break;
        }
    }
    assert_eq!(baseline.as_ref(), Some(&local));
    if app == "chat" {
        let ok = observed(port, &json!(local), request.clone());
        assert_eq!(ok.root.props["reply"]["changed"], true);
    } else {
        let mut peer = Peer::new(port);
        peer.send(json!({"Witness":local}));
        peer.send(json!("Attach"));
        let quote = peer.until("confirm");
        peer.click(&quote, "confirm", Value::Null);
        peer.until("retry");
    }
    assert_eq!(receipt_count(control.path()), 1);
    drop(unprotected);
    let mut a = witness::Pin::open(alice.path()).unwrap();
    a.accept(&done.root.props).unwrap();
    let latest = a.seen().unwrap();
    assert_eq!(
        latest,
        witness::tip(&live.path().join("app.sqlite")).unwrap()
    );
    assert_ne!(latest, local);
    // Only finish the handoff once publication is observable.
    for _ in 0..4 {
        let raw = shared::fetch(shared::DOC).unwrap().unwrap();
        if raw != [0; 24] && witness::Point::decode(&raw).unwrap() == latest {
            break;
        }
    }
    drop(a);
    drop(host);
    let (host, addr) = launch(&app, stale.path());
    let mut b = witness::Pin::open(bob.path()).unwrap();
    assert_eq!(b.seen(), Some(local.clone()));
    // Measure a warm hit separately from any outstanding delivery at handoff.
    // Only the experiment knows Alice's stamp. The viewer never waits on it.
    let waiting = Instant::now();
    if std::env::var_os("KUI_PREFETCH").is_some() {
        while cache.cached() != Some(latest.encode().unwrap()) {
            assert!(waiting.elapsed() < Duration::from_secs(3));
            sleep(Duration::from_millis(2));
        }
    }
    let gap = waiting.elapsed();
    let start = Instant::now();
    let raw = cache.read(shared::DOC).unwrap().unwrap();
    let elapsed = start.elapsed();
    let peer = witness::Point::decode(&raw).unwrap();
    assert_eq!(peer, latest);
    let points = [json!(peer), json!(local)];
    let blocked = observed_points(addr, &points, request.clone());
    let total = start.elapsed();
    assert_eq!(blocked.root.props["witness_error"], "rollback");
    assert!(b.accept(&blocked.root.props).is_err());
    assert_eq!(b.seen(), Some(local));
    assert_eq!(receipt_count(stale.path()), 0);
    assert_eq!(witness::tip(&stale_db).unwrap(), b.seen().unwrap());
    drop(host);
    let (_host, addr) = launch(&app, live.path());
    let ok = observed_points(addr, &points, request);
    b.accept(&ok.root.props).unwrap();
    if app == "chat" {
        assert_eq!(ok.root.props["reply"]["changed"], true);
    }
    assert_eq!(
        receipt_count(live.path()),
        if app == "chat" { 2 } else { 1 }
    );
    println!(
        "{}",
        json!({"app":app,"checkout_ms":checkout_ms,"waiting_for_push_ms":gap.as_millis(),"mailbox_ms":elapsed.as_millis(),"blocked_ms":total.as_millis(),"unpublished_receipts":1,"stale_receipts":0,"live_receipts":receipt_count(live.path())})
    );
}

// Schedule the busy frame and receipt from their actual arrival times.
// Their propagation can overlap. One cumulative ACK covers both records.
fn timed_checkout(p: &mut Peer, quote: &Snapshot) -> (Snapshot, Duration) {
    let start = Instant::now();
    p.click(quote, "confirm", Value::Null);
    let profile = Profile {
        latency: 350,
        jitter: 35,
        kbps: 256,
    };
    loop {
        let mut n = [0; 4];
        p.socket.read_exact(&mut n).unwrap();
        let mut raw = vec![0; u32::from_le_bytes(n) as usize];
        p.socket.read_exact(&mut raw).unwrap();
        let due = p.down.due(Instant::now(), raw.len() + 4, profile);
        let frame: Snapshot =
            serde_json::from_reader(flate2::read::ZlibDecoder::new(raw.as_slice())).unwrap();
        assert!(find(&frame.root, "check").is_none());
        if find(&frame.root, "retry").is_some() {
            sleep(due.saturating_duration_since(Instant::now()));
            send(&mut p.socket, json!({"Applied":frame.id}));
            return (frame, start.elapsed());
        }
    }
}

// No viewer publication in this probe. Only the shop can advance the mailbox.
#[test]
#[ignore = "requires a disposable confirmation relay"]
fn confirmed_checkout() {
    let live = tempfile::tempdir().unwrap();
    let stale = tempfile::tempdir().unwrap();
    let path = live.path();
    std::fs::write(path.join("client-witness"), "").unwrap();
    let (host, addr) = launch("shop", path);
    let mut p = Peer::new(addr);
    p.send(json!("Attach"));
    let s = p.until("qty-wake");
    p.click(&s, "qty-wake", json!({"value":"1"}));
    let s = p.until("review");
    p.click(&s, "review", Value::Null);
    let q = p.until("confirm");
    copy_pair(path, stale.path());
    assert_eq!(shared::fetch(shared::DOC).unwrap().unwrap(), [0; 24]);
    let (done, elapsed) = timed_checkout(&mut p, &q);
    assert_eq!(receipt_count(path), 1);
    let tip = shared::fetch(shared::DOC).unwrap().unwrap();
    let point = witness::Point::decode(&tip).unwrap();
    assert_eq!(json!(point), done.root.props["witness_point"]);
    let (bad, port) = launch("shop", stale.path());
    let held = observed(port, &json!(point), json!("Attach"));
    assert_eq!(held.root.props["witness_error"], "rollback");
    assert_eq!(receipt_count(stale.path()), 0);
    drop(bad);

    // Lose the independent ack after its durable commit. No success or second
    // submit action may escape while the outcome is unknown.
    p.click(&done, "reset", Value::Null);
    let s = p.until("qty-wake");
    p.click(&s, "qty-wake", json!({"value":"1"}));
    let s = p.until("review");
    p.click(&s, "review", Value::Null);
    let q = p.until("confirm");
    std::fs::write(std::env::var_os("KUI_ACK_MARKER").unwrap(), "").unwrap();
    p.click(&q, "confirm", Value::Null);
    loop {
        let s = p.read();
        assert!(find(&s.root, "retry").is_none());
        assert!(find(&s.root, "confirm").is_none());
        assert!(
            s.root
                .props
                .get("reply")
                .is_none_or(|v| v["receipt"].is_null())
        );
        if find(&s.root, "check").is_some() {
            break;
        }
    }
    assert_eq!(receipt_count(path), 2);
    let second = shared::fetch(shared::DOC).unwrap().unwrap();
    assert_ne!(tip, second);
    drop(p);
    drop(host);
    let (host, addr) = launch("shop", path);
    let mut p = Peer::new(addr);
    p.send(json!("Attach"));
    let done = p.until("retry");
    assert_eq!(done.root.props["reply"]["receipt"]["id"], 2);
    assert_eq!(shared::fetch(shared::DOC).unwrap().unwrap(), second);
    assert_eq!(receipt_count(path), 2);

    // Kill after the local transaction and before the publication begins.
    p.click(&done, "reset", Value::Null);
    let s = p.until("qty-wake");
    p.click(&s, "qty-wake", json!({"value":"1"}));
    let s = p.until("review");
    p.click(&s, "review", Value::Null);
    let q = p.until("confirm");
    p.click(&q, "after", Value::Null);
    let start = Instant::now();
    while !path.join("fault").exists() {
        assert!(start.elapsed() < Duration::from_secs(5));
        sleep(Duration::from_millis(10));
    }
    drop(host);
    drop(p);
    assert_eq!(receipt_count(path), 3);
    assert_eq!(shared::fetch(shared::DOC).unwrap().unwrap(), second);
    let (_host, addr) = launch("shop", path);
    let mut p = Peer::new(addr);
    p.send(json!("Attach"));
    let recovered = p.until("retry");
    let third = shared::fetch(shared::DOC).unwrap().unwrap();
    assert_ne!(third, second);
    assert_eq!(
        json!(witness::Point::decode(&third).unwrap()),
        recovered.root.props["witness_point"]
    );
    assert_eq!(recovered.root.props["reply"]["receipt"]["id"], 3);
    assert_eq!(receipt_count(path), 3);
    let db = rusqlite::Connection::open(path.join("app.sqlite")).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM orders", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        3
    );
    println!(
        "{}",
        json!({"app":"shop","checkout_ms":elapsed.as_millis(),"stale_receipts":0,"orders":3,"lost_ack":true,"killed_before_publish":true})
    );
}

// A recent heartbeat can still be stale. Demonstrate the actual exposure,
// then cut both legs, verify expiry and time the synchronous fallback.
#[test]
#[ignore = "requires a disposable relay with link markers"]
fn observation_gap() {
    let dir = std::path::PathBuf::from(std::env::var_os("KUI_LINK_DIR").unwrap());
    let hold = dir.join("service.relay.hold-watch");
    let cut = dir.join("service.relay.cut");
    let first = [1u8; 24];
    let next = [2u8; 24];
    assert_eq!(shared::exchange(shared::DOC, first).unwrap(), first);
    let cache = shared::Prefetch::start(shared::DOC);
    let t = Instant::now();
    while cache.cached() != Some(first) {
        assert!(t.elapsed() < Duration::from_secs(4));
        sleep(Duration::from_millis(5));
    }
    std::fs::write(&hold, "").unwrap();
    let t = Instant::now();
    assert_eq!(shared::exchange(shared::DOC, next).unwrap(), next);
    assert_eq!(cache.read(shared::DOC).unwrap(), Some(first));
    let age = t.elapsed();
    std::fs::write(&cut, "").unwrap();
    sleep(Duration::from_millis(650));
    assert!(cache.cached().is_none());
    assert!(cache.read(shared::DOC).is_err());
    std::fs::remove_file(cut).unwrap();
    let t = Instant::now();
    assert_eq!(cache.read(shared::DOC).unwrap(), Some(next));
    let elapsed = t.elapsed();
    std::fs::remove_file(hold).unwrap();
    println!(
        "{}",
        json!({"app":"mailbox","old_point_after_ms":age.as_millis(),"cut_held":true,"fallback_ms":elapsed.as_millis()})
    );
}
