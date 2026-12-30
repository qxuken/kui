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
        p.click(&quote, "confirm", Value::Null);
        let done = p.until("retry");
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
    let start = Instant::now();
    let raw = shared::fetch(shared::DOC).unwrap().unwrap();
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
        json!({"app":app,"mailbox_ms":elapsed.as_millis(),"blocked_ms":total.as_millis(),"unpublished_receipts":1,"stale_receipts":0,"live_receipts":receipt_count(live.path())})
    );
}
