//! Independent TLS peer, real runner. No renderer or global test environment.
use super::*;
#[cfg(unix)]
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, StreamOwned, pki_types::PrivatePkcs8KeyDer,
};
use std::{fs, net::TcpListener};
#[cfg(unix)]
use std::{os::unix::fs::PermissionsExt, sync::Arc};

fn cli(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kui"));
    cmd.env("KUI_SESSION_DIR", root);
    cmd
}

#[test]
fn profiles_are_exclusive_and_cannot_enable_plain_lan() {
    let tmp = tempfile::tempdir().unwrap();
    let run = |cmd: &[&str]| cli(tmp.path()).args(cmd).output().unwrap().status.success();
    assert!(run(&["session", "init", "one"]));
    #[cfg(unix)]
    assert_eq!(
        fs::metadata(tmp.path().join("one/key.der"))
            .unwrap()
            .permissions()
            .mode()
            & 0o077,
        0
    );
    assert!(!run(&["session", "init", "one"]));
    assert!(!run(&["session", "init", "../escape"]));
    assert!(!run(&["session", "revoke"]));
    assert!(!run(&[
        "serve",
        "--mode",
        "document",
        "--listen",
        "192.168.0.1:2333"
    ]));
    assert!(!run(&[
        "serve",
        "--mode",
        "document",
        "--listen",
        "127.0.0.1:0",
        "--session",
        "one"
    ]));
    assert!(!run(&["connect", "kui://one", "--client", "Alice"]));
    assert!(!run(&["connect", "kui://one?account=Alice"]));
    assert!(!run(&["connect", "kui://one", "--mode", "quads"]));
    let pin = tmp.path().join("one/cert.der");
    let pin = pin.to_str().unwrap();
    assert!(!run(&[
        "session",
        "trust",
        "one",
        "0.0.0.0:7878",
        "Alice",
        pin
    ]));
    assert!(!run(&[
        "session",
        "host",
        "one",
        ".",
        "127.0.0.1:7878",
        "--shared",
        &format!("A={pin}"),
        &format!("B={pin}")
    ]));
}

// This independent peer reads the raw key. Windows stores a DPAPI blob.
#[cfg(unix)]
#[test]
fn authenticated_chat_admission_before_join_and_reconnect() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons/kit/samples/chat");
    let cmd = |args: &[&str]| {
        assert!(
            cli(root)
                .arg("session")
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        )
    };
    cmd(&["init", "host"]);
    cmd(&["init", "alice"]);
    let addr = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    cmd(&[
        "host",
        "host",
        app.to_str().unwrap(),
        &addr.to_string(),
        "--shared",
        &format!("Alice={}", root.join("alice/cert.der").display()),
    ]);
    let mut host = Server(
        cli(root)
            .args(["serve", "--mode", "document", "--session", "host"])
            .arg(&app)
            .env("KUI_DEMO_HISTORY", root.join("unused"))
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut log = BufReader::new(host.0.stderr.take().unwrap());
    assert!(
        log.by_ref()
            .lines()
            .map(Result::unwrap)
            .any(|l| l.contains("authenticated document"))
    );
    let mut roots = RootCertStore::empty();
    roots
        .add(fs::read(root.join("host/cert.der")).unwrap().into())
        .unwrap();
    let mut config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_root_certificates(roots)
            .with_client_auth_cert(
                vec![fs::read(root.join("alice/cert.der")).unwrap().into()],
                PrivatePkcs8KeyDer::from(fs::read(root.join("alice/key.der")).unwrap()).into(),
            )
            .unwrap();
    // An incompatible transport must fail before the server sends any binding.
    config.alpn_protocols = vec![b"kui-document/99-mtls".to_vec()];
    let tcp = TcpStream::connect(addr).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(6))).unwrap();
    let conn =
        ClientConnection::new(Arc::new(config.clone()), "localhost".try_into().unwrap()).unwrap();
    let mut incompatible = StreamOwned::new(conn, tcp);
    let err = incompatible.read_exact(&mut [0; 24]).unwrap_err();
    assert!(!matches!(
        err.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    ));
    drop(incompatible);
    config.alpn_protocols = vec![b"kui-document/1-mtls".to_vec()];
    let config = Arc::new(config);
    let dial = || {
        let tcp = TcpStream::connect(addr).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(6))).unwrap();
        let conn = ClientConnection::new(config.clone(), "localhost".try_into().unwrap()).unwrap();
        let mut tls = StreamOwned::new(conn, tcp);
        let mut binding = [0; 24];
        tls.read_exact(&mut binding).unwrap();
        (tls, binding)
    };
    let (mut mismatched, _) = dial();
    mismatched.write_all(b"KUI-DOC9").unwrap();
    assert_closed(&mut mismatched);
    drop(mismatched);
    let join = |request: serde_json::Value| {
        let (mut tls, binding) = dial();
        assert_eq!(&binding[..5], b"Alice");
        assert_eq!(tls.conn.alpn_protocol().unwrap(), b"kui-document/1-mtls");
        let bytes = serde_json::to_vec(&request).unwrap();
        tls.write_all(b"KUI-DOC1").unwrap();
        tls.write_all(&(bytes.len() as u32).to_le_bytes()).unwrap();
        tls.write_all(&bytes).unwrap();
        tls.flush().unwrap();
        tls
    };
    for invalid in [
        json!("Follow"),
        json!({"Join":{"client":"alice"}}),
        json!({"Resume":{"client":"Bob","epoch":"unknown","pending":null,"watch":null}}),
    ] {
        let mut tls = join(invalid);
        assert_closed(&mut tls);
    }
    let mut tls = join(json!({"Join":{"client":"Alice"}}));
    let mut header = [0; 4];
    tls.read_exact(&mut header).unwrap();
    let mut bytes = vec![0; u32::from_le_bytes(header) as usize];
    tls.read_exact(&mut bytes).unwrap();
    let view: Snapshot =
        serde_json::from_reader(flate2::read::ZlibDecoder::new(bytes.as_slice())).unwrap();
    assert_eq!(view.root.props["client"], "Alice");
    assert!(!view.root.props.contains_key("witness_point"));
    cmd(&["revoke", "host", "Alice"]);
    assert_closed(&mut tls);
    assert_eq!(dial().1, [0; 24]);
}

#[cfg(unix)]
fn assert_closed(io: &mut impl Read) {
    match io.read(&mut [0]) {
        Ok(0) => {}
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::BrokenPipe
            ) => {}
        result => panic!("expected disconnected session, got {result:?}"),
    }
}

#[test]
fn first_use_and_recovery_are_bound_to_the_invited_device() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons/kit/samples/chat");
    let addr = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let url = format!("kui://{addr}");
    let host = |args: &[&str]| {
        cli(root)
            .arg("session")
            .args(args)
            .output()
            .unwrap()
            .status
            .success()
    };
    assert!(host(&["init", "demo"]));
    assert!(host(&[
        "host",
        "demo",
        app.to_str().unwrap(),
        &addr.to_string(),
        "--shared",
        "Alice",
        "Bob",
        "Carol"
    ]));
    let issue = |actor: &str, file: &str| {
        host(&["invite", "demo", actor, root.join(file).to_str().unwrap()])
    };
    let start = || {
        let mut server = Server(
            cli(root)
                .args(["serve", "--mode", "document", "--session", "demo"])
                .arg(&app)
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut log = BufReader::new(server.0.stderr.take().unwrap());
        assert!(
            log.by_ref()
                .lines()
                .map(Result::unwrap)
                .any(|l| l.contains("authenticated document"))
        );
        (server, log)
    };
    let running = start();
    let enroll = |device: &str, address: &str, file: &str| {
        cli(&root.join(device))
            .args(["session", "enroll", address])
            .arg(root.join(file))
            .output()
            .unwrap()
            .status
            .success()
    };
    let expire = |name: &str| {
        let ticket = root
            .join("demo")
            .join(format!("invite-{:x?}", name.as_bytes()));
        let mut data: serde_json::Value =
            serde_json::from_slice(&fs::read(&ticket).unwrap()).unwrap();
        data["expires"] = json!(0);
        fs::write(ticket, serde_json::to_vec(&data).unwrap()).unwrap();
    };
    // No document clients exist at startup. Issue, replace and consume
    // one slot while the host is already running.
    assert!(issue("Alice", "old.kui-invite"));
    let dns_file = root.join("carol.kui-invite");
    assert!(host(&[
        "invite",
        "demo",
        "Carol",
        dns_file.to_str().unwrap(),
        "--host",
        "LocalHost"
    ]));
    assert!(!enroll("c", &url, "carol.kui-invite"));
    assert!(!enroll(
        "c",
        &format!("kui://other.local:{}", addr.port()),
        "carol.kui-invite"
    ));
    assert!(!root.join("c").exists());
    assert!(enroll(
        "c",
        &format!("kui://LOCALHOST:{}/", addr.port()),
        "carol.kui-invite"
    ));
    assert!(issue("Alice", "current.kui-invite"));
    assert!(!enroll("a", "kui://127.0.0.1:1", "current.kui-invite"));
    assert!(!root.join("a").exists());
    assert!(!enroll("a", &url, "old.kui-invite"));
    assert!(enroll("a", &url, "current.kui-invite"));
    assert!(!enroll("other", &url, "current.kui-invite"));
    assert!(!issue("Alice", "extra.kui-invite"));
    drop(running);
    // Simulate the durable state immediately after server commit but
    // before the client received its acknowledgment. Keep the device key.
    let profile = root.join(format!(
        "a/.addresses/127.0.0.1-{}/profile.json",
        addr.port()
    ));
    fs::remove_file(&profile).unwrap();
    expire("Alice");
    assert!(issue("Bob", "expired.kui-invite"));
    expire("Bob");
    let _running = start();
    assert!(!enroll("b", &url, "expired.kui-invite"));
    assert!(enroll("a", &url, "current.kui-invite"));
    assert!(!enroll("other", &url, "current.kui-invite"));
    assert!(issue("Bob", "unused.kui-invite"));
    assert!(host(&["revoke", "demo", "Bob"]));
    assert!(!enroll("b", &url, "unused.kui-invite"));
    assert!(host(&["revoke", "demo", "Alice"]));
    fs::remove_file(profile).unwrap();
    assert!(!enroll("a", &url, "current.kui-invite"));
}

#[test]
fn visitor_invitations_print_the_guest_link() {
    let tmp = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| cli(tmp.path()).arg("session").args(args).output().unwrap();
    assert!(run(&["init", "shop"]).status.success());
    let app = tmp.path().to_str().unwrap();
    assert!(
        !run(&[
            "host",
            "shop",
            app,
            "127.0.0.1:43979",
            "--shared",
            "--visitors",
            "Alice"
        ])
        .status
        .success()
    );
    let peer = format!("Alice={app}/shop/cert.der");
    assert!(
        !run(&["host", "shop", app, "127.0.0.1:43979", "--visitors", &peer])
            .status
            .success()
    );
    assert!(
        run(&[
            "host",
            "shop",
            app,
            "127.0.0.1:43979",
            "--visitors",
            "Alice"
        ])
        .status
        .success()
    );
    assert!(
        !run(&["link", "shop", "--wss", "shop.example"])
            .status
            .success()
    );
    assert!(!run(&["link", "shop", "shop.lan"]).status.success());
    let url = String::from_utf8(run(&["link", "shop", "localhost"]).stdout).unwrap();
    assert!(url.starts_with("kui://localhost:43979#sha256="));
    let path = tmp.path().join("a.kui-invite");
    let invitation = run(&[
        "invite",
        "shop",
        "Alice",
        path.to_str().unwrap(),
        "--host",
        "localhost",
    ]);
    assert!(invitation.status.success());
    assert_eq!(
        String::from_utf8(invitation.stdout)
            .unwrap()
            .split_whitespace()
            .next(),
        Some(url.trim())
    );
}

#[test]
fn delegated_operator_needs_a_separate_identity_and_blocks_invitations() {
    let tmp = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        cli(tmp.path())
            .arg("session")
            .args(args)
            .output()
            .unwrap()
            .status
            .success()
    };
    assert!(run(&["init", "shop"]));
    assert!(run(&["init", "delegate"]));
    let file = tmp.path().join("policy.json");
    let host = |who: &str, subject: &str| {
        let cert = fs::read(tmp.path().join(who).join("cert.der")).unwrap();
        let policy = serde_json::json!({"desktop":true,"issuer":"https://example.org","certificate":cert,"subjects":[{"subject":subject,"account":"A"}]});
        fs::write(&file, serde_json::to_vec(&policy).unwrap()).unwrap();
        run(&[
            "host",
            "shop",
            tmp.path().to_str().unwrap(),
            "127.0.0.1:43979",
            "--visitors",
            "--pipe",
            file.to_str().unwrap(),
            "A",
        ])
    };
    assert!(!host("shop", "subject"));
    assert!(!host("delegate", ""));
    assert!(host("delegate", "subject"));
    assert!(!run(&["link", "shop", "--wss", "127.0.0.1"]));
    assert!(run(&["link", "shop", "--wss", "shop.example"]));
    assert!(!run(&[
        "invite",
        "shop",
        "A",
        tmp.path().join("device.kui-invite").to_str().unwrap()
    ]));
    assert!(run(&["revoke-pipe", "shop"]));
}
