use super::{
    Input, MAX_INPUT, Request, VERSION, Viewport, WINDOW, invalid, read_packet,
    scene::{Encoder, Frame},
};
use kui_native::{
    App, HeadlessInput, HeadlessRunner, InputEvent, KeyCode, KeyMods, KeyPress, MouseButton, Vec2,
};
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::time::{Duration, Instant};

pub(super) struct Transport<I, O> {
    socket: TcpStream,
    pub requests: Receiver<I>,
    pub frames: SyncSender<O>,
}

enum Cancel {
    Resize,
    Blur,
}

struct Peer {
    io: Transport<Request, Frame>,
    view: Option<Viewport>,
    encoder: Encoder,
    stamp: u64,
    cancel: Option<Cancel>,
    preedit_open: bool,
    sent: u64,
    applied: u64,
    dirty: bool,
    last_progress: Instant,
}

impl<I, O> Drop for Transport<I, O> {
    fn drop(&mut self) {
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}

impl<I: Send + 'static, O: Send + 'static> Transport<I, O> {
    pub fn start(
        socket: TcpStream,
        version: &'static [u8; 8],
        decode: impl Fn(&[u8]) -> io::Result<I> + Send + 'static,
        encode: impl Fn(&O) -> io::Result<Vec<u8>> + Send + 'static,
    ) -> io::Result<Self> {
        // macOS can inherit O_NONBLOCK from the listener. The two socket
        // threads use blocking read_exact/write_all.
        socket.set_nonblocking(false)?;
        socket.set_nodelay(true)?;
        let mut reader = socket.try_clone()?;
        let mut writer = socket.try_clone()?;
        let (tx, requests) = mpsc::sync_channel(128);
        let (frames, rx) = mpsc::sync_channel::<O>(WINDOW as usize);
        std::thread::spawn(move || {
            let mut magic = [0; 8];
            if reader.read_exact(&mut magic).is_err() || &magic != version {
                return;
            }
            while let Ok(bytes) = read_packet(&mut reader, MAX_INPUT) {
                let Ok(request) = decode(&bytes) else {
                    break;
                };
                if tx.send(request).is_err() {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            for frame in rx {
                if let Err(e) = encode(&frame).and_then(|packet| writer.write_all(&packet)) {
                    eprintln!("kui serve: {e}");
                    let _ = writer.shutdown(Shutdown::Both);
                    break;
                }
            }
        });
        Ok(Self {
            socket,
            requests,
            frames,
        })
    }
}

impl Peer {
    fn start(socket: TcpStream) -> io::Result<Self> {
        Ok(Self {
            io: Transport::start(
                socket,
                VERSION,
                |bytes| postcard::from_bytes(bytes).map_err(invalid),
                Frame::encode,
            )?,
            view: None,
            encoder: Encoder::default(),
            stamp: 0,
            cancel: None,
            preedit_open: false,
            sent: 0,
            applied: 0,
            dirty: true,
            last_progress: Instant::now(),
        })
    }

    // Process a bounded batch per turn. Acknowledging frame N releases
    // credit through N. Any intervening unsent frames cost only a dirty bit.
    fn drain<A: App>(&mut self, runner: &mut HeadlessRunner<A>) -> io::Result<bool> {
        if (self.view.is_none() || self.sent > self.applied)
            && self.last_progress.elapsed() > Duration::from_secs(30)
        {
            return Err(invalid("viewer stalled"));
        }
        let input = runner.input();
        for _ in 0..128 {
            let req = match self.io.requests.try_recv() {
                Ok(req) => req,
                Err(TryRecvError::Disconnected) => return Ok(false),
                Err(TryRecvError::Empty) => break,
            };
            match req.input {
                Input::Applied(id) if id > self.applied && id <= self.sent => {
                    self.applied = id;
                    self.last_progress = Instant::now();
                }
                Input::Applied(_) => return Err(invalid("bad ACK")),
                Input::Resize(view) => {
                    if !view.supported() {
                        return Err(invalid("unsupported viewport"));
                    }
                    input.resize(
                        view.width as f32 / view.scale,
                        view.height as f32 / view.scale,
                        view.scale,
                    );
                    if self.view.is_none() {
                        input.focus(true)
                    } else {
                        self.cancel = Some(Cancel::Resize);
                    }
                    self.view = Some(view);
                    break;
                }
                _ if self.view.is_none() => return Err(invalid("expected viewport")),
                Input::Focus(focus) => {
                    if focus {
                        input.focus(true);
                    } else {
                        // Blur synthesizes releases. Cancel captures before queuing it.
                        self.cancel = Some(Cancel::Blur);
                    }
                    break;
                }
                Input::Button {
                    layout, down: true, ..
                } if layout != super::scene::layout(runner.core_mut()) => {
                    eprintln!("kui serve: skipped press on stale layout");
                    self.dirty = true;
                    break;
                }
                event => {
                    self.stamp = req.stamp;
                    match &event {
                        Input::Preedit(text, _) => self.preedit_open = !text.is_empty(),
                        Input::Commit(_) => self.preedit_open = false,
                        _ => {}
                    }
                    dispatch(&input, runner.core_mut().platform(), event)?;
                }
            }
        }
        Ok(true)
    }

    fn cancel_input<A: App>(&mut self, runner: &mut HeadlessRunner<A>) {
        runner.core_mut().cancel_input();
        // A custom key sink keeps its own composition outside the core editor.
        if std::mem::take(&mut self.preedit_open) {
            runner
                .input()
                .send(InputEvent::Preedit(String::new(), None));
        }
    }

    fn publish<A: App>(&mut self, runner: &mut HeadlessRunner<A>) -> io::Result<()> {
        let Some(view) = self.view else { return Ok(()) };
        if !self.dirty || self.sent - self.applied >= WINDOW {
            return Ok(());
        }
        let frame = self
            .encoder
            .record(runner.core_mut(), view, self.sent + 1, self.stamp)?;
        self.io
            .frames
            .try_send(frame)
            .map_err(|_| invalid("writer unavailable"))?;
        if self.sent == self.applied {
            self.last_progress = Instant::now();
        }
        self.sent += 1;
        self.dirty = false;
        Ok(())
    }
}

fn decode_key(name: &str, physical: &str, location: &str, mods: u32) -> io::Result<KeyPress> {
    let code = KeyCode::from_name(name).ok_or_else(|| invalid("unknown key"))?;
    let at = KeyCode::from_name(physical).ok_or_else(|| invalid("unknown physical key"))?;
    let location = kui_core::KeyLocation::from_name(location)
        .ok_or_else(|| invalid("unknown key location"))?;
    Ok(KeyPress::from_layout(code, at, KeyMods::from_bits(mods)).with_location(location))
}

// Focus is resolved when the core processes these events. A click queued
// earlier in the same transport batch can still change the target.
fn edit_event(key: &KeyPress, platform: kui_core::Platform) -> Option<InputEvent> {
    use kui_core::EditKey;
    if key.mods.primary_on(platform)
        && !key.mods.alt
        && let KeyCode::Char(c) = key.code
    {
        let command = match c.to_ascii_lowercase() {
            'a' => EditKey::SelectAll,
            'z' if !key.mods.shift => EditKey::Undo,
            'z' | 'y' => EditKey::Redo,
            _ => return key.edit_event_on(platform),
        };
        return Some(InputEvent::Key(command, Default::default()));
    }
    key.edit_event_on(platform).or_else(|| {
        // Option-Space may carry a composed non-breaking space even
        // though the editor correctly ignores a bare Alt-Space chord.
        let text = key.text.as_ref()?;
        (key.code == KeyCode::Space
            && key.mods.alt
            && !key.mods.ctrl
            && !key.mods.super_key
            && text.chars().any(|c| !c.is_control()))
        .then(|| InputEvent::Text(text.clone()))
    })
}

fn dispatch(input: &HeadlessInput, platform: kui_core::Platform, event: Input) -> io::Result<()> {
    let ev = match event {
        Input::Move(x, y) if x.is_finite() && y.is_finite() => {
            InputEvent::CursorMoved(Vec2::new(x, y))
        }
        Input::Leave => InputEvent::CursorLeft,
        Input::Button {
            button,
            down,
            clicks,
            ..
        } => {
            let button = MouseButton::from_code(button);
            if down {
                InputEvent::MouseDown { button, clicks }
            } else {
                InputEvent::MouseUp { button }
            }
        }
        Input::Scroll {
            x,
            y,
            lines,
            begins,
        } if x.is_finite() && y.is_finite() => {
            let delta = Vec2::new(x, y);
            if lines {
                InputEvent::Wheel {
                    lines: delta,
                    begins,
                }
            } else {
                InputEvent::ScrollGesture { delta, begins }
            }
        }
        Input::Modifiers(bits) => InputEvent::Modifiers(KeyMods::from_bits(bits)),
        Input::Key {
            name,
            physical,
            location,
            text,
            mods,
            down,
            repeat,
        } => {
            let mut key = decode_key(&name, &physical, &location, mods)?;
            key.repeat = repeat;
            if !text.is_empty() {
                key = key.with_text(text)
            }
            if down {
                let edit = edit_event(&key, platform);
                // A layout can compose text at an unnamed physical
                // position. Only the editor channel sees that press.
                if key.code != KeyCode::Unknown {
                    input.send(InputEvent::KeyDown(key));
                }
                if let Some(ev) = edit {
                    input.send(ev)
                }
                return Ok(());
            }
            InputEvent::KeyUp(key.released())
        }
        Input::Commit(text) => InputEvent::Commit(text),
        Input::Preedit(text, cursor)
            if cursor.is_none_or(|(a, b)| {
                a <= b && text.is_char_boundary(a) && text.is_char_boundary(b)
            }) =>
        {
            InputEvent::Preedit(text, cursor)
        }
        _ => return Err(invalid("invalid input")),
    };
    input.send(ev);
    Ok(())
}

pub fn serve<A: App>(runner: HeadlessRunner<A>, addr: SocketAddr) -> Result<(), String> {
    let listener = TcpListener::bind(addr).map_err(|e| format!("listen on {addr}: {e}"))?;
    drive(runner, listener)
}

fn drive<A: App>(mut runner: HeadlessRunner<A>, listener: TcpListener) -> Result<(), String> {
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    eprintln!(
        "kui serve: trusted local demo only. Open with kui connect {}",
        listener.local_addr().map_err(|e| e.to_string())?
    );
    let mut peer: Option<Peer> = None;
    let mut next_send = Instant::now();
    loop {
        if peer.is_none() {
            match listener.accept() {
                Ok((socket, _)) => {
                    peer = Some(Peer::start(socket).map_err(|e| e.to_string())?);
                    eprintln!("kui serve: viewer attached");
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        let mut detached = false;
        if let Some(p) = &mut peer {
            detached = match p.drain(&mut runner) {
                Ok(alive) => !alive,
                Err(e) => {
                    eprintln!("kui serve: {e}");
                    true
                }
            };
        }
        // Finish dispatching any input already submitted before cancelling
        // captures. Nothing from this peer can reach the next connection.
        let before = runner.frames();
        let wait = if peer.is_some() { 4 } else { 40 };
        if !runner.turn_until(Instant::now() + Duration::from_millis(wait)) {
            return Ok(());
        }
        if !detached && let Some(p) = &mut peer {
            // Cancel after the input queued earlier in the batch has run.
            if let Some(reason) = p.cancel.take() {
                p.cancel_input(&mut runner);
                if matches!(reason, Cancel::Blur) {
                    runner.input().focus(false);
                }
                runner.waker().wake();
                if !runner.turn() {
                    return Ok(());
                }
            }
            p.dirty |= runner.frames() != before;
            if Instant::now() >= next_send && p.dirty && p.sent - p.applied < WINDOW {
                // The writer can disappear before the reader reports EOF.
                // Retire the stream together with its delta base.
                if let Err(e) = p.publish(&mut runner) {
                    eprintln!("kui serve: {e}");
                    detached = true;
                }
                next_send = Instant::now() + Duration::from_millis(16);
            }
        }
        if detached {
            if let Some(mut p) = peer.take() {
                p.cancel_input(&mut runner);
            }
            runner.input().focus(false);
            eprintln!("kui serve: viewer detached, app retained");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{MAX_FRAME, packet, scene::Scene};
    use super::*;
    use kui_native::{Color, NodeSpec, Ui, UiEvent};

    #[test]
    fn unnamed_keys_and_option_space_preserve_composed_text() {
        for (code, alt, text) in [
            (KeyCode::Unknown, false, "¥"),
            (KeyCode::Space, true, "\u{a0}"),
        ] {
            let key = KeyPress::new(
                code,
                KeyMods {
                    alt,
                    ..Default::default()
                },
            )
            .with_text(text);
            assert!(
                matches!(edit_event(&key, kui_core::Platform::MacOs), Some(InputEvent::Text(t)) if t == text)
            );
        }
    }

    #[test]
    fn primary_editor_chords_follow_the_preceding_click() {
        use kui_core::{EditKey, Platform};
        let platform = Platform::current();
        let mac = platform == Platform::MacOs;
        for (c, shift, expected) in [
            ('a', false, EditKey::SelectAll),
            ('z', false, EditKey::Undo),
            ('Z', true, EditKey::Redo),
            ('y', false, EditKey::Redo),
        ] {
            let key = KeyPress::new(
                KeyCode::Char(c),
                KeyMods {
                    super_key: mac,
                    ctrl: !mac,
                    shift,
                    alt: false,
                },
            );
            assert!(
                matches!(edit_event(&key,platform),Some(InputEvent::Key(k,_)) if k == expected)
            );
            if expected == EditKey::SelectAll {
                let mut core = kui_core::Core::new();
                let mut ui = core.frame(kui_core::Size::new(300., 100.), 1.);
                ui.configure_root(NodeSpec::column().fill());
                let field = ui.text_edit_value(
                    "field",
                    "sync",
                    &Default::default(),
                    NodeSpec::column().size(250., 40.),
                );
                ui.finish();
                let chord = edit_event(&key, platform).unwrap();
                for event in [
                    InputEvent::CursorMoved(Vec2::new(10., 10.)),
                    InputEvent::mouse_down(1),
                    InputEvent::mouse_up(),
                    InputEvent::KeyDown(key),
                    chord,
                    InputEvent::Text("proxy".into()),
                ] {
                    core.handle_input(event);
                }
                assert_eq!(core.edit_text(field).as_deref(), Some("proxy"));
            }
        }
    }

    #[test]
    fn viewport_limit_is_shared_in_physical_pixels() {
        let view = Viewport {
            serial: 0,
            width: 8192,
            height: 1600,
            scale: 2.,
        };
        assert!(view.supported());
        assert!(
            !Viewport {
                width: 9000,
                ..view
            }
            .supported()
        );
        assert!(
            !Viewport {
                height: 8193,
                ..view
            }
            .supported()
        );
        assert!(
            !Viewport {
                scale: f32::NAN,
                ..view
            }
            .supported()
        );
    }

    #[test]
    fn shifted_keys_keep_their_physical_identity_until_release() {
        fn roundtrip(name: &str, physical: &str, location: &str, down: bool) -> KeyPress {
            let input = Input::Key {
                name: name.into(),
                physical: physical.into(),
                location: location.into(),
                text: String::new(),
                mods: 0,
                down,
                repeat: false,
            };
            let bytes = postcard::to_extend(&Request { input, stamp: 1 }, Vec::new()).unwrap();
            let req: Request = postcard::from_bytes(&bytes).unwrap();
            let Input::Key {
                name,
                physical,
                location,
                mods,
                ..
            } = req.input
            else {
                unreachable!()
            };
            decode_key(&name, &physical, &location, mods).unwrap()
        }
        assert_ne!(VERSION, b"KUI-RM01");
        let press = roundtrip("!", "1", "standard", true);
        let release = roundtrip("1", "1", "standard", false);
        assert_eq!(press.physical, release.physical);
        assert_ne!(press.code, release.code);
        assert_ne!(
            roundtrip("1", "1", "numpad", true).location,
            release.location
        );
        assert_eq!(roundtrip("f5", "f5", "standard", true).code, KeyCode::F(5));
    }

    struct Toggle(bool);
    impl App for Toggle {
        fn view(&mut self, ui: &mut Ui<'_>) {
            ui.leaf(
                NodeSpec::row()
                    .size(100., 100.)
                    .bg(if self.0 { Color::WHITE } else { Color::BLACK })
                    .on_click("toggle"),
            );
        }
        fn on_event(&mut self, ev: UiEvent) {
            if ev.payload.get_str("tag") == Some("toggle")
                || ev.payload == kui_native::Value::str("toggle")
            {
                self.0 = !self.0;
            }
        }
    }

    fn send(socket: &mut TcpStream, input: Input, stamp: u64) {
        let bytes = postcard::to_extend(&Request { input, stamp }, Vec::new()).unwrap();
        socket
            .write_all(&packet(&bytes, MAX_INPUT).unwrap())
            .unwrap();
    }

    fn receive(socket: &mut TcpStream, scene: &mut Scene) -> u64 {
        let frame = Frame::decode(&read_packet(socket, MAX_FRAME).unwrap()).unwrap();
        let stamp = frame.stamp;
        scene.apply(frame).unwrap();
        send(socket, Input::Applied(scene.id), 0);
        stamp
    }

    #[test]
    fn retained_app_gets_new_stream_and_does_not_replay_input() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let runner = kui_native::app("wire").open_headless(Toggle(false), 200., 200., 1.);
            tx.send(runner.input()).unwrap();
            drive(runner, listener).unwrap();
        });
        let close = rx.recv().unwrap();
        let connect = || {
            let mut socket = TcpStream::connect(addr).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket.write_all(VERSION).unwrap();
            send(
                &mut socket,
                Input::Resize(Viewport {
                    serial: 0,
                    width: 200,
                    height: 200,
                    scale: 1.,
                }),
                0,
            );
            socket
        };
        let attach = || {
            let mut socket = connect();
            let mut scene = Scene::default();
            assert_eq!(receive(&mut socket, &mut scene), 0);
            assert_eq!(scene.id, 1);
            (socket, scene)
        };
        let (mut socket, mut scene) = attach();
        assert_eq!(scene.list.quads[0].color, Color::BLACK);
        send(&mut socket, Input::Move(10., 10.), 1);
        for down in [true, false] {
            send(
                &mut socket,
                Input::Button {
                    button: 0,
                    down,
                    clicks: 1,
                    layout: scene.layout,
                },
                if down { 2 } else { 3 },
            );
        }
        while receive(&mut socket, &mut scene) < 3 {}
        assert_eq!(scene.list.quads[0].color, Color::WHITE);
        drop(socket);
        // Abandon partial frames without acknowledging them. Each new
        // connection still has to begin with an independent snapshot.
        for _ in 0..12 {
            connect().read_exact(&mut [0; 4]).unwrap();
        }
        let (mut socket, mut scene) = attach();
        assert_eq!(scene.list.quads[0].color, Color::WHITE);
        // An obsolete press must not land on the new layout.
        send(&mut socket, Input::Move(10., 10.), 4);
        for down in [true, false] {
            send(
                &mut socket,
                Input::Button {
                    button: 0,
                    down,
                    clicks: 1,
                    layout: scene.layout ^ 1,
                },
                if down { 5 } else { 6 },
            );
        }
        while receive(&mut socket, &mut scene) < 6 {}
        assert_eq!(scene.list.quads[0].color, Color::WHITE);
        close.close();
        worker.join().unwrap();
    }
}
