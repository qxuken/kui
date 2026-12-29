//! The unchanged sample's actual producer, with a data-only viewer. No Lua
//! runtime, graphics adapter or native event loop in this test process.
use kui_document::{Kind, Node};
use serde::Deserialize;
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Deserialize)]
struct Snapshot {
    session: u64,
    id: u64,
    ack: u64,
    root: Node,
}

fn send(sock: &mut TcpStream, req: serde_json::Value) {
    let msg = serde_json::to_vec(&req).unwrap();
    sock.write_all(&(msg.len() as u32).to_le_bytes()).unwrap();
    sock.write_all(&msg).unwrap();
}
fn receive(sock: &mut TcpStream) -> Snapshot {
    let mut len = [0; 4];
    sock.read_exact(&mut len).unwrap();
    let mut frame = vec![0; u32::from_le_bytes(len) as usize];
    sock.read_exact(&mut frame).unwrap();
    let s: Snapshot =
        serde_json::from_reader(flate2::read::ZlibDecoder::new(frame.as_slice())).unwrap();
    send(sock, json!({"Applied":s.id}));
    s
}
fn find<'a>(root: &'a Node, key: &str) -> Option<&'a Node> {
    if root.props.get("key").and_then(|v| v.as_str()) == Some(key) {
        return Some(root);
    }
    root.groups
        .values()
        .flatten()
        .find_map(|child| find(child, key))
}
#[test]
fn preferences_keeps_edits_across_connections_and_routes_only_current_actions() {
    let tmp = tempfile::tempdir().unwrap();
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons/kit/samples/preferences");
    for file in ["main.lua", "view.lua", "settings.lua"] {
        std::fs::copy(app.join(file), tmp.path().join(file)).unwrap();
    }
    let config = tmp.path().join("test.toml");
    let mut sv = Server(
        Command::new(env!("CARGO_BIN_EXE_kui"))
            .args(["serve", "--mode", "document", "--listen", "127.0.0.1:0"])
            .arg(tmp.path())
            .args(["--", "--config"])
            .arg(&config)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let lines = BufReader::new(sv.0.stderr.as_mut().unwrap()).lines();
    let addr: SocketAddr = lines
        .map(Result::unwrap)
        .find_map(|line| {
            line.split_once("kui connect ")
                .and_then(|(_, arg)| arg.split_whitespace().next()?.parse().ok())
        })
        .unwrap();
    let connect = || {
        let mut sock = TcpStream::connect(addr).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
        sock.write_all(b"KUI-DOC1").unwrap();
        send(&mut sock, json!("Attach"));
        let s = receive(&mut sock);
        assert_eq!(s.id, 1);
        (sock, s)
    };
    let (mut sock, first) = connect();
    let toggle = find(&first.root, "open_at_login").unwrap();
    let changed = !toggle.props["on"].as_bool().unwrap();
    let act = toggle.events["toggle"].id;
    send(
        &mut sock,
        json!({"Invoke":{"seq":1,"id":act,"stamp":1,"data":{"on":changed,"kind":"save"}}}),
    );
    let edited = receive(&mut sock);
    assert_eq!(edited.ack, 1);
    assert_eq!(
        find(&edited.root, "open_at_login").unwrap().props["on"],
        changed
    );
    assert!(find(&edited.root, "save").is_some());
    assert!(!config.exists());
    drop(sock);
    let (mut sock, next) = connect();
    assert_eq!(next.session, first.session);
    assert_eq!(next.root, edited.root);
    let q = find(&next.root, "query").unwrap();
    assert_eq!(q.kind, Kind::Component("kit/search".into()));
    let action = &q.events["change"];
    assert!(action.binding.as_ref().unwrap().draft);
    send(
        &mut sock,
        json!({"Invoke":{"seq":2,"id":action.id,"stamp":2,"data":{"text":"sync"}}}),
    );
    let results = receive(&mut sock);
    assert_eq!(find(&results.root, "query").unwrap().props["value"], "sync");
    assert!(find(&results.root, "content.search").is_some());
    assert!(
        !find(&results.root, "folder")
            .unwrap()
            .props
            .contains_key("browse")
    );
    assert!(find(&results.root, "save").is_some());
    let save = find(&results.root, "save").unwrap().events["press"].id;
    send(
        &mut sock,
        json!({"Invoke":{"seq":3,"id":save,"stamp":3,"data":null}}),
    );
    let saved = receive(&mut sock);
    assert!(find(&saved.root, "save").is_none());
    assert!(config.is_file());
}

#[test]
fn collection_pages_and_retries_are_idempotent() {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons/kit/samples/chat");
    let mut sv = Server(
        Command::new(env!("CARGO_BIN_EXE_kui"))
            .args(["serve", "--mode", "document", "--listen", "127.0.0.1:0"])
            .arg(app)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let addr: SocketAddr = BufReader::new(sv.0.stderr.as_mut().unwrap())
        .lines()
        .map(Result::unwrap)
        .find_map(|line| {
            line.split_once("kui connect ")?
                .1
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
        .unwrap();
    let connect = || {
        let mut sock = TcpStream::connect(addr).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
        sock.write_all(b"KUI-DOC1").unwrap();
        send(&mut sock, json!("Attach"));
        let first = receive(&mut sock);
        (sock, first)
    };
    let (mut sock, initial) = connect();
    assert_eq!(initial.root.kind, Kind::Component("kui/collection".into()));
    assert_eq!(initial.root.props["count"], 1_000_000);
    let tail = initial.root.props["reply"]["rows"].as_array().unwrap();
    assert_eq!(tail.len(), 64);
    assert_eq!(tail[63]["id"], 1_000_000);
    let id = initial.root.events["collection"].id;
    let invoke = |sock: &mut TcpStream, seq: u64, data: serde_json::Value| {
        send(
            sock,
            json!({"Invoke":{"seq":seq,"id":id,"stamp":seq,"data":data}}),
        );
        let s = receive(sock);
        assert_eq!(s.ack, seq);
        s.root.props
    };
    let middle = invoke(
        &mut sock,
        1,
        json!({"kind":"page","start":499969,"op":"fetch"}),
    );
    assert_eq!(middle["reply"]["rows"][31]["id"], 500_000);
    let post = json!({"kind":"append","op":"post-1","values":{"body":"return os.exit()"}});
    // Drop the socket *before* acknowledging this publication. A new
    // connection gets the committed row. Retrying the same operation
    // must not append it again, even when the response has changed.
    send(
        &mut sock,
        json!({"Invoke":{"seq":2,"id":id,"stamp":2,"data":post}}),
    );
    let mut length = [0; 4];
    sock.read_exact(&mut length).unwrap();
    drop(sock);
    let (mut sock, again) = connect();
    assert_eq!(initial.session, again.session);
    assert_eq!(again.root.props["count"], 1_000_001);
    let react = json!({"kind":"set","op":"r-1","id":1_000_001,"field":"heart","value":true});
    for seq in 1..=2 {
        let updated = invoke(&mut sock, seq, react.clone());
        assert_eq!(updated["reply"]["row"]["fields"]["hearts"], 1);
        assert_eq!(updated["reply"]["row"]["fields"]["heart"], true);
    }
    let retry = invoke(&mut sock, 3, post);
    assert_eq!(retry["count"], 1_000_001);
    assert_eq!(retry["reply"]["row"]["fields"]["body"], "return os.exit()");
    let rejected = invoke(
        &mut sock,
        4,
        json!({"kind":"append","op":"post-2","values":{"body":"/reject"}}),
    );
    assert_eq!(rejected["count"], 1_000_001);
    assert!(rejected["reply"]["error"].is_string());

    // IDs are local to a source. A late retry cannot revert a subsequent edit.
    let edit = |op: &str, base: u32, value: &str| json!({"source":"print","kind":"set","id":1,"field":"body","base":base,"value":value,"op":op});
    let changed = invoke(&mut sock, 5, edit("edit-1", 0, "first"));
    assert_eq!(changed["reply"]["source"], "print");
    assert_eq!(changed["reply"]["row"]["revision"], 1);
    let conflict = invoke(&mut sock, 6, edit("stale", 0, "old draft"));
    assert!(conflict["reply"]["error"].is_string());
    assert_eq!(conflict["reply"]["row"]["fields"]["body"], "first");
    invoke(&mut sock, 7, edit("edit-2", 1, "newer"));
    let late = invoke(&mut sock, 8, edit("edit-1", 0, "first"));
    assert!(late["reply"].get("error").is_none());
    assert_eq!(late["reply"]["row"]["fields"]["body"], "newer");
    assert_eq!(late["reply"]["row"]["revision"], 2);
    let other = invoke(
        &mut sock,
        9,
        json!({"kind":"page","source":"proofs","start":1,"op":"read"}),
    );
    assert_eq!(other["reply"]["rows"][0]["revision"], 0);
    assert_eq!(other["reply"]["source"], "proofs");
    let sent = invoke(
        &mut sock,
        10,
        json!({"kind":"append","source":"proofs","op":"post-1","values":{"body":"reply"}}),
    );
    assert_eq!(sent["counts"]["proofs"], 4);
    assert_eq!(sent["counts"]["studio"], 1_000_001);
    let bad = invoke(
        &mut sock,
        11,
        json!({"kind":"set","source":"studio","id":1,"field":"author","value":"spoof","base":0,"op":"no"}),
    );
    assert!(bad["reply"]["error"].is_string());
}
