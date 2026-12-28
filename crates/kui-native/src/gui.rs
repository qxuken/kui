use std::sync::Arc;

use crate::{decode_image, system};
use kui_core::*;

mod access_bridge;
pub mod audio;
mod axis_lock;
/// What shows through the window: a blur, a tint, the desktop, or nothing.
mod backdrop;
mod capture;
pub use capture::{Capture, Captures, capture, capture_drawing};
mod clipboard;
mod dialogs;
/// The wallpaper a `Tinted` backdrop draws where the OS has no material.
mod ground;
mod headless;
pub use headless::{HeadlessInput, HeadlessRunner};
#[cfg(all(windows, feature = "dx11"))]
mod dx11;
mod icon;
mod keys;
/// A `Blur` backdrop asked of a Linux compositor.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod linux_blur;
#[cfg(target_os = "linux")]
mod linux_drop;
/// The traffic lights' keep-out and the OS titlebar's height, measured.
#[cfg(target_os = "macos")]
mod macos_chrome;
/// Files dragged in from the Finder, with where they are.
#[cfg(target_os = "macos")]
mod macos_drop;
/// The first press on a pumped window's edge on macOS 26 (backlog RG168).
#[cfg(target_os = "macos")]
mod macos_first_click;
#[cfg(target_os = "macos")]
mod macos_force;
/// A non-activating window that refuses to become key (the popup flick).
#[cfg(target_os = "macos")]
mod macos_key;
/// The platform's own context menu, where there is one.
#[cfg(target_os = "macos")]
mod macos_menu;
/// The documents the Finder, the Dock and `open -a` hand the app.
#[cfg(target_os = "macos")]
mod macos_open;
/// The palette's and dictation's inserts, which winit's view drops.
#[cfg(target_os = "macos")]
mod macos_text_input;
/// A context menu that does not fit its window, in a popup of its own.
mod menu_popup;
mod menus;
mod pacer;
mod pane;
mod popups;
mod retarget;
mod retry;
mod scroll_gesture;
mod secure_input;
pub mod testing;
mod unseen;
mod windows;
#[cfg(any(windows, test))]
mod windows_drop;
#[cfg(windows)]
mod windows_wheel;

use pane::{
    Pane, appearance_of, apply_ime_off, ime_off_change, level_change, level_supported,
    option_as_alt_change, sync_env, theme_appearance,
};
/// The OS settings winit has no call for, asked once and re-asked when the
/// user has evidently been in a settings app.
mod system_env;
/// The installed fonts changing while the app runs: the platform's signal,
/// turned into a rescan (`Core::reload_system_fonts`).
mod system_fonts;
#[cfg(target_os = "windows")]
mod windows_anim;
/// The terminal a `windows_subsystem = "windows"` app was launched from,
/// given back to it (`attach_parent`).
#[cfg(target_os = "windows")]
mod windows_console;
#[cfg(target_os = "windows")]
mod windows_nc;
/// The OS's light/dark switch reaching winit while the app runs.
#[cfg(target_os = "windows")]
mod windows_theme;

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{
    ElementState, Ime, MouseButton as WinitButton, WindowEvent as WinitWindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};
// `WindowId` is `kui_core`'s here (re-exported above); winit's own is the
// OS handle the event loop routes by, and only this file names it.
use winit::window::{CursorIcon, ResizeDirection, Window, WindowId as WinitWindowId};

use crate::App;

/// A handle into the event loop that any thread may hold; [`Waker::wake`]
/// asks for a frame from wherever the app's data arrived. Cheap to clone,
/// and harmless after the loop has ended (a wake nobody hears is dropped).
/// An app gets one in [`App::setup`], a host from [`PumpRunner::waker`].
#[derive(Clone)]
pub struct Waker {
    target: WakeTarget,
    /// What its wakes are named, in a recording (ADR 0058): `None` for
    /// one handed out, the name [`Waker::named`] gave.
    name: Option<Arc<str>>,
}

/// The names of the wakes rung since the loop last read them: a named
/// waker's wake leaves its name here, and the loop hands each to the
/// main window's core (`Core::note_wake`) as it handles the wake.
static WAKE_NAMES: std::sync::Mutex<Vec<Arc<str>>> = std::sync::Mutex::new(Vec::new());

/// The wake names left since the last call, for the loop that handles
/// the wakes.
pub(crate) fn take_wake_names() -> Vec<Arc<str>> {
    std::mem::take(&mut *WAKE_NAMES.lock().unwrap_or_else(|e| e.into_inner()))
}

/// What a [`Waker`] rings: a window's event loop, or a runner with no
/// window (`mod headless`).
#[derive(Clone)]
enum WakeTarget {
    Loop(EventLoopProxy<access_bridge::UserEvent>),
    Headless(Arc<headless::Signal>),
}

impl Waker {
    fn of(proxy: EventLoopProxy<access_bridge::UserEvent>) -> Self {
        Waker {
            target: WakeTarget::Loop(proxy),
            name: None,
        }
    }

    fn headless(signal: Arc<headless::Signal>) -> Self {
        Waker {
            target: WakeTarget::Headless(signal),
            name: None,
        }
    }

    /// This waker under a name: its wakes read `wake: name` among the
    /// next frame's causes in a recording (ADR 0058, decision 8), where a
    /// plain one reads `wake`. A thread per system keeps one each:
    /// `waker.named("parser")`, `waker.named("pty")`.
    pub fn named(&self, name: &str) -> Waker {
        Waker {
            target: self.target.clone(),
            name: Some(Arc::from(name)),
        }
    }

    fn leave_name(&self) {
        if let Some(n) = &self.name {
            let mut names = WAKE_NAMES.lock().unwrap_or_else(|e| e.into_inner());
            // A thread waking a thousand times a frame leaves one name.
            if !names.iter().any(|x| x == n) {
                names.push(n.clone());
            }
        }
    }

    /// Asks every window for a frame: the loop wakes, `view` runs and the
    /// frame is drawn. Safe from any thread and at any rate, since wakes
    /// coalesce into the loop's next turn rather than queueing frames.
    ///
    /// A window that cannot be seen — minimized, or covered where the
    /// platform says so — runs its `view` all the same and draws nothing
    /// until it is back: where the platform delivers it no redraw, in a
    /// frame built and not drawn, at most four a second (backlog F169).
    pub fn wake(&self) {
        match &self.target {
            WakeTarget::Loop(p) => {
                self.leave_name();
                let _ = p.send_event(access_bridge::UserEvent::Wake);
            }
            WakeTarget::Headless(s) => s.wake(None, self.name.as_ref()),
        }
    }

    /// Asks every window for a frame at `at` (backlog F135): the loop
    /// sleeps until then and `view` runs, with no thread waiting for it.
    /// The earliest time asked for wins; one already past is a wake now.
    /// From the view itself `Ui::request_frame_at`, on the frame clock,
    /// says the same thing without a `Waker`.
    pub fn wake_at(&self, at: std::time::Instant) {
        match &self.target {
            WakeTarget::Loop(p) => {
                self.leave_name();
                let _ = p.send_event(access_bridge::UserEvent::WakeAt(at));
            }
            WakeTarget::Headless(s) => s.wake(Some(at), self.name.as_ref()),
        }
    }
}

impl std::fmt::Debug for Waker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Waker")
    }
}

/// Who draws the window chrome.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Chrome {
    /// The OS titlebar and buttons (the default).
    #[default]
    Native,
    /// The app draws its own titlebar (`widgets::titlebar`). On macOS the
    /// native traffic lights stay, overlaid on the content (their rect is
    /// reported in `env.window.native_controls`); elsewhere the window is
    /// undecorated and the runner synthesizes edge resizing, double-click
    /// maximize, and applies the `WindowCommand`s chrome nodes produce.
    Custom,
    /// No decorations and no chrome expectations (splash screens, popups).
    Borderless,
}

/// How tall the titlebar strip is under [`Chrome::Custom`] (backlog
/// W22): on macOS where the traffic lights sit in it, and everywhere the
/// height `widgets::titlebar` draws at.
///
/// On macOS the lights are AppKit's to place: a taller titlebar is
/// AppKit's own taller one, made by giving the window an empty toolbar,
/// and AppKit keeps the lights in it through resizing, fullscreen and
/// focus. Measured on macOS 27, the strip about the lights and the close
/// button's top-left corner:
///
/// | | strip | lights at |
/// |---|---|---|
/// | `Standard` | 32 | (9, 9) |
/// | `Medium` | 40 | (12, 13) |
/// | `Tall` | 52 | (19, 19) |
///
/// The numbers are the OS's, and moved between releases before; what the
/// window got is `env.window.native_controls`, measured,
/// `widgets::titlebar` lays out against it, and the window's
/// `titlebar_h` metric is the measured height too, `Standard` included.
///
/// On Windows and Linux the strip under custom chrome is the app's, as
/// tall as the `titlebar_h` metric: `Medium` and `Tall` make that
/// window's platform height 40 and 52 ([`Titlebar::strip_h`]) in place
/// of the caption's 32 or 34, so `ui.metrics().titlebar_h`, `$titlebar_h`
/// and the drawn buttons, which grow to the strip, all read it. An app's
/// own metrics keep it while their `titlebar_h` is the stock number
/// (`Metrics::compact()`, Node's `base`); a number of the app's own wins
/// (`Core::set_platform_titlebar_h`).
///
/// Nothing under [`Chrome::Native`] or [`Chrome::Borderless`], on a
/// popup or on the devtools' window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Titlebar {
    /// The titlebar a window without a toolbar has (the default).
    #[default]
    Standard,
    /// A compact toolbar's (`NSWindowToolbarStyle::UnifiedCompact`).
    Medium,
    /// A full toolbar's (`NSWindowToolbarStyle::Unified`).
    Tall,
}

impl Titlebar {
    /// The strip's height off macOS, where the strip under custom chrome
    /// is the app's: the height the macOS titlebar of the same name has
    /// on macOS 27, so one ask draws one strip on all three. `None` for
    /// `Standard`, which is the platform's own caption height.
    pub const fn strip_h(self) -> Option<f32> {
        match self {
            Titlebar::Standard => None,
            Titlebar::Medium => Some(40.0),
            Titlebar::Tall => Some(52.0),
        }
    }

    /// The keep-out macOS 27 measures for this titlebar under custom
    /// chrome (the table above): the traffic lights with the gap before
    /// them repeated after, and the strip they are centred in — 78×32,
    /// 84×40 and 98×52. What a headless run pinned to macOS reports as
    /// `env.window.native_controls`, having no window to measure (backlog
    /// F221).
    pub const fn mac_controls(self) -> Rect {
        match self {
            Titlebar::Standard => Rect {
                x: 0.0,
                y: 0.0,
                w: 78.0,
                h: 32.0,
            },
            Titlebar::Medium => Rect {
                x: 0.0,
                y: 0.0,
                w: 84.0,
                h: 40.0,
            },
            Titlebar::Tall => Rect {
                x: 0.0,
                y: 0.0,
                w: 98.0,
                h: 52.0,
            },
        }
    }

    /// Every name [`Titlebar::from_name`] reads, in order.
    pub const NAMES: [&'static str; 3] = ["standard", "medium", "tall"];

    /// The variant a binding names in lower case (`"medium"`).
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "standard" => Some(Self::Standard),
            "medium" => Some(Self::Medium),
            "tall" => Some(Self::Tall),
            _ => None,
        }
    }
}

/// How outline glyphs are antialiased.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAa {
    /// LCD subpixel coverage when the GPU can blend per channel, grayscale
    /// otherwise (the default). `KUI_TEXT_AA=gray|subpixel` overrides.
    #[default]
    Auto,
    Grayscale,
    Subpixel,
}

/// Starts a [`Launcher`] for a window titled `title`.
///
/// Chain the window's options, then [`Launcher::run`]:
///
/// ```rust,no_run
/// # use kui_native::{App, Ui};
/// # struct Mine;
/// # impl App for Mine { fn view(&mut self, _ui: &mut Ui<'_>) {} }
/// kui_native::app("Mine")
///     .size(800.0, 600.0)
///     .min_size(320.0, 240.0)
///     .devtools(true)
///     .run(Mine)
///     .unwrap();
/// ```
///
/// The default window is 960 by 640 logical pixels with the OS's own
/// chrome. `KUI_WINDOW=WxH` in the environment overrides the size.
pub fn app(title: &str) -> Launcher {
    Launcher {
        title: title.to_string(),
        audio: audio::Audio::new(),
        chrome: Chrome::Native,
        size: (960.0, 640.0),
        min_size: None,
        max_size: None,
        extensions: Extensions::new(),
        text_aa: TextAa::Auto,
        diagnostics: None,
        core: None,
        setup_core: Vec::new(),
        deferred_events: false,
        system: SystemEnv::default(),
        icon: None,
        icon_resource: None,
        app_id: None,
        frame_latency: None,
        backdrop: Backdrop::Opaque,
        titlebar: Titlebar::Standard,
        platform: None,
    }
}

/// One [`Launcher::setup_core`] step.
type CoreSetup = Box<dyn FnOnce(&mut Core)>;

/// The windowed runner's builder, made by [`app`].
///
/// Every method takes and returns the launcher; [`Launcher::run`] opens the
/// window and runs the event loop, [`Launcher::open`] opens it and hands the
/// loop back as a [`PumpRunner`].
pub struct Launcher {
    audio: audio::Audio,
    title: String,
    chrome: Chrome,
    size: (f64, f64),
    /// Inner-size bounds (logical px) handed to the OS, which enforces them
    /// for user resizing; `None` leaves that side unbounded.
    min_size: Option<(f64, f64)>,
    max_size: Option<(f64, f64)>,
    extensions: Extensions,
    text_aa: TextAa,
    /// The main window's core, when the host made it ahead
    /// ([`Launcher::core`]); the launcher makes one otherwise.
    core: Option<Core>,
    /// What to do to the main core before its first frame
    /// ([`Launcher::setup_core`]).
    setup_core: Vec<CoreSetup>,
    /// Whether the core's diagnostics run (see `kui_core::diag`); None =
    /// on in debug builds, off in release.
    diagnostics: Option<bool>,
    /// Whether the host answers events after the loop has handed them over
    /// (see [`Launcher::deferred_events`]).
    deferred_events: bool,
    /// The OS settings the app pinned ([`Launcher::system`]); unknown is
    /// not pinned.
    system: SystemEnv,
    /// The windows' icon ([`Launcher::icon`]), checked when it was given.
    icon: Option<icon::Pixels>,
    /// The executable's icon resource on Windows
    /// ([`Launcher::icon_resource`]).
    icon_resource: Option<u16>,
    /// The name the Linux desktop knows the app's windows by
    /// ([`Launcher::app_id`]).
    app_id: Option<String>,
    /// Frames queued ahead of the one on screen
    /// ([`Launcher::frame_latency`]).
    frame_latency: Option<u32>,
    /// What shows through the app's windows ([`Launcher::backdrop`]).
    backdrop: Backdrop,
    /// How tall the macOS titlebar is under custom chrome
    /// ([`Launcher::titlebar`]).
    titlebar: Titlebar,
    /// The platform a headless run draws as ([`Launcher::platform`]);
    /// `None` is the build's.
    platform: Option<Platform>,
}

impl Launcher {
    /// Select where the window's sounds play, before or during the run.
    /// Independent PCM streams each select their own device at open.
    #[cfg(feature = "audio")]
    pub fn audio_output(&self) -> audio::OutputRoute {
        self.audio.output_route()
    }

    /// Who draws the window chrome; see [`Chrome`]. The OS by default.
    pub fn chrome(mut self, chrome: Chrome) -> Self {
        self.chrome = chrome;
        self
    }

    /// Glyph antialiasing; see [`TextAa`].
    pub fn text_aa(mut self, aa: TextAa) -> Self {
        self.text_aa = aa;
        self
    }

    /// Limits how many frames each window can queue ahead of the one on screen.
    ///
    /// Windows defaults to one. A single DX11 window can temporarily queue a
    /// second frame during sustained heavy animation. Set this to one to keep
    /// the single-frame cap even under load.
    ///
    /// Other platforms default to two ([`kui_wgpu::DEFAULT_FRAME_LATENCY`]).
    /// On macOS 14+ the runner paces frames to the display, so the second
    /// queued frame costs no latency. On Linux and under a pumped runner it
    /// reaches the screen one vsync later.
    ///
    /// Values below one are clamped to one. `KUI_FRAME_LATENCY` overrides
    /// this setting and `KUI_FRAME_PACING=0` disables pacing.
    pub fn frame_latency(mut self, frames: u32) -> Self {
        self.frame_latency = Some(frames.max(1));
        self
    }

    /// Whether the core looks for silent misconfigurations and the runner
    /// prints them to stderr (see [`diag`]). On in debug builds and off in
    /// release unless set, so a shipped app stays quiet.
    pub fn diagnostics(mut self, on: bool) -> Self {
        self.diagnostics = Some(on);
        self
    }

    /// Opens the app with the devtools panel docked beside it: the event
    /// stream, the runtime's facts and the node tree. `KUI_DEVTOOLS=1` in
    /// the environment asks the same of an app that never called this.
    /// Sugar for `setup_core(|c| c.set_devtools(on))`.
    pub fn devtools(self, on: bool) -> Self {
        self.setup_core(move |core| core.set_devtools(on))
    }

    /// Whether a mouse wheel's notch glides toward its place on a scroll
    /// container rather than jumping there on the next frame (ADR 0050):
    /// on unless this says otherwise, in every window the app opens. The
    /// system's reduced motion jumps either way, and a trackpad's pixels
    /// are never eased. Sugar for `setup_core(|c| c.set_smooth_wheel(on))`;
    /// the runner copies the main window's setting to every other.
    pub fn smooth_wheel(self, on: bool) -> Self {
        self.setup_core(move |core| core.set_smooth_wheel(on))
    }

    /// Enables acceleration for rapid wheel notches on scroll containers,
    /// in every window the app opens. Off by default.
    pub fn wheel_acceleration(self, on: bool) -> Self {
        self.setup_core(move |core| core.set_wheel_acceleration(on))
    }

    /// Maximum travel multiplier when wheel acceleration is enabled. Defaults to 2.
    pub fn max_wheel_acceleration(self, limit: f32) -> Self {
        self.setup_core(move |core| core.set_max_wheel_acceleration(limit))
    }

    /// How a mouse wheel's notch scrolls: how far a line goes and how its
    /// glide eases there ([`kui_core::WheelFeel`], `WheelFeel::BRISK` and
    /// the other presets), in every window the app opens. `KUI_WHEEL` in
    /// the environment, a preset's name or `line_px,response,kick`,
    /// overrides it for comparing without a rebuild. Sugar for
    /// `setup_core(|c| c.set_wheel_feel(feel))`; the runner copies the
    /// main window's feel to every other.
    pub fn wheel_feel(self, feel: kui_core::WheelFeel) -> Self {
        self.setup_core(move |core| core.set_wheel_feel(feel))
    }

    /// How a held drag scrolls a container at its edge — kui's own caret
    /// drag and drag-select, and an app's through `Ui::edge_scroll`
    /// ([`kui_core::EdgeScrollFeel`], `EdgeScrollFeel::BRISK` and the
    /// other presets) — in every window the app opens. `KUI_EDGE_SCROLL`
    /// in the environment, a preset's name or up to seven numbers in the
    /// struct's order, overrides it for comparing without a rebuild.
    /// Sugar for `setup_core(|c| c.set_edge_scroll_feel(feel))`; the
    /// runner copies the main window's feel to every other.
    pub fn edge_scroll_feel(self, feel: kui_core::EdgeScrollFeel) -> Self {
        self.setup_core(move |core| core.set_edge_scroll_feel(feel))
    }

    /// Respells the chord that moves the keyboard into the devtools panel
    /// and back, and brings a hidden panel back, from its default
    /// `Ctrl+Shift+I`: `Accel::parse("f12")`, `"mod+shift+d"`, any spelling
    /// a menu item takes. The panel's other chords stay
    /// `Ctrl+Shift+<letter>`, and `Ctrl+Shift+I` is the app's again. Sugar
    /// for `setup_core(|c| c.set_devtools_key(key))`.
    pub fn devtools_key(self, key: Accel) -> Self {
        self.setup_core(move |core| core.set_devtools_key(key))
    }

    /// Runs `f` on the main window's [`Core`] before its first frame: the
    /// place for what a core is told rather than declared in a view, such
    /// as a pinned theme, `set_native_menus` or the devtools. Every call
    /// adds one; they run in order.
    pub fn setup_core(mut self, f: impl FnOnce(&mut Core) + 'static) -> Self {
        self.setup_core.push(Box::new(f));
        self
    }

    /// Opens the main window on `core` rather than on one the launcher
    /// makes. Everything registered on it beforehand (fonts, images,
    /// sounds, tokens, a pinned theme, menus) reaches the window, and its
    /// session becomes the app's, so a second window joins it and handles
    /// minted by an earlier headless frame keep drawing. The launcher's own
    /// settings still apply on top, in order: [`Launcher::diagnostics`],
    /// then `KUI_DEVTOOLS`, then every [`Launcher::setup_core`]. For a host
    /// that drew headless first, or built the core through a binding.
    pub fn core(mut self, core: Core) -> Self {
        self.core = Some(core);
        self
    }

    /// Declares that the app answers an event after `on_event` returns,
    /// which only a host driving the loop itself can do ([`Launcher::open`],
    /// [`PumpRunner`]): `on_event` keeps the event, the pump returns, the
    /// host runs its handler and submits the next view.
    ///
    /// With it set, an input whose events reached the app does not ask for
    /// a frame itself; the host asks with [`PumpRunner::request_redraw`]
    /// once its handler has run, so a button's release and what the release
    /// did land in one frame instead of two. Nothing else changes: a
    /// transition, a caret blink, a [`Waker`] wake or the OS's own repaint
    /// still paint when they ask, and an input that reached nobody still
    /// asks for its own frame.
    pub fn deferred_events(mut self) -> Self {
        self.deferred_events = true;
        self
    }

    /// Pins part of `env.system` for this app's windows. Every field of
    /// `pinned` that is not "cannot tell" is what the views read, over
    /// whatever the OS says, for as long as the app runs; the fields left
    /// at their default keep following the OS, and a change to one of
    /// those still arrives as the `system` event.
    ///
    /// ```rust,no_run
    /// # use kui_native::{SystemEnv, MotionPref};
    /// kui_native::app("mine").system(SystemEnv { motion: MotionPref::Reduced, ..Default::default() });
    /// ```
    ///
    /// Use it to see the window a user who asked for less motion, or a
    /// dark appearance, would get. It is on the launcher rather than an
    /// environment variable so that a shipped app's motion is decided in
    /// its own code; a headless core takes the same reading through
    /// `core.env.system`.
    pub fn system(mut self, pinned: SystemEnv) -> Self {
        self.system = pinned;
        self
    }

    /// The platform a headless run ([`Launcher::open_headless`]) draws
    /// as, in place of the build's (backlog F220): a picture of the Mac's
    /// window taken on Windows, or the other way round. The core is told
    /// it runs there (`Core::set_platform`), so the `platform` conditions
    /// and `env.platform` read it, a drawn menu writes its shortcuts as
    /// that platform does (`⌥⌘8`, `Ctrl+Alt+8`), the primary modifier a
    /// shortcut and an editing key mean is its own (⌘ or Ctrl), and the
    /// titlebar under [`Chrome::Custom`] is its own: on macOS the OS's
    /// traffic lights in `env.window.native_controls`
    /// ([`Titlebar::mac_controls`]) and the strip as tall as they say,
    /// elsewhere the caption's height or [`Titlebar::strip_h`], with
    /// `widgets::titlebar` drawing its own buttons.
    ///
    /// ```rust,no_run
    /// # use kui_native::{App, Platform, Titlebar, Ui};
    /// # struct Notes;
    /// # impl App for Notes { fn view(&mut self, _ui: &mut Ui<'_>) {} }
    /// let runner = kui_native::app("Notes")
    ///     .custom_titlebar()
    ///     .titlebar(Titlebar::Tall)
    ///     .platform(Platform::MacOs)
    ///     .open_headless(Notes, 800.0, 500.0, 2.0);
    /// ```
    ///
    /// A window keeps the build's: its chrome and its keys are the OS's,
    /// whatever the launcher says.
    pub fn platform(mut self, platform: Platform) -> Self {
        self.platform = Some(platform);
        self
    }

    /// The icon every window of the app is created with: `rgba` is
    /// `width` by `height` pixels, four bytes each, row by row from the top
    /// left, alpha not premultiplied. Windows shows it in the title bar,
    /// Alt-Tab and the taskbar, X11 in the window manager's. A macOS
    /// window has no icon, so there it is the app's, in the Dock and ⌘Tab
    /// while the app runs (backlog F181) — unless the app is a bundle
    /// whose `Info.plist` names an icon, which wins; a `cargo run` or a
    /// Node app under `node` shows these pixels rather than the
    /// executable's. Wayland takes the app's icon from the `.desktop`
    /// file ([`Launcher::app_id`]) and ignores this. Pass something a
    /// taskbar can shrink cleanly, 64 to 256 px — 512 or 1024 for a Dock
    /// that draws it large, with the margin a macOS icon leaves around its
    /// shape. Panics when the pixels are not that size;
    /// [`Launcher::try_icon`] returns the reason instead.
    ///
    /// ```rust,no_run
    /// # let rgba = vec![0u8; 64 * 64 * 4];
    /// kui_native::app("mine").icon(rgba, 64, 64);
    /// ```
    ///
    /// On Windows, [`Launcher::icon_resource`] names the icon linked into
    /// the executable and wins over these pixels.
    pub fn icon(self, rgba: Vec<u8>, width: u32, height: u32) -> Self {
        match self.try_icon(rgba, width, height) {
            Ok(this) => this,
            Err(e) => panic!("kui: {e}"),
        }
    }

    /// [`Launcher::icon`] for pixels that came from outside the program,
    /// refused with the reason rather than a panic. The launcher is
    /// consumed either way.
    pub fn try_icon(mut self, rgba: Vec<u8>, width: u32, height: u32) -> Result<Self, String> {
        self.icon = Some(icon::from_rgba(rgba, width, height)?);
        Ok(self)
    }

    /// [`Launcher::icon`] from an image file's bytes — a PNG, JPEG, WebP
    /// or GIF, decoded by [`decode_image`] (backlog F138):
    /// `.icon_bytes(include_bytes!("icon.png"))`. Panics, naming why, on
    /// bytes that are not an image; [`Launcher::try_icon_bytes`] returns
    /// the reason instead.
    pub fn icon_bytes(self, bytes: &[u8]) -> Self {
        match self.try_icon_bytes(bytes) {
            Ok(this) => this,
            Err(e) => panic!("kui: {e}"),
        }
    }

    /// [`Launcher::icon_bytes`] for a file that came from outside the
    /// program, refused with the reason rather than a panic.
    pub fn try_icon_bytes(self, bytes: &[u8]) -> Result<Self, String> {
        let p = decode_image(bytes).map_err(|e| format!("an icon: {e}"))?;
        self.try_icon(p.rgba, p.width, p.height)
    }

    /// The executable's icon resource `id` as every window's icon, on
    /// Windows: the `.ico` a `1 ICON "app.ico"` line in the program's `.rc`
    /// links in, from which the title bar and the taskbar each load the
    /// frame drawn for their size. A resource the executable does not have
    /// is reported once on stderr, and [`Launcher::icon`]'s pixels are used
    /// if there are any. Nothing on other platforms, so an app passes both
    /// and each OS takes its own.
    pub fn icon_resource(mut self, id: u16) -> Self {
        self.icon_resource = Some(id);
        self
    }

    /// The name the Linux desktop knows every window of the app by: the
    /// Wayland `app_id`, and on X11 both halves of `WM_CLASS` (backlog
    /// F172). A compositor finds a Wayland window's icon, and groups it
    /// in the dock or the task switcher, by the `.desktop` file named
    /// `<id>.desktop`; an X11 window manager by the file whose
    /// `StartupWMClass` is `id`. The file's `Icon=` is then the icon the
    /// window is shown with — Wayland has no other.
    ///
    /// ```rust,no_run
    /// // Installed as ~/.local/share/applications/org.example.Notes.desktop
    /// kui_native::app("Notes").app_id("org.example.Notes");
    /// ```
    ///
    /// Without it a Wayland window has no `app_id` and the compositor
    /// draws its generic icon; an X11 window's `WM_CLASS` is the
    /// executable's name (`RESOURCE_NAME` overriding the instance half).
    /// An empty id is none. Nothing on Windows or macOS, which find the
    /// app by its executable and its bundle.
    pub fn app_id(mut self, id: impl Into<String>) -> Self {
        let id = id.into();
        self.app_id = (!id.is_empty()).then_some(id);
        self
    }

    /// What shows through the app's windows where a frame paints nothing,
    /// or paints with alpha (backlog F126), by effect: `Transparent` (the
    /// desktop as it is), `Blur` (a live blur of what is behind the
    /// window), `Tinted` (the desktop's colour, steady). `Backdrop::Opaque`,
    /// the default, is the window every app had before. Which regions show
    /// it is the app's: paint them with alpha and the rest opaque.
    ///
    /// ```rust,no_run
    /// # use kui_native::{App, Backdrop, Ui};
    /// # struct Notes;
    /// # impl App for Notes { fn view(&mut self, _ui: &mut Ui<'_>) {} }
    /// kui_native::app("Notes")
    ///     .custom_titlebar()
    ///     .backdrop(Backdrop::Blur)
    ///     .run(Notes)
    ///     .unwrap();
    /// ```
    ///
    /// How each platform gives it:
    ///
    /// | | `Blur` | `Tinted` |
    /// |---|---|---|
    /// | macOS | `NSVisualEffectView`, behind-window (the sidebar material) | `NSVisualEffectView`, the window-background material |
    /// | Windows 11 22H2+ | Acrylic | Mica |
    /// | KDE Plasma | the compositor's blur (`ext-background-effect-v1`, `org_kde_kwin_blur`, `_KDE_NET_WM_BLUR_BEHIND_REGION`) | the wallpaper, drawn by kui |
    /// | GNOME, other Linux, Windows 10 | the wallpaper, drawn by kui (reads `Tinted`) | the wallpaper, drawn by kui |
    ///
    /// "The wallpaper, drawn by kui" is the desktop's picture — GNOME's
    /// `picture-uri` (or `-dark`), Plasma's config, Windows'
    /// `SPI_GETDESKWALLPAPER` — read on a thread, scaled down and blurred
    /// once, and drawn under the frame aligned to where the window sits on
    /// its monitor (centred on Wayland, which does not say); with no
    /// wallpaper to read, the window is opaque. Hyprland, SwayFX and picom
    /// blur translucent windows themselves when configured to: ask for
    /// `Transparent` there. `KUI_BACKDROP_EMULATE=1` draws the wallpaper
    /// for `Blur` and `Tinted` on Windows and Linux, to look at it (macOS
    /// reads no wallpaper, so the window there is `Opaque`).
    ///
    /// Asking changes three things. Where the OS draws the effect the
    /// frame is cleared to nothing rather than to the theme's `bg`, so what
    /// a view paints is all that sits over it: a region with a translucent
    /// `bg` (`theme.bg.with_alpha(0.6)`) shows the effect through it, and a
    /// region with an opaque `bg` does not. Glyphs are antialiased in
    /// grayscale under `TextAa::Auto`, since an LCD mask cannot be
    /// composited over what the window cannot see. And on Windows the
    /// device presents through DirectComposition, the one D3D12 swapchain
    /// that takes alpha.
    ///
    /// What the platform gave is `ui.env().window.backdrop`, every frame,
    /// and is what a view decides by — less where the platform has less
    /// (a `Blur` asked of GNOME reads `Tinted`, or `Opaque` with no
    /// wallpaper). Paint the translucent regions opaque when it reads
    /// `Opaque`:
    ///
    /// ```rust
    /// # use kui_native::{Backdrop, Color, Env};
    /// fn pane_bg(env: &Env, base: Color) -> Color {
    ///     match env.window.backdrop {
    ///         Backdrop::Opaque => base,
    ///         // The desktop unblurred: text over it is a lottery.
    ///         Backdrop::Transparent => base.with_alpha(0.92),
    ///         Backdrop::Blur | Backdrop::Tinted => base.with_alpha(0.55),
    ///     }
    /// }
    /// # let _ = pane_bg(&Env::default(), Color::hex(0x202020ff));
    /// ```
    ///
    /// It applies to the main window and to every window the app's frames
    /// declare (`Ui::window`) — not to a popup, which is a menu surface,
    /// nor to the devtools' window.
    pub fn backdrop(mut self, backdrop: Backdrop) -> Self {
        self.backdrop = backdrop;
        self
    }

    /// How tall the titlebar strip is under [`Chrome::Custom`] — on macOS
    /// AppKit's titlebar and so where the traffic lights sit, elsewhere
    /// the `titlebar_h` metric; see [`Titlebar`]. Applies to the main
    /// window and every window the app's frames declare, as
    /// [`Launcher::chrome`] does.
    ///
    /// ```rust,no_run
    /// # use kui_native::{App, Titlebar, Ui};
    /// # struct Notes;
    /// # impl App for Notes { fn view(&mut self, ui: &mut Ui<'_>) {
    /// #     kui_native::widgets::titlebar(ui, "Notes");
    /// # } }
    /// kui_native::app("Notes")
    ///     .custom_titlebar()
    ///     .titlebar(Titlebar::Tall)
    ///     .run(Notes)
    ///     .unwrap();
    /// ```
    pub fn titlebar(mut self, titlebar: Titlebar) -> Self {
        self.titlebar = titlebar;
        self
    }

    /// Shorthand for `.chrome(Chrome::Custom)`.
    pub fn custom_titlebar(self) -> Self {
        self.chrome(Chrome::Custom)
    }

    /// Shorthand for `.chrome(Chrome::Borderless)`.
    pub fn borderless(self) -> Self {
        self.chrome(Chrome::Borderless)
    }

    /// Initial inner size, logical px (`KUI_WINDOW=WxH` still overrides).
    /// Clamped into the `min_size`/`max_size` bounds, as the OS would.
    pub fn size(mut self, w: f64, h: f64) -> Self {
        self.size = (w, h);
        self
    }

    /// Smallest inner size the user may resize the window to, logical px.
    /// The OS enforces it; the initial size is clamped up into it.
    pub fn min_size(mut self, w: f64, h: f64) -> Self {
        self.min_size = Some((w, h));
        self
    }

    /// Largest inner size the user may resize the window to, logical px.
    /// A bound below the matching `min_size` loses to it, as on the OS side.
    pub fn max_size(mut self, w: f64, h: f64) -> Self {
        self.max_size = Some((w, h));
        self
    }

    /// Loads `ext` under its own name as its namespace. The components it
    /// provides are placed as `ui.component("<name>/<component>", &props)`
    /// (ADR 0067). Panics when the name is
    /// already another extension's namespace; two of one name need
    /// [`Launcher::extension_as`].
    pub fn extension(self, ext: impl Extension + 'static) -> Self {
        let ns = ext.name().to_owned();
        self.extension_as(ns, ext)
    }

    /// Loads `ext` under `namespace`, so the same extension loaded twice is
    /// two namespaces with two sets of components and props. Panics on a
    /// namespace already taken, an empty one, or an extension whose
    /// component names contain `/`.
    pub fn extension_as(self, namespace: impl Into<String>, ext: impl Extension + 'static) -> Self {
        match self.try_extension_as(namespace, ext) {
            Ok(this) => this,
            Err(e) => panic!("kui: {e}"),
        }
    }

    /// [`Launcher::extension_as`] for a caller that reports the refusal
    /// rather than panicking, such as a plugin named from outside the
    /// program. The launcher is consumed either way.
    pub fn try_extension_as(
        mut self,
        namespace: impl Into<String>,
        ext: impl Extension + 'static,
    ) -> Result<Self, String> {
        self.extensions.push_as(namespace, Box::new(ext))?;
        Ok(self)
    }

    /// Takes an [`Extensions`] list already loaded, replacing any
    /// `extension` calls before it. For a host that built the list
    /// elsewhere, as the C binding does.
    pub fn with_extensions(mut self, extensions: Extensions) -> Self {
        self.extensions = extensions;
        self
    }

    /// [`Launcher::extension`] for each, in order.
    pub fn extensions(mut self, exts: Vec<Box<dyn Extension>>) -> Self {
        for ext in exts {
            if let Err(e) = self.extensions.push(ext) {
                panic!("kui: {e}");
            }
        }
        self
    }

    /// The shell for `app`, boxed: the one generic step between an app
    /// and the runner, kept to moving fields. Everything after it
    /// takes the box unsized, as a [`DynShell`].
    fn shell<A: App>(mut self, app: A) -> Box<Shell<A>> {
        let (diagnostics, session, core) = self.main_core();
        Box::new(Shell {
            title: self.title,
            icon: icon::AppIcon::new(self.icon, self.icon_resource).with_app_id(self.app_id),
            chrome: self.chrome,
            size: clamp_size(self.size, self.min_size, self.max_size),
            min_size: self.min_size,
            max_size: self.max_size,
            text_aa: self.text_aa,
            frame_latency: wanted_frame_latency(
                self.frame_latency,
                std::env::var("KUI_FRAME_LATENCY").ok().as_deref(),
            ),
            backdrop: self.backdrop,
            titlebar: self.titlebar,
            diagnostics,
            subpixel: false,
            extensions: self.extensions,
            session,
            main_core: Some(core),
            panes: Vec::new(),
            #[cfg(all(windows, feature = "dx11"))]
            dx11: None,
            gpu: None,
            reopened: None,
            reopen_owed: false,
            pretended_loss: false,
            locks: kui_core::KeyLocks::default(),
            script: kui_core::LayoutScript::default(),
            epoch: std::time::Instant::now(),
            system: system_env::query(),
            pinned_system: self.system,
            clipboard: arboard::Clipboard::new().ok(),
            #[cfg(target_os = "macos")]
            native_menu: macos_menu::MacMenu::new(),
            #[cfg(target_os = "macos")]
            menu_shown: false,
            #[cfg(target_os = "macos")]
            native_menu_bar: macos_menu::MacMenuBar::new(),
            #[cfg(target_os = "macos")]
            applied_menu_bar: None,
            audio: self.audio,
            audio_touch: std::time::Instant::now(),
            smoke_frames: Self::smoke_frames(),
            frames_drawn: 0,
            exit_requested: false,
            startup_error: None,
            torn_down: false,
            secure_input: secure_input::SecureInput::default(),
            pumped: false,
            opened: false,
            primary_down: None,
            armed: Vec::new(),
            swallowed_press: None,
            proxy: None,
            next_deadline: None,
            wake_at: None,
            saw_event: false,
            woke: false,
            deferred_events: self.deferred_events,
            owed: std::cell::Cell::new(false),
            app,
        })
    }

    /// A shell as the runner sees it, for the tests.
    #[cfg(test)]
    fn dyn_shell<A: App + 'static>(self, app: A) -> Box<DynShell<'static>> {
        self.shell(app)
    }

    /// Whether diagnostics are on, the session, and the main window's core
    /// with the launcher's setup applied — the part of `shell` that does
    /// not need the app's type.
    fn main_core(&mut self) -> (bool, Session, Core) {
        self.main_core_for(true)
    }

    /// [`Self::main_core`], `windowed` false for a runner with no window,
    /// which `KUI_DEVTOOLS` does not reach: a run's pictures are the app's.
    fn main_core_for(&mut self, windowed: bool) -> (bool, Session, Core) {
        // Before anything prints: a windows-subsystem app started from a
        // shell has no stdout until it takes its parent's, and the
        // diagnostics, the panics and `report_faults` are all worth
        // reading there (`mod windows_console`).
        #[cfg(target_os = "windows")]
        windows_console::attach_parent();
        // Diagnostics are a development aid: on in debug builds unless the
        // launcher says otherwise, so a shipped app pays and prints nothing.
        let diagnostics = self.diagnostics.unwrap_or(cfg!(debug_assertions));
        // A handed core brings its session; a made one gets a fresh one.
        let (session, mut core) = match self.core.take() {
            Some(core) => (core.session().clone(), core),
            None => {
                let session = system::new_session();
                let core = Core::new_in(&session);
                (session, core)
            }
        };
        if windowed && core.platform() == Platform::Other {
            let platform = Platform::current();
            session.set_platform(platform);
            core.set_platform(platform);
        }
        system::configure_spelling(&mut core);
        system::configure_assets(&session);
        core.set_diagnostics(diagnostics);
        // `KUI_DEVTOOLS=1` opens the panel for a program that never asked
        // (ADR 0024); read here, for a window, and never by a headless
        // core. What the launcher was told comes after, and wins.
        if windowed {
            core.devtools_from_setting(std::env::var("KUI_DEVTOOLS").ok().as_deref());
        }
        core.set_devtools_smoke_frames(
            std::env::var("KUI_SMOKE_FRAMES")
                .ok()
                .and_then(|value| value.parse().ok()),
        );
        // `KUI_PERF_TRACE=path` records the session to a file (ADR 0058).
        system::configure_recording(&mut core);
        // `KUI_PAINT_AUDIT=1` checks every frame's quads against the clip
        // their node is held by (ADR 0074): a test aid, a `paint-escape`
        // warning per node that drew outside it.
        if std::env::var_os("KUI_PAINT_AUDIT").is_some_and(|v| !v.is_empty() && v != "0") {
            core.set_paint_audit(true);
        }
        for f in std::mem::take(&mut self.setup_core) {
            f(&mut core);
        }
        // Over what the launcher was told, as `KUI_FRAME_LATENCY` is: it
        // is there to try another feel in an app that set its own.
        if let Some(feel) = wheel_feel_from_env() {
            core.set_wheel_feel(feel);
        }
        if let Some(feel) = edge_scroll_feel_from_env() {
            core.set_edge_scroll_feel(feel);
        }
        (diagnostics, session, core)
    }

    /// `KUI_SMOKE_FRAMES=n`, in a build that honours it.
    ///
    /// A development aid, gated the way `shell` gates the diagnostics: an app you
    /// ship should not close its own window because something in the
    /// environment it was launched from happened to set a variable, and
    /// the app's author never asked for that behaviour. Live in a dev
    /// build, which is where it is used by hand (`KUI_SMOKE_FRAMES=120
    /// cargo run --example fragment`), and in a release build that asks
    /// for it with `--features smoke` — which is what
    /// the smoke round passes under `--release`
    /// (examples/devtools/src/bin/smoke.rs), and
    /// the whole reason this is a feature rather than `debug_assertions`
    /// alone: the round is worth running against what actually ships.
    fn smoke_frames() -> Option<u32> {
        if !(cfg!(debug_assertions) || cfg!(feature = "smoke")) {
            return None;
        }
        std::env::var("KUI_SMOKE_FRAMES")
            .ok()
            .and_then(|s| s.parse().ok())
    }

    /// Opens the main window and runs the event loop until the main window
    /// closes. Returns `Ok` then, or the error when the window or its
    /// renderer could not be made. One event loop per process: a process
    /// that has used [`Launcher::open`] opens again rather than calling
    /// `run`.
    pub fn run<A: App>(self, app: A) -> Result<(), Box<dyn std::error::Error>> {
        let event_loop = run_loop(self.core.is_none())?;
        event_loop.set_control_flow(ControlFlow::Wait);
        #[cfg(windows)]
        let options = kui_wgpu::GpuOptions::transparent(self.backdrop.is_translucent());
        #[cfg(all(windows, feature = "dx11"))]
        let native = dx11::enabled();
        let attach = || {
            let mut shell: Box<DynShell<'_>> = self.shell(app);
            shell.attach(&event_loop);
            shell
        };
        // Device discovery can take hundreds of milliseconds.
        // Overlap it with font discovery and app setup. The window and
        // swapchain still belong to the event thread.
        #[cfg(windows)]
        let shell = std::thread::scope(|scope| {
            #[cfg(feature = "dx11")]
            if native {
                let worker = std::thread::Builder::new()
                    .name("kui-dx11".into())
                    .spawn_scoped(scope, kui_dx11::Renderer::new)
                    .ok();
                let mut shell = attach();
                shell.dx11 = worker
                    .and_then(|w| {
                        w.join()
                            .expect("kui-dx11 panicked")
                            .map_err(|e| eprintln!("kui: D3D11 unavailable, using wgpu: {e}"))
                            .ok()
                    })
                    .map(|r| dx11::Native::new(r, shell.frame_latency));
                return shell;
            }
            let worker = std::thread::Builder::new()
                .name("kui-device".into())
                .spawn_scoped(scope, move || {
                    // SAFETY: only the shell draws on this GPU, as in open_renderer.
                    unsafe { kui_wgpu::Renderer::prepare_native_gpu(options) }
                })
                .ok();
            let mut shell = attach();
            shell.gpu = worker.and_then(|w| w.join().expect("kui-device panicked"));
            shell
        });
        #[cfg(not(windows))]
        let shell = attach();
        run_shell(event_loop, shell)
    }

    /// Opens the window but keeps the event loop in the caller's hands: the
    /// returned [`PumpRunner`] processes OS events only when
    /// [`PumpRunner::pump`] is called, so a foreign loop (libuv, a game
    /// loop, a test harness) can interleave with winit on the main thread.
    /// winit allows one event loop per process, but any number of runners
    /// in turn: a runner whose main window has closed parks the loop, and
    /// the next `open` on the thread takes it back.
    pub fn open<A: App>(self, app: A) -> Result<PumpRunner<A>, Box<dyn std::error::Error>> {
        let event_loop = take_event_loop(self.core.is_none())?;
        let mut shell = self.shell(app);
        let state = PumpState::open(event_loop, &mut *shell);
        let mut runner = PumpRunner {
            state,
            shell: std::mem::ManuallyDrop::new(shell),
        };
        if !runner.state.alive {
            runner.retire();
        }
        // Retired above, so the loop is parked and the next `open` can
        // try again (backlog RG47).
        if let Some(why) = runner.shell.startup_error.take() {
            return Err(why.into());
        }
        Ok(runner)
    }
}

/// The event loop `run` owns. Not a parked loop: a pumped runner leaves
/// winit's loop *running* (it never exits it — see `PARKED_LOOP`), and
/// `run_app` on a running loop is a `debug_assert` in winit's macOS path.
/// `run` is the one-shot runner; a process that has pumped opens again.
fn run_loop(
    needs_fonts: bool,
) -> Result<EventLoop<access_bridge::UserEvent>, Box<dyn std::error::Error>> {
    if PARKED_LOOP.with(|p| p.borrow().is_some()) {
        return Err(
            "kui: `run` cannot follow a pumped runner in this process — a loop \
                    a `PumpRunner` parked is still running; open another `PumpRunner`"
                .into(),
        );
    }
    Ok(new_event_loop(needs_fonts)?)
}

/// On macOS, winit's first NSApplication setup takes longer than scanning
/// the installed fonts. Start the process-wide catalog while AppKit works
/// on the main thread. A caller supplying its own core may use a completely
/// different font set, and a parked loop skips this path altogether.
fn new_event_loop(
    _needs_fonts: bool,
) -> Result<EventLoop<access_bridge::UserEvent>, winit::error::EventLoopError> {
    let build = || EventLoop::<access_bridge::UserEvent>::with_user_event().build();
    #[cfg(target_os = "macos")]
    if _needs_fonts {
        return std::thread::scope(|scope| {
            // If spawning fails, new_session still prepares the catalog
            // synchronously. The scope joins even when loop creation fails.
            let _ = std::thread::Builder::new()
                .name("kui-font-catalog".into())
                .spawn_scoped(scope, system::warm_font_catalog);
            build()
        });
    }
    build()
}

/// `Launcher::run` past the one generic step: compiled here, once.
fn run_shell(
    event_loop: EventLoop<access_bridge::UserEvent>,
    mut shell: Box<DynShell<'_>>,
) -> Result<(), Box<dyn std::error::Error>> {
    event_loop.run_app(&mut Handler(&mut shell))?;
    match shell.startup_error.take() {
        Some(why) => Err(why.into()),
        None => Ok(()),
    }
}

impl DynShell<'_> {
    /// The main window, or its renderer, could not be made: `why` becomes
    /// the error `run` or `open` returns, and the runner ends. `run`'s
    /// loop is asked to exit; a pumped one is not — it is parked for the
    /// next runner, as when a window closes.
    fn fail_open(&mut self, event_loop: &ActiveEventLoop, why: String) {
        self.startup_error = Some(why);
        self.exit_requested = true;
        if !self.pumped {
            event_loop.exit();
        }
    }

    /// Whether this turn of `about_to_wait` should report the window in use
    /// (a deadline of now), marking `woke` for the pump runner to count.
    /// A turn whose batch saw an event does. So does a later turn of the
    /// same pump: built against the macOS 27 SDK, AppKit draws the redraw
    /// an event asked for inside the pump that saw it, a display frame
    /// later, and the loop waits again after it. That turn's batch is
    /// empty, but `woke` — not yet taken by the runner — still says the
    /// pump saw one; answering "nothing due" there told a driver after
    /// every scroll event that the window was idle, and it backed off to
    /// its idle gap, ~25 frames a second (backlog RG169). A loop that owns
    /// itself never has `woke` taken, so only a pumped one keeps it.
    fn take_woken(&mut self) -> bool {
        let woken = std::mem::take(&mut self.saw_event) || (self.pumped && self.woke);
        self.woke |= woken;
        woken
    }

    /// What a shell takes from the loop it runs on before the first
    /// event: the proxy, the app's waker, and the wakers of the platform
    /// paths no winit event carries.
    fn attach(&mut self, event_loop: &EventLoop<access_bridge::UserEvent>) {
        self.proxy = Some(event_loop.create_proxy());
        self.app.setup(Waker::of(event_loop.create_proxy()));
        // A menu-bar item chosen by its ⌘-shortcut is the whole of the
        // event as far as winit is concerned — AppKit consumed the key —
        // so the bar rings the loop itself.
        #[cfg(target_os = "macos")]
        if let Some(bar) = &self.native_menu_bar {
            bar.set_waker(Waker::of(event_loop.create_proxy()));
        }
        // And so does an insert the platform makes from the palette or
        // dictation: no winit event carries it.
        #[cfg(target_os = "macos")]
        macos_text_input::set_waker(Waker::of(event_loop.create_proxy()));
        // And a file drag's position (ADR 0031), which winit's do not.
        #[cfg(target_os = "macos")]
        macos_drop::set_waker(Waker::of(event_loop.create_proxy()));
        // And the documents the OS asks the app to open (backlog F124),
        // which winit's application delegate does not answer: installed
        // here, before `run_app` launches the app, since the launch-time
        // ones come inside `finishLaunching`.
        #[cfg(target_os = "macos")]
        {
            macos_open::set_waker(Waker::of(event_loop.create_proxy()));
            macos_open::install();
        }
        // And the installed fonts changing, which winit has no event for.
        system_fonts::watch(event_loop.create_proxy());
    }
}

thread_local! {
    /// The process's one event loop, parked between runners. winit refuses
    /// to build a second (`EventLoopError::RecreationAttempt`, a static
    /// flag it never clears), so a host that opens a window, closes it
    /// and opens another — a smoke test running two configurations in
    /// sequence, an app whose second launch is in-process — needs the
    /// first runner to hand the loop back rather than drop it. The pump
    /// path never calls winit's `exit()` for the same reason: an exited
    /// loop answers every later pump with `Exit` and nothing public clears
    /// that; the runner ends itself on `exit_requested` instead, and the
    /// loop stays live for the next shell.
    static PARKED_LOOP: std::cell::RefCell<Option<EventLoop<access_bridge::UserEvent>>> =
        const { std::cell::RefCell::new(None) };
}

/// The parked loop if an earlier runner left one, else a new one — which
/// winit allows once per process. For `open` only: `run` builds its own
/// (above), since a parked loop is a running one.
fn take_event_loop(
    needs_fonts: bool,
) -> Result<EventLoop<access_bridge::UserEvent>, winit::error::EventLoopError> {
    if let Some(parked) = PARKED_LOOP.with(|p| p.borrow_mut().take()) {
        return Ok(parked);
    }
    new_event_loop(needs_fonts)
}

/// Whether this input is one whose own visible effect is finished, so the
/// app's answer to it belongs in the same frame.
///
/// A press or a release changes what the core itself paints — the button
/// goes down, the button comes up — and that change reads as the whole of
/// what happened, so a frame showing the button let go with the count
/// unchanged is a frame that lies. A keystroke, an IME commit and an
/// assistive-technology action are discrete the same way.
///
/// A pointer moving, a wheel turning and a preedit being revised are not:
/// they arrive as a stream, every frame during one is superseded by the
/// next, and an app's content trailing the pointer by a frame is what
/// every toolkit does. Waiting on those would halve the frame rate of a
/// drag for nothing — measured at 18 frames against 36 in a 578 ms drag —
/// so they never wait.
/// Puts a copy on the system clipboard, with the formatting beside the
/// words where there is any.
///
/// Both flavours or neither: `set_html` writes the HTML *and* the plain
/// text it is given as an alternative, so an app that understands one
/// takes it and everything else takes the words. A clipboard holding only
/// HTML pastes markup into every plain-text field on the machine, which is
/// the failure mode this shape exists to avoid.
fn set_clipboard(clipboard: Option<&mut arboard::Clipboard>, text: String, html: Option<String>) {
    let Some(cb) = clipboard else { return };
    match html {
        Some(html) => {
            let _ = cb.set_html(html, Some(text));
        }
        None => {
            let _ = cb.set_text(text);
        }
    }
}

/// Puts a picture on the system clipboard (`Core::set_clipboard_image`,
/// `capture_to_clipboard`): arboard writes it as the platform's image
/// type — a PNG and TIFF on the macOS pasteboard, a DIB on Windows, a
/// `image/png` offer on Linux — which every app that pastes images reads.
fn set_clipboard_image(
    clipboard: Option<&mut arboard::Clipboard>,
    width: u32,
    height: u32,
    rgba: &[u8],
) {
    let Some(cb) = clipboard else { return };
    let image = arboard::ImageData {
        width: width as usize,
        height: height as usize,
        bytes: std::borrow::Cow::Borrowed(rgba),
    };
    if let Err(e) = cb.set_image(image) {
        eprintln!("kui: putting a {width}x{height} picture on the clipboard: {e}");
    }
}

/// Puts files on the system clipboard (`Core::set_clipboard_files`), as a
/// file manager's Copy does: arboard writes them as `CF_HDROP` on Windows
/// (which Explorer pastes as a copy), file URLs on the macOS pasteboard,
/// and a `text/uri-list` offer on Linux, X11 and Wayland alike — what
/// Dolphin, Thunar and a mail client take. Each path made absolute first,
/// its separators the platform's (backlog F247).
fn set_clipboard_files(clipboard: Option<&mut arboard::Clipboard>, paths: &[String]) {
    let Some(cb) = clipboard else { return };
    let paths: Vec<std::path::PathBuf> = paths
        .iter()
        .map(|p| {
            let p = std::path::Path::new(p);
            std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
        })
        .collect();
    if let Err(e) = cb.set().file_list(&paths) {
        eprintln!("kui: putting {} file(s) on the clipboard: {e}", paths.len());
    }
}

fn input_completes(ev: &InputEvent) -> bool {
    match ev {
        InputEvent::MouseDown { .. }
        | InputEvent::MouseUp { .. }
        // A force click is one moment and one answer, like a press.
        | InputEvent::ForceClick(_)
        | InputEvent::Key(..)
        | InputEvent::KeyDown(_)
        | InputEvent::KeyUp(_)
        | InputEvent::Text(_)
        | InputEvent::Commit(_)
        | InputEvent::Paste { .. }
        | InputEvent::Access(_)
        // A drop is a release; a cancel ends the drag the same way.
        | InputEvent::DropFiles { .. }
        | InputEvent::DragCancel
        // A dialog's answer is one moment, as a paste is, and so are the
        // documents the OS hands over.
        | InputEvent::Files(_)
        | InputEvent::Open(_) => true,
        InputEvent::CursorMoved(_)
        | InputEvent::CursorLeft
        | InputEvent::Scroll(_)
        | InputEvent::ScrollGesture { .. }
        | InputEvent::Wheel { .. }
        | InputEvent::Pinch { .. }
        | InputEvent::Preedit(..)
        | InputEvent::Modifiers(_)
        // Files moving over the window is the pointer moving.
        | InputEvent::DragFiles { .. } => false,
    }
}

/// Whether a redraw waits for the host's answer instead of painting now.
///
/// Two conditions, and the second is the one that makes this safe. `owed`
/// says an input reached an app that answers later, so what would be
/// painted predates that input ([`Launcher::deferred_events`]).
/// `deferred_last` says this window's previous redraw already waited — and
/// a frame never waits twice running.
///
/// That bound is not a nicety. Waiting until the host says otherwise is
/// the obvious rule and it starves the window: winit hands a pump its
/// input before that pump's redraw, so under a stream of input that
/// reaches the app — a drag, an auto-repeating key — each pump re-arms the
/// wait before the frame the host just asked for is delivered, and the
/// window paints **nothing** until the stream ends (measured: one frame in
/// a 578 ms drag). The same unbounded rule freezes a window for a whole
/// title-bar drag, since a platform's modal move loop never returns to the
/// host that would end the wait. Never twice running costs at worst half
/// the frame rate under continuous input, and bounds every one of those to
/// a single frame.
fn frame_waits_for_host(owed: bool, deferred_last: bool) -> bool {
    owed && !deferred_last
}

fn pump_once(
    event_loop: &mut EventLoop<access_bridge::UserEvent>,
    shell: &mut DynShell<'_>,
) -> bool {
    use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
    match event_loop.pump_app_events(Some(std::time::Duration::ZERO), &mut Handler(shell)) {
        PumpStatus::Continue => !shell.exit_requested,
        PumpStatus::Exit(_) => false,
    }
}

/// A windowed runner driven from outside, from [`Launcher::open`]: the
/// same runner as [`Launcher::run`] (input mapping, IME, clipboard, chrome,
/// caret blink), but the host calls [`pump`](Self::pump) or
/// [`pump_until`](Self::pump_until) on its own cadence instead of parking
/// in the event loop.
///
/// Ask [`next_deadline`](Self::next_deadline) after each pump for how long
/// to sleep, and [`request_redraw`](Self::request_redraw) after changing
/// what `view` will produce. The runner ends when the main window closes;
/// dropping it earlier closes the windows and parks the loop for the next
/// `open`.
pub struct PumpRunner<A: App> {
    state: PumpState,
    /// Dropped by hand, unsized (`drop_shell`): as a plain field its drop
    /// glue — every window, core and store the shell owns — was generated
    /// in the app's crate.
    shell: std::mem::ManuallyDrop<Box<Shell<A>>>,
}

/// What a [`PumpRunner`] keeps beside its shell, and does to it, without
/// its app's type.
struct PumpState {
    /// `None` once the runner has retired: the loop is parked for the next
    /// runner on this thread (see `PARKED_LOOP`).
    event_loop: Option<EventLoop<access_bridge::UserEvent>>,
    alive: bool,
    /// Every turn this runner has taken — [`pump`](PumpRunner::pump) and
    /// [`pump_until`](PumpRunner::pump_until) alike, the first one that
    /// opened the window included. What a driver's backoff is measured in
    ///: the runner knows how often it pumped where the app
    /// could only read a process monitor.
    pumps: u64,
    /// The turns among `pumps` whose batch carried an OS event or a wake
    ///: what `saw_event` marks, counted once per turn.
    woken_pumps: u64,
}

impl PumpState {
    fn open(
        mut event_loop: EventLoop<access_bridge::UserEvent>,
        shell: &mut DynShell<'_>,
    ) -> PumpState {
        event_loop.set_control_flow(ControlFlow::Wait);
        shell.pumped = true;
        #[cfg(all(windows, feature = "dx11"))]
        if dx11::enabled() {
            shell.dx11 = kui_dx11::Renderer::new()
                .ok()
                .map(|r| dx11::Native::new(r, shell.frame_latency));
        }
        shell.attach(&event_loop);
        // A pump leaves AppKit's run loop between slices, which its
        // first-click resize on macOS 26 cannot take (backlog RG168).
        #[cfg(target_os = "macos")]
        if let Some(mtm) = objc2::MainThreadMarker::new() {
            macos_first_click::install(mtm);
        }
        // First pump delivers `resumed`, creating the window + renderer —
        // or, on a loop taken back from an earlier runner, `about_to_wait`
        // does, since winit's init events came and went with the first.
        let alive = pump_once(&mut event_loop, shell);
        let mut state = PumpState {
            event_loop: Some(event_loop),
            alive,
            pumps: 1,
            woken_pumps: 0,
        };
        state.tally(shell);
        state
    }

    /// Counts the turn that just ran as woken if its batch saw an event.
    /// The flag is taken, so the quiet turns after it are not counted too.
    fn tally(&mut self, shell: &mut DynShell<'_>) {
        if std::mem::take(&mut shell.woke) {
            self.woken_pumps += 1;
        }
    }

    fn pump(&mut self, shell: &mut DynShell<'_>) -> bool {
        let Some(event_loop) = &mut self.event_loop else {
            return false;
        };
        self.pumps += 1;
        self.alive = pump_once(event_loop, shell);
        self.tally(shell);
        if !self.alive {
            self.retire(shell);
        }
        self.alive
    }

    /// The end of this runner: every window closed (dropping the panes
    /// is what closes them — the pump path never asks winit to exit) and
    /// the loop handed back for the next `Launcher::open` on the thread.
    fn retire(&mut self, shell: &mut DynShell<'_>) {
        self.alive = false;
        shell.teardown_once();
        // The main core outlives its window, as it predated it: a host
        // still reads events, warnings and the tree off a runner that
        // has ended (`core_mut`), and the Node driver does so for the
        // pump that returned false.
        #[cfg(all(windows, feature = "dx11"))]
        {
            shell.dx11 = None;
        }
        let mut panes = std::mem::take(&mut shell.panes);
        // The facts the platform's text input reads are keyed by the
        // view's address, which the next window's view may get.
        #[cfg(target_os = "macos")]
        for pane in &panes {
            macos_text_input::detach(&pane.window);
            macos_drop::detach(&pane.window);
        }
        if !panes.is_empty() {
            shell.main_core = Some(panes.remove(0).core);
        }
        if let Some(event_loop) = self.event_loop.take() {
            PARKED_LOOP.with(|p| *p.borrow_mut() = Some(event_loop));
        }
    }

    fn pump_until(&mut self, shell: &mut DynShell<'_>, deadline: std::time::Instant) -> bool {
        use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
        let Some(event_loop) = &mut self.event_loop else {
            return false;
        };
        let timeout = deadline.saturating_duration_since(std::time::Instant::now());
        self.pumps += 1;
        self.alive = match event_loop.pump_app_events(Some(timeout), &mut Handler(shell)) {
            PumpStatus::Continue => !shell.exit_requested,
            PumpStatus::Exit(_) => false,
        };
        self.tally(shell);
        if !self.alive {
            self.retire(shell);
        }
        self.alive
    }

    fn waker(&self, shell: &DynShell<'_>) -> Waker {
        match &self.event_loop {
            Some(event_loop) => Waker::of(event_loop.create_proxy()),
            // Retired: the proxy the shell kept still names the loop.
            None => Waker::of(shell.proxy.clone().expect("a pump runner keeps its proxy")),
        }
    }
}

impl DynShell<'_> {
    fn core_mut_of(&mut self, id: WindowId) -> Option<&mut Core> {
        if id == WindowId::MAIN {
            return Some(self.core_mut());
        }
        self.panes
            .iter_mut()
            .find(|p| p.id == id)
            .map(|p| &mut p.core)
    }

    fn window_id(&mut self, name: &str) -> Option<WindowId> {
        self.core_mut()
            .windows()
            .into_iter()
            .find(|(_, n)| &**n == name)
            .map(|(id, _)| id)
    }

    fn request_redraw(&self) {
        self.owed.set(false);
        for p in &self.panes {
            // A foreign host can answer a timer between pumps. Its new
            // view belongs to the paced hidden frame already scheduled.
            if p.unseen.pending() && !p.can_draw() {
                p.cause.note(FrameCause::HOST);
            } else {
                p.redraw_for(FrameCause::HOST);
            }
        }
    }
}

impl<A: App> Drop for PumpRunner<A> {
    /// A runner dropped while alive — a host that let go of it without
    /// pumping to the end — parks the loop too, so the next `open` on the
    /// thread is not refused for its sake.
    fn drop(&mut self) {
        // `retire` reaches `App::teardown` too, so a runner a panic unwinds
        // through hears the window go (backlog RG1); a second panic out of
        // that `teardown` is an abort, as any panic in a drop is.
        self.retire();
        // SAFETY: taken once, here, and the field is not read again.
        let shell: Box<Shell<A>> = unsafe { std::mem::ManuallyDrop::take(&mut self.shell) };
        drop_shell(shell);
    }
}

/// Drops a shell unsized, so its drop glue is kui's (see `PumpRunner`).
fn drop_shell(shell: Box<DynShell<'_>>) {
    drop(shell);
}

impl<A: App> PumpRunner<A> {
    fn shell(&self) -> &DynShell<'_> {
        &**self.shell
    }

    fn shell_mut(&mut self) -> &mut DynShell<'_> {
        &mut **self.shell
    }

    fn retire(&mut self) {
        self.state.retire(&mut **self.shell);
    }

    /// Processes all pending OS events without blocking. Returns false once
    /// the main window has closed — and from that pump on the windows are
    /// gone and the loop is parked for the next runner; further pumps are
    /// no-ops.
    pub fn pump(&mut self) -> bool {
        self.state.pump(&mut **self.shell)
    }

    /// How many turns this runner has taken, the one that opened the
    /// window included: every `pump` and `pump_until` that ran, not the
    /// no-ops after it retired. Monotonic, so two readings a second apart
    /// give the pump rate over that second. How many of them something
    /// outside the app caused is [`woken_pumps`](Self::woken_pumps).
    pub fn pumps(&self) -> u64 {
        self.state.pumps
    }

    /// How many of those [`pumps`](Self::pumps) found an OS event or a
    /// wake in their batch: any window event but a redraw (a key, the
    /// pointer crossing the window, a focus change, a resize, the window
    /// moved or occluded), or anything that came through the loop's proxy
    /// (a [`Waker::wake`], assistive technology asking, a file dialog's
    /// answer). Monotonic, and never more than `pumps`.
    ///
    /// Unmoved over a second, the desktop left the window alone and
    /// whatever it drew was the app's own doing; moved, the desktop or a
    /// person reached in, so an idle-window measurement should restart
    /// rather than fail.
    pub fn woken_pumps(&self) -> u64 {
        self.state.woken_pumps
    }

    /// [`pump`](Self::pump), but parked until an OS event, a
    /// [`Waker::wake`] or `deadline`, whichever comes first, so a host that
    /// owns the loop blocks on all three instead of polling on a timer.
    /// Returns false once the main window has closed.
    pub fn pump_until(&mut self, deadline: std::time::Instant) -> bool {
        self.state.pump_until(&mut **self.shell, deadline)
    }

    /// When the runner next needs pumping, including deadlines the host
    /// changed after the last pump. A caret blink, a tick, a transition's
    /// next frame, the audio poll or a first-frame retry may bring it
    /// forward. `None` when nothing it knows about is
    /// due. Ask after each pump and sleep until the answer rather than
    /// pumping on a fixed interval.
    ///
    /// It does not say whether an OS event is waiting, since nothing short
    /// of pumping can, so a driver still needs a ceiling of its own; this
    /// only ever says to come back sooner.
    pub fn next_deadline(&self) -> Option<std::time::Instant> {
        self.shell
            .next_deadline
            .into_iter()
            .chain(
                self.shell
                    .panes
                    .iter()
                    // An unseen frame already has a paced wake. Reusing
                    // its expired timer here would spin the foreign loop.
                    .filter(|p| !p.unseen.pending())
                    .filter_map(|p| pane_deadline(self.shell.epoch, &p.core)),
            )
            .min()
    }

    /// Refresh the frame clock before handling a host-side callback
    /// between pumps, for instance to schedule a relative timer after idle.
    pub fn stamp_clock(&mut self) {
        self.shell_mut().stamp_clock();
    }

    /// A [`Waker`] for this loop, to clone into the threads the host's
    /// data arrives on.
    pub fn waker(&self) -> Waker {
        self.state.waker(&**self.shell)
    }

    /// The registry shared by every window. Hosts can count and update
    /// slot contributions between pumps. Request a redraw after an update.
    pub fn extensions_mut(&mut self) -> &mut Extensions {
        &mut self.shell.extensions
    }

    /// The app, for a host that reads or changes its state between pumps.
    pub fn app_mut(&mut self) -> &mut A {
        &mut self.shell.app
    }

    /// Delivers `events` the way this runner's own loop does: an
    /// extension's event to the extension, and the rest, with whatever the
    /// extension replied, to `to_app`. Use it for events the loop never
    /// saw, such as those a host produced by driving the core directly
    /// (`core_mut().press`, an access action, a drained
    /// `take_pending_events`); pushing those straight at the app would
    /// hand it an extension's clicks and leave the extension deaf to them.
    ///
    /// `to_app` is lent the core of the window each event came from, as
    /// [`App::on_event_with`] is.
    pub fn route_events(
        &mut self,
        events: impl IntoIterator<Item = UiEvent>,
        mut to_app: impl FnMut(&mut A, UiEvent, &mut Core),
    ) {
        self.shell_mut().stamp_clock();
        let Shell {
            extensions,
            app,
            panes,
            main_core,
            ..
        } = &mut **self.shell;
        extensions.route(events, |ev| {
            if let Some(core) = window_core(panes, main_core, ev.window) {
                to_app(app, ev, core);
            }
        });
    }

    /// The main window's core. Every window of the app shares its session,
    /// so resources registered through it draw in all of them, and
    /// `Core::windows` on it lists them.
    pub fn core_mut(&mut self) -> &mut Core {
        self.shell_mut().core_mut()
    }

    /// The core of the window `id` names, if that window is open; the main
    /// window's for `WindowId::MAIN`. Everything that is one window's
    /// rather than the session's (its focus, its editors' text, its scroll
    /// offsets, its tokens) is answered by this core and no other.
    pub fn core_mut_of(&mut self, id: WindowId) -> Option<&mut Core> {
        self.shell_mut().core_mut_of(id)
    }

    /// The id of the open window named `name` (`"main"` for the launcher's),
    /// or `None` while no window of that name is open — before its first
    /// frame's diff, or after the user closed it.
    pub fn window_id(&mut self, name: &str) -> Option<WindowId> {
        self.shell_mut().window_id(name)
    }

    /// The main window's inner size (logical px) and its scale factor.
    /// Unlike `core_mut().viewport()` this is known before the first frame,
    /// so a host can size its model at setup. `core_mut().host_area(size)`
    /// is what the next frame lays out against: the window less the
    /// devtools' dock while the panel is docked, the window otherwise.
    pub fn window_size(&self) -> (Size, f32) {
        self.shell().window_size()
    }

    /// Schedules a redraw of every window; call it after changing what
    /// `view` will produce. Under [`Launcher::deferred_events`] it also
    /// ends a frame's wait: the host is saying its view is current, so the
    /// waiting frame is painted with the answer in it.
    pub fn request_redraw(&self) {
        self.shell().request_redraw();
    }

    /// Asks the app to close; the next `pump` observes it and returns false.
    pub fn request_exit(&mut self) {
        self.shell.exit_requested = true;
    }

    /// Hands the core's queued audio commands to the device now rather than
    /// at the next pump, for a host that calls `Core::play` between pumps
    /// and wants the sound to start at once.
    pub fn flush_audio(&mut self) {
        self.shell_mut().apply_audio();
    }
}

/// `app(title).extensions(extensions).run(application)` in one call.
pub fn run<A: App>(
    title: &str,
    application: A,
    extensions: Vec<Box<dyn Extension>>,
) -> Result<(), Box<dyn std::error::Error>> {
    app(title).extensions(extensions).run(application)
}

/// Clamps a requested inner size into `min`/`max` (logical px), the way the
/// OS clamps a resize once the window exists — so a host reading
/// `PumpRunner::window_size` before the first frame sees the real size.
/// `min` wins where the two bounds cross, matching the platforms.
fn clamp_size(size: (f64, f64), min: Option<(f64, f64)>, max: Option<(f64, f64)>) -> (f64, f64) {
    let (mut w, mut h) = size;
    if let Some((mw, mh)) = max {
        w = w.min(mw);
        h = h.min(mh);
    }
    if let Some((mw, mh)) = min {
        w = w.max(mw);
        h = h.max(mh);
    }
    (w, h)
}

/// Width of the invisible resize band synthesized on undecorated windows.
const RESIZE_BAND: f32 = 6.0;
/// A second titlebar press within this window toggles maximize.
#[cfg(not(target_os = "macos"))]
const DOUBLE_CLICK_MS: u128 = 350;
/// Presses within this window (and `MULTI_CLICK_SLOP` px) count up the
/// multi-click sent with `InputEvent::MouseDown` (double = word select).
const MULTI_CLICK_MS: u128 = 400;
const MULTI_CLICK_SLOP: f32 = 4.0;
/// Caret blink half-period while an edit widget is focused.
const BLINK_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);
/// How often the loop wakes to notice a playing sound finishing.
const AUDIO_POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// How long the output device is held open after the last input or sound.
/// An open device is a real-time thread the OS runs ~94 times a second
/// whether or not anything is playing, which is the entire idle CPU cost of
/// an app that owns a sound — the counter example sat at 0.3% doing nothing.
/// Held rather than closed at once because the point of opening early is
/// that a click finds it open (the ~90 ms open used to stall the counter's
/// first click), and any input at all re-warms it: the pointer moving
/// towards a button is minutes of warning before the button is pressed.
const AUDIO_IDLE_CLOSE: std::time::Duration = std::time::Duration::from_secs(5);
/// How long after one try at opening a new device (`Shell::reopen_device`)
/// the next may be made. A device that will not open — a driver still
/// being installed, an adapter gone — is tried once a second, and the
/// loop sleeps until then rather than asking for frames that could only
/// ask again.
const REOPEN_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);
/// Frames in a row a surface may refuse for being configured wrong, each
/// answered by configuring it again, before it is given up with its device.
const SURFACE_TRIES: u8 = 3;

/// When a new device asked for at `now` may be opened: at once if none
/// has been tried, else `REOPEN_INTERVAL` after the last try and never
/// sooner. A time not after `now` means now; a later one is the wake the
/// loop sleeps until (`about_to_wait`), since nothing else is bound to ask
/// — an idle app's windows draw nothing on their own, and an animating
/// one's frames, with no surface to present to, are not paced by vsync
/// and would spin the loop until the second was up.
fn reopen_due(last_try: Option<std::time::Instant>, now: std::time::Instant) -> std::time::Instant {
    last_try.map_or(now, |t| (t + REOPEN_INTERVAL).max(now))
}

/// What a frame does with a surface refused for being configured wrong.
#[derive(Debug, PartialEq, Eq)]
enum Refused {
    /// Configure it to the window's size and draw again at once.
    Retry,
    /// Give it up with its device (`Shell::reopen_device`); `say` on the
    /// first frame past the tries, not on each one refused after it while
    /// the reopen waits out its second.
    GiveUp { say: bool },
}

/// Counts one more refusal in `tries` — saturating, since while a reopen
/// is owed every frame input asks for is refused again and counted, and
/// a `u8` that wrapped would start the retries over (or, in a debug
/// build, panic) — and says what the frame does with it: the first
/// `SURFACE_TRIES` are retried, the rest give the surface up.
fn surface_refused(tries: &mut u8) -> Refused {
    *tries = tries.saturating_add(1);
    if *tries <= SURFACE_TRIES {
        Refused::Retry
    } else {
        Refused::GiveUp {
            say: *tries == SURFACE_TRIES + 1,
        }
    }
}

/// Whether text is drawn with LCD subpixel masks: what was asked for
/// (`KUI_TEXT_AA` over the launcher's `text_aa`, `wanted_text_aa`), and
/// for `Auto` or `Subpixel` only where the device blends per channel —
/// a mask the blend cannot split draws coloured fringes. Decided with each
/// device, the first and every one opened after a loss, since a reopen can
/// land on another adapter.
fn subpixel_on(wanted: TextAa, dual_source: bool) -> bool {
    match wanted {
        TextAa::Grayscale => false,
        TextAa::Subpixel | TextAa::Auto => dual_source,
    }
}

/// The antialiasing `Auto` means for an app that asked for a backdrop
/// (backlog F126): grayscale, since an LCD mask is a blend against the
/// pixels under it and the window cannot see what the OS composites
/// behind a translucent one — subpixel text over a sidebar's material
/// draws colour fringes the size of a stem. One decision for every
/// window of the app, made before any knows what it got. A `Subpixel`
/// the app or `KUI_TEXT_AA` named is kept.
fn aa_under(wanted: TextAa, backdrop: Backdrop) -> TextAa {
    match wanted {
        TextAa::Auto if backdrop.is_translucent() => TextAa::Grayscale,
        other => other,
    }
}

/// The frame latency asked for: `KUI_FRAME_LATENCY` if it is a positive
/// number, for comparing without a rebuild, else the launcher's.
fn wanted_frame_latency(launcher: Option<u32>, env: Option<&str>) -> Option<u32> {
    env.and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|n| *n >= 1)
        .or(launcher)
}

/// The wheel feel `KUI_WHEEL` asks for, for comparing without a rebuild:
/// a preset's name (`brisk`), or `line_px,response,kick` with any
/// trailing number left at the standard feel's (`56` or `56,0.25`).
/// `None` when it is unset or reads as neither.
fn wheel_feel_from_env() -> Option<kui_core::WheelFeel> {
    parse_wheel_feel(&std::env::var("KUI_WHEEL").ok()?)
}

fn parse_wheel_feel(s: &str) -> Option<kui_core::WheelFeel> {
    use kui_core::WheelFeel;
    if let Some(feel) = WheelFeel::preset(s) {
        return Some(feel);
    }
    let nums = s
        .split(',')
        .map(|n| n.trim().parse::<f32>().ok())
        .collect::<Option<Vec<_>>>()?;
    let s = WheelFeel::STANDARD;
    match nums[..] {
        [l] => Some(WheelFeel { line_px: l, ..s }),
        [l, r] => Some(WheelFeel {
            line_px: l,
            response: r,
            ..s
        }),
        [l, r, k] => Some(WheelFeel {
            line_px: l,
            response: r,
            kick: k,
        }),
        _ => None,
    }
}

/// The edge scroll feel `KUI_EDGE_SCROLL` asks for, for comparing
/// without a rebuild: a preset's name (`brisk`), or up to seven numbers
/// in `EdgeScrollFeel`'s order — `zone_px,speed_px_s,curve,ramp_secs,
/// ramp_max,cap_px_s,pull_back_px` — any left out at the standard feel's
/// (`72` or `72,600`). `None` when it is unset or reads as neither.
fn edge_scroll_feel_from_env() -> Option<kui_core::EdgeScrollFeel> {
    parse_edge_scroll_feel(&std::env::var("KUI_EDGE_SCROLL").ok()?)
}

fn parse_edge_scroll_feel(s: &str) -> Option<kui_core::EdgeScrollFeel> {
    use kui_core::EdgeScrollFeel;
    if let Some(feel) = EdgeScrollFeel::preset(s) {
        return Some(feel);
    }
    let nums = s
        .split(',')
        .map(|n| n.trim().parse::<f32>().ok())
        .collect::<Option<Vec<_>>>()?;
    if nums.len() > 7 {
        return None;
    }
    let mut f = EdgeScrollFeel::STANDARD;
    let fields = [
        &mut f.zone_px,
        &mut f.speed_px_s,
        &mut f.curve,
        &mut f.ramp_secs,
        &mut f.ramp_max,
        &mut f.cap_px_s,
        &mut f.pull_back_px,
    ];
    for (field, n) in fields.into_iter().zip(nums) {
        *field = n;
    }
    Some(f)
}

/// The text antialiasing asked for: `KUI_TEXT_AA` if set, for quick A/B
/// comparisons, else what the launcher was told.
fn wanted_text_aa(launcher: TextAa) -> TextAa {
    match std::env::var("KUI_TEXT_AA").ok().as_deref() {
        Some("gray") | Some("grayscale") => TextAa::Grayscale,
        Some("subpixel") | Some("lcd") => TextAa::Subpixel,
        _ => launcher,
    }
}

/// The core's derived pointer shape in winit's vocabulary. One-to-one:
/// `CursorShape` is spelled after the platform names on purpose.
/// Chromeless, in the spelling each platform actually honours.
///
/// Everywhere but macOS that is `with_decorations(false)`. On macOS it is
/// **not**: `with_decorations(false)` gives a window with the borderless
/// style mask, and AppKit never sends `mouseUp:` to one — every press in it
/// lands and never releases, so nothing in the window can be clicked, no
/// drag ever ends, and a pressed style never clears. A hidden titlebar over
/// a fullsize content view looks the same, is a real window, and is what
/// `Chrome::Custom` already asks for; chromeless is that plus the traffic
/// lights hidden. It keeps the rounded corners, the drop shadow and the
/// native edge-resizing that a borderless window has none of.
///
/// Found by pressing a menu item and watching nothing happen;
/// the popup surface and `Chrome::Borderless` share this because they were
/// separately wrong in the same way.
fn undecorated(attrs: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::WindowAttributesExtMacOS;
        attrs
            .with_titlebar_transparent(true)
            .with_fullsize_content_view(true)
            .with_title_hidden(true)
            .with_titlebar_buttons_hidden(true)
    }
    #[cfg(not(target_os = "macos"))]
    {
        attrs.with_decorations(false)
    }
}

/// A popup this press is about : one that opened while the primary button was down, or the
/// one the button went down inside. For the rest of that press the owner's
/// moves are retargeted into it and its release is classified against it.
struct Armed {
    /// The popup. Its owner and its anchor are the pane's, so nothing here
    /// can go stale against the window it names.
    id: WindowId,
    /// Whether the last retargeted move landed inside this popup, so that
    /// dragging off the list costs one `CursorLeft` and staying off it
    /// costs nothing.
    inside: bool,
}

/// The runner's state for one app, over every window it opens.
///
/// Generic only in its last field: everything is written against
/// [`DynShell`] and compiled once, here; a `Shell<A>` is only built,
/// boxed, and handed over unsized. Written `impl<A: App> Shell<A>`,
/// the whole runner was instantiated and optimised again inside every app
/// crate, on every edit: the counter's release rebuild went from 1.20 s
/// to 1.57 s as the runner grew.
struct Shell<A: App + ?Sized> {
    title: String,
    /// What every window is created with (`Launcher::icon`).
    icon: icon::AppIcon,
    chrome: Chrome,
    /// Initial inner size (logical px), already clamped into the bounds.
    size: (f64, f64),
    min_size: Option<(f64, f64)>,
    max_size: Option<(f64, f64)>,
    text_aa: TextAa,
    /// What every renderer is configured with: `Launcher::frame_latency`
    /// under `KUI_FRAME_LATENCY`.
    frame_latency: Option<u32>,
    /// What the app asked to show through its windows
    /// (`Launcher::backdrop`); what each window got is its pane's.
    backdrop: Backdrop,
    /// The titlebar's height under custom chrome (`Launcher::titlebar`),
    /// for every window opened with it.
    titlebar: Titlebar,
    /// What every core is created with; see `Launcher::diagnostics`.
    diagnostics: bool,
    /// Whether the GPU blends per channel, decided by the first renderer,
    /// again by each device opened after a loss (`reopen_device`), and
    /// applied to every core.
    subpixel: bool,
    /// Each under the namespace the host gave it; their `Fill` is what draws
    /// the components a view places.
    extensions: Extensions,
    /// What every window shares: fonts, images, sounds, the audio queue and
    /// the declared window set.
    session: Session,
    /// The main window's core until `resumed` moves it into its pane, so
    /// `PumpRunner::core_mut` has an answer before the first pump.
    main_core: Option<Core>,
    /// The open windows, main first.
    panes: Vec<Pane>,
    #[cfg(all(windows, feature = "dx11"))]
    dx11: Option<Box<dx11::Native>>,
    /// The device shared by the wgpu windows, from the first renderer.
    gpu: Option<kui_wgpu::Gpu>,
    /// When the device was last opened again after being lost
    /// (`reopen_device`), so a device that will not open is tried once a
    /// second rather than once a frame.
    reopened: Option<std::time::Instant>,
    /// A new device was asked for inside the second after the last try,
    /// or the last try left a window without a renderer: `about_to_wait`
    /// opens it when `reopen_due` says, and sleeps until then — the ask
    /// is kept here rather than in a frame asked for again, which in an
    /// idle app nothing would ask for and in an animating one would be
    /// asked for every turn with no vsync to pace it.
    reopen_owed: bool,
    /// Whether `KUI_LOSE_DEVICE` has had its one loss.
    pretended_loss: bool,
    /// Caps Lock and Num Lock as the lock keys' presses have turned them,
    /// in any window — what a press reports where the OS is not asked
    /// (`keys::lock_state`). One keyboard, one record: it
    /// was each pane's, so a popup began at off and a toggle in one window
    /// never reached another.
    locks: kui_core::KeyLocks,
    /// The layout's script as the letter keys have shown it — what a
    /// press goes by where the OS is not asked (`keys::layout_script`).
    /// One keyboard, one record, as `locks`.
    script: kui_core::LayoutScript,
    /// Origin of the frame clock handed to the cores for transitions.
    epoch: std::time::Instant,
    /// What the OS was asked for at startup — the accent colour, the
    /// reduce-motion setting and the language (`mod system_env`) — pushed
    /// into every pane's env each frame and re-asked when the user has
    /// evidently been somewhere else. The appearance is not here: it is
    /// per-window and comes off the window itself.
    system: system_env::Queried,
    /// What the app pinned over it (`Launcher::system`); merged in
    /// `sync_env`, so it is never lost to the per-frame write.
    pinned_system: SystemEnv,
    clipboard: Option<arboard::Clipboard>,
    /// The platform's context menu, where the platform has one.
    /// `None` on every other platform and on a macOS build that
    /// could not reach the main thread, and then the core draws its own.
    #[cfg(target_os = "macos")]
    native_menu: Option<macos_menu::MacMenu>,
    /// Whether a menu the core opened has been handed to the platform and
    /// is waiting for an answer. One per app: only one menu can be up.
    /// Beside `native_menu` because it means nothing without one.
    #[cfg(target_os = "macos")]
    menu_shown: bool,
    /// The platform's application menu bar, where the platform has one
    ///. One per process,
    /// because that is what macOS has: it carries the declaration of the
    /// window that has the keyboard, or of whichever window made one.
    #[cfg(target_os = "macos")]
    native_menu_bar: Option<macos_menu::MacMenuBar>,
    /// What it currently carries: a declaration — the window it came from
    /// and that core's `menu_bar_revision` — or the standard bar. The diff
    /// that keeps a re-declared bar from being rebuilt sixty times a second.
    #[cfg(target_os = "macos")]
    applied_menu_bar: Option<AppliedBar>,
    /// The audio device the core's audio commands drive; see `audio`.
    audio: audio::Audio,
    /// When the app was last doing something that could lead to a sound:
    /// any input, or any audio command. The device is warmed while this is
    /// recent and let go once it is not — see `AUDIO_IDLE_CLOSE`. Starts at
    /// launch, so a session holding sounds still opens the device before
    /// its first click the way it always did.
    audio_touch: std::time::Instant,
    /// `KUI_SMOKE_FRAMES=n`: quit after the main window has presented `n`
    /// frames, so an example is a self-terminating check — a real window
    /// on a real GPU, driven by the real loop, that exits 0 when it drew
    /// and non-zero when it did not. It is what the smoke round
    /// (examples/devtools/src/bin/smoke.rs) runs; the wgpu validation
    /// error that made `fragments` panic on
    /// first paint (an alignment the adapter and the device disagreed
    /// about) is exactly the class of bug no headless test can see.
    /// `None` — unset, or unparseable — is the ordinary endless run.
    smoke_frames: Option<u32>,
    /// Main-window frames presented so far, counted only while
    /// `smoke_frames` is set.
    frames_drawn: u32,
    /// Set by `WindowCommand::Close` on the main window; honored at the end
    /// of the event.
    exit_requested: bool,
    /// Why the main window or its renderer could not be made, when they
    /// could not: `run` and `open` return it as their error. It was an
    /// `expect`, and a panic there aborted a Node process outright — the
    /// unwind cannot cross the addon's boundary — when a compositor that
    /// had just gone away refused the window.
    startup_error: Option<String>,
    /// Whether `App::teardown` has run: once, whichever of the loop's
    /// exit and the runner's retirement comes first.
    torn_down: bool,
    /// The one count of secure keyboard entry this runner may hold, moved
    /// at the end of every batch to whether a window whose frame asked
    /// (`Ui::secure_input`) has the keyboard, given back at teardown and
    /// on drop (`mod secure_input`).
    secure_input: secure_input::SecureInput,
    /// Driven by a `PumpRunner` rather than `run_app`: the main window's
    /// close ends the runner (`exit_requested`) instead of exiting winit's
    /// loop, which the next runner on this thread reuses.
    pumped: bool,
    /// Whether `resumed` has opened the main window — once per shell, so a
    /// reused loop that delivers no `resumed` opens it from `about_to_wait`
    /// and a main window the user closed is not reopened from there.
    opened: bool,
    /// Which pane the primary button is down in, if any. A
    /// popup is armed against it: a non-activating popup that opens while this is
    /// set joins that press, which is the observable form of "the drag
    /// whose press opened the popup" and needs no geometry.
    primary_down: Option<WindowId>,
    /// The popups armed into the press `primary_down` names, in opening
    /// order — where two overlap the last is on top. Emptied by the release
    /// that classifies it, and by `close_pane` for a window that goes
    /// first.
    armed: Vec<Armed>,
    /// A primary press that dismissed a non-activating popup and was
    /// consumed rather than dispatched, by the pane
    /// it landed in. Its release is swallowed with it: the core never saw
    /// the `down`, so nothing should see the `up`.
    swallowed_press: Option<WindowId>,
    /// Hands AccessKit a way back into the loop; set before the window
    /// exists.
    proxy: Option<EventLoopProxy<access_bridge::UserEvent>>,
    /// The shell's own deadline from `about_to_wait`. The host may change
    /// a core's timers between pumps, so those are read separately.
    next_deadline: Option<std::time::Instant>,
    /// The earliest `Waker::wake_at` not yet reached (backlog F135).
    wake_at: Option<std::time::Instant>,
    /// Whether this batch carried an OS event the shell acted on. A driver
    /// cannot see most of them — a pointer crossing a window that declares no
    /// hover produces no *app* event at all, and neither does a key nothing
    /// is listening for — so a driver pacing itself on what the app saw
    /// concludes that a window being moved across is idle. It is the reason
    /// `next_deadline` reports "now" after an event: the shell asked for a
    /// redraw and wants pumping to present it, and that is also the honest
    /// signal for "somebody is using this window".
    saw_event: bool,
    /// `saw_event` as `about_to_wait` took it, left for the pump runner to
    /// take in turn and count (`PumpRunner::woken_pumps`). A
    /// loop that owns itself never reads it.
    woke: bool,
    /// The host answers events after the loop hands them over
    /// (`Launcher::deferred_events`).
    deferred_events: bool,
    /// An input reached the app and the host has not answered yet, so the
    /// next frame would be painted from a view that predates that input.
    /// Set only under `deferred_events`; cleared when the host says its
    /// view is current ([`PumpRunner::request_redraw`], which every
    /// `setView` and every drained `pollEvents` reaches).
    ///
    /// A `Cell` because the clearing is the host's `&self` call, and the
    /// alternative — taking `&mut self` there — is a signature break for
    /// what is bookkeeping.
    owed: std::cell::Cell<bool>,
    /// Last, so a `Box<Shell<A>>` unsizes to a `Box<DynShell>`.
    app: A,
}

/// A shell over any app: what the runner is written against. Generic only
/// in a lifetime, which is erased, so its code is kui's and not the app
/// crate's, and an app that borrows is still an app.
type DynShell<'a> = Shell<dyn App + 'a>;

/// The core of window `id`, from a shell's two homes for one: the panes,
/// and the main window's core before its pane exists — the main window's
/// for a window that has closed since its event was made. Over the fields
/// rather than `&mut Shell`, so the app can be lent beside it.
fn window_core<'a>(
    panes: &'a mut [Pane],
    main_core: &'a mut Option<Core>,
    id: WindowId,
) -> Option<&'a mut Core> {
    let at = panes
        .iter()
        .position(|p| p.id == id)
        .or_else(|| panes.iter().position(|p| p.id == WindowId::MAIN));
    match at {
        Some(i) => Some(&mut panes[i].core),
        None => main_core.as_mut(),
    }
}

/// What winit's loop drives: it wants a sized handler, and a `DynShell`
/// is not one.
struct Handler<'s, 'a>(&'s mut DynShell<'a>);

impl ApplicationHandler<access_bridge::UserEvent> for Handler<'_, '_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.0.resumed(event_loop);
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: winit::event::StartCause) {
        self.0.new_events(event_loop, cause);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window: WinitWindowId,
        event: WinitWindowEvent,
    ) {
        self.0.window_event(event_loop, window, event);
    }

    fn exiting(&mut self, event_loop: &ActiveEventLoop) {
        self.0.exiting(event_loop);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: access_bridge::UserEvent) {
        self.0.user_event(event_loop, event);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.0.about_to_wait(event_loop);
    }
}

impl DynShell<'_> {
    /// Brings every core's frame clock up to now (backlog F139). The
    /// frame stamps it too, but the loop parks between frames, so input
    /// handled after an idle stretch and the handlers it reaches would
    /// otherwise read the last frame's time: a toast stamped in a click
    /// handler would expire early, a type-ahead would extend a search
    /// typed seconds ago. Called before input is handled and before
    /// events reach the app. The clock only moves forward, and a frame's
    /// own readings go by the time its frame began (`AnimStore`'s
    /// `drove_at`), so stamping between frames changes no drawing.
    fn stamp_clock(&mut self) {
        let now = self.epoch.elapsed().as_secs_f64();
        for p in &mut self.panes {
            p.core.set_time(now);
        }
        if let Some(core) = &mut self.main_core {
            core.set_time(now);
        }
    }

    /// The main window's core: its pane's once it exists, the one the
    /// launcher built before that.
    fn core_mut(&mut self) -> &mut Core {
        match self.panes.first_mut() {
            Some(p) => &mut p.core,
            None => self
                .main_core
                .as_mut()
                .expect("the main core exists until its pane takes it"),
        }
    }

    /// What the device is opened for: surfaces that can take alpha when
    /// the app asked for a backdrop, which on Windows is another D3D12
    /// swapchain (backlog F126) — so only then.
    fn gpu_options(&self) -> kui_wgpu::GpuOptions {
        kui_wgpu::GpuOptions::transparent(self.backdrop.is_translucent())
    }

    async fn open_renderer(
        window: Arc<winit::window::Window>,
        width: u32,
        height: u32,
        options: kui_wgpu::GpuOptions,
    ) -> Result<kui_wgpu::Renderer, Box<dyn std::error::Error>> {
        #[cfg(any(windows, target_os = "macos"))]
        // SAFETY: the shell owns every renderer sharing this GPU, including
        // popups and replacement surfaces. Only kui-wgpu records commands
        // (direct draws, including fallback passes). Apps supply display
        // lists and fragment source, never encoders or indirect arguments.
        unsafe {
            kui_wgpu::Renderer::new_for_native_runner(window, width, height, options).await
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        kui_wgpu::Renderer::new_with(window, width, height, options).await
    }

    /// Main inner size in logical px plus the scale factor; the launcher's
    /// requested size until the window exists.
    fn window_size(&self) -> (Size, f32) {
        match self.panes.first() {
            Some(p) => p.size(),
            None => (Size::new(self.size.0 as f32, self.size.1 as f32), 1.0),
        }
    }

    /// `App::teardown`, once: from `exiting` — the loop's
    /// last word, which the OS's Quit reaches too, on macOS through
    /// `applicationWillTerminate` where the process ends without `run`
    /// ever returning — and from a pumped runner's retirement, whichever
    /// comes first.
    fn teardown_once(&mut self) {
        // The keyboard is given back before the app's teardown runs, and
        // on every path here: a process that ends from `exiting` never
        // drops the runner (backlog F85).
        self.secure_input.set(false);
        // And off the screen before the app's teardown: a Quit from the OS
        // and a pumped runner's retirement come here without `exit_main`
        // (backlog F246).
        self.hide_windows();
        if !self.torn_down {
            self.torn_down = true;
            self.app.teardown();
            // A recording to a file is written out: a process that ends
            // from `exiting` never drops the core.
            if let Some(core) = self
                .panes
                .first_mut()
                .map(|p| &mut p.core)
                .or(self.main_core.as_mut())
            {
                let _ = core.perf_flush();
            }
        }
    }

    /// The main window is done: `run_app`'s loop exits; a pumped loop is
    /// left running for the next runner, and the runner ends itself on
    /// the flag (see `PARKED_LOOP`).
    fn exit_main(&mut self, event_loop: &ActiveEventLoop) {
        self.exit_requested = true;
        self.hide_windows();
        if !self.pumped {
            event_loop.exit();
        }
    }

    /// Takes every window off the screen the moment the close is
    /// accepted, before the app's `teardown` runs and the surfaces go:
    /// left up, a window whose swapchain was dropped showed the OS's
    /// empty surface — white on Windows — for as long as the teardown
    /// took, which in an app that saves its documents on the way out was
    /// long enough to see (backlog F246, from Carnet). Hidden, not
    /// closed: the windows and their cores live until the runner ends, as
    /// before. Once, and harmless again.
    fn hide_windows(&mut self) {
        for p in &self.panes {
            p.window.set_visible(false);
        }
    }

    /// A native receiver handles this pane. A positionless winit batch
    /// would duplicate the files or hit-test an unrelated cursor.
    fn file_drag_is_overridden(&self, _i: usize) -> bool {
        #[cfg(target_os = "macos")]
        {
            macos_drop::installed()
        }
        #[cfg(target_os = "linux")]
        {
            self.panes[_i].linux_drop.installed()
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            false
        }
    }

    /// The file drags the platform reported since the last turn:
    /// Native receivers capture the actual points during the drag.
    /// The fallback collects winit's per-file events into one batch.
    fn pump_file_drag(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(any(windows, target_os = "linux"))]
        {
            // A handler can close its own window, so resolve each event by id.
            let mut events = Vec::new();
            for pane in &mut self.panes {
                #[cfg(windows)]
                if let Some(target) = &pane.ole_drop {
                    events.extend(target.take().into_iter().map(|ev| (pane.id, ev)));
                }
                #[cfg(target_os = "linux")]
                events.extend(pane.linux_drop.take().into_iter().map(|ev| (pane.id, ev)));
            }
            for (id, event) in events {
                if let Some(i) = self.pane_of(id) {
                    self.dispatch(event_loop, i, event);
                }
            }
        }
        #[cfg(target_os = "macos")]
        for (delegate, msg) in macos_drop::take_messages() {
            let Some(i) = self
                .panes
                .iter()
                .position(|p| macos_drop::delegate_ptr(&p.window) == Some(delegate))
            else {
                continue;
            };
            let ev = match msg {
                macos_drop::DragMsg::Over(paths, at) => InputEvent::DragFiles { paths, at },
                macos_drop::DragMsg::Drop(paths, at) => InputEvent::DropFiles { paths, at },
                macos_drop::DragMsg::Cancel => InputEvent::DragCancel,
            };
            if let Some(i) = self.dispatch(event_loop, i, ev) {
                let pane = &self.panes[i];
                macos_drop::stamp(&pane.window, pane.core.drop_target().is_some());
            }
        }
        // Collected first, then dispatched by window id: a drop's handler
        // may close its window, and a pane's index is not its identity
        // (backlog AR39).
        let batches: Vec<(WindowId, InputEvent)> = self
            .panes
            .iter_mut()
            .filter_map(|pane| {
                let dropped = pane.file_drag_pending.take()?;
                let paths = std::mem::take(&mut pane.file_drag);
                let at = pane.cursor;
                let ev = if dropped {
                    InputEvent::DropFiles { paths, at }
                } else {
                    InputEvent::DragFiles { paths, at }
                };
                Some((pane.id, ev))
            })
            .collect();
        for (id, ev) in batches {
            if let Some(i) = self.pane_of(id) {
                self.dispatch(event_loop, i, ev);
            }
        }
    }

    /// The documents the OS asked the app to open since the last turn
    /// (backlog F124), each list as one `InputEvent::Open` to the main
    /// window's core. Before that window has opened — the launch-time
    /// open, which AppKit sends inside `finishLaunching` — they stay
    /// queued for the first turn after it has. Nothing sends them off
    /// macOS: there the documents are in the process's arguments.
    fn pump_open_documents(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(target_os = "macos")]
        {
            if !macos_open::pending() || self.pane_of(WindowId::MAIN).is_none() {
                return;
            }
            for paths in macos_open::take() {
                // Looked up per list: a handler may close a window.
                let Some(i) = self.pane_of(WindowId::MAIN) else {
                    // Gone between two lists: the rest wait, as the
                    // launch-time ones do, for a main window to hear them.
                    macos_open::requeue(paths);
                    continue;
                };
                self.dispatch(event_loop, i, InputEvent::Open(paths));
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = event_loop;
    }

    /// Hands one input to pane `i`'s core and does what followed from it:
    /// the events routed, the menu actions, the window commands, the
    /// audio. Returns where that pane is afterwards — the commands may
    /// have closed a window, and a close in front of it moves it down,
    /// so its index is not its identity; `None` when the
    /// input closed the pane itself. A caller that goes on addressing the
    /// pane goes on with the returned index.
    fn dispatch(
        &mut self,
        event_loop: &ActiveEventLoop,
        i: usize,
        ev: InputEvent,
    ) -> Option<usize> {
        if self.app.on_input(&ev) {
            return Some(i);
        }
        self.dispatch_accepted(event_loop, i, ev)
    }

    /// The app has declined to consume this input. A platform edit can
    /// now set its selection without a rejected input moving the caret.
    fn dispatch_accepted(
        &mut self,
        event_loop: &ActiveEventLoop,
        i: usize,
        ev: InputEvent,
    ) -> Option<usize> {
        let t0 = std::time::Instant::now();
        // Someone is using the app, so a sound may be moments away: keep
        // the device warm (`AUDIO_IDLE_CLOSE`).
        self.audio_touch = t0;
        let completes = input_completes(&ev);
        #[cfg(target_os = "macos")]
        self.panes[i].pacer.prepare_input();
        let here = self.panes[i].id;
        self.stamp_clock();
        let pane = &mut self.panes[i];
        #[cfg(windows)]
        let mut events = match ev {
            InputEvent::Wheel { lines, begins } if pane.modifiers.is_empty() => {
                windows_wheel::dispatch(&mut pane.core, lines, begins)
            }
            ev => pane.core.handle_input(ev),
        };
        #[cfg(not(windows))]
        let mut events = pane.core.handle_input(ev);
        // A menu's popup has no view to hear its core: what its rows said
        // is its answer (`pump_menu_popups`), and nothing else is the app's.
        if self.panes[i].menu_pane.is_some() {
            events.clear();
        }
        let changed = self.route_events(events);
        self.owe_for(changed && completes);
        self.apply_menu_actions(event_loop, i);
        self.apply_window_commands(event_loop);
        self.apply_audio();
        self.pump_native_menu(event_loop);
        self.pump_menu_popups(event_loop);
        let i = self.pane_of(here)?;
        let pane = &mut self.panes[i];
        if pane.menu_pane.is_none() {
            self.app.after_input(&mut pane.core);
        }
        pane.apply_cursor();
        // Hover styling depends on input too, so any input redraws. A
        // damage pass can tighten this later.
        pane.core.stats.pending_input_ms += t0.elapsed().as_secs_f32() * 1e3;
        pane.window.request_redraw();
        Some(i)
    }

    /// Hands the session's queued audio commands to the device. A session
    /// that holds a sound is going to play one: the device starts opening
    /// here, on its own thread, so the first play finds it open instead of
    /// stalling the frame for the ~90 ms the open takes.
    fn apply_audio(&mut self) {
        let core = self.core_mut();
        let cmds = core.take_audio_commands();
        let resources = core.resources.clone();
        if !cmds.is_empty() {
            self.audio_touch = std::time::Instant::now();
        }
        // Warmed while the app is being used and let go when it is not.
        // Not every frame: a frame is drawn for the caret, for a
        // transition, for a window moving over the top — none of which is
        // anybody about to play anything, and re-warming on one of those
        // would reopen the device the moment `about_to_wait` closed it.
        if resources.has_sounds() && self.audio_touch.elapsed() < AUDIO_IDLE_CLOSE {
            self.audio.warm();
        }
        // Two things only the device knows come back here. A `Stop` it found
        // still playing is a one-shot cut off, which the core turns into
        // `truncated-playback` on the node that went away; a refused play
        // never starts and so never ends, so the core turns that into a
        // `refused` event and a warning, or a tagged node waits on an
        // `ended` that cannot come.
        let answered = self.audio.apply(cmds, &resources);
        if answered.truncated.is_empty() && answered.refused.is_empty() {
            return;
        }
        let core = self.core_mut();
        for (playback, at) in answered.truncated {
            core.audio_truncated(playback, at);
        }
        for playback in answered.refused {
            core.audio_refused(playback);
        }
        self.route_playback_events();
    }

    /// Folds playbacks that finished on their own back into the core, and
    /// routes the `sound` events tagged ones become.
    fn poll_audio(&mut self) {
        let ended = self.audio.poll_ended();
        if ended.is_empty() {
            return;
        }
        let core = self.core_mut();
        for playback in ended {
            core.audio_ended(playback);
        }
        self.route_playback_events();
    }

    /// Routes whatever the audio fold-back queued (`ended`, `refused`) and
    /// redraws for what handling it changed.
    fn route_playback_events(&mut self) {
        let pending = self.core_mut().take_pending_events();
        if pending.is_empty() {
            return;
        }
        self.route_events(pending);
        for p in &self.panes {
            p.redraw_for(FrameCause::AUDIO);
        }
    }

    /// Input may have moved shared state: under `deferred_events` the next
    /// frame owes the host's answer (see `frame_waits_for_host`).
    fn owe_for(&self, changed: bool) {
        if changed && self.deferred_events {
            self.owed.set(true);
        }
    }

    /// Returns whether a handler may have changed shared state, including
    /// an extension that handles the event without emitting to the host.
    fn route_events(&mut self, events: Vec<UiEvent>) -> bool {
        self.stamp_clock();
        let changed = !events.is_empty();
        let timed = self.panes.len() > 1 && events.iter().any(|ev| ev.event == EventKind::Timer);
        // An extension's emits go to whoever placed its instance (ADR
        // 0060, ADR 0067): not routed by origin — an emit is addressed by
        // the instance it came from — and arriving as the placer's own
        // message for the prop, with the window and the instance's key.
        // For every instance this host placed itself, the receiver is this
        // host; for one a guest placed, it is the guest, and `route` is the
        // walk up.
        let Shell {
            extensions,
            app,
            panes,
            main_core,
            ..
        } = self;
        extensions.route(events, |ev| {
            // Lent the core of the window the event came from (ADR 0036).
            // Timed as `handler` in a recording (ADR 0058, decision 5).
            match window_core(panes, main_core, ev.window) {
                Some(core) => {
                    let span = core.span_begin(kui_core::kui_trace::analysis::HANDLER);
                    app.on_event_with(ev, core);
                    core.span_end(span);
                }
                None => app.on_event(ev),
            }
        });
        // One app, one model, N windows: a handler that ran in answer to
        // input in *this* window can change what *another* window declares
        // — choosing an item in a popup is the app closing the popup, and
        // the declaration that closes it lives in the window that opened
        // it. Extensions also share their state across windows: the Lua
        // app handles its own events without emitting to the outer host.
        // So any delivered event redraws every window; the caller has
        // already redrawn the one the input landed in. Guarded
        // on there being more than one, so the single-window path — every
        // hover, every keystroke — is exactly what it was.
        if changed && self.panes.len() > 1 {
            for p in &mut self.panes {
                if timed {
                    p.run_for_timer(FrameCause::ELSEWHERE);
                } else {
                    p.redraw_for(FrameCause::ELSEWHERE);
                }
            }
        }
        changed
    }

    /// Direct edits (cut) mutate the document outside `handle_input`, so
    /// the `change` the core queued for it is routed here, and the window
    /// redrawn. The core posts the event (AR15: this used to build one by
    /// hand, and the menu's Cut posted none), so it is stamped and routed
    /// like the ones a keystroke makes.
    fn after_direct_edit(&mut self, i: usize) {
        let events = self.panes[i].core.take_pending_events();
        // A cut is input too: the frame that shows the text gone should
        // show what the app made of `change`.
        let changed = self.route_events(events);
        self.owe_for(changed);
        // The one caller is the runner's own ⌘X, which the core never
        // hears as a key.
        self.panes[i].redraw_for(FrameCause::KEY);
    }

    /// Builds and draws one window's frame.
    fn redraw(&mut self, i: usize) {
        // A window the platform says is covered or minimized (`Occluded`)
        // still has its redraws delivered on macOS and X11, and its
        // surface refused every one — after the atlas was synced and the
        // frame's instances written for a GPU that would never present
        // them. Its frame is built as an unseen one (`mod unseen`): the
        // view runs, the timers' work shows when it is back, and nothing
        // is rendered or submitted. Being uncovered asks for the frame
        // that draws.
        let seen = !self.panes[i].cause.is_dark();
        self.frame(i, seen);
    }

    /// Draws an admitted redraw, then applies its window and app effects.
    fn draw_admitted(&mut self, event_loop: &ActiveEventLoop, i: usize) {
        self.panes[i].deferred_frame = false;
        self.redraw(i);
        let here = self.panes[i].id;
        self.after_frame(event_loop, here);
    }

    /// Builds one window's frame and, `seen`, draws it. Unseen, it is the
    /// frame of a window that cannot draw (`mod unseen`): laid out at the
    /// size it last drew at, and everything the frame declared applied —
    /// its title, its level, its windows (by the caller) — but nothing
    /// rendered, presented or counted as drawn.
    fn frame(&mut self, i: usize, seen: bool) {
        let Shell {
            app,
            extensions,
            panes,
            min_size,
            max_size,
            epoch,
            system,
            pinned_system,
            audio,
            pretended_loss,
            ..
        } = self;
        #[cfg(windows)]
        let pace_animation = !self.pumped && panes.len() == 1;
        let pane = &mut panes[i];
        let size = pane.window.inner_size();
        #[cfg(windows)]
        let seen = if seen && (size.width == 0 || size.height == 0) {
            // A redraw can arrive before the matching WM_SIZE.
            pane.went_dark();
            false
        } else {
            seen
        };
        // The wallpaper kui draws where the OS has no material, found and
        // read on a thread: an answer that there is none to draw, or none
        // that decodes, is said once, and the window is opaque from then
        // on — before the view runs, so this frame's already reads it.
        if let Some(g) = pane.ground.as_mut()
            && let Err(why) = g.settle()
        {
            eprintln!("kui: no wallpaper to draw behind the window: {why}");
            pane.ground = None;
            pane.backdrop = Backdrop::Opaque;
        }
        // What the driver knows and the view only reads, refreshed for
        // this frame (it was already filled in when the pane opened).
        let environment = pane.core.span_begin("native environment");
        sync_env(pane, system, *pinned_system, audio.env());
        pane.core.span_end(environment);
        #[cfg(all(windows, feature = "dx11"))]
        let animation = self
            .dx11
            .as_mut()
            .map(|d| d.animation(pane, seen && pace_animation))
            .unwrap_or_default();
        #[cfg(all(windows, feature = "dx11"))]
        let _locality = animation.prefer_local_cache();
        #[cfg(all(windows, not(feature = "dx11")))]
        let heavy = false;
        let window = &pane.window;
        // The core turns a changed viewport into a `resize` event, routed
        // with the rest of the pending events after this frame. Unseen,
        // the size the window last drew at: a minimized window is no size
        // at all on Windows, and the app would hear it as a resize.
        let (viewport, scale) = if seen {
            let (viewport, scale) = pane.logical_size(size);
            pane.unseen.drew(viewport, scale);
            (viewport, scale)
        } else {
            pane.unseen.size(pane.logical_size(size))
        };
        // The view runs in this frame, drawn or not: what an unseen one
        // was owed for is answered.
        pane.unseen.answered();
        pane.core.set_time(epoch.elapsed().as_secs_f64());
        pane.core.set_text_maintenance_after_render(true);
        if pane.menu_pane.is_none() {
            let start = std::time::Instant::now();
            app.before_frame(&mut pane.core);
            pane.core.stats.pending_input_ms += start.elapsed().as_secs_f32() * 1e3;
        }
        // before_frame may still capture the previous display list.
        if let Some(on) = pane.pending_subpixel.take() {
            pane.core.set_subpixel_text(on);
        }
        let t_view = std::time::Instant::now();
        // Why the runner asked, beside the input the core recorded: the
        // view reads both as `frame_cause` (backlog F111).
        pane.core.note_frame_cause(pane.cause.take());
        // The extensions draw the components the host's view places, in
        // place (`Ui::component`), and each one's `"root"` after it unless
        // the host placed that too — `finish` below does the latter (ADR
        // 0067). The core numbers their origins.
        //
        // A frame only an animation of the core's asks for, while the app
        // and its extensions say nothing they read has moved, is built from
        // the last frame's tree, with no view (backlog C138).
        let (view_ms, layout_ms) = if pane.menu_pane.is_some() {
            // A menu's popup: its frame is the menu its core holds, drawn
            // by `Ui::finish`, and nothing of the app's (`mod menu_popup`).
            let ui = pane.core.frame(viewport, scale);
            ui.finish();
            (0.0, t_view.elapsed().as_secs_f32() * 1e3)
        } else {
            build_app_frame(
                app,
                &mut pane.core,
                extensions,
                &mut pane.view_state,
                viewport,
                scale,
                t_view,
            )
        };

        // Silent misconfigurations the core noticed (a grow weight with
        // nothing to split against, a transition on a positional key, two
        // nodes on one key): each once, to stderr, so they stop looking
        // like "the feature is broken".
        for w in pane.core.take_warnings() {
            eprintln!(
                "kui: warning [{}] node {:016x}: {}",
                w.code, w.key.0, w.message
            );
        }

        // OLE needs a synchronous answer at its own point, even on
        // release when the last DragOver was over another zone.
        #[cfg(windows)]
        if let Some(target) = &pane.ole_drop {
            target.update(&pane.core);
        }
        #[cfg(target_os = "linux")]
        pane.linux_drop.update(window, &pane.core, scale, || {
            self.proxy.clone().map(Waker::of)
        });

        // Mirror this frame's hit regions into the WM_NCHITTEST answerer.
        #[cfg(target_os = "windows")]
        if let Some(nc) = &pane.nc {
            nc.update(
                scale,
                window.is_maximized(),
                pane.core
                    .interaction
                    .hits()
                    .iter()
                    .map(|h| (h.window, h.rect.intersect(&h.clip))),
            );
        }

        if let Some(t) = pane.core.window_title()
            && t != pane.applied_title
        {
            pane.applied_title = t.to_string();
            window.set_title(&pane.applied_title);
        }

        // The level, the same way (backlog C30): a per-frame fact, applied
        // when it differs from what this pane has, and a popup's is never
        // touched. What the OS made of it is `env.window.always_on_top`
        // on the next `sync_env`, from the record `level_change` keeps.
        if let Some(level) = level_change(
            pane.kind,
            pane.core.always_on_top(),
            &mut pane.applied_on_top,
        ) {
            window.set_window_level(level);
        }

        // Which Option keys are Alt, the same way (backlog F113): applied
        // when it differs from what this window has, never per frame. A
        // popup's own ask is applied too and never read — it cannot
        // become key on macOS, so its keys come through its owner.
        if let Some(_option_as_alt) =
            option_as_alt_change(pane.core.option_as_alt(), &mut pane.applied_option_as_alt)
        {
            #[cfg(target_os = "macos")]
            {
                use winit::platform::macos::{OptionAsAlt as Winit, WindowExtMacOS};
                window.set_option_as_alt(match _option_as_alt {
                    kui_core::OptionAsAlt::None => Winit::None,
                    kui_core::OptionAsAlt::Left => Winit::OnlyLeft,
                    kui_core::OptionAsAlt::Right => Winit::OnlyRight,
                    kui_core::OptionAsAlt::Both => Winit::Both,
                });
            }
        }

        // Publish the new caret state before either winit or AppKit
        // asks the view to refresh its text-input coordinates.
        #[cfg(target_os = "macos")]
        macos_text_input::stamp(window, &pane.core);

        // The input method, the same way (backlog F125). Off, winit's
        // `keyDown:` stops calling `interpretKeyEvents:`, and everything
        // the OS composes there goes with it — an IME, a dead key, and
        // macOS's press-and-hold, which is an input method that swallows a
        // held letter's repeats; the key still arrives with the layout's
        // character as its text. A key still held from a press the IME
        // never saw keeps it off until it comes up (`Pane::ime_off_held`).
        if let Some(off) = ime_off_change(pane.ime_off_wanted(), &mut pane.applied_ime_off) {
            apply_ime_off(window, off);
        }

        // The floor the app declared is a floor on the *app*: while the
        // devtools are docked in the main window, the pane's extent goes
        // on top of it, so the OS stops the window where the app is at
        // its minimum and not where the app less the dock is. After the
        // frame, since the handle's drag and the placement buttons land
        // in one; on change only, since it is a window-manager call.
        if pane.id == WindowId::MAIN
            && let Some((mw, mh)) = *min_size
        {
            // And the pane hears the floor, so a drag stops where the app
            // would go under it rather than asking for a wider window
            // (backlog RG167).
            pane.core
                .set_app_min_size(kui_core::geom::Size::new(mw as f32, mh as f32));
            let inset = pane.core.devtools_inset();
            let want = clamp_size((mw + inset.w as f64, mh + inset.h as f64), None, *max_size);
            if pane.applied_min != Some(want) {
                pane.applied_min = Some(want);
                #[cfg(target_os = "macos")]
                pane.displays.forget_zoom();
                window.set_min_inner_size(Some(LogicalSize::new(want.0, want.1)));
            }
        }

        // Anchor the OS IME candidate window at the focused caret.
        if let Some(r) = pane.core.ime_rect() {
            window.set_ime_cursor_area(
                winit::dpi::LogicalPosition::new(r.x, r.y),
                winit::dpi::LogicalSize::new(r.w.max(1.0), r.h),
            );
        }

        // Retire shared resources even if this window never draws again.
        // Reading via drawn() leaves atlas edits pending for presentation.
        if !seen {
            #[cfg(all(windows, feature = "dx11"))]
            if let Some(device) = self.dx11.as_mut() {
                device.retire_removed(pane);
            }
            if let Some(r) = pane.renderer.as_mut() {
                r.retire_removed(pane.core.drawn().0);
            }
            pane.core.finish_text_maintenance();
            #[cfg(windows)]
            pane.publish_access();
            return;
        }
        let t_render = std::time::Instant::now();
        // KUI_LOSE_DEVICE=SECS marks the device lost that long after
        // launch, once, to see the reopening below happen without a
        // driver update to cause it.
        let lose = !*pretended_loss
            && lose_device_at().is_some_and(|s| epoch.elapsed().as_secs_f64() >= s);
        if lose && let Some(r) = pane.renderer.as_ref() {
            *pretended_loss = true;
            r.gpu().mark_lost();
        }
        // The ground under the frame is a theme role like any other
        // (ADR 0019). Without this a view that paints no root background
        // — every example that lets the window show through — would show
        // the renderer's own near-black on a light desktop, which is the
        // one surface a `bg` prop cannot reach.
        // Written straight through: the renderer asks for a non-sRGB
        // surface, so a clear component is the byte it lands as, the same
        // way a quad's colour is.
        // Over a backdrop the ground is nothing at all (backlog F126): what
        // the view paints is what covers the material, and a view that
        // paints no root background shows it whole.
        let clear = |pane: &Pane| {
            if pane.backdrop.is_translucent() && pane.ground.is_none() {
                kui_wgpu::wgpu::Color::TRANSPARENT
            } else {
                let ground = pane.core.theme().bg;
                kui_wgpu::wgpu::Color {
                    r: ground.r as f64,
                    g: ground.g as f64,
                    b: ground.b as f64,
                    a: ground.a as f64,
                }
            }
        };
        let frame_number = pane.core.stats.total + 1;
        let mut wait_ms = 0.0;
        let mut reopen = false;
        let animating = cfg!(target_os = "macos") && pane.core.animating();
        #[cfg(target_os = "macos")]
        let (drawable, waited_since) = pane.pacer.drawable();
        #[cfg(not(target_os = "macos"))]
        let waited_since = None;
        #[cfg(all(windows, feature = "dx11"))]
        let native = if let Some(device) = self.dx11.as_mut() {
            *pretended_loss |= lose;
            let report = if lose {
                eprintln!("kui: simulating D3D11 device loss");
                None
            } else if !kui_dx11::Renderer::supports(pane.core.drawn().0) {
                // Hand the complete session to wgpu before waiting for a
                // D3D11 drawable or consuming any pending atlas updates.
                None
            } else {
                device
                    .present(pane, clear(pane), animation)
                    .map_err(|e| eprintln!("kui: D3D11 presentation failed: {e}"))
                    .ok()
            };
            if report.is_none() {
                // Release every flip swapchain before replacing the device.
                // Submit this same display list through the new renderer.
                self.dx11 = None;
                self.reopen_device();
            }
            report
        } else {
            None
        };
        #[cfg(all(windows, feature = "dx11"))]
        let pane = &mut self.panes[i];
        #[cfg(not(all(windows, feature = "dx11")))]
        let native: Option<kui_wgpu::RenderReport> = None;
        let drawn = native.map(Ok).or_else(|| {
            // A replacement device may have a different alpha mode and
            // needs a fresh upload even if DX11 consumed the last update.
            let clear = clear(pane);
            pane.renderer.as_mut().map(|r| {
                if let Some(g) = pane.ground.as_mut() {
                    g.prepare(&pane.window, r);
                }
                r.label_frame(u64::from(pane.id.0), frame_number);
                r.clear_color = clear;
                let (dl, atlas) = pane.core.output();
                #[cfg(target_os = "macos")]
                if let Some(attempt) = drawable.as_ref() {
                    let Some(drawable) = attempt else {
                        return Err(kui_wgpu::RenderError::Skip);
                    };
                    // SAFETY: acquired from this renderer's own surface layer.
                    return unsafe { r.render_metal_drawable(dl, atlas, &drawable.0) };
                }
                r.render(dl, atlas)
            })
        });
        // A failed acquire may have skipped resource retirement. This
        // window may close before another redraw on the shared device.
        if let (Some(Err(_)), Some(renderer)) = (&drawn, &mut pane.renderer) {
            renderer.retire_removed(pane.core.drawn().0);
        }
        #[cfg(all(windows, feature = "dx11"))]
        let heavy = self.dx11.is_some() && animation != dx11::Animation::Normal;
        match drawn {
            Some(Ok(report)) => {
                wait_ms = report.vsync_wait_ms;
                // Only wait early for a single continuously animating window.
                // A second window or a host driving the pump may have work
                // of its own before this window's next refresh.
                #[cfg(windows)]
                if pace_animation
                    && pane.animates_now()
                    && (heavy
                        || pacer::animation_has_slack(
                            &pane.core.stats,
                            pane.core.env.frame_budget_ms(),
                        ))
                {
                    let start = std::time::Instant::now();
                    #[cfg(feature = "dx11")]
                    if let Some(d) = self.dx11.as_mut() {
                        d.wait(pane, animation);
                    }
                    if let Some(r) = pane.renderer.as_mut() {
                        r.wait_for_animation();
                    }
                    wait_ms += start.elapsed().as_secs_f32() * 1e3;
                }
                pane.pacer.presented(
                    std::time::Instant::now(),
                    (size.width, size.height),
                    animating,
                );
                pane.retry.presented();
                // Only a successful submission counts toward KUI_SMOKE_FRAMES.
                // A skip, hidden redraw or device loss cannot satisfy the target.
                if pane.id == WindowId::MAIN
                    && let Some(target) = self.smoke_frames
                {
                    self.frames_drawn += 1;
                    if self.frames_drawn >= target {
                        self.exit_requested = true;
                    } else {
                        pane.redraw_for(FrameCause::SMOKE);
                    }
                }
                pane.surface_tries = 0;
                pane.awaits_device = false;
                // A window kept off the screen until there was a frame of
                // kui's to show, rather than the OS's empty surface.
                if std::mem::take(&mut pane.cloaked) {
                    menu_popup::cloak(&pane.window, false);
                    // DWM can refuse activation while the HWND is cloaked.
                    // Honor the opening edge once content is on screen.
                    if pane.activates && !pane.hidden_by_app {
                        pane.window.focus_window();
                    }
                }
            }
            Some(Err(kui_wgpu::RenderError::Reconfigure)) => {
                if let Some(r) = pane.renderer.as_mut() {
                    r.resize(size.width, size.height);
                }
                pane.redraw_for(FrameCause::RETRY);
            }
            // The surface is configured wrong for the window — a size the
            // platform never told us, a swapchain a driver update left
            // behind: configure it to the window's size and draw again;
            // a surface that stays wrong is given up with its device.
            // Past the tries the frame asks for no other: the reopen is
            // what asks for the next one, and if it has to wait out its
            // second, a frame asked for now would only be refused again —
            // at once, with no vsync to pace it. Said once per surface
            // given up, not once per refused frame.
            Some(Err(kui_wgpu::RenderError::Validation)) => {
                match surface_refused(&mut pane.surface_tries) {
                    Refused::Retry => {
                        if let Some(r) = pane.renderer.as_mut() {
                            r.resize(size.width, size.height);
                        }
                        pane.redraw_for(FrameCause::RETRY);
                    }
                    Refused::GiveUp { say } => {
                        if say {
                            eprintln!("kui: the surface stays invalid; reopening the device");
                        }
                        reopen = true;
                    }
                }
            }
            // Occluded or timed out: nothing to present, and the frame is
            // owed — *scheduled*, since nothing else may ask for one. A
            // window ordered front, or brought back with ⌘-Tab, reports
            // itself occluded for a beat or two before the platform
            // catches up; its frame dropped, it showed the one from
            // before until a stray mouse move woke it (F102). Only for a
            // bounded number of tries, and not while the platform says
            // the window is covered, so a hidden window does not spin.
            Some(Err(kui_wgpu::RenderError::Skip)) => {
                // Keep an opening window cloaked until a frame actually
                // lands. A timeout on the first acquire is not content:
                // revealing it here would bring back the white flash.
                let now = std::time::Instant::now();
                pane.retry.skipped(now, waited_since);
                // A skipped frame paces the next as a presented one does:
                // what asks while the surface skips (a waker, the host) is
                // held for the display, or its fallback, instead of drawn
                // at once into another skip (backlog RG98).
                // The retry deadline is independent of whether the app
                // wants animation. An idle skip must not promote the
                // window to three drawable buffers.
                pane.pacer
                    .presented(now, (size.width, size.height), animating);
            }
            // The device is gone (a driver update, a GPU reset), or a
            // frame ago it was and no new one could be opened: open one.
            Some(Err(kui_wgpu::RenderError::DeviceLost)) | None => reopen = true,
        }
        pane.awaits_device |= reopen;
        let render_ms = (t_render.elapsed().as_secs_f32() * 1e3 - wait_ms).max(0.0);
        Self::serve_captures(pane, self.proxy.as_ref());

        pane.core.push_frame_sample(FrameSample {
            input_ms: 0.0,
            view_ms,
            layout_ms,
            render_ms,
            maintenance_ms: 0.,
            wait_ms,
        });
        let maintenance = std::time::Instant::now();
        pane.core.finish_text_maintenance();
        // UI Automation can consume most of a refresh when thousands of
        // labels change. Count publication in the same frame's CPU budget,
        // after any display wait and before the next input sample.
        #[cfg(windows)]
        pane.publish_access();
        pane.core
            .stats
            .add_maintenance(maintenance.elapsed().as_secs_f32() * 1e3);
        if reopen {
            self.reopen_device();
        }
    }

    fn serve_captures(pane: &mut Pane, proxy: Option<&EventLoopProxy<access_bridge::UserEvent>>) {
        // What the app asked to keep of the window (ADR 0055): the frame
        // just finished, drawn again on the process's capture device, so
        // it does not matter whether this one reached the screen. Its
        // `capture` events go out with the frame's others (`after_frame`).
        // A recording is written on a thread of its own, so recording a
        // window costs it a draw and a submit a frame, not a wait for the
        // GPU and the encode; the thread wakes the loop when the file is
        // written, for the frame that answers.
        if !pane.captures.writes_on_thread()
            && let Some(p) = proxy
        {
            let waker = Waker::of(p.clone());
            pane.captures.write_on_thread(move || waker.wake());
        }
        pane.captures.serve(&mut pane.core);
    }

    /// What follows a frame of window `here`, drawn or unseen: what it
    /// declared applied and the events it made routed.
    fn after_frame(&mut self, event_loop: &ActiveEventLoop, here: WindowId) {
        let Some(i) = self.pane_of(here) else { return };
        #[cfg(not(windows))]
        self.panes[i].publish_access();
        // Views can declare windows and window commands too
        // (ui.window, ui.window_command); apply them the same frame
        // they were declared. Likewise the sounds a frame started
        // (audio nodes, ui.play), and the clipboard work a view
        // queued (ui.set_clipboard, ui.request_paste — backlog
        // C33), which until now only an input's drain reached.
        self.apply_menu_actions(event_loop, i);
        self.apply_window_commands(event_loop);
        self.apply_audio();
        // The frame may have closed this very pane.
        let Some(i) = self.pane_of(here) else { return };
        // A new frame can put something else under a still cursor.
        self.panes[i].apply_cursor();
        // A frame can resize the viewport, and can change what sits
        // under a still cursor; route the resulting resize / hover
        // events now rather than with the next input, and run the view
        // again for what they change — unseen, in a window that cannot
        // draw (`Pane::run_for`).
        let pending = self.panes[i].core.take_pending_events();
        // A menu's popup's frame posts nothing that is anybody's.
        if !pending.is_empty() && self.panes[i].menu_pane.is_none() {
            let timed = pending.iter().any(|ev| ev.event == EventKind::Timer);
            self.route_events(pending);
            if let Some(p) = self.panes.get_mut(i) {
                if timed {
                    p.run_for_timer(FrameCause::AFTER_FRAME);
                } else {
                    p.run_for(FrameCause::AFTER_FRAME);
                }
            }
        }
        // A view can open a menu, and a hover a popup's frame resolved can
        // open a submenu, which is a popup of its own: either may open or
        // close windows, and move this one.
        self.pump_menu_popups(event_loop);
        // Windows moves and resizes a window inside its own modal
        // loop, where `about_to_wait` — the pacing that asks for
        // the next frame of an animation — does not run, so a
        // transition froze for as long as the title bar was held
        // (backlog W3). The pane's own timer is what answers that,
        // and this is where it learns whether there is anything to
        // animate; `mod windows_anim` is why it is a timer and not
        // a redraw asked for from right here. Not while the window
        // waits for a device: `about_to_wait` asks it for no
        // animation frames then (RG29), and the timer asked for 64
        // a second, each a view built for no renderer (RG40). The
        // reopen's own `request_redraw` arms it again. Nor while
        // it is minimized (RG45); the restore's `Resized` does.
        #[cfg(target_os = "windows")]
        if let Some(i) = self.pane_of(here)
            && let Some(p) = self.panes.get_mut(i)
        {
            let animating = p.animates_now();
            if let Some(t) = &mut p.anim_timer {
                t.set(animating);
            }
        }
    }

    /// The frames owed to windows that cannot draw (`mod unseen`, backlog
    /// F169), built now — each at most one a `unseen::GAP` — and the
    /// earliest time the loop must wake for one held to its gap.
    fn unseen_frames(
        &mut self,
        event_loop: &ActiveEventLoop,
        now: std::time::Instant,
    ) -> Option<std::time::Instant> {
        let mut wake: Option<std::time::Instant> = None;
        let mut due = Vec::new();
        for pane in &mut self.panes {
            // Back where it draws since it was asked: the drawn frame
            // answers it.
            if pane.can_draw() {
                pane.unseen.answered();
                continue;
            }
            match pane.unseen.poll(now, pane.unseen_grace()) {
                (true, _) => due.push(pane.id),
                (false, Some(at)) => wake = Some(wake.map_or(at, |w| w.min(at))),
                (false, None) => {}
            }
        }
        if due.is_empty() {
            return wake;
        }
        // By id: a frame may close a window, and with it move the rest.
        for id in due {
            if let Some(i) = self.pane_of(id) {
                self.frame(i, false);
                self.after_frame(event_loop, id);
                // The hidden view may itself have scheduled the next
                // frame. Keep it on the same cadence as a hidden wake.
                if let Some(i) = self.pane_of(id) {
                    let pane = &mut self.panes[i];
                    if pane_deadline(self.epoch, &pane.core).is_some_and(|at| at <= now) {
                        pane.unseen.ask(now);
                    }
                }
            }
        }
        // Routing a private timer may have scheduled a response in any
        // pane, including one already polled or created by the handler.
        self.panes
            .iter()
            .filter(|p| p.unseen.pending())
            .filter_map(|p| p.unseen.deadline(p.unseen_grace()))
            .min()
    }

    /// The device is gone — a driver update or a GPU reset took it, and
    /// every swapchain with it — so one new device is opened, and a
    /// renderer on it for every window, each window's old one dropped
    /// before its new surface is made (DXGI gives a window one flip-model
    /// swapchain). The windows keep their cores: the next frame draws
    /// what the last one would have. A window whose renderer cannot be
    /// made has none, and the device is tried again a second later; a
    /// device that cannot be opened is tried, and said, once a second, not
    /// once a frame. Asked for inside that second, the ask is owed
    /// (`reopen_owed`) and `about_to_wait` makes it when the second is up.
    fn reopen_device(&mut self) {
        let now = std::time::Instant::now();
        if reopen_due(self.reopened, now) > now {
            self.reopen_owed = true;
            return;
        }
        self.reopened = Some(now);
        // Dropped, not leaked: the old swapchain has to be released for
        // DXGI to allow the window a new one (leaked, the new surface's
        // configure fails with "invalid surface").
        for pane in &mut self.panes {
            #[cfg(target_os = "macos")]
            pane.pacer.reset_acquire();
            pane.renderer = None;
            pane.surface_tries = 0;
        }
        self.gpu = None;
        let mut gpu: Option<kui_wgpu::Gpu> = None;
        let options = self.gpu_options();
        for pane in &mut self.panes {
            let px = pane.window.inner_size();
            let made = match &gpu {
                None => pollster::block_on(Self::open_renderer(
                    pane.window.clone(),
                    px.width,
                    px.height,
                    options,
                )),
                Some(gpu) => kui_wgpu::Renderer::new_in_with(
                    gpu,
                    pane.window.clone(),
                    px.width,
                    px.height,
                    pane.backdrop.is_translucent(),
                ),
            };
            match made {
                Ok(mut r) => {
                    r.set_frame_latency(
                        self.frame_latency
                            .unwrap_or(kui_wgpu::DEFAULT_FRAME_LATENCY),
                    );
                    // The window keeps its backdrop where the new surface
                    // takes alpha too; one that will not any more leaves
                    // the window opaque, and says so.
                    if pane.backdrop.is_translucent() && pane.ground.is_none() && !r.transparent() {
                        pane.backdrop = Backdrop::Opaque;
                    }
                    // A wallpaper drawn by kui goes to the new renderer too.
                    if let Some(g) = pane.ground.as_mut() {
                        g.renderer_replaced();
                    }
                    let opened = gpu.is_none();
                    gpu.get_or_insert_with(|| r.gpu().clone());
                    if opened {
                        eprintln!("kui: device reopened");
                    }
                    pane.renderer = Some(r);
                    pane.redraw_for(FrameCause::DEVICE);
                }
                Err(err) => eprintln!("kui: cannot reopen window {}: {err}", pane.id.0),
            }
            pane.awaits_device = pane.renderer.is_none();
        }
        // A window left without a renderer — or every window, when no
        // device would open — is tried again a second from now, whether
        // or not anything asks it for a frame.
        self.reopen_owed = self.panes.iter().any(|p| p.awaits_device);
        // The new device may be another adapter's, with or without the
        // per-channel blend LCD masks need: decided again, for every core,
        // or a core keeps rasterising masks the new pipeline cannot split.
        // Changing AA clears the atlas. Keep it intact for same-frame
        // replay and pending captures until the next view is built.
        if let Some(gpu) = &gpu {
            let wanted = aa_under(wanted_text_aa(self.text_aa), self.backdrop);
            let on = subpixel_on(wanted, gpu.dual_source());
            if on != self.subpixel {
                self.subpixel = on;
                for pane in &mut self.panes {
                    pane.pending_subpixel = Some(on);
                }
            }
        }
        self.gpu = gpu;
    }
}

/// Which bar `pump_menu_bar` last handed the platform.
#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppliedBar {
    /// The standard bar: no window declared one, or the front
    /// window draws its own declaration and the platform's is the standard.
    Standard,
    /// A window's declaration, at that revision.
    Declared(WindowId, u64),
}

impl ApplicationHandler<access_bridge::UserEvent> for DynShell<'_> {
    /// The loop woke, and why — in a recording (ADR 0058, decision 5).
    fn new_events(&mut self, _event_loop: &ActiveEventLoop, cause: winit::event::StartCause) {
        use winit::event::StartCause;
        let Some(core) = self.panes.first_mut().map(|p| &mut p.core) else {
            return;
        };
        if !core.perf_measuring() {
            return;
        }
        let by = match cause {
            StartCause::ResumeTimeReached { .. } => "timer",
            StartCause::WaitCancelled { .. } => "event",
            StartCause::Poll => "poll",
            StartCause::Init => "init",
        };
        core.note_loop(kui_core::LoopNote::Woke(by));
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if !self.panes.is_empty() || self.opened {
            return;
        }
        self.opened = true;
        // KUI_WINDOW=WxH overrides the initial size (useful for testing).
        let size = std::env::var("KUI_WINDOW")
            .ok()
            .and_then(|s| {
                let (w, h) = s.split_once('x')?;
                Some((w.parse().ok()?, h.parse().ok()?))
            })
            .map(|s| clamp_size(s, self.min_size, self.max_size))
            .unwrap_or(self.size);
        let mut attrs = self.window_attrs(&self.title.clone(), size, self.chrome, self.backdrop);
        if let Some((mw, mh)) = self.min_size {
            attrs = attrs.with_min_inner_size(LogicalSize::new(mw, mh));
        }
        if let Some((mw, mh)) = self.max_size {
            attrs = attrs.with_max_inner_size(LogicalSize::new(mw, mh));
        }
        // KUI_WINDOW_AT=X,Y places it, logical px from the screen's top
        // left: the smoke round's `--jobs` cascades its windows by it, so
        // none is wholly covered — a covered window is `Occluded` and
        // presents nothing, and the round counts presents.
        if let Some((x, y)) = std::env::var("KUI_WINDOW_AT").ok().and_then(|s| {
            let (x, y) = s.split_once(',')?;
            Some((x.parse::<f64>().ok()?, y.parse::<f64>().ok()?))
        }) {
            attrs = attrs.with_position(LogicalPosition::new(x, y));
        }
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => return self.fail_open(event_loop, format!("cannot open the window: {e}")),
        };
        self.icon.set_on(&window);
        self.icon.show_in_dock();
        let px = window.inner_size();
        #[cfg(all(windows, feature = "dx11"))]
        let native = self
            .dx11
            .as_mut()
            .is_some_and(|d| d.attach(WindowId::MAIN, &window, self.backdrop.is_translucent()));
        #[cfg(not(all(windows, feature = "dx11")))]
        let native = false;
        let (renderer, backdrop, subpixel) = if native {
            (None, backdrop::apply(&window, true, self.backdrop), true)
        } else {
            #[cfg(all(windows, feature = "dx11"))]
            {
                self.dx11 = None;
            }
            let options = self.gpu_options();
            let open = || {
                pollster::block_on(Self::open_renderer(
                    window.clone(),
                    px.width,
                    px.height,
                    options,
                ))
            };
            // A preselected adapter may not support this surface. Drop it
            // before retrying with the window as a hard requirement.
            let renderer = match self.gpu.take() {
                Some(gpu) => kui_wgpu::Renderer::new_in_with(
                    &gpu,
                    window.clone(),
                    px.width,
                    px.height,
                    options.transparent,
                )
                .or_else(|_| {
                    drop(gpu);
                    open()
                }),
                None => open(),
            };
            let mut renderer = match renderer {
                Ok(r) => r,
                Err(e) => {
                    return self.fail_open(event_loop, format!("cannot draw in the window: {e}"));
                }
            };
            renderer.set_frame_latency(
                self.frame_latency
                    .unwrap_or(kui_wgpu::DEFAULT_FRAME_LATENCY),
            );
            // What shows through it, now that there is a surface to present
            // with alpha (backlog F126); before it is shown.
            let backdrop = backdrop::apply(&window, renderer.transparent(), self.backdrop);
            self.gpu = Some(renderer.gpu().clone());
            let subpixel = renderer.subpixel_text();
            (Some(renderer), backdrop, subpixel)
        };
        // Subpixel text only where the renderer blends per channel; the
        // env var wins over the builder for quick A/B comparisons.
        self.subpixel = subpixel_on(
            aa_under(wanted_text_aa(self.text_aa), self.backdrop),
            subpixel,
        );
        let mut core = self
            .main_core
            .take()
            .expect("the main core is built once, by the launcher");
        core.set_subpixel_text(self.subpixel);
        // A kui-wgpu renderer draws a faded subtree as one picture (ADR
        // 0056).
        core.set_opacity_groups(true);
        core.env.window.id = WindowId::MAIN;
        self.push_pane(
            event_loop,
            WindowId::MAIN,
            WindowConfig::default(),
            WindowId::MAIN,
            self.chrome,
            core,
            window,
            renderer,
            backdrop,
        );
        self.panes[0].applied_title = self.title.clone();
        self.panes[0].applied_min = self.min_size;
        // AppKit can take another turn to deliver the first redraw. Only
        // the standalone main window prefetches a drawable in push_pane.
        // The regular redraw path still owns admission, effects and exit.
        #[cfg(target_os = "macos")]
        if self.panes[0].pacer.first_drawable_ready() && !macos_open::pending() {
            let id = self.panes[0].window.id();
            self.window_event(event_loop, id, WinitWindowEvent::RedrawRequested);
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        id: WinitWindowId,
        event: WinitWindowEvent,
    ) {
        let Some(i) = self.pane_index(id) else { return };
        // The OS events no input comes of, in a recording (ADR 0058,
        // decision 5): what kept the loop awake without the app hearing.
        if i == 0 && self.panes[0].core.perf_measuring() {
            let os = match &event {
                WinitWindowEvent::Moved(_) => Some("moved"),
                WinitWindowEvent::Occluded(_) => Some("occluded"),
                WinitWindowEvent::ThemeChanged(_) => Some("theme"),
                WinitWindowEvent::ScaleFactorChanged { .. } => Some("scale"),
                WinitWindowEvent::Resized(_) => Some("resized"),
                WinitWindowEvent::Focused(_) => Some("focused"),
                _ => None,
            };
            if let Some(kind) = os {
                self.panes[0].core.note_loop(kui_core::LoopNote::Os(kind));
            }
        }
        // Everything but the redraw itself: a redraw is the *answer* to an
        // event, so counting it would make a frame its own reason for the
        // next one and an animation would report activity for ever.
        if !matches!(event, WinitWindowEvent::RedrawRequested) {
            self.saw_event = true;
        }
        {
            let pane = &mut self.panes[i];
            if let Some(bridge) = &mut pane.access {
                bridge.process_event(&pane.window, &event);
            }
        }
        #[cfg(target_os = "macos")]
        if matches!(
            event,
            WinitWindowEvent::Moved(_)
                | WinitWindowEvent::Resized(_)
                | WinitWindowEvent::ScaleFactorChanged { .. }
                | WinitWindowEvent::Focused(_)
                | WinitWindowEvent::Occluded(_)
        ) {
            self.panes[i].displays.forget_zoom();
        }
        match event {
            WinitWindowEvent::CloseRequested => {
                let id = self.panes[i].id;
                self.request_close(event_loop, id);
            }
            // On Windows minimizing and restoring are each a `WM_SIZE`:
            // the first is where the window went dark, the second the
            // frame that brings it back (backlog RG97).
            WinitWindowEvent::Resized(size) => {
                let pane = &mut self.panes[i];
                if let Some(r) = pane.renderer.as_mut() {
                    r.resize(size.width, size.height);
                }
                if let Some(g) = pane.ground.as_mut() {
                    g.moved();
                }
                if pane.minimized() || cfg!(windows) && (size.width == 0 || size.height == 0) {
                    pane.went_dark();
                    pane.redraw_for(FrameCause::RESIZE);
                } else if pane.cause.is_dark() && cfg!(target_os = "windows") {
                    pane.came_back(FrameCause::RESIZE);
                } else {
                    // Elsewhere a window resized while covered is still
                    // covered; `Occluded(false)` is its way back.
                    pane.redraw_for(FrameCause::RESIZE);
                }
            }
            WinitWindowEvent::ScaleFactorChanged { .. } => {
                self.panes[i].redraw_for(FrameCause::SCALE);
            }
            // The wallpaper kui draws behind a window stays put on the
            // screen as the window moves over it (backlog F126); nothing
            // else here cares where the window is.
            WinitWindowEvent::Moved(_) => {
                let pane = &mut self.panes[i];
                if let Some(g) = pane.ground.as_mut() {
                    g.moved();
                    pane.redraw_for(FrameCause::RESIZE);
                }
            }
            WinitWindowEvent::CursorMoved { position, .. } => {
                let pane = &mut self.panes[i];
                let scale = pane.window.scale_factor() as f32;
                let p = Vec2::new(position.x as f32 / scale, position.y as f32 / scale);
                if pane.synthesizes_resize() {
                    pane.resize_edge = pane.resize_edge_at(p);
                }
                if pane.cursor != p {
                    pane.scroll_gesture.pointer_moved();
                }
                pane.cursor = p;
                let from = pane.id;
                self.dispatch(event_loop, i, InputEvent::CursorMoved(p));
                // And then, if this pane is holding a press that a popup
                // joined, the same move again in that popup's coordinates.
                self.retarget_move(event_loop, from, p);
            }
            WinitWindowEvent::CursorLeft { .. } => {
                self.dispatch(event_loop, i, InputEvent::CursorLeft);
            }
            // Files dragged in from the OS, as winit reports them: one
            // event per file and no position (ADR 0031, decision 5).
            // Native receivers deliver positioned batches directly.
            // These are the fallback.
            WinitWindowEvent::HoveredFile(path) => {
                if !self.file_drag_is_overridden(i) {
                    let pane = &mut self.panes[i];
                    pane.file_drag.push(path.to_string_lossy().into_owned());
                    pane.file_drag_pending = Some(false);
                }
            }
            WinitWindowEvent::DroppedFile(path) => {
                if !self.file_drag_is_overridden(i) {
                    let pane = &mut self.panes[i];
                    // A hover batch still waiting in the same turn is the
                    // same files: the drop's list starts over.
                    if pane.file_drag_pending != Some(true) {
                        pane.file_drag.clear();
                    }
                    pane.file_drag.push(path.to_string_lossy().into_owned());
                    pane.file_drag_pending = Some(true);
                }
            }
            WinitWindowEvent::HoveredFileCancelled => {
                if !self.file_drag_is_overridden(i) {
                    let pane = &mut self.panes[i];
                    pane.file_drag.clear();
                    pane.file_drag_pending = None;
                    self.dispatch(event_loop, i, InputEvent::DragCancel);
                }
            }
            // Recorded, not acted on: what a view reads is derived from
            // every window's copy at the end of the batch (`settle_focus`),
            // because focus *moving* is two events and neither alone is the
            // answer.
            WinitWindowEvent::Focused(focused) => {
                self.panes[i].os_focused = focused;
                // A modifier let go elsewhere never comes up here: what
                // was down is forgotten with the keyboard (backlog F108).
                if !focused {
                    self.panes[i].modifier_keys_down.clear();
                    // And so is a key held through a mode change: its
                    // release lands elsewhere, so the IME it was keeping
                    // off is the frame's to decide again.
                    self.panes[i].ime_off_held.clear();
                    self.panes[i].sync_ime();
                }
                // Coming back to the app is the cheap, reliable sign that
                // the user may have been in a settings app: the accent and
                // the reduce-motion setting have no event to subscribe to
                // here, and re-asking costs microseconds against something
                // that happens when a human switches windows.
                if focused {
                    let before = (self.system, self.panes[i].appearance);
                    self.system = system_env::query();
                    // And the window's own setting, in case the platform
                    // changed it without an event while we were away.
                    self.panes[i].appearance = appearance_of(&self.panes[i].window);
                    // A change found this way has no event of its own
                    // behind it, so ask for the frame that reports it:
                    // `begin_frame` turns the difference into a `system`
                    // event, and a host that only draws on input would
                    // otherwise not learn of it until it drew for
                    // something else (F40).
                    if before != (self.system, self.panes[i].appearance) {
                        for p in &self.panes {
                            p.redraw_for(FrameCause::APPEARANCE);
                        }
                    }
                }
            }
            // Covered or uncovered — where the platform says (macOS, X11):
            // uncovered, the window shows what it presented before it was
            // covered, so a frame is owed now (F102); covered, frames the
            // surface skips are not retried.
            // Covered is where a window goes dark, minimized on macOS
            // included, and uncovered where it comes back (RG97).
            WinitWindowEvent::Occluded(covered) => {
                self.panes[i]
                    .retry
                    .occluded(covered, std::time::Instant::now());
                if covered {
                    self.panes[i].went_dark();
                } else {
                    self.panes[i].came_back(FrameCause::OCCLUSION);
                }
            }
            // The theme changing is the other one, and the only one that
            // arrives while the app is in front. The next frame reads the
            // appearance off the window anyway; the redraw is what makes
            // there *be* a next frame in an app that only draws on input.
            WinitWindowEvent::ThemeChanged(theme) => {
                self.panes[i].appearance = theme_appearance(Some(theme));
                self.system = system_env::query();
                self.panes[i].redraw_for(FrameCause::APPEARANCE);
            }
            // The four keyboard events go to `key_target`, which is this
            // pane unless it is lending its keyboard to a non-activating
            // popup. The modifier mirror follows them, or the popup would
            // read a stale Shift.
            WinitWindowEvent::ModifiersChanged(m) => {
                // The keyboard's state is one fact for the pair: the OS
                // delivers the edge to the owner, the target reads it for
                // the keys it borrows, and the owner keeps reading it once
                // the popup is gone — written to the target alone, a Shift
                // released while a menu was up left the owner's next key a
                // Shift chord (AR23).
                let t = self.key_target(i);
                self.panes[i].modifiers = m.state();
                self.panes[t].modifiers = m.state();
                use winit::keyboard::ModifiersKeyState::Pressed;
                let alt = (m.lalt_state() == Pressed, m.ralt_state() == Pressed);
                self.panes[i].alt_held = alt;
                self.panes[t].alt_held = alt;
                let kmods = self.panes[t].kmods();
                self.dispatch(event_loop, t, InputEvent::Modifiers(kmods));
            }
            // Not a press winit made up: on Windows and X11 a window
            // gaining focus is handed a press of every key already held —
            // made in another window or another app — and a key whose
            // press closed a window pressed again in the one beneath it
            // (backlog RG100). The releases it makes up as a window loses
            // focus are kept: they are what lets go of a key a sink held.
            WinitWindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                if !(is_synthetic && event.state == ElementState::Pressed) {
                    let t = self.key_target(i);
                    self.on_key(event_loop, i, t, event)
                }
            }
            WinitWindowEvent::Ime(Ime::Commit(text)) => {
                // Its own channel, not `Text`: a sink hears a commit as a
                // `text` event and a keystroke as a `key` event, once each
                // (backlog C17); a stock editor takes both the same way.
                self.panes[i].preedit_open = false;
                let t = self.key_target(i);
                self.dispatch(event_loop, t, InputEvent::Commit(text));
            }
            WinitWindowEvent::Ime(Ime::Preedit(text, cursor)) => {
                self.panes[i].preedit_open = !text.is_empty();
                let t = self.key_target(i);
                self.dispatch(event_loop, t, InputEvent::Preedit(text, cursor));
            }
            // The IME went away — the frame turned it off (`imeOff`), or
            // the user switched input source — and winit's contract is
            // that a pending preedit is cleared: a composition still open
            // ends without a commit, as an empty preedit, the way an IME
            // that cancels says it.
            WinitWindowEvent::Ime(Ime::Disabled) => {
                if std::mem::take(&mut self.panes[i].preedit_open) {
                    let t = self.key_target(i);
                    self.dispatch(event_loop, t, InputEvent::Preedit(String::new(), None));
                }
            }
            // Force Touch: stage 2 is the deepened press macOS calls a
            // force click. winit reports the whole ramp, and only the
            // *edge* into stage 2 is the gesture — a stage that stays at 2
            // while the finger presses harder is the same click still
            // happening (ADR 0017, decision 6). macOS-only: no other
            // winit backend reports pressure at all.
            WinitWindowEvent::TouchpadPressure { stage, .. } => {
                let pane = &mut self.panes[i];
                let was = std::mem::replace(&mut pane.pressure_stage, stage);
                if stage >= 2 && was < 2 {
                    let at = pane.cursor;
                    self.dispatch(event_loop, i, InputEvent::ForceClick(at));
                }
            }
            WinitWindowEvent::MouseWheel { delta, phase, .. } => {
                let started = phase == winit::event::TouchPhase::Started;
                let pane = &mut self.panes[i];
                let scale = pane.window.scale_factor() as f32;
                let now = std::time::Instant::now();
                // A notch goes in lines, so the core can glide it (ADR 0050).
                let mut lines = None;
                let (d, kind) = match delta {
                    winit::event::MouseScrollDelta::LineDelta(x, y) => {
                        pane.axis_lock.end();
                        lines = Some(Vec2::new(x, y));
                        (
                            Vec2::new(Core::lines_to_px(x), Core::lines_to_px(y)),
                            scroll_gesture::Kind::Line,
                        )
                    }
                    // A trackpad's swipe keeps to its axis (`mod axis_lock`),
                    // and a finger put down begins the next, glide or no
                    // glide (backlog F117).
                    winit::event::MouseScrollDelta::PixelDelta(p) => {
                        if pane.scroll_gesture.phase(phase, now) {
                            pane.axis_lock.end();
                        }
                        (
                            pane.axis_lock
                                .pixel(Vec2::new(p.x as f32 / scale, p.y as f32 / scale), now),
                            scroll_gesture::Kind::Pixel,
                        )
                    }
                };
                // The gesture it is part of keeps the targets it began
                // with (`mod scroll_gesture`, backlog F107).
                if d != Vec2::ZERO {
                    let begins = pane.scroll_gesture.begins(kind, started, now);
                    let ev = match lines {
                        Some(lines) => InputEvent::Wheel { lines, begins },
                        None => InputEvent::ScrollGesture { delta: d, begins },
                    };
                    self.dispatch(event_loop, i, ev);
                } else {
                    pane.scroll_gesture.note(kind, started, now);
                }
            }
            // A trackpad's pinch (backlog F256): the magnification as
            // winit reports it, a gesture from its `Started` on. macOS
            // and iOS only — no other winit backend reports one. The
            // pointer it zooms about is the pane's cursor, which the
            // core already has.
            WinitWindowEvent::PinchGesture { delta, phase, .. } => {
                let begins = phase == winit::event::TouchPhase::Started;
                let delta = delta as f32;
                if begins || (delta != 0.0 && delta.is_finite()) {
                    self.dispatch(event_loop, i, InputEvent::Pinch { delta, begins });
                }
            }
            WinitWindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    WinitButton::Left => MouseButton::Primary,
                    WinitButton::Right => MouseButton::Secondary,
                    WinitButton::Middle => MouseButton::Middle,
                    // `onButton` hears these as `Other`'s code (backlog
                    // F105), so the numbering has to be stable: back,
                    // forward, then whatever the platform reports beyond
                    // them.
                    WinitButton::Back => MouseButton::Other(0),
                    WinitButton::Forward => MouseButton::Other(1),
                    WinitButton::Other(n) => {
                        MouseButton::Other(n.saturating_add(2).min(u8::MAX as u16) as u8)
                    }
                };
                let primary = button == MouseButton::Primary;
                let here = self.panes[i].id;
                // Which pane holds a primary press, for ADR 0009's arming.
                // Set for a consumed press too: the button is down whatever
                // the core was told, and the release below clears it.
                if primary {
                    self.primary_down = (state == ElementState::Pressed).then_some(here);
                    if state == ElementState::Pressed {
                        // A consumed press whose release never arrived — the
                        // window lost the keyboard mid-gesture, say — must
                        // not swallow the next one instead.
                        self.swallowed_press = None;
                    }
                }
                // A press anywhere but inside a popup is "outside" it —
                // the owner's own window included, which is exactly the
                // line a separate surface draws. Reported before the press
                // is dispatched, so an app that stops declaring the popup
                // on the dismissal still sees the click it was dismissed
                // by, the way a modal's dismissal works (ADR 0003).
                //
                // And then a primary press that dismissed a
                // **non-activating** popup is **consumed** — not dispatched
                // to the window it landed in, and its release swallowed with
                // it (ADR 0009 decision 5). The pass-through this replaces
                // claimed to mirror ADR 0003 and had it backwards: under an
                // in-window modal everything outside emits no hit region, so
                // the outside press dismisses and lands on nothing, while a
                // popup's owner is live (ADR 0004 decision 10) and the press
                // dismisses *and* acts. Invisible with click-to-open;
                // decisive with open-on-press, where a press on the open
                // field would otherwise dismiss and reopen in one gesture,
                // and no ordering of the two events lets the app tell that
                // press from the first. An **activating** popup — a tear-off
                // panel — keeps the pass-through, since someone working in a
                // panel beside the app expects a click in the app to act.
                if state == ElementState::Pressed {
                    let mut consumed = false;
                    let mut reached_app = false;
                    for (id, activates) in self.popups_outside(i) {
                        reached_app |= self.dismiss(id, DismissReason::Outside);
                        consumed |= primary && !activates;
                    }
                    if consumed {
                        self.swallowed_press = Some(here);
                        // Choosing in a menu closes it *and* does what it
                        // says: one frame, so this one waits for the host.
                        self.owe_for(reached_app);
                        // The press the core never saw.
                        for p in &self.panes {
                            p.redraw_for(FrameCause::BUTTON);
                        }
                        return;
                    }
                }
                // A press inside a non-activating popup arms that popup for
                // its own release (ADR 0009 decision 4's last paragraph):
                // the OS keeps the drag here whatever it wanders over, so a
                // drag off the top edge and a release on the desktop has to
                // be classified rather than ignored — the measured case in
                // backlog W2. It gets no retargeted moves, having the real
                // ones already.
                if primary
                    && state == ElementState::Pressed
                    && self.panes[i].kind == WindowKind::Popup
                    && !self.panes[i].activates
                    && !self.armed.iter().any(|a| a.id == here)
                {
                    self.armed.push(Armed {
                        id: here,
                        inside: true,
                    });
                }
                if state == ElementState::Released && primary {
                    // The release of a press the driver ate goes with it:
                    // the core never saw the `down`, so nothing should see
                    // this `up`.
                    if self.swallowed_press == Some(here) {
                        self.swallowed_press = None;
                        self.primary_down = None;
                        return;
                    }
                    let at = self.panes[i].cursor;
                    self.classify_release(event_loop, here, at);
                }
                // The frame the classification ran may have closed a window
                // and moved this one down the list.
                let Some(i) = self.pane_of(here) else { return };
                let pane = &mut self.panes[i];
                // A press on the synthesized resize band starts an OS resize
                // instead of reaching the UI.
                if primary
                    && state == ElementState::Pressed
                    && let Some(dir) = pane.resize_edge
                {
                    let _ = pane.window.drag_resize_window(dir);
                    return;
                }
                let ev = match state {
                    ElementState::Pressed => {
                        // Multi-click is the primary button's: a right
                        // press between two left ones does not break the
                        // run, and never counts up one of its own.
                        let clicks = if primary {
                            let now = std::time::Instant::now();
                            let clicks = match pane.last_click {
                                Some((t, p, n))
                                    if now.duration_since(t).as_millis() < MULTI_CLICK_MS
                                        && (p.x - pane.cursor.x).abs() < MULTI_CLICK_SLOP
                                        && (p.y - pane.cursor.y).abs() < MULTI_CLICK_SLOP =>
                                {
                                    // Cycle 1 → 2 → 3 → 1 like most editors.
                                    n % 3 + 1
                                }
                                _ => 1,
                            };
                            pane.last_click = Some((now, pane.cursor, clicks));
                            clicks
                        } else {
                            1
                        };
                        InputEvent::MouseDown { button, clicks }
                    }
                    ElementState::Released => InputEvent::MouseUp { button },
                };
                self.dispatch(event_loop, i, ev);
            }
            WinitWindowEvent::RedrawRequested
                if frame_waits_for_host(self.owed.get(), self.panes[i].deferred_frame) =>
            {
                // What would be painted predates an input the app has been
                // told about and not yet answered — the release of a
                // button, with the count still at its old value. The host
                // asks again the moment its handler has run, and that
                // frame carries both. Never twice running, so nothing here
                // can stop a window painting.
                self.panes[i].deferred_frame = true;
            }
            // A frame asked for while frames run back to back waits for
            // the display, which asks again at the vsync (`mod pacer`).
            WinitWindowEvent::RedrawRequested
                if !self.panes[i].admit_frame(self.proxy.as_ref()) => {}
            WinitWindowEvent::RedrawRequested => {
                self.draw_admitted(event_loop, i);
            }
            _ => {}
        }
        if self.exit_requested {
            self.exit_main(event_loop);
        }
    }

    /// AccessKit's side of the conversation: assistive technology attaching
    /// (send it the tree, and let the view know), detaching, or asking for
    /// an action (input).
    /// The loop's last event: the app's `teardown`, before the process
    /// goes (a Quit from the OS) or `run` returns (the main window
    /// closed).
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.teardown_once();
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: access_bridge::UserEvent) {
        // A wake is the app saying "what `view` shows has changed": every
        // window draws, as after any input. Coalesced by the platform's
        // queue, so a thread waking a thousand times a frame costs one.
        // A wake for later is a deadline, not a frame: the loop sleeps to
        // it in `about_to_wait`.
        if let access_bridge::UserEvent::WakeAt(at) = event {
            self.wake_at = Some(self.wake_at.map_or(at, |w| w.min(at)));
            return;
        }
        #[cfg(target_os = "macos")]
        if let access_bridge::UserEvent::DrawableReady(window) = event {
            self.saw_event = true;
            if let Some(i) = self.pane_index(window)
                && self.panes[i].pacer.drawable_ready()
                && !frame_waits_for_host(self.owed.get(), self.panes[i].deferred_frame)
                && self.panes[i].admit_frame(self.proxy.as_ref())
            {
                self.draw_admitted(event_loop, i);
                if self.exit_requested {
                    self.exit_main(event_loop);
                }
            }
            return;
        }
        self.saw_event = true;
        if matches!(event, access_bridge::UserEvent::Wake) {
            // A named waker's wake reads by its name in the main window's
            // recording (ADR 0058, decision 8).
            for name in take_wake_names() {
                self.core_mut().note_wake(&name);
            }
            self.app.on_wake();
            // Where a window cannot draw, its view runs all the same, at
            // the turn's end and drawn when it is back (`mod unseen`).
            for pane in &mut self.panes {
                pane.run_for(FrameCause::WAKE);
            }
            return;
        }
        // The installed fonts changed: the session scans again, through
        // any one window's core since every window shares it, and the
        // windows draw — each shapes its text again on that frame
        // (`weights_rev`), fallback being free to land on a new face. A
        // signal that found nothing new (a second window's copy of a
        // Windows broadcast) changes nothing and draws nothing.
        if matches!(event, access_bridge::UserEvent::FontsChanged) {
            system_fonts::handled();
            let changed = self
                .panes
                .first_mut()
                .map_or(0, |pane| pane.core.reload_system_fonts());
            if changed > 0 {
                for pane in &self.panes {
                    pane.redraw_for(FrameCause::APPEARANCE);
                }
            }
            return;
        }
        let Some(i) = access_bridge::window_of(&event).and_then(|w| self.pane_index(w)) else {
            return;
        };
        // A file dialog's answer, from the thread that waited on it: the
        // window that asked hears it as input.
        let event = match event {
            access_bridge::UserEvent::Files { paths, .. } => {
                self.dispatch(event_loop, i, InputEvent::Files(paths));
                return;
            }
            other => other,
        };
        let Some(bridge) = &mut self.panes[i].access else {
            return;
        };
        let was_listening = bridge.active();
        let req = bridge.on_event(event);
        // A client attaching or leaving is a fact the view reads
        // (`env.system.assistive`, backlog F48): `sync_env` writes it on
        // the next frame and the core reports it as a `system` event, so
        // the frame has to happen — an app that only redraws on input
        // would otherwise hear it with the next click.
        if bridge.active() != was_listening {
            self.panes[i].redraw_for(FrameCause::APPEARANCE);
        }
        if let Some(req) = req {
            self.dispatch(event_loop, i, InputEvent::Access(req));
        }
        if let Some(pane) = self.panes.get_mut(i) {
            pane.publish_access();
        }
    }

    /// Runs after every event batch (including timer wake-ups): the caret
    /// blink clock, the transition clock, and the audio poll. Any caret
    /// activity re-arms the blink timer with the caret solid; each expiry
    /// toggles the phase and schedules the next. A transition mid-flight
    /// asks for the next frame right away (vsync paces it). While a sound
    /// plays, the loop wakes every `AUDIO_POLL` to notice it finishing.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // A loop taken back from an earlier runner delivered its init
        // events — `resumed` among them — to that runner's shell; this one
        // opens its window from the first turn it gets instead.
        if self.pumped && !self.opened && !self.exit_requested {
            self.resumed(event_loop);
        }
        // The platform's menu comes and goes between turns of the loop, so
        // this is where its answer is collected. The menu bar is handed
        // over and read back from the same place, for the same reason.
        self.pump_native_menu(event_loop);
        self.pump_menu_popups(event_loop);
        self.pump_menu_bar(event_loop);
        self.pump_text_input(event_loop);
        self.pump_file_drag(event_loop);
        self.pump_open_documents(event_loop);
        self.settle_focus();
        self.apply_secure_input();
        self.dismiss_popups_if_deactivated();
        self.poll_audio();
        self.apply_audio();
        let now = std::time::Instant::now();
        let mut deadline: Option<std::time::Instant> = None;
        // A delayed Wayland drop must neither consume nor be consumed
        // by an application wake. Both survive unrelated early pumps.
        #[cfg(target_os = "linux")]
        for pane in &self.panes {
            if let Some(at) = pane.linux_drop.deadline() {
                deadline = Some(deadline.map_or(at, |d| d.min(at)));
            }
        }
        // A frame asked for at a time (backlog F135): by a `Waker` for
        // every window, by a view for its own (`Core::next_frame_at`, on
        // the frame clock, whose origin is `epoch`). Drawn once it is due,
        // and slept to until then.
        // Both reach a window that cannot draw as a frame built and not
        // drawn, as a wake does (`mod unseen`): a time asked for comes
        // round while the window is minimized too.
        if let Some(at) = self.wake_at {
            if at <= now {
                self.wake_at = None;
                for pane in &mut self.panes {
                    pane.run_for(FrameCause::WAKE);
                }
            } else {
                deadline = Some(deadline.map_or(at, |d| d.min(at)));
            }
        }
        for pane in &mut self.panes {
            if pane_deadline(self.epoch, &pane.core).is_some_and(|at| at <= now) {
                pane.run_for_timer(FrameCause::WAKE);
            }
        }
        // The frames those asked of windows that cannot draw, built now;
        // the times their views ask for next are read after them.
        if let Some(at) = self.unseen_frames(event_loop, now) {
            deadline = Some(deadline.map_or(at, |d| d.min(at)));
        }
        // A new device owed (`reopen_owed`): made now if its second is
        // up, and otherwise — or when this try left a window without one —
        // woken for when it is. This deadline is the only thing that
        // brings the loop back to it: a window waiting for a device asks
        // for no frames of its own, below.
        if self.reopen_owed {
            if reopen_due(self.reopened, now) <= now {
                self.reopen_device();
            }
            if self.reopen_owed {
                let at = reopen_due(self.reopened, now);
                deadline = Some(deadline.map_or(at, |d| d.min(at)));
            }
        }
        for pane in &mut self.panes {
            // Not while the window waits for a device: with nothing to
            // present to there is no vsync to pace the frame, and each one
            // would only find the device still owed. Nor while it is
            // minimized or covered (`Pane::animates_now`, RG45, RG98).
            // Nor while the pacer holds one for the display: the link
            // brings that frame back at the next vsync, `overdue` below
            // is the wake if it does not, and asking again in between is
            // held again at once — the loop went round as fast as it
            // could until the vsync came (backlog F103). Nor straight
            // after a frame the surface skipped: that returned at once,
            // with no vsync behind it, and the next is asked for a retry
            // apart instead of on the loop's next turn (`mod retry`).
            if pane.animates_now() && !pane.pacer.holding() {
                match pane.retry.animation_waits(now) {
                    None => pane.request_animation(now),
                    Some(at) => deadline = Some(deadline.map_or(at, |d| d.min(at))),
                }
            }
            // A frame held for a display that stopped firing is drawn
            // anyway once it has waited too long (`mod pacer`).
            if let Some((at, due)) = pane.pacer.overdue(now) {
                if due {
                    pane.redraw_for(FrameCause::OVERDUE);
                } else {
                    deadline = Some(deadline.map_or(at, |d| d.min(at)));
                }
            }
            // A frame the surface skipped asks again — a retry apart, and
            // only so many times (`mod retry`).
            let (ask, wake) = pane.retry.poll(now);
            if ask {
                pane.redraw_for(FrameCause::RETRY);
            }
            if let Some(at) = wake {
                deadline = Some(deadline.map_or(at, |d| d.min(at)));
            }
            // A caret to blink: the stock editor's, or the `caret` a
            // custom editor declares on one of its lines (backlog C35).
            // None, or a solid one (`caret_solid`, F68): the phase is
            // parked on — focused window or not, since the clock owns
            // the phase only of a caret it blinks; what a solid caret
            // looks like without the keyboard (hollow, as a GUI editor's
            // block goes; dimmed; gone) is the view's own reading of
            // `env.focused`, which the hiding below is not a substitute
            // for (RG14 (j), in F68's entry). Caught mid-blink — Escape
            // from insert mode on the off phase — the frame that handled
            // the key read the phase off, so one more is asked for; once,
            // not a loop.
            if !pane.core.has_caret() {
                if !pane.blink_visible {
                    pane.blink_visible = true;
                    pane.core.set_caret_visible(true);
                    pane.redraw_for(FrameCause::CARET);
                }
                pane.blink_deadline = None;
                continue;
            }
            // A caret in a window that does not have the keyboard is not
            // blinking on any platform, and the blink is the one thing in
            // an idle app that asks for a frame twice a second forever: an
            // editor left in the background drew 120 frames a minute for a
            // caret nobody could type into. Hidden rather than parked
            // solid, because solid is what a *focused* field looks like.
            // The caret comes back with the keyboard: `blink_deadline` is
            // cleared here, and a cleared deadline is what the arm below
            // reads as "start blinking", so the first `about_to_wait`
            // after focus returns shows it and re-arms.
            if !pane.core.env.focused {
                if pane.blink_visible {
                    pane.blink_visible = false;
                    pane.core.set_caret_visible(false);
                    pane.redraw_for(FrameCause::CARET);
                }
                pane.blink_deadline = None;
                continue;
            }
            let stamp = pane.core.caret_stamp();
            if stamp != pane.caret_stamp_seen || pane.blink_deadline.is_none() {
                pane.caret_stamp_seen = stamp;
                pane.blink_deadline = Some(now + BLINK_INTERVAL);
                if !pane.blink_visible {
                    pane.blink_visible = true;
                    pane.core.set_caret_visible(true);
                    pane.redraw_for(FrameCause::CARET);
                }
            } else if now >= pane.blink_deadline.unwrap() {
                pane.blink_visible = !pane.blink_visible;
                pane.core.set_caret_visible(pane.blink_visible);
                pane.blink_deadline = Some(now + BLINK_INTERVAL);
                pane.redraw_for(FrameCause::CARET);
            }
            if let Some(d) = pane.blink_deadline {
                deadline = Some(deadline.map_or(d, |e| e.min(d)));
            }
        }
        if self.audio.active() {
            let poll = now + AUDIO_POLL;
            deadline = Some(deadline.map_or(poll, |d| d.min(poll)));
        }
        // An output device nothing has used for `AUDIO_IDLE_CLOSE` is let
        // go: it is a real-time thread the OS keeps calling, and it is what
        // an idle app that owns a sound spends its whole CPU on. The wake
        // this schedules is the point — under `ControlFlow::Wait` a truly
        // idle app is never called again, so without a deadline the close
        // would be scheduled and never run.
        if self.audio.holds_device() {
            if !self.audio.active() && self.audio_touch.elapsed() >= AUDIO_IDLE_CLOSE {
                self.audio.close();
            }
            if self.audio.holds_device() {
                // Either it is still in use (wake when the hold expires) or
                // the close found it mid-open (ask again shortly).
                let at = (self.audio_touch + AUDIO_IDLE_CLOSE).max(now + AUDIO_POLL);
                deadline = Some(deadline.map_or(at, |d| d.min(at)));
            }
        }
        // A batch that carried an event has left a redraw asked for, so the
        // shell wants pumping at once to present it — and a driver reading
        // this is also being told that the window is in use, which is the
        // one thing it cannot work out from the events *it* was handed.
        if self.take_woken() {
            deadline = Some(now);
        }
        self.next_deadline = deadline;
        // A due time was already handled above. Only future times should
        // wake winit again while the requested redraw is pending.
        for pane in &self.panes {
            if let Some(at) = frame_deadline(self.epoch, &pane.core).filter(|at| *at > now) {
                deadline = Some(deadline.map_or(at, |d| d.min(at)));
            }
        }
        // The loop goes to sleep, in a recording (ADR 0058, decision 5).
        let for_ms = deadline.map(|d| d.saturating_duration_since(now).as_secs_f64() * 1e3);
        if self.panes.first().is_some_and(|p| p.core.perf_measuring()) {
            self.core_mut()
                .note_loop(kui_core::LoopNote::Sleep { for_ms });
        }
        for pane in &mut self.panes {
            let _ = pane.core.perf_drain();
        }
        event_loop.set_control_flow(match deadline {
            Some(d) => ControlFlow::WaitUntil(d),
            None => ControlFlow::Wait,
        });
    }
}

fn pane_deadline(epoch: std::time::Instant, core: &Core) -> Option<std::time::Instant> {
    if core.has_next_frame_timer() {
        Some(epoch)
    } else {
        frame_deadline(epoch, core)
    }
}

// A finite JS or Lua number can exceed both Duration and the platform's
// range of Instants. Such a deadline cannot wake this process.
fn frame_deadline(epoch: std::time::Instant, core: &Core) -> Option<std::time::Instant> {
    let secs = core.next_frame_at().filter(|s| s.is_finite())?;
    epoch.checked_add(std::time::Duration::try_from_secs_f64(secs.max(0.)).ok()?)
}

// Re-exported so apps can reach the renderer without depending on kui-wgpu.
pub use kui_wgpu::{RenderError, Renderer, wgpu};

/// `KUI_LOSE_DEVICE=SECS`, read once: when after launch to pretend the
/// device was lost (`Shell::redraw`), or never.
fn lose_device_at() -> Option<f64> {
    static AT: std::sync::OnceLock<Option<f64>> = std::sync::OnceLock::new();
    *AT.get_or_init(|| std::env::var("KUI_LOSE_DEVICE").ok()?.parse().ok())
}

/// Desktop and headless share replay eligibility, settlement and timing.
/// A replay can itself cross a lazy breakpoint. Finish that retry before
/// either driver presents the resulting display list.
fn build_app_frame(
    app: &mut dyn App,
    core: &mut Core,
    extensions: &mut Extensions,
    previous: &mut Option<u64>,
    viewport: Size,
    scale: f32,
    started: std::time::Instant,
) -> (f32, f32) {
    let elapsed_ms = || started.elapsed().as_secs_f32() * 1e3;
    let state = app.view_state();
    if state.is_some()
        && state == *previous
        && extensions.roots_unchanged_for(core.env.window.id)
        && core.reframe(viewport, scale)
        && !core.rerun_owed()
    {
        return (0., elapsed_ms());
    }
    let mut view_ms = None;
    core.build_settled(viewport, scale, Some(extensions), |ui| {
        app.view(ui);
        view_ms.get_or_insert_with(elapsed_ms);
    });
    *previous = app.view_state();
    let view_ms = view_ms.unwrap_or_default();
    (view_ms, elapsed_ms() - view_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_timer_deadlines_follow_replacement_and_cancellation_between_pumps() {
        use std::time::{Duration, Instant};
        let epoch = Instant::now();
        let mut core = Core::new();
        core.set_time(100.);
        core.after("host", 250., Value::Null);
        assert_eq!(
            frame_deadline(epoch, &core),
            Some(epoch + Duration::from_millis(100250))
        );
        core.at("host", 101., Value::Null);
        assert_eq!(
            frame_deadline(epoch, &core),
            Some(epoch + Duration::from_secs(101))
        );
        core.cancel_timer("host");
        assert_eq!(frame_deadline(epoch, &core), None);
        core.next_frame("host", Value::Null);
        assert_eq!(pane_deadline(epoch, &core), Some(epoch));
        core.cancel_timer("host");
        assert_eq!(pane_deadline(epoch, &core), None);
        core.at("host", f64::MAX, Value::Null);
        assert_eq!(frame_deadline(epoch, &core), None);
    }

    #[test]
    fn replay_settles_a_lazy_crossing_before_presentation() {
        #[derive(Default)]
        struct Branch(usize);
        impl App for Branch {
            fn view_state(&self) -> Option<u64> {
                Some(1)
            }
            fn view(&mut self, ui: &mut Ui<'_>) {
                self.0 += 1;
                ui.configure_root(NodeSpec::row().fill());
                ui.leaf_keyed(
                    "pulse",
                    NodeSpec::row()
                        .size(20., 20.)
                        .transition_with(Transition::ms(1000.))
                        .keyframes(vec![Keyframe::default().at(0.5).width(100.)]),
                );
                ui.lazy_with(
                    LazySpec::needs(Needs::w(120.)).on_query(Value::str("lazy")),
                    |ui| {
                        ui.leaf_keyed("wide", NodeSpec::row().size(80., 20.));
                    },
                )
                .fallback(|ui| {
                    ui.leaf_keyed("small", NodeSpec::row().size(30., 20.));
                });
            }
        }
        let mut core = Core::new();
        let mut app = Branch::default();
        let mut extensions = Extensions::new();
        let mut state = None;
        let mut draw = |core: &mut Core, now| {
            core.set_time(now);
            build_app_frame(
                &mut app,
                core,
                &mut extensions,
                &mut state,
                Size::new(200., 100.),
                1.,
                std::time::Instant::now(),
            );
            app.0
        };
        draw(&mut core, 0.);
        let calls = draw(&mut core, 0.05);
        assert_eq!(draw(&mut core, 0.1), calls, "a replay skipped the view");
        assert!(core.key_of("wide").is_some());
        core.take_pending_events();
        assert_eq!(draw(&mut core, 0.5), calls + 1, "one settling build");
        assert!(core.key_of("small").is_some());
        assert!(!core.rerun_owed());
        assert_eq!(
            core.take_pending_events()
                .iter()
                .filter(|e| e.event == EventKind::Query)
                .count(),
            1
        );
    }

    #[test]
    fn extension_updates_in_either_window_invalidate_the_shared_view_without_a_timer() {
        use std::{cell::RefCell, rc::Rc};
        struct Deck(Rc<RefCell<Vec<WindowId>>>);
        impl Extension for Deck {
            fn name(&self) -> &str {
                "deck"
            }
            fn view(&mut self, _: &kui_core::Instance<'_>, _: &mut Ui<'_>) -> Result<(), String> {
                Ok(())
            }
            fn on_event(&mut self, ev: &UiEvent) -> Vec<kui_core::Value> {
                self.0.borrow_mut().push(ev.window);
                Vec::new() // The Lua app updates its model without emitting to the runner.
            }
        }
        let updates = Rc::new(RefCell::new(Vec::new()));
        let mut shell = app("deck")
            .diagnostics(false)
            .extensions(vec![Box::new(Deck(updates.clone()))])
            .dyn_shell(Empty);
        assert!(
            !shell.route_events(Vec::new()),
            "idle routing should not request frames"
        );
        for window in [WindowId::MAIN, WindowId(2)] {
            let mut ev = UiEvent::declared(
                kui_core::EventKind::Click,
                kui_core::OriginId(1),
                kui_core::Key(1),
                None,
                kui_core::Value::Null,
            );
            ev.window = window;
            let changed = shell.route_events(vec![ev]);
            assert_eq!(updates.borrow().last(), Some(&window));
            assert!(
                changed,
                "an extension update from {window:?} must schedule the other window immediately"
            );
            shell.deferred_events = true;
            shell.owe_for(changed);
            assert!(
                shell.owed.replace(false),
                "deferred hosts must also wake for extension updates"
            );
        }
    }

    /// `KUI_WHEEL` reads a preset's name or up to three numbers, the rest
    /// at the standard feel's; anything else is nothing.
    #[test]
    fn kui_wheel_reads_a_preset_or_numbers() {
        use kui_core::WheelFeel;
        let s = WheelFeel::STANDARD;
        assert_eq!(parse_wheel_feel("brisk"), Some(WheelFeel::BRISK));
        assert_eq!(parse_wheel_feel("SWIFT"), Some(WheelFeel::SWIFT));
        assert_eq!(
            parse_wheel_feel("56"),
            Some(WheelFeel { line_px: 56.0, ..s })
        );
        assert_eq!(
            parse_wheel_feel("56, 0.25"),
            Some(WheelFeel {
                line_px: 56.0,
                response: 0.25,
                ..s
            })
        );
        assert_eq!(
            parse_wheel_feel("56,0.25,0.7"),
            Some(WheelFeel {
                line_px: 56.0,
                response: 0.25,
                kick: 0.7,
            })
        );
        for bad in ["", "turbo", "1,2,3,4", "56,fast"] {
            assert_eq!(parse_wheel_feel(bad), None, "{bad:?}");
        }
    }

    /// `KUI_EDGE_SCROLL` reads a preset's name or up to seven numbers,
    /// the rest at the standard feel's; anything else is nothing.
    #[test]
    fn kui_edge_scroll_reads_a_preset_or_numbers() {
        use kui_core::EdgeScrollFeel;
        let s = EdgeScrollFeel::STANDARD;
        assert_eq!(parse_edge_scroll_feel("brisk"), Some(EdgeScrollFeel::BRISK));
        assert_eq!(
            parse_edge_scroll_feel(" GENTLE "),
            Some(EdgeScrollFeel::GENTLE)
        );
        assert_eq!(
            parse_edge_scroll_feel("72"),
            Some(EdgeScrollFeel { zone_px: 72.0, ..s })
        );
        assert_eq!(
            parse_edge_scroll_feel("72, 600, 1.5"),
            Some(EdgeScrollFeel {
                zone_px: 72.0,
                speed_px_s: 600.0,
                curve: 1.5,
                ..s
            })
        );
        assert_eq!(
            parse_edge_scroll_feel("40,800,3,1,4,6000,12"),
            Some(EdgeScrollFeel {
                zone_px: 40.0,
                speed_px_s: 800.0,
                curve: 3.0,
                ramp_secs: 1.0,
                ramp_max: 4.0,
                cap_px_s: 6000.0,
                pull_back_px: 12.0,
            })
        );
        for bad in ["", "turbo", "1,2,3,4,5,6,7,8", "60,fast"] {
            assert_eq!(parse_edge_scroll_feel(bad), None, "{bad:?}");
        }
    }

    struct Empty;
    impl App for Empty {
        fn view(&mut self, _ui: &mut Ui<'_>) {}
    }

    /// An app that borrows is still an app: the runner is compiled once
    /// against `Shell<dyn App + 'a>`, and neither `run` nor
    /// `open` asks for `'static`. Checked by the compiler alone: a loop
    /// cannot be built on a test's worker thread.
    #[test]
    fn an_app_that_borrows_still_runs() {
        struct Borrowing<'a>(&'a str);
        impl App for Borrowing<'_> {
            fn view(&mut self, ui: &mut Ui<'_>) {
                ui.text(self.0, TextStyle::new(12.0));
            }
        }
        let title = String::from("t");
        let _run = || app("t").run(Borrowing(&title));
        let _open = || {
            let mut runner = app("t").open(Borrowing(&title))?;
            let Borrowing(s) = runner.app_mut();
            assert_eq!(*s, "t");
            Ok::<_, Box<dyn std::error::Error>>(())
        };
    }

    /// `App::teardown` runs once, whichever of the runner's ends comes
    /// first and however many come after:
    /// `retire` — what a pump returning false, `request_exit` and the
    /// runner's drop all reach — and `teardown_once` itself, which is what
    /// the loop's `exiting` calls. The runner is built without a loop
    /// here: winit builds its loop on the main thread only, and a test
    /// runs on a worker.
    #[test]
    fn teardown_runs_once_across_retire_and_drop() {
        use std::cell::Cell;
        use std::rc::Rc;
        struct Counting(Rc<Cell<u32>>);
        impl App for Counting {
            fn view(&mut self, _ui: &mut Ui<'_>) {}
            fn teardown(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }
        let count = Rc::new(Cell::new(0));
        let runner_of = |app: Counting| PumpRunner {
            state: PumpState {
                event_loop: None,
                alive: true,
                pumps: 0,
                woken_pumps: 0,
            },
            shell: std::mem::ManuallyDrop::new(super::app("t").diagnostics(false).shell(app)),
        };
        let mut runner = runner_of(Counting(count.clone()));
        assert_eq!(count.get(), 0, "nothing before the end");
        runner.request_exit();
        assert_eq!(count.get(), 0, "asking is not the end");
        runner.retire();
        assert_eq!(count.get(), 1, "retiring is");
        assert!(!runner.state.alive);
        runner.retire();
        runner.shell_mut().teardown_once();
        assert_eq!(count.get(), 1, "once, however many ends come after");
        drop(runner);
        assert_eq!(
            count.get(),
            1,
            "the drop retires again, and it is still once"
        );

        // The drop alone — a runner let go of while alive — is an end too.
        let count = Rc::new(Cell::new(0));
        drop(runner_of(Counting(count.clone())));
        assert_eq!(count.get(), 1);
    }

    /// A turn whose batch saw an event is counted once, and the flag is
    /// taken with it: left set, every quiet turn after the first event
    /// would count, and a test reading `woken_pumps` would
    /// see the desktop in every idle second. Driven through `tally`, the
    /// step each pump ends with, since `about_to_wait` — which sets the
    /// flag — needs a live loop, and winit builds one on the main thread
    /// only.
    #[test]
    fn a_woken_turn_is_counted_once() {
        let mut runner = PumpRunner {
            state: PumpState {
                event_loop: None,
                alive: true,
                pumps: 0,
                woken_pumps: 0,
            },
            shell: std::mem::ManuallyDrop::new(super::app("t").diagnostics(false).shell(Empty)),
        };
        let tally = |r: &mut PumpRunner<Empty>| r.state.tally(&mut **r.shell);
        tally(&mut runner);
        assert_eq!(runner.woken_pumps(), 0, "a quiet turn is not woken");
        runner.shell_mut().woke = true;
        tally(&mut runner);
        assert_eq!(runner.woken_pumps(), 1);
        assert!(!runner.shell().woke, "taken by the turn that counted it");
        tally(&mut runner);
        tally(&mut runner);
        assert_eq!(
            runner.woken_pumps(),
            1,
            "and the quiet turns after it are quiet"
        );
    }

    /// A pump that saw an event reports the window in use for every turn
    /// it takes until the runner counts it (backlog RG169): built against
    /// the macOS 27 SDK, AppKit draws the event's redraw inside the same
    /// pump and the loop waits a second time, with nothing in that batch.
    /// The turn after the count is quiet again, and a loop that owns itself
    /// — whose `woke` nobody takes — is never kept awake by it.
    #[test]
    fn a_pump_that_saw_an_event_stays_woken_until_counted() {
        let mut runner = PumpRunner {
            state: PumpState {
                event_loop: None,
                alive: true,
                pumps: 0,
                woken_pumps: 0,
            },
            shell: std::mem::ManuallyDrop::new(super::app("t").diagnostics(false).shell(Empty)),
        };
        runner.shell_mut().pumped = true;
        assert!(
            !runner.shell_mut().take_woken(),
            "a quiet turn reports nothing"
        );
        runner.shell_mut().saw_event = true;
        assert!(
            runner.shell_mut().take_woken(),
            "the turn that saw the event"
        );
        assert!(
            runner.shell_mut().take_woken(),
            "and the turn after the redraw, in the same pump"
        );
        runner.state.tally(&mut **runner.shell);
        assert_eq!(runner.woken_pumps(), 1, "counted once");
        assert!(!runner.shell_mut().take_woken(), "the next pump is quiet");

        let mut owned: Box<DynShell<'_>> = super::app("t").diagnostics(false).shell(Empty);
        owned.saw_event = true;
        assert!(owned.take_woken());
        assert!(
            !owned.take_woken(),
            "a loop that owns itself is not kept awake"
        );
    }

    /// A frame waits only for an answer that is actually owed, and never
    /// twice running — the bound that keeps a stream of input, or a
    /// platform modal loop the host cannot interrupt, from stopping the
    /// window altogether.
    /// A press and a release finish something the core drew; a pointer
    /// moving and a wheel turning do not, and a frame that waited on those
    /// would cost a drag half its frames.
    #[test]
    fn only_a_discrete_input_is_worth_waiting_for() {
        assert!(input_completes(&InputEvent::mouse_down(1)));
        assert!(input_completes(&InputEvent::mouse_up()));
        assert!(input_completes(&InputEvent::Text("x".into())));
        assert!(!input_completes(&InputEvent::CursorMoved(Vec2::ZERO)));
        assert!(!input_completes(&InputEvent::Scroll(Vec2::ZERO)));
        assert!(!input_completes(&InputEvent::CursorLeft));
    }

    #[test]
    fn a_frame_never_waits_twice_running() {
        assert!(frame_waits_for_host(true, false));
        assert!(!frame_waits_for_host(true, true));
        assert!(!frame_waits_for_host(false, false));
        assert!(!frame_waits_for_host(false, true));
    }

    /// The default is an app that answers inside `on_event`; only a host
    /// driving the loop itself opts out.
    #[test]
    fn deferred_events_is_opt_in() {
        assert!(!app("t").deferred_events);
        assert!(app("t").deferred_events().deferred_events);
    }

    #[test]
    fn clamp_size_honors_each_bound() {
        let bounds = (Some((400.0, 300.0)), Some((1200.0, 900.0)));
        assert_eq!(
            clamp_size((800.0, 600.0), bounds.0, bounds.1),
            (800.0, 600.0)
        );
        assert_eq!(
            clamp_size((100.0, 100.0), bounds.0, bounds.1),
            (400.0, 300.0)
        );
        assert_eq!(
            clamp_size((4000.0, 4000.0), bounds.0, bounds.1),
            (1200.0, 900.0)
        );
        // Per-axis, and unbounded sides pass through untouched.
        assert_eq!(
            clamp_size((100.0, 4000.0), bounds.0, bounds.1),
            (400.0, 900.0)
        );
        assert_eq!(clamp_size((10.0, 10.0), None, None), (10.0, 10.0));
        // A max below the min loses to it, as the platforms resolve it.
        assert_eq!(
            clamp_size((800.0, 600.0), Some((500.0, 500.0)), Some((200.0, 200.0))),
            (500.0, 500.0)
        );
    }

    #[test]
    fn diagnostics_follow_the_build_unless_told_otherwise() {
        assert_eq!(
            app("t").dyn_shell(Empty).core_mut().diagnostics(),
            cfg!(debug_assertions)
        );
        assert!(
            app("t")
                .diagnostics(true)
                .dyn_shell(Empty)
                .core_mut()
                .diagnostics()
        );
        assert!(
            !app("t")
                .diagnostics(false)
                .dyn_shell(Empty)
                .core_mut()
                .diagnostics()
        );
    }

    /// `Launcher::core`: what the host registered on the
    /// core it hands over is the window's, its session is the app's, and
    /// what the launcher was told still lands on top, in order.
    #[test]
    fn a_handed_core_is_the_main_window_s_and_its_session_the_app_s() {
        let session = Session::new();
        let mut core = Core::new_in(&session);
        core.set_devtools(true);
        core.set_native_menus(false);
        let image = core.resources.add_image(1, 1, vec![0; 4]);
        let mut shell = app("t").diagnostics(false).core(core).dyn_shell(Empty);
        assert!(shell.session.is(&session), "the session came along");
        assert!(shell.core_mut().devtools(), "the devtools door held");
        assert!(!shell.core_mut().native_menus(), "so did the menus one");
        assert!(
            !shell.core_mut().diagnostics(),
            "the launcher's own setting lands after"
        );
        assert_eq!(
            shell.core_mut().resources.image_size(image),
            Some((1, 1)),
            "a resource the host registered draws in the window"
        );

        // `setup_core` runs on the handed core, last.
        let mut core = Core::new();
        core.set_devtools(true);
        let mut shell = app("t")
            .core(core)
            .setup_core(|c| c.set_devtools(false))
            .dyn_shell(Empty);
        assert!(!shell.core_mut().devtools());
    }

    /// `Launcher::devtools_key` is the `set_devtools_key` door in builder
    /// form: the chord lands on the main window's core before its first
    /// frame, and the default stands for an app that never asked.
    #[test]
    fn the_devtools_chord_is_the_launcher_s_to_respell() {
        let mut shell = app("t").diagnostics(false).dyn_shell(Empty);
        assert_eq!(shell.core_mut().devtools_key().spelling(), "ctrl+shift+i");
        let mut shell = app("t")
            .diagnostics(false)
            .devtools_key(Accel::parse("f12").unwrap())
            .dyn_shell(Empty);
        assert_eq!(shell.core_mut().devtools_key().spelling(), "f12");
    }

    /// An icon from a PNG's bytes (backlog F138), and bytes that are not
    /// one refused with the reason.
    #[test]
    fn launcher_takes_an_icon_from_a_png() {
        let img = image::RgbaImage::from_pixel(16, 16, image::Rgba([10, 20, 30, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let l = app("t").try_icon_bytes(png.get_ref()).unwrap();
        assert!(l.icon.is_some());
        let e = app("t").try_icon_bytes(b"not a png").err().unwrap();
        assert!(e.starts_with("an icon: not an image"), "{e}");
    }

    /// The app id is kept as given, the last call wins, and an empty one
    /// is none (backlog F172).
    #[test]
    fn launcher_keeps_the_app_id_and_an_empty_one_is_none() {
        assert_eq!(app("t").app_id, None);
        let l = app("t").app_id("org.example.Notes");
        assert_eq!(l.app_id.as_deref(), Some("org.example.Notes"));
        assert_eq!(l.app_id("").app_id, None);
    }

    #[test]
    fn launcher_clamps_the_initial_size_into_the_bounds() {
        let shell = app("t")
            .size(320.0, 240.0)
            .min_size(640.0, 480.0)
            .dyn_shell(Empty);
        assert_eq!(shell.size, (640.0, 480.0));
        assert_eq!(shell.min_size, Some((640.0, 480.0)));

        let shell = app("t")
            .size(1600.0, 1200.0)
            .max_size(800.0, 600.0)
            .dyn_shell(Empty);
        assert_eq!(shell.size, (800.0, 600.0));
        assert_eq!(shell.max_size, Some((800.0, 600.0)));

        // Builder order is irrelevant: the clamp happens once, at `shell`.
        let shell = app("t")
            .min_size(640.0, 480.0)
            .size(320.0, 240.0)
            .dyn_shell(Empty);
        assert_eq!(shell.size, (640.0, 480.0));
    }

    /// A device that will not open is tried once a second (RG29): the
    /// first ask runs at once, an ask inside the second after a try waits
    /// for the second to be up — the instant `about_to_wait` sleeps until,
    /// not a frame asked for every turn — and one after it runs at once.
    #[test]
    fn a_reopen_waits_out_the_second_after_the_last_try() {
        let now = std::time::Instant::now();
        assert_eq!(reopen_due(None, now), now, "the first try is at once");
        let recent = now - std::time::Duration::from_millis(300);
        assert_eq!(
            reopen_due(Some(recent), now),
            recent + REOPEN_INTERVAL,
            "inside the second: woken when it is up"
        );
        assert!(reopen_due(Some(recent), now) > now, "and not before");
        let old = now - std::time::Duration::from_secs(5);
        assert_eq!(reopen_due(Some(old), now), now, "past it: at once");
        let edge = now - REOPEN_INTERVAL;
        assert_eq!(reopen_due(Some(edge), now), now, "at it: at once");
    }

    /// A surface refused frame after frame while its reopen waits (RG30):
    /// retried `SURFACE_TRIES` times, then given up — said once — and the
    /// count saturates rather than wrapping back into retries or, in a
    /// debug build, panicking, however many frames input asks for.
    #[test]
    fn a_refused_surface_is_retried_then_given_up_once_and_the_count_saturates() {
        let mut tries = 0u8;
        let answers: Vec<Refused> = (0..1000).map(|_| surface_refused(&mut tries)).collect();
        let retries = SURFACE_TRIES as usize;
        assert!(answers[..retries].iter().all(|a| *a == Refused::Retry));
        assert_eq!(answers[retries], Refused::GiveUp { say: true });
        assert!(
            answers[retries + 1..]
                .iter()
                .all(|a| *a == Refused::GiveUp { say: false }),
            "given up, and said only the once"
        );
        assert_eq!(tries, u8::MAX);
    }

    #[test]
    fn explicit_latency_is_distinct_from_the_adaptive_default() {
        let auto = app("auto").frame_latency;
        assert_eq!(wanted_frame_latency(auto, None), None);
        assert_eq!(wanted_frame_latency(auto, Some("0")), None);
        assert_eq!(wanted_frame_latency(auto, Some(" 1 ")), Some(1));
        let fixed = app("fixed").frame_latency(1).frame_latency;
        assert_eq!(wanted_frame_latency(fixed, None), Some(1));
        assert_eq!(wanted_frame_latency(fixed, Some("2")), Some(2));
        assert_eq!(app("min").frame_latency(0).frame_latency, Some(1));
    }

    /// Subpixel text follows the device it is drawn on (RG32): asked for
    /// or left to `Auto`, it is on only where the device blends per
    /// channel — so a reopen onto an adapter without dual-source blending
    /// turns it off — and grayscale asked for is grayscale everywhere.
    #[test]
    fn subpixel_text_is_decided_by_each_device() {
        assert!(subpixel_on(TextAa::Auto, true));
        assert!(!subpixel_on(TextAa::Auto, false));
        assert!(subpixel_on(TextAa::Subpixel, true));
        assert!(!subpixel_on(TextAa::Subpixel, false));
        assert!(!subpixel_on(TextAa::Grayscale, true));
        assert!(!subpixel_on(TextAa::Grayscale, false));
    }

    /// Over a backdrop `Auto` is grayscale (backlog F126): an LCD mask is
    /// a blend against pixels the window cannot see. What the app named
    /// stands, and an opaque window keeps `Auto`.
    #[test]
    fn a_backdrop_takes_auto_to_grayscale() {
        assert_eq!(aa_under(TextAa::Auto, Backdrop::Opaque), TextAa::Auto);
        for b in [Backdrop::Transparent, Backdrop::Blur, Backdrop::Tinted] {
            assert_eq!(aa_under(TextAa::Auto, b), TextAa::Grayscale);
            assert_eq!(aa_under(TextAa::Subpixel, b), TextAa::Subpixel);
        }
        assert!(!subpixel_on(aa_under(TextAa::Auto, Backdrop::Tinted), true));
    }

    /// An app that never asked opens its device as it always did: no
    /// transparent surfaces, so on Windows the swapchain on the window's
    /// handle it always had.
    #[test]
    fn only_a_backdrop_opens_a_transparent_device() {
        let shell = app("plain").dyn_shell(Empty);
        assert!(!shell.gpu_options().transparent);
        let shell = app("glass").backdrop(Backdrop::Blur).dyn_shell(Empty);
        assert!(shell.gpu_options().transparent);
    }
}
