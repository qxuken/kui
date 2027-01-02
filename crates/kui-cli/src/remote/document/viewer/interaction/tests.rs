use super::*;

const ID: &str = "0123456789ab";

#[test]
fn only_recognized_fields_reach_native_chrome() {
    for descriptor in [
        json!({"kind":"sign-in","id":ID,"offers":["browser/1"],"url":"https://example.org/"}),
        json!({"kind":"sign-in","id":"0123","offers":["browser/1"]}),
        json!({"kind":"sign-in","id":ID,"offers":[{"command":"open"}]}),
        json!({"kind":"complete","id":ID,"account":"Alice"}),
        json!({"kind":"launch","id":ID}),
    ] {
        assert!(parse(&descriptor).is_none());
    }
}

#[test]
fn interaction_metadata_stays_out_of_kit_props() {
    let node: Node = serde_json::from_value(json!({
        "kind":"Column", "props":{"kui_interaction":{"kind":"sign-in","id":ID,"offers":["browser/1"]}}
    })).unwrap();
    let lua = Lua::new();
    let table = Mount::default().node(&lua, &node, true).unwrap();
    assert!(!table.contains_key("kui_interaction").unwrap());
}

#[cfg(all(
    feature = "document-sessions",
    any(windows, target_os = "macos", target_os = "linux")
))]
#[test]
fn browser_requires_a_current_native_gesture() {
    use kui_native::{Core, testing::Drive};
    // Isolate the visitor store and check the actual private launcher pipe.
    // No OS browser, display, live issuer or network connection is needed.
    const CHILD: &str = "KUI_TEST_INTERACTION_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let root = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--nocapture",
                "--quiet",
                "--test-threads=1",
                "browser_requires_a_current_native_gesture",
            ])
            .env(CHILD, "1")
            .env("KUI_SESSION_DIR", root.path())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(child.stdin.take().unwrap(), "opened {ID}").unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let records: Vec<Value> = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        assert_eq!(
            records,
            [json!({"browser": ID}), json!({"browser":"abcdefabcdef"})]
        );
        return;
    }
    let mut opts = local_options();
    opts.session = Some(
        crate::session::Client::load(&format!("shop.lan:443#sha256={}", "a".repeat(64))).unwrap(),
    );
    let client = opts.session.as_ref().unwrap();
    assert_eq!(client.browser_origin(), Some("https://shop.lan"));
    let lab = std::path::PathBuf::from(std::env::var_os("KUI_SESSION_DIR").unwrap())
        .join(".browser-lab.json");
    let name = format!("shop.lan:443#sha256={}", "a".repeat(64));
    std::fs::write(&lab, "invalid").unwrap();
    assert!(
        crate::session::Client::load(&name)
            .unwrap()
            .browser_origin()
            .is_none()
    );
    std::fs::write(
        &lab,
        json!({"port":48192,"link":format!("kui://{name}")}).to_string(),
    )
    .unwrap();
    assert_eq!(
        crate::session::Client::load(&name)
            .unwrap()
            .browser_origin(),
        Some("http://127.0.0.1:48192")
    );
    let other = format!("shop.lan:443#sha256={}", "b".repeat(64));
    assert_eq!(
        crate::session::Client::load(&other)
            .unwrap()
            .browser_origin(),
        Some("https://shop.lan")
    );
    let (ext, rx) = bridge().unwrap();
    let mut app = viewer(opts, OriginId::HOST, ext.lua().clone(), rx);
    app.retry = None;
    app.online = true;
    let mut drive = Drive::new(Core::new(), 640., 480.);
    let request = json!({"kind":"sign-in","id":ID,"offers":["browser/1"]});
    let complete = json!({"kind":"complete","id":ID});
    let action = format!("browser:{ID}");
    assert!(!app.interaction.update(&app.options, Some(&request)));
    drive.frame(&mut app);
    assert!(drive.key_of(&action).is_none());
    assert!(!app.interaction.update(&app.options, Some(&complete)));

    let channel = json!({"kind":"sign-in","id":ID,"offers":["browser/2","browser-channel/1"]});
    let mut panel = Panel::default();
    panel.update(&app.options, Some(&channel));
    let click = |p: &mut Panel| {
        let Some(Request::Browser { serial, code }) =
            p.click(&app.options, true, &format!("desktop:{ID}"))
        else {
            panic!("expected an in-channel launch")
        };
        assert_eq!(code, ID);
        serial
    };
    let handle = "b".repeat(64);
    let stale = click(&mut panel);
    panel.cancel_launch();
    let serial = click(&mut panel);
    panel.reply(&app.options, stale, Some(handle.clone()));
    assert!(panel.awaiting.is_some());
    panel.reply(&app.options, serial, Some(handle.clone()));
    let url = panel.opening.take().unwrap().try_recv().unwrap().unwrap();
    assert_eq!(url, format!("https://shop.lan/open/{handle}"));
    for invalid in [
        None,
        Some("/".repeat(64)),
        Some("F".repeat(64)),
        Some("a".repeat(63)),
    ] {
        let serial = click(&mut panel);
        panel.reply(&app.options, serial, invalid);
        assert!(panel.opening.take().unwrap().try_recv().unwrap().is_err());
    }
    let serial = click(&mut panel);
    panel.awaiting.as_mut().unwrap().0 = Instant::now();
    panel.reply(&app.options, serial, Some(handle.clone()));
    assert!(panel.opening.take().unwrap().try_recv().is_err());
    let serial = click(&mut panel);
    panel.update(&app.options, Some(&complete));
    panel.reply(&app.options, serial, Some(handle));
    assert!(panel.opening.is_none());

    let now = Instant::now();
    for _ in 0..WINDOW {
        app.enqueue(now, 100, Box::new(Frame::Chunk(vec![])))
            .unwrap();
    }
    app.interaction.update(&app.options, Some(&channel));
    let old = app
        .interaction
        .click(&app.options, true, &format!("desktop:{ID}"));
    let Some(Request::Browser { serial: old, .. }) = old else {
        panic!()
    };
    app.enqueue(now, 16, Box::new(Frame::Browser(old, None)))
        .unwrap();
    app.interaction.cancel_launch();
    let new = app
        .interaction
        .click(&app.options, true, &format!("desktop:{ID}"));
    let Some(Request::Browser { serial: new, .. }) = new else {
        panic!()
    };
    for id in [new, old, new] {
        app.enqueue(now, 16, Box::new(Frame::Browser(id, None)))
            .unwrap();
    }
    assert_eq!(app.pending.len(), WINDOW as usize + 1);
    assert!(matches!(*app.pending.back().unwrap().2, Frame::Browser(n, _) if n == new));
    app.pending.clear();

    let native = json!({"kind":"sign-in","id":ID,"offers":["browser/2"]});
    assert!(!app.interaction.update(&app.options, Some(&native)));
    app.online = false;
    drive.frame(&mut app);
    let native_key = drive.key_of(&format!("desktop:{ID}")).unwrap();
    drive.click_key(&mut app, native_key);
    assert!(app.interaction.opening.is_none());
    app.online = true;
    drive.frame(&mut app);
    assert!(
        drive
            .texts_under("kui:interaction")
            .join(" ")
            .contains("https://shop.lan")
    );
    let now = Instant::now();
    let mut pulse = Pulse::new(now - Duration::from_secs(4));
    let (seq, warn) = pulse.probe(now, app.options.profile, true).unwrap();
    assert!(warn);
    pulse.next = now + Duration::from_secs(30);
    app.pulse = Some(pulse);
    drive.frame(&mut app);
    assert!(
        drive
            .texts_under("kui:interaction")
            .join(" ")
            .contains("Sign-in is paused")
    );
    drive.click_key(&mut app, native_key);
    assert!(app.interaction.opening.is_none());
    app.pending.push_back((now, 16, Box::new(Frame::Echo(seq))));
    drive.frame(&mut app);
    assert!(!app.waiting() && app.online);
    assert!(
        !drive
            .texts_under("kui:interaction")
            .join(" ")
            .contains("Sign-in is paused")
    );
    app.pulse = None;
    // The worker reply belongs only to the original online gesture.
    for replacement in [
        None,
        Some(&request),
        Some(&json!({"kind":"sign-in","id":"abcdefabcdef","offers":["browser/2"]})),
    ] {
        app.interaction.update(&app.options, Some(&native));
        let (tx, rx) = mpsc::channel();
        app.interaction.opening = Some(rx);
        if let Some(prompt) = replacement {
            app.interaction.update(&app.options, Some(prompt));
        } else {
            app.interaction.cancel_launch();
        }
        assert!(tx.send(Ok("discarded".into())).is_err());
    }
    app.options.interaction = Some("demo".into());
    let unsupported = json!({"kind":"sign-in", "id":ID, "offers":["browser/99"]});
    assert!(!app.interaction.update(&app.options, Some(&unsupported)));
    drive.frame(&mut app);
    assert!(drive.key_of(&action).is_none());
    assert!(!app.interaction.update(&app.options, Some(&request)));
    app.online = false;
    drive.frame(&mut app);
    let key = drive
        .key_of(&action)
        .expect("missing native browser button");
    drive.click_key(&mut app, key);
    assert!(app.interaction.sent.is_none());
    app.online = true;
    drive.frame(&mut app);
    let text = drive.texts_under("kui:interaction").join(" ");
    assert!(
        text.contains("shop.lan:443") && text.contains("Test provider"),
        "{text}"
    );
    let key = drive.key_of(&action).unwrap();
    // A live region around the panel would hide the button from macOS AX
    // even though clicking its key directly still works.
    assert!(drive.core.access_tree().nodes.iter().any(|n| n.key == key
        && n.role == kui_core::Role::Button
        && n.name.as_deref() == Some("Continue in browser")));
    let events = drive.click_key(&mut app, key);
    let mut click = events
        .into_iter()
        .find(|e| e.message::<String>().as_deref() == Some(&action))
        .expect("missing browser click");
    assert_eq!(click.origin, OriginId::HOST);
    assert!(app.interaction.sent.is_some());
    app.on_event(click.clone());
    assert_eq!(
        app.interaction
            .launch
            .take()
            .unwrap()
            .recv_timeout(Duration::from_secs(3)),
        Ok(true)
    );
    assert!(app.interaction.update(&app.options, Some(&complete)));
    assert!(!app.interaction.update(&app.options, Some(&complete)));
    assert!(!app.interaction.update(&app.options, Some(&request)));
    click.origin = OriginId(1);
    app.on_event(click.clone());
    assert!(app.interaction.sent.is_none());
    let next = json!({"kind":"sign-in","id":"abcdefabcdef","offers":["browser/1"]});
    assert!(!app.interaction.update(&app.options, Some(&next)));
    click.origin = OriginId::HOST;
    app.on_event(click);
    assert!(app.interaction.sent.is_none());
    drive.frame(&mut app);
    let key = drive.key_of("browser:abcdefabcdef").unwrap();
    let point = drive.rect_of(key).unwrap().center();
    drive.click(&mut app, point.x, point.y);
    assert!(app.interaction.sent.is_some());
    // EOF on the private channel reports a launch failure.
    assert_eq!(
        app.interaction
            .launch
            .take()
            .unwrap()
            .recv_timeout(Duration::from_secs(3)),
        Ok(false)
    );
    // A delayed completion from the first launch cannot focus this window.
    assert!(!app.interaction.update(&app.options, Some(&complete)));
}
