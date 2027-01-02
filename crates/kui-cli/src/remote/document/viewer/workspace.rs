//! One native window, two independently mounted document roots.
//! The only shared mutable application service here is the guest origin.
use super::*;
use crate::session::origin::Origin;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

pub(super) fn run(
    mut options: Options,
    mut extensions: Extensions,
    kit: OriginId,
    lua: Lua,
    intents: Receiver<Intent>,
) -> Result<i32, String> {
    let name = options.workspace.clone().unwrap();
    let (width, height) = options.size;
    // Select the main document *before* cloning so both clients share
    // the same connection, even when their first dials race.
    options
        .session
        .as_mut()
        .unwrap()
        .select_workspace("main")
        .map_err(|e| e.to_string())?;
    let mut secondary = options.clone();
    secondary
        .session
        .as_mut()
        .unwrap()
        .select_workspace(&name)
        .map_err(|e| e.to_string())?;
    options.workspace = Some("main".into());
    secondary.disconnect_after = None;
    let (inspector, rx) = bridge().map_err(|e| e.to_string())?;
    let side = viewer(secondary, kit, inspector.lua().clone(), rx);
    extensions.push_as("side", Box::new(inspector))?;
    let main = viewer(options, kit, lua, intents);
    eprintln!(
        "kui connect: workspace main + {name}, F3 profile, F4 cut connection, F6 toggle test transfer"
    );
    kui_native::app("Kui workspace")
        .size(width as f64, height as f64)
        .with_extensions(extensions)
        .run(Workspace::new(main, side, name))
        .map_err(|e| e.to_string())?;
    Ok(0)
}

#[derive(Default)]
struct Progress {
    cancel: AtomicBool,
    percent: AtomicU64,
}

struct Transfer {
    origin: std::sync::Weak<Origin>,
    progress: Arc<Progress>,
    result: Receiver<io::Result<()>>,
}
impl Drop for Transfer {
    fn drop(&mut self) {
        self.cancel();
    }
}
impl Transfer {
    fn cancel(&self) {
        if !self.progress.cancel.swap(true, Ordering::AcqRel)
            && let Some(origin) = self.origin.upgrade()
        {
            origin.cancel_transfer();
        }
    }
    fn start(origin: Arc<Origin>) -> Self {
        let weak = Arc::downgrade(&origin);
        let (reply, result) = mpsc::sync_channel(1);
        let progress = Arc::new(Progress::default());
        let job = progress.clone();
        std::thread::spawn(move || {
            let status = origin.transfer(|done, total| {
                job.percent
                    .store(done.saturating_mul(100) / total.max(1), Ordering::Relaxed);
                !job.cancel.load(Ordering::Acquire)
            });
            let _ = reply.send(status);
        });
        Self {
            origin: weak,
            progress,
            result,
        }
    }
}

struct Workspace {
    main: Viewer,
    side: Viewer,
    name: String,
    transfer: Option<Transfer>,
    outcome: &'static str,
    cut: Option<Instant>,
    renewals: u64,
}

impl Workspace {
    fn new(main: Viewer, side: Viewer, name: String) -> Self {
        Self {
            main,
            side,
            name,
            transfer: None,
            outcome: "",
            cut: None,
            renewals: 0,
        }
    }

    fn origin(&self) -> Option<Arc<Origin>> {
        self.main.options.session.as_ref()?.workspace_origin().ok()
    }

    fn control(&mut self, key: u8) {
        match key {
            1..=3 => {
                self.main.options.profile.adjust(key);
                self.side.options.profile = self.main.options.profile;
                if let Some(origin) = self.origin() {
                    origin.set_profile(self.main.options.profile);
                }
            }
            4 => {
                // A dial in progress has no established origin to cut.
                if let Some(origin) = self.origin() {
                    origin.disconnect();
                } else if self.main.options.session.is_some() {
                    return;
                }
                if self.transfer.take().is_some() {
                    self.outcome = "Interrupted";
                }
                for pane in [&mut self.main, &mut self.side] {
                    if !pane.denied {
                        pane.detach(pane.options.offline);
                    }
                }
            }
            5 => {
                self.main.control(5);
                self.side.control(5);
            }
            6 => {
                if let Some(job) = &self.transfer {
                    job.cancel();
                } else if let Some(origin) = self.origin() {
                    self.outcome = "";
                    self.transfer = Some(Transfer::start(origin));
                }
            }
            _ => {}
        }
        if let Some(wake) = &self.main.wake {
            wake.wake();
        }
    }

    fn toolbar(&self, ui: &mut Ui<'_>) {
        let profile = self.main.options.profile;
        let narrow = ui.viewport().w < 565.;
        let network = match profile.kbps {
            0 if profile.latency == 0 && profile.jitter == 0 => "No delay".to_owned(),
            0 => format!("{} ms", profile.latency),
            _ if narrow => format!("{} kbps", profile.kbps),
            _ => format!(
                "{} ± {} ms  ·  {} kbps",
                profile.latency, profile.jitter, profile.kbps
            ),
        };
        let transfer = match &self.transfer {
            Some(job) if job.progress.cancel.load(Ordering::Acquire) => "Stopping…".into(),
            Some(job) => format!("Stop  {}%", job.progress.percent.load(Ordering::Relaxed)),
            None => "Test transfer".into(),
        };
        ui.with_keyed(
            "workspace:tools",
            NodeSpec::row()
                .grow_width()
                .cross_align(Align::Center)
                .bg(Color::hex(0x142331ff))
                .pad_xy(10., 7.)
                .gap(8.),
            |ui| {
                let button = |ui: &mut Ui<'_>, id: &str, label: &str, enabled: bool| {
                    kui_native::widgets::button_with(
                        ui,
                        id,
                        label,
                        kui_native::widgets::button_spec(&ui.theme(), &ui.metrics())
                            .on_click(id.to_owned())
                            .disabled(!enabled),
                        None,
                    );
                };
                if !narrow {
                    ui.text(
                        "Workspace",
                        TextStyle::new(15.).bold().color(Color::hex(0xffffffff)),
                    );
                }
                ui.leaf_keyed("workspace:spacer", NodeSpec::row().grow_width());
                if !self.outcome.is_empty() && ui.viewport().w >= 370. {
                    ui.text(
                        self.outcome,
                        TextStyle::new(13.).color(Color::hex(0xdce9f5ff)),
                    );
                }
                button(
                    ui,
                    "workspace:transfer",
                    &transfer,
                    self.transfer.is_some() || self.main.online || self.side.online,
                );
                button(ui, "workspace:network", &network, true);
                if !narrow {
                    button(ui, "workspace:cut", "Cut link", self.origin().is_some());
                }
            },
        );
    }
}

impl App for Workspace {
    fn setup(&mut self, waker: Waker) {
        self.main.setup(waker.clone());
        self.side.setup(waker);
    }
    fn on_input(&mut self, event: &InputEvent) -> bool {
        let InputEvent::KeyDown(key) = event else {
            return false;
        };
        let n = match key.code {
            KeyCode::F(n @ 1..=6) => n,
            KeyCode::Char(c @ '1'..='6') if key.mods.ctrl => c as u8 - b'0',
            _ => return false,
        };
        if !key.repeat {
            self.control(n);
        }
        true
    }
    fn on_event(&mut self, event: kui_core::UiEvent) {
        if event.origin == OriginId::HOST {
            match event.message::<String>().as_deref() {
                Some("workspace:transfer") => return self.control(6),
                Some("workspace:cut") => return self.control(4),
                Some("workspace:network") => return self.control(3),
                _ => {}
            }
        }
        // Only doc/main can issue a native browser interaction. Application
        // control events route through each extension's own Lua bridge.
        self.main.on_event(event);
    }
    fn before_frame(&mut self, core: &mut kui_core::Core) {
        if self.cut.is_some_and(|at| at <= Instant::now()) {
            self.cut = None;
            self.control(4);
        }
        let main_joining = self.main.net.is_none();
        let side_joining = self.side.net.is_none();
        self.main.before_frame(core);
        self.side.before_frame(core);
        if let Some(at) = self.main.cut.take() {
            self.cut = Some(at);
        }
        if let Some(origin) = self.origin() {
            if (main_joining && self.main.net.is_some())
                || (side_joining && self.side.net.is_some())
            {
                // The simulator may have changed during an asynchronous dial.
                origin.set_profile(self.main.options.profile);
            }
            if self.main.options.stats && self.renewals != origin.renewals() {
                self.renewals = origin.renewals();
                eprintln!("kui connect: workspace renewals {}", self.renewals);
            }
        }
        if let Some(job) = &mut self.transfer {
            self.outcome = match job.result.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Ok(Ok(())) => "Transfer complete",
                _ if job.progress.cancel.load(Ordering::Acquire) => "Cancelled",
                Ok(Err(e)) if e.kind() == io::ErrorKind::Interrupted => "Cancelled",
                _ => "Transfer unavailable",
            };
            // A finished transfer no longer owns a stream to cancel.
            job.origin = std::sync::Weak::new();
            self.transfer = None;
            if self.main.options.stats {
                eprintln!("kui connect: {}", self.outcome);
                if let Some(origin) = self.origin() {
                    eprintln!(
                        "kui connect: workspace bulk connections opened {}",
                        origin.bulk_dials()
                    );
                }
            }
        }
    }
    fn view(&mut self, ui: &mut Ui<'_>) {
        ui.configure_root(NodeSpec::column().fill().bg(Color::hex(0x293849ff)));
        crate::kit::seed(ui, self.main.kit);
        self.toolbar(ui);
        self.main.interaction.view(
            ui,
            &self.main.options,
            self.main.online && !self.main.waiting(),
        );
        let stacked = ui.viewport().w < 780.;
        let body = if stacked {
            NodeSpec::column()
        } else {
            NodeSpec::row()
        };
        let side = if stacked {
            NodeSpec::column()
                .grow_width()
                .height((ui.viewport().h * 0.31).min(224.))
        } else {
            NodeSpec::column()
                .grow_height()
                .width((ui.viewport().w * 0.27).clamp(232., 390.))
        };
        ui.with_keyed("workspace:panes", body.fill().gap(1.), |ui| {
            pane(
                ui,
                &self.main,
                "app/root",
                "Main",
                NodeSpec::column().fill(),
            );
            pane(ui, &self.side, "side/root", &self.name, side);
        });
        if self.transfer.is_some() {
            ui.request_frame_at(ui.now() + 0.075);
        }
        if let Some(t) = self.cut {
            request_frame(ui, t);
        }
        if let Some(client) = &self.main.options.session {
            ui.window_title(&format!(
                "Kui  /  {}  ·  main + {}  ·  F3 profile  F4 cut  F6 transfer",
                client.name, self.name
            ));
        }
    }
}

fn request_frame(ui: &mut Ui<'_>, at: Instant) {
    ui.request_frame_at(ui.now() + at.saturating_duration_since(Instant::now()).as_secs_f64());
}

fn pane(ui: &mut Ui<'_>, viewer: &Viewer, root: &str, name: &str, spec: NodeSpec) {
    let warning = viewer.draft_warning.filter(|t| *t > Instant::now());
    let oversized = viewer.input_warning.filter(|t| *t > Instant::now());
    let status = if viewer.denied {
        "Unavailable"
    } else if viewer.waiting() {
        "Waiting"
    } else if viewer.online {
        "Live"
    } else if viewer.snapshot.is_some() {
        "Offline"
    } else if viewer.generation > 1 {
        "Retrying…"
    } else {
        "Connecting…"
    };
    let detail = if warning.is_some() {
        " · Edit rejected".into()
    } else if oversized.is_some() {
        " · Edit too large".into()
    } else if viewer.state.pending() > 0 {
        format!(" · {} pending", viewer.state.pending())
    } else if viewer.inflight != 0 {
        " · Pending".into()
    } else if viewer.online
        && let Some(ms) = viewer.feedback
    {
        format!(" · {ms} ms")
    } else {
        String::new()
    };
    let color = if viewer.online && !viewer.waiting() && warning.is_none() && oversized.is_none() {
        0x9ee1c8ff
    } else {
        0xffcf80ff
    };
    ui.with_keyed(root, spec.clip(), |ui| {
        ui.with_keyed(
            "status",
            NodeSpec::row()
                .grow_width()
                .bg(Color::hex(0x233648ff))
                .pad_xy(12., 6.)
                .gap(8.)
                .cross_align(Align::Center)
                .live(Live::Polite),
            |ui| {
                ui.text(
                    name,
                    TextStyle::new(13.).bold().color(Color::hex(0xf7fcffff)),
                );
                ui.leaf_keyed("space", NodeSpec::row().grow_width());
                ui.text(
                    &format!("{status}{detail}"),
                    TextStyle::new(12.).color(Color::hex(color)),
                );
            },
        );
        ui.with_keyed(
            "body",
            NodeSpec::column().fill().clip().bg(ui.theme().surface),
            |ui| {
                ui.component(root, &kui_core::Value::Null);
            },
        );
    });
    if let Some(at) = [
        viewer.pulse.as_ref().map(|p| p.next),
        viewer.retry,
        viewer.pending.front().map(|p| p.0),
        warning,
        oversized,
    ]
    .into_iter()
    .flatten()
    .min()
    {
        request_frame(ui, at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kui_native::{Core, testing::Drive};

    #[test]
    fn resize_and_click_identically_keyed_controls_in_independent_roots() {
        let mut drive = Drive::new(Core::new(), 1060., 720.);
        let kit = drive
            .exts
            .add(
                crate::kit::NAMESPACE,
                Box::new(crate::kit::extension().unwrap()),
            )
            .unwrap();
        let mut build = |namespace: &str, title: &str| {
            let (extension, rx) = bridge().unwrap();
            let lua = extension.lua().clone();
            let mut pane = viewer(
                Options {
                    workspace: Some("basket".into()),
                    ..Default::default()
                },
                kit,
                lua.clone(),
                rx,
            );
            pane.online = true;
            pane.retry = None;
            let node: Node = serde_json::from_value(json!({
                "kind":"Column", "props":{"key":"same-key","width":"grow","height":60},
                "events":{"click":{"id":7}},
                "groups":{"":[{"kind":"Text","props":{"value":title}}]}
            }))
            .unwrap();
            let doc = pane.mount.node(&lua, &node, true).unwrap();
            lua.globals().set("document", doc).unwrap();
            drive.extension(namespace, extension).unwrap();
            pane
        };
        let mut app = Workspace::new(
            build("app", "Catalog"),
            build("side", "Summary"),
            "basket".into(),
        );
        for width in [1060., 420.] {
            drive.viewport.w = width;
            drive.frame(&mut app);
            let main = drive.key_of("app/root").unwrap();
            let side = drive.key_of("side/root").unwrap();
            let main = drive.rect_of(main).unwrap();
            let side = drive.rect_of(side).unwrap();
            assert!(main.w > 0. && side.w > 0. && main.h > 0. && side.h > 0.);
            assert!(main.x + main.w <= side.x || main.y + main.h <= side.y);
            assert!(drive.texts_under("app/root").iter().any(|v| v == "Catalog"));
            assert!(
                drive
                    .texts_under("side/root")
                    .iter()
                    .any(|v| v == "Summary")
            );
            for (rect, pane, other) in [(main, true, false), (side, false, true)] {
                drive.click(&mut app, rect.x + 12., rect.y + 43.);
                let a = app.main.intents.try_recv().ok().map(|v| v.id);
                let b = app.side.intents.try_recv().ok().map(|v| v.id);
                assert_eq!(a, pane.then_some(7));
                assert_eq!(b, other.then_some(7));
            }
            assert!(drive.warnings().is_empty(), "{:?}", drive.warnings());
        }
        app.control(3);
        assert_eq!(app.main.options.profile, app.side.options.profile);
        assert_ne!(app.main.options.profile, link::Profile::default());
        assert_eq!(app.main.link_profile(), link::Profile::default());
        assert_eq!(app.side.link_profile(), link::Profile::default());
        app.control(4);
        assert!(!app.main.online && !app.side.online);
    }
}
