use super::{
    DEFAULT_ADDR, HELP, Input, Request, Viewport, WINDOW, address,
    link::{self, Event, Lane, Link, Profile},
    scene::{Frame, Scene},
};
use kui_native::{KeyCode, KeyMods, RenderError, Renderer, wgpu};
use std::{
    collections::VecDeque,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalPosition, LogicalSize},
    event::{ElementState, Ime, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{Key, NamedKey},
    window::{CursorIcon, Window, WindowId},
};

#[derive(Clone)]
pub(super) struct Options {
    pub workspace: Option<String>,
    pub interaction: Option<String>,
    pub binary: bool,
    pub mode: super::Mode,
    pub addr: SocketAddr,
    pub session: Option<super::channel::Client>,
    pub size: (u32, u32),
    pub profile: Profile,
    pub offline: Duration,
    pub disconnect_after: Option<Duration>,
    pub stats: bool,
    pub resource_lock: Option<std::path::PathBuf>,
    pub resource_cache: Option<std::path::PathBuf>,
    pub surface: Option<(String, std::path::PathBuf)>,
    pub local_app: Option<(String, std::path::PathBuf)>,
    pub layout_major: u32,
    pub client: Option<String>,
    pub outbox_dir: Option<std::path::PathBuf>,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            workspace: None,
            interaction: None,
            binary: false,
            mode: super::Mode::Quads,
            addr: DEFAULT_ADDR,
            session: None,
            size: (1040, 760),
            profile: Profile::default(),
            offline: Duration::from_secs(3),
            disconnect_after: None,
            stats: false,
            resource_lock: None,
            resource_cache: None,
            layout_major: 2,
            surface: None,
            local_app: None,
            client: None,
            outbox_dir: None,
        }
    }
}

fn parse(args: &[String]) -> Result<Option<Options>, String> {
    let mut options = Options::default();
    let mut has_addr = false;
    let mut profile = None;
    let mut document = None;
    let mut mode = false;
    let mut iter = args.iter();
    while let Some(flag) = iter.next() {
        let mut value = || {
            iter.next()
                .ok_or_else(|| format!("{flag} requires a value"))
        };
        let mut number = |max| {
            value()?
                .parse::<u64>()
                .ok()
                .filter(|n| *n <= max)
                .ok_or_else(|| format!("{flag} expects 0..={max}"))
        };
        match flag.as_str() {
            "-h" | "--help" => return Ok(None),
            "--workspace" => options.workspace = Some(value()?.clone()),
            "--origin-document" => document = Some(value()?),
            "--mode" => {
                mode = true;
                options.mode = value()?.parse()?
            }
            "--size" => {
                let (w, h) = value()?.split_once('x').ok_or("--size expects WxH")?;
                let dim = |s: &str| {
                    s.parse::<u32>()
                        .ok()
                        .filter(|n| (1..=8192).contains(n))
                        .ok_or("invalid size")
                };
                options.size = (dim(w)?, dim(h)?);
            }
            "--latency" => options.profile.latency = number(2000)?,
            "--jitter" => options.profile.jitter = number(1000)?,
            "--kbps" => options.profile.kbps = number(10_000_000)?,
            "--offline" => options.offline = Duration::from_millis(number(600_000)?),
            "--disconnect-after" => {
                options.disconnect_after = Some(Duration::from_millis(number(86_400_000)?))
            }
            "--client" => {
                let name = value()?;
                if !super::document::valid_client(name) {
                    return Err(
                        "expected a 1–24 character client name using letters, digits, - or _"
                            .into(),
                    );
                }
                options.client = Some(name.clone());
            }
            "--local-app" | "--surface" => {
                let (id, dir) = value()?
                    .split_once('=')
                    .ok_or_else(|| format!("{flag} expects ID=DIR"))?;
                if !super::document::valid_client(id) || dir.is_empty() {
                    return Err("invalid local app ID or directory".into());
                }
                let path = std::fs::canonicalize(dir).map_err(|e| format!("local app: {e}"))?;
                let pack = flag == "--surface"
                    && path.is_file()
                    && path.extension().is_some_and(|x| x == "kui");
                if !path.is_dir() && !pack {
                    return Err(
                        "expected a local app directory or a .kui pack for --surface".into(),
                    );
                }
                let app = Some((id.to_owned(), path));
                if flag == "--surface" {
                    options.surface = app;
                } else {
                    options.local_app = app;
                }
            }
            "--resource-lock" => options.resource_lock = Some(value()?.into()),
            "--resource-cache" => options.resource_cache = Some(value()?.into()),
            "--layout-major" => options.layout_major = number(2)? as u32,
            "--binary" => options.binary = true,
            "--interaction-stdio" => {
                let label = value()?;
                if label.is_empty()
                    || label.len() > 128
                    || !label.bytes().all(|b| b.is_ascii_graphic())
                {
                    return Err("invalid local provider label".into());
                }
                options.interaction = Some(label.clone());
            }
            "--stats" => options.stats = true,
            "--outbox-dir" => options.outbox_dir = Some(value()?.into()),
            s if s
                .get(..6)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("kui://"))
                && !has_addr =>
            {
                profile = Some(&s[6..]);
                has_addr = true;
            }
            s if !s.starts_with('-') && !has_addr => {
                options.addr = address(s)?;
                if options.addr.port() == 0 {
                    return Err("connect needs a nonzero port".into());
                }
                has_addr = true;
            }
            _ => return Err(format!("unexpected argument {flag}\n{HELP}")),
        }
    }
    if let Some(name) = options.workspace.as_deref() {
        if document.is_some() || profile.is_none() || options.binary {
            return Err(
                "--workspace requires a JSON guest link and replaces --origin-document".into(),
            );
        }
        if name == "main" || !super::document::valid_client(name) {
            return Err("--workspace expects the name of a secondary document".into());
        }
    }
    if document.is_some() && (profile.is_none() || options.binary) {
        return Err("--origin-document requires a JSON guest session".into());
    }
    if let Some(name) = profile {
        if (mode && options.mode != super::Mode::Document)
            || options.client.is_some()
            || options.resource_cache.is_some()
            || options.resource_lock.is_some()
            || options.outbox_dir.is_some()
            || options.surface.is_some()
            || options.local_app.is_some()
            || std::env::var_os("KUI_DEMO_UDP").is_some()
            || std::env::var_os("KUI_DEMO_RESTART").is_some()
        {
            return Err("session profiles select the document and identity. Local packs, resource, outbox and demo adapters are disabled".into());
        }
        let mut client = super::channel::Client::load(name)
            .map_err(|e| format!("cannot open document profile: {e}"))?;
        options.mode = super::Mode::Document;
        if let Some(doc) = document {
            client.select_document(doc).map_err(|e| e.to_string())?;
        }
        options.addr = client.addr;
        options.client = Some(client.actor.clone());
        options.session = Some(client);
    }
    if options.interaction.is_some()
        && (!options.session.as_ref().is_some_and(|c| c.is_guest())
            || std::io::IsTerminal::is_terminal(&std::io::stdout())
            || std::io::IsTerminal::is_terminal(&std::io::stdin()))
    {
        return Err(
            "interaction launcher requires a pinned guest link and private stdin/stdout".into(),
        );
    }
    if options.binary && options.mode != super::Mode::Document {
        return Err("--binary requires --mode document".into());
    }
    Ok(Some(options))
}

pub fn connect(args: &[String]) -> Result<i32, String> {
    let Some(options) = parse(args)? else {
        print!("{HELP}");
        return Ok(0);
    };
    if options.mode == super::Mode::Document {
        return super::document::connect(options);
    }
    let event_loop = EventLoop::<Event>::with_user_event()
        .build()
        .map_err(|e| e.to_string())?;
    let now = Instant::now();
    let mut client = Client {
        options,
        proxy: event_loop.create_proxy(),
        window: None,
        renderer: None,
        net: None,
        generation: 1,
        retry: Some(now),
        cut: None,
        redraw_at: None,
        covered: false,
        down: Lane::default(),
        pending: VecDeque::new(),
        scene: Scene::default(),
        current: None,
        resize_serial: 0,
        next_ime: None,
        presented_ime: None,
        presented_layout: 0,
        ready: false,
        started: now,
        stamp: 0,
        feedback: 0,
        last_click: None,
        last_scroll: None,
        cursor: None,
        focused: false,
        preedit_open: false,
        mods: KeyMods::NONE,
        keys: Default::default(),
        fail: None,
        bytes: 0,
    };
    eprintln!("kui connect: F1/F2 latency, F3 link profile, F4 disconnect (or Ctrl+1..4)");
    event_loop.run_app(&mut client).map_err(|e| e.to_string())?;
    client.fail.map_or(Ok(0), Err)
}

struct Client {
    options: Options,
    proxy: EventLoopProxy<Event>,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    net: Option<Link>,
    generation: u64,
    retry: Option<Instant>,
    cut: Option<Instant>,
    redraw_at: Option<Instant>,
    covered: bool,
    down: Lane,
    pending: VecDeque<(Instant, usize, Box<Frame>)>,
    scene: Scene,
    current: Option<Viewport>,
    resize_serial: u64,
    next_ime: Option<[f32; 4]>,
    presented_ime: Option<[f32; 4]>,
    presented_layout: u64,
    ready: bool,
    started: Instant,
    stamp: u64,
    feedback: u64,
    last_click: Option<(Instant, (f32, f32), u8)>,
    last_scroll: Option<Instant>,
    cursor: Option<(f32, f32)>,
    focused: bool,
    preedit_open: bool,
    mods: KeyMods,
    keys: kui_native::WindowKeys,
    fail: Option<String>,
    bytes: usize,
}

impl Client {
    fn view(&self) -> Viewport {
        let window = self.window.as_ref().unwrap();
        let size = window.inner_size();
        Viewport {
            serial: self.resize_serial,
            width: size.width.max(1),
            height: size.height.max(1),
            scale: window.scale_factor() as f32,
        }
    }

    fn status(&self) {
        let Some(window) = &self.window else { return };
        let p = self.options.profile;
        let state = if !self.view().supported() {
            "Paused · Resize to 8192 physical pixels or less (scale 0.5–8)"
        } else if self.ready {
            "Live"
        } else if self.retry.is_some() {
            "Offline · retrying"
        } else {
            "Connecting"
        };
        let rate = if p.kbps == 0 {
            "uncapped".to_string()
        } else {
            format!("{} kbps", p.kbps)
        };
        let feedback = if self.feedback > 0 {
            format!(" · input {} ms", self.feedback)
        } else {
            String::new()
        };
        window.set_title(&format!("Kui quads   /   {state}   ·   {} ± {} ms each way   ·   {rate}{feedback}   ·   F3 profile   F4 cut",p.latency,p.jitter));
    }

    fn detach(&mut self, delay: Duration) {
        self.generation += 1;
        self.net = None;
        self.pending.clear();
        self.down = Lane::default();
        self.current = None;
        self.ready = false;
        self.sync_ime();
        self.last_click = None;
        self.last_scroll = None;
        self.stamp = 0;
        self.feedback = 0;
        self.retry = Some(Instant::now() + delay);
        self.status();
    }

    // The window can lose focus or the pointer while the link is down
    // or awaiting the first frame at a new size.
    fn sync_focus(&mut self) {
        self.sync_ime();
        self.send(Input::Focus(self.focused));
        if self.focused {
            self.send(Input::Modifiers(self.mods.bits()));
            self.send(self.cursor.map_or(Input::Leave, |(x, y)| Input::Move(x, y)));
        }
    }

    fn sync_ime(&mut self) {
        let Some(window) = &self.window else { return };
        if self.focused
            && self.ready
            && let Some([x, y, width, height]) = self.presented_ime
        {
            window.set_ime_allowed(true);
            window.set_ime_cursor_area(LogicalPosition::new(x, y), LogicalSize::new(width, height));
        } else {
            self.preedit_open = false;
            window.set_ime_allowed(false);
        }
    }

    fn send(&mut self, input: Input) {
        if !self.ready && !matches!(input, Input::Resize(_) | Input::Applied(_)) {
            return;
        }
        let stamp = self.started.elapsed().as_micros() as u64;
        if let Some(net) = &mut self.net
            && let Err(e) = net.send(Request { stamp, input }, self.options.profile)
        {
            eprintln!("kui connect: {e}");
            self.detach(Duration::from_millis(500));
        }
    }

    fn control(&mut self, n: u8) {
        let p = &mut self.options.profile;
        match n {
            1..=3 => p.adjust(n),
            4 => {
                eprintln!(
                    "kui connect: cutting connection for {:?}",
                    self.options.offline
                );
                self.detach(self.options.offline);
                return;
            }
            _ => return,
        }
        eprintln!("kui connect: {p:?}");
        self.status();
    }

    fn apply(&mut self, frame: Frame, bytes: usize) -> Result<(), String> {
        let id = frame.id;
        let view = frame.view;
        let cursor = match frame.cursor.as_str() {
            "text" => CursorIcon::Text,
            "pointer" => CursorIcon::Pointer,
            "grab" => CursorIcon::Grab,
            "grabbing" => CursorIcon::Grabbing,
            "notAllowed" => CursorIcon::NotAllowed,
            "ewResize" => CursorIcon::EwResize,
            "nsResize" => CursorIcon::NsResize,
            "nwseResize" => CursorIcon::NwseResize,
            "neswResize" => CursorIcon::NeswResize,
            _ => CursorIcon::Default,
        };
        let ime = frame.ime;
        let [r, g, b, a] = frame.background;
        let stamp = frame.stamp;
        if id == 1 {
            // Forget all per-device identities across server restarts.
            self.renderer
                .as_mut()
                .unwrap()
                .trim_capture_cache(&Default::default());
            self.scene = Scene::default();
        }
        self.scene.apply(frame).map_err(|e| e.to_string())?;
        self.renderer.as_mut().unwrap().clear_color = wgpu::Color {
            r: r.into(),
            g: g.into(),
            b: b.into(),
            a: a.into(),
        };
        self.current = Some(view);
        let w = self.window.as_ref().unwrap();
        w.set_cursor(cursor);
        self.next_ime = ime;
        if stamp > self.stamp {
            self.feedback =
                (self.started.elapsed().as_micros() as u64).saturating_sub(stamp) / 1000;
            self.stamp = stamp;
        }
        self.bytes += bytes;
        if id == 1 || self.options.stats {
            eprintln!(
                "kui connect: stream {} frame {id}, {} quads, {bytes} B, {} B total, input→frame {} ms",
                self.generation,
                self.scene.list.quads.len(),
                self.bytes,
                self.feedback
            );
        }
        w.request_redraw();
        self.send(Input::Applied(id));
        Ok(())
    }

    fn draw(&mut self) -> Result<(), String> {
        self.redraw_at = None;
        if self.scene.id == 0 || self.covered {
            return Ok(());
        }
        let view = self.view();
        let r = self.renderer.as_mut().unwrap();
        let scene = &mut self.scene;
        r.trim_capture_cache(&scene.list);
        match r.render(&scene.list, &mut scene.atlas) {
            Ok(_) => {
                self.presented_layout = scene.layout;
                let was_ready = self.ready;
                self.ready = self.current == Some(view) && self.net.is_some();
                self.presented_ime = self.next_ime;
                if self.ready && !was_ready {
                    if let Some(delay) = self.options.disconnect_after.take() {
                        self.cut = Some(Instant::now() + delay)
                    }
                    self.sync_focus();
                } else {
                    self.sync_ime();
                }
                self.status();
            }
            Err(RenderError::Skip) => {
                // A hidden surface or a timeout can skip presentation.
                // Resizing and immediately requesting another frame spins.
                self.redraw_at = Some(Instant::now() + Duration::from_millis(100));
            }
            Err(RenderError::Reconfigure) => {
                r.resize(view.width, view.height);
                self.window.as_ref().unwrap().request_redraw();
            }
            Err(e) => return Err(e.to_string()),
        }
        Ok(())
    }

    fn key(&mut self, event: winit::event::KeyEvent) {
        let down = event.state == ElementState::Pressed;
        let shortcut = match &event.logical_key {
            Key::Named(NamedKey::F1) => Some(1),
            Key::Named(NamedKey::F2) => Some(2),
            Key::Named(NamedKey::F3) => Some(3),
            Key::Named(NamedKey::F4) => Some(4),
            Key::Character(c) if self.mods.ctrl => {
                c.parse::<u8>().ok().filter(|n| (1..=4).contains(n))
            }
            _ => None,
        };
        // A digit pressed before Ctrl still needs its release. The core
        // ignores unmatched releases for shortcuts consumed here.
        if down && let Some(n) = shortcut {
            if !event.repeat {
                self.control(n)
            }
            return;
        }
        for key in self.keys.translate(&event, self.mods) {
            if key.code == KeyCode::Unknown && key.text.is_none() {
                continue;
            }
            self.send(Input::Key {
                name: key.code.name(),
                physical: key.physical.name(),
                location: key.location.name().into(),
                text: key.text.unwrap_or_default(),
                down,
                repeat: key.repeat,
                mods: key.mods.bits(),
            });
        }
    }
}

impl ApplicationHandler<Event> for Client {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let (width, height) = self.options.size;
        let attrs = Window::default_attributes()
            .with_title("Kui · Connecting")
            .with_max_inner_size(winit::dpi::PhysicalSize::new(
                Viewport::MAX_SIDE,
                Viewport::MAX_SIDE,
            ))
            .with_inner_size(LogicalSize::new(width, height));
        let window = match el.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                self.fail = Some(e.to_string());
                el.exit();
                return;
            }
        };
        let size = window.inner_size();
        match pollster::block_on(Renderer::new(
            window.clone(),
            size.width.min(Viewport::MAX_SIDE),
            size.height.min(Viewport::MAX_SIDE),
        )) {
            Ok(r) => self.renderer = Some(r),
            Err(e) => {
                self.fail = Some(e.to_string());
                el.exit();
                return;
            }
        }
        self.focused = window.has_focus();
        self.window = Some(window);
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, event: Event) {
        match event {
            Event::Connected(g, net) if g == self.generation => {
                let view = self.view();
                if !view.supported() {
                    self.detach(Duration::ZERO);
                    return;
                }
                self.net = Some(net);
                self.send(Input::Resize(view));
            }
            Event::Closed(g, reason) if g == self.generation => {
                eprintln!("kui connect: {reason}, retrying");
                self.detach(Duration::from_secs(1));
            }
            Event::Frame(g, at, bytes, frame) if g == self.generation => {
                if self.pending.len() >= WINDOW as usize {
                    self.detach(Duration::from_secs(1));
                    return;
                }
                let due = self.down.due(at, bytes, self.options.profile);
                self.pending.push_back((due, bytes, frame));
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.window.is_none() {
            return;
        }
        if !self.view().supported() {
            self.status();
            el.set_control_flow(ControlFlow::Wait);
            return;
        }
        let now = Instant::now();
        if self.cut.is_some_and(|t| t <= now) {
            self.cut = None;
            self.control(4);
        }
        if self.retry.is_some_and(|t| t <= now) {
            self.retry = None;
            self.status();
            link::open(self.options.addr, self.generation, self.proxy.clone());
        }
        while self.pending.front().is_some_and(|(due, ..)| *due <= now) {
            let (_, bytes, frame) = self.pending.pop_front().unwrap();
            if let Err(e) = self.apply(*frame, bytes) {
                eprintln!("kui connect: {e}, resetting drawing");
                self.detach(Duration::from_secs(1));
            }
        }
        if self.redraw_at.is_some_and(|at| at <= now) {
            self.redraw_at = None;
            self.window.as_ref().unwrap().request_redraw();
        }
        let due = [
            self.retry,
            self.cut,
            self.redraw_at,
            self.pending.front().map(|p| p.0),
        ]
        .into_iter()
        .flatten()
        .min();
        el.set_control_flow(due.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let scale = self.view().scale;
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Occluded(covered) => {
                self.covered = covered;
                if !covered {
                    self.window.as_ref().unwrap().request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.draw() {
                    self.fail = Some(e);
                    el.exit()
                }
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.resize_serial = self.resize_serial.wrapping_add(1);
                self.ready = false;
                self.current = None;
                self.sync_ime();
                self.status();
                let view = self.view();
                if !view.supported() {
                    self.detach(Duration::ZERO);
                    return;
                }
                self.renderer
                    .as_mut()
                    .unwrap()
                    .resize(view.width, view.height);
                self.send(Input::Resize(view));
            }
            WindowEvent::Focused(f) => {
                self.focused = f;
                if !f {
                    self.preedit_open = false;
                    self.last_click = None;
                    self.last_scroll = None;
                    self.mods = KeyMods::NONE;
                    self.keys = Default::default();
                }
                self.sync_focus();
            }
            WindowEvent::CursorMoved { position, .. } => {
                let (x, y) = (position.x as f32 / scale, position.y as f32 / scale);
                self.cursor = Some((x, y));
                if self.focused {
                    self.send(Input::Move(x, y));
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor = None;
                self.send(Input::Leave);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    MouseButton::Left => 0,
                    MouseButton::Right => 1,
                    MouseButton::Middle => 2,
                    _ => return,
                };
                let down = state == ElementState::Pressed;
                if down && (!self.focused || self.cursor.is_none() || !self.ready) {
                    return;
                }
                let now = Instant::now();
                let clicks = match (self.last_click, self.cursor) {
                    (Some((at, (a, b), n)), Some((x, y)))
                        if down
                            && button == 0
                            && now - at < Duration::from_millis(400)
                            && (x - a).abs() < 4.
                            && (y - b).abs() < 4. =>
                    {
                        n % 3 + 1
                    }
                    _ => 1,
                };
                if down && button == 0 {
                    self.last_click = self.cursor.map(|point| (now, point, clicks));
                }
                self.send(Input::Button {
                    layout: self.presented_layout,
                    button,
                    down,
                    clicks,
                });
            }
            WindowEvent::MouseWheel { delta, phase, .. } => {
                let (x, y, lines) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x, y, true),
                    MouseScrollDelta::PixelDelta(p) => {
                        (p.x as f32 / scale, p.y as f32 / scale, false)
                    }
                };
                let now = Instant::now();
                let begins = phase == TouchPhase::Started
                    || self
                        .last_scroll
                        .is_none_or(|at| now - at > Duration::from_millis(200));
                self.last_scroll = Some(now);
                self.send(Input::Scroll {
                    x,
                    y,
                    lines,
                    begins,
                });
            }
            WindowEvent::ModifiersChanged(m) => {
                let s = m.state();
                self.mods = KeyMods {
                    shift: s.shift_key(),
                    alt: s.alt_key(),
                    ctrl: s.control_key(),
                    super_key: s.super_key(),
                };
                self.send(Input::Modifiers(self.mods.bits()));
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } if self.focused && !(is_synthetic && event.state == ElementState::Pressed) => {
                self.key(event)
            }
            WindowEvent::Ime(Ime::Preedit(s, c)) if self.ready && self.focused => {
                self.preedit_open = !s.is_empty();
                self.send(Input::Preedit(s, c));
            }
            WindowEvent::Ime(Ime::Commit(s)) if self.ready && self.focused => {
                self.preedit_open = false;
                self.send(Input::Commit(s));
            }
            WindowEvent::Ime(Ime::Disabled) if std::mem::take(&mut self.preedit_open) => {
                self.send(Input::Preedit(String::new(), None));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod option_tests {
    use super::parse;

    #[test]
    fn workspace_requires_a_guest_and_distinct_json_documents() {
        for args in [
            vec!["--workspace", "basket"],
            vec!["kui://guest", "--workspace", "main"],
            vec!["kui://guest", "--workspace", "doc/basket"],
            vec!["kui://guest", "--workspace", "basket", "--binary"],
            vec![
                "kui://guest",
                "--workspace",
                "basket",
                "--origin-document",
                "main",
            ],
        ] {
            assert!(parse(&args.into_iter().map(String::from).collect::<Vec<_>>()).is_err());
        }
    }

    #[test]
    fn help_is_special_only_in_flag_position() {
        for name in ["-h", "--help"] {
            let args = ["--mode", "document", "--client", name].map(String::from);
            assert_eq!(parse(&args).unwrap().unwrap().client.as_deref(), Some(name));
            assert!(parse(&["--stats".into(), name.into()]).unwrap().is_none());
        }
    }
}
