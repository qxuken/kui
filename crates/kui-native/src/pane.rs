//! One window of the runner: the `Pane` — its OS surface, renderer, `Core`
//! and per-window input state — with the env sync that keeps its core's
//! facts current and the two small translations (appearance, cursor icon)
//! a pane makes between winit and the core. Split off `lib.rs` as a pure
//! move; the shell in `lib.rs` owns the list of panes.

use super::*;
use winit::keyboard::PhysicalKey;

/// winit's display queries cross into Core Graphics. In particular, a
/// variable refresh display can need a temporary CVDisplayLink just to
/// obtain the nominal rate. Reuse a window's reading until AppKit reports
/// a new display configuration or a window crossing between screens.
#[cfg(target_os = "macos")]
mod displays {
    use super::*;
    use std::sync::{
        Once,
        atomic::{AtomicU64, Ordering},
    };

    fn generation() -> u64 {
        static GENERATION: AtomicU64 = AtomicU64::new(1);
        static INSTALL: Once = Once::new();
        INSTALL.call_once(|| {
            use objc2_app_kit::{
                NSApplicationDidChangeScreenParametersNotification,
                NSWindowDidChangeBackingPropertiesNotification,
                NSWindowDidChangeScreenNotification,
            };
            use objc2_foundation::{NSNotification, NSNotificationCenter};

            let center = NSNotificationCenter::defaultCenter();
            let changed = block2::RcBlock::new(|_: std::ptr::NonNull<NSNotification>| {
                GENERATION.fetch_add(1, Ordering::Relaxed);
            });
            // SAFETY: no object or queue restriction. The notification
            // center keeps this observer for the process lifetime and
            // its callback touches only a static atomic on any thread.
            unsafe {
                for name in [
                    NSApplicationDidChangeScreenParametersNotification,
                    NSWindowDidChangeScreenNotification,
                    NSWindowDidChangeBackingPropertiesNotification,
                ] {
                    let _ = center.addObserverForName_object_queue_usingBlock(
                        Some(name),
                        None,
                        None,
                        &changed,
                    );
                }
            }
        });
        GENERATION.load(Ordering::Relaxed)
    }

    #[derive(Default)]
    pub(crate) struct Reading {
        generation: u64,
        hz: Option<f32>,
        names: Vec<String>,
        zoom: Option<(bool, bool)>,
    }

    impl Reading {
        fn update(&mut self, generation: u64, query: impl FnOnce() -> (Option<f32>, Vec<String>)) {
            if self.generation != generation {
                self.forget_zoom();
                (self.hz, self.names) = query();
                // A just-opened or unplugged screen may have no reading.
                // Retry next frame even if no further notification comes.
                if self.hz.is_some() && !self.names.is_empty() {
                    self.generation = generation;
                }
            }
        }

        pub(crate) fn forget_zoom(&mut self) {
            self.zoom = None;
        }

        /// AppKit computes the standard frame on every isZoomed call.
        /// A worker wake or animation by itself cannot change the geometry.
        /// Movement, resize, display changes, focus, occlusion, constraints
        /// and zoom commands invalidate the reading independently. Always
        /// ask again on an OS redraw or a wake mixed with other events.
        pub(super) fn maximized(
            &mut self,
            cause: FrameCause,
            fullscreen: bool,
            query: impl FnOnce() -> bool,
        ) -> bool {
            if matches!(cause, FrameCause::OWED | FrameCause::WAKE)
                && let Some((previous, zoom)) = self.zoom
                && previous == fullscreen
            {
                return zoom;
            }
            let zoom = query();
            self.zoom = Some((fullscreen, zoom));
            zoom
        }

        pub(super) fn sync(&mut self, window: &Window, core: &mut Core) {
            self.update(generation(), || (refresh_hz(window), display_names(window)));
            core.env.refresh_hz = self.hz;
            if core.display_names != self.names {
                core.display_names.clone_from(&self.names);
            }
        }
    }

    #[test]
    fn a_wake_or_animation_alone_can_reuse_zoom() {
        let mut reading = Reading::default();
        reading.update(1, || (Some(60.), vec!["A".into()]));
        assert!(reading.maximized(FrameCause::OWED, false, || true));
        assert!(reading.maximized(FrameCause::OWED, false, || panic!("unchanged window")));
        assert!(
            !reading.maximized(FrameCause::OWED, true, || false),
            "entered fullscreen"
        );
        assert!(
            reading.maximized(FrameCause::OWED, false, || true),
            "left fullscreen"
        );
        assert!(
            !reading.maximized(FrameCause::NONE, false, || false),
            "non-animation frame"
        );
        assert!(!reading.maximized(FrameCause::WAKE, false, || panic!("worker wake")));
        assert!(reading.maximized(FrameCause::WAKE | FrameCause::RESIZE, false, || true));
        reading.forget_zoom();
        assert!(
            !reading.maximized(FrameCause::WAKE, false, || false),
            "changed geometry"
        );
        reading.update(2, || (Some(60.), vec!["B".into()]));
        assert!(
            reading.maximized(FrameCause::WAKE, false, || true),
            "changed screen"
        );
    }

    #[test]
    fn refresh_displays_on_screen_changes_and_retry_incomplete_queries() {
        let mut reading = Reading::default();
        reading.update(1, || (Some(60.), vec!["A".into()]));
        reading.update(1, || panic!("unchanged display"));
        reading.update(2, || (None, vec!["B".into()]));
        assert_eq!(reading.hz, None);
        reading.update(2, || (Some(120.), Vec::new()));
        reading.update(2, || (Some(120.), vec!["B".into()]));
        reading.update(2, || panic!("already read the new display"));
        assert_eq!(reading.hz, Some(120.));
        assert_eq!(reading.names, ["B"]);
    }
}

pub(super) fn refresh_hz(window: &Window) -> Option<f32> {
    window
        .current_monitor()
        .and_then(|m| m.refresh_rate_millihertz())
        .map(|mhz| mhz as f32 / 1000.0)
}

fn display_names(window: &Window) -> Vec<String> {
    window
        .available_monitors()
        .enumerate()
        .map(|(i, m)| m.name().unwrap_or_else(|| format!("Display {}", i + 1)))
        .collect()
}

/// Everything about a pane the driver owns and the app only reads: the
/// display's refresh rate, the four OS settings, whether assistive
/// technology is listening, and what kind of window this is.
///
/// Written here rather than only before a frame because a host that drives
/// its own loop runs its view before the first one — Node's `runWindowed`
/// renders as soon as the window exists — and a view that read these off a
/// core nothing had filled in got the defaults: appearance unknown, no
/// refresh rate, `custom_chrome` false in an app that draws its own
/// titlebar. It is also the frame the user actually sees in an app that
/// only redraws on input, since nothing re-runs a view that nothing asked
/// a question of.
pub(crate) fn sync_env(
    pane: &mut Pane,
    system: &system_env::Queried,
    pinned: SystemEnv,
    audio: AudioEnv,
) {
    let window = &pane.window;
    let chrome = pane.chrome;
    #[cfg(target_os = "macos")]
    if chrome == Chrome::Custom {
        macos_chrome::sync_toolbar(window);
        // Fullscreen hides the lights. Re-measure on return as AppKit
        // restores the toolbar; a creation-time rect stays stale forever.
        pane.native_controls = window
            .fullscreen()
            .is_none()
            .then(|| macos_chrome::native_controls(window));
        // Keep the windowed strip height in fullscreen, even though its
        // keep-out area is gone.
        if let Some(r) = pane.native_controls {
            pane.core.set_platform_titlebar_h(Some(r.h));
        }
    }
    #[cfg(target_os = "macos")]
    pane.displays.sync(window, &mut pane.core);
    #[cfg(not(target_os = "macos"))]
    {
        pane.core.env.refresh_hz = refresh_hz(window);
        pane.core.display_names = display_names(window);
    }
    // All four settings are event-driven rather than re-asked here: the
    // appearance arrives on `ThemeChanged` (and is read once when the
    // window is created), the other three were asked of the OS in `mod
    // system_env`. Taking focus back re-asks both, which covers a
    // change the platform did not report.
    pane.core.env.system = system_reading(
        pane.appearance,
        system,
        pinned,
        // Not a setting but the same shape of fact: whether an
        // accessibility client has asked this window for its tree. The
        // bridge is the one place that knows, and a pane without one (the
        // `accesskit` feature off) cannot tell (backlog F48).
        pane.access
            .as_ref()
            .map_or(Assistive::Unknown, |b| b.assistive()),
    );
    let fullscreen = window.fullscreen().is_some();
    #[cfg(target_os = "macos")]
    let maximized = pane
        .displays
        .maximized(pane.cause.noted.get(), fullscreen, || window.is_maximized());
    #[cfg(not(target_os = "macos"))]
    let maximized = window.is_maximized();
    pane.core.env.window = WindowEnv {
        id: pane.id,
        custom_chrome: chrome != Chrome::Native,
        maximized,
        fullscreen,
        // The runner's own record of the level it set — winit has no
        // getter, so a level the OS dropped afterwards is not seen (backlog
        // AR49) — and false on a platform without a level whatever was
        // asked of it.
        always_on_top: pane.applied_on_top && pane.level_supported,
        native_controls: pane.native_controls,
        backdrop: pane.backdrop,
    };
    // One device per app, so every pane reads the same state; per-frame
    // because the driver opens it off-thread and closes it when idle, and
    // both of those happen between frames.
    pane.core.env.audio = audio;
}

/// What a window's views read as `env.system`: the OS's four settings —
/// the appearance off the window, the other three from `system_env` —
/// with what the app pinned laid over them (`Launcher::system`).
/// Being applied here, in the write that happens before every frame,
/// is what makes the pin hold: a reading pushed into `core.env` from
/// anywhere else would be gone by the next `sync_env`, which is why a
/// window has no `set_env`. The fields the app left unknown are still the
/// OS's, so a real change to one of them still arrives — and the `system`
/// event that reports it carries the pin, since the event is the reading.
pub(crate) fn system_reading(
    appearance: Appearance,
    queried: &system_env::Queried,
    pinned: SystemEnv,
    assistive: Assistive,
) -> SystemEnv {
    pinned.over(SystemEnv {
        appearance,
        accent: queried.accent,
        motion: queried.motion,
        locale: queried.locale,
        assistive,
        contrast: queried.contrast,
    })
}

/// A window's OS light/dark setting, as `env.system.appearance`.
///
/// winit answers on macOS and Windows and returns `None` on X11 and on
/// Wayland without an override — and `None` is `Unknown`, which is the
/// reading saying nobody could tell rather than a guessed `Light`.
pub(crate) fn appearance_of(window: &Window) -> Appearance {
    theme_appearance(window.theme())
}

/// The same, from the theme `WindowEvent::ThemeChanged` carries — the
/// event says what it changed to, so nothing has to ask again.
pub(crate) fn theme_appearance(theme: Option<winit::window::Theme>) -> Appearance {
    match theme {
        Some(winit::window::Theme::Light) => Appearance::Light,
        Some(winit::window::Theme::Dark) => Appearance::Dark,
        None => Appearance::Unknown,
    }
}

/// What a frame's `always_on_top` ask does to the window's level: the
/// level to set now, or `None` when the window already has it — so the
/// call reaches the OS once per change and never per frame. `applied` is
/// the runner's record of the level (`Pane::applied_on_top`), updated
/// here. A popup's level is its own: it opened `AlwaysOnTop` by
/// construction and stays there whatever its frame — or its owner's —
/// declares, since an owner pinned above everything with a dropdown
/// lowered under it is the visible defect a naive apply-to-every-window
/// would ship.
pub(crate) fn level_change(
    kind: WindowKind,
    want: bool,
    applied: &mut bool,
) -> Option<winit::window::WindowLevel> {
    if kind == WindowKind::Popup || want == *applied {
        return None;
    }
    *applied = want;
    Some(if want {
        winit::window::WindowLevel::AlwaysOnTop
    } else {
        winit::window::WindowLevel::Normal
    })
}

/// What a frame's `option_as_alt` ask does to the window:
/// the setting to hand winit now, or `None` when the window already has
/// it — so the call reaches the OS once per change and never per frame,
/// the level's rule. `applied` is the runner's record
/// (`Pane::applied_option_as_alt`), updated here. Every window starts at
/// winit's default, which is `None`, so an app that never declares it
/// never makes the call.
pub(crate) fn option_as_alt_change(
    want: kui_core::OptionAsAlt,
    applied: &mut kui_core::OptionAsAlt,
) -> Option<kui_core::OptionAsAlt> {
    if want == *applied {
        return None;
    }
    *applied = want;
    Some(want)
}

/// What a frame's `ime_off` ask does to the window: whether to turn the
/// input method off (`Some(true)`) or back on (`Some(false)`), or `None`
/// when the window already has it — once per change, never per frame, the
/// level's rule. `applied` is the runner's record (`Pane::applied_ime_off`),
/// updated here. Every window opens with its IME allowed, so an app that
/// never declares it never makes the call.
pub(crate) fn ime_off_change(want: bool, applied: &mut bool) -> Option<bool> {
    if want == *applied {
        return None;
    }
    *applied = want;
    Some(want)
}

/// Turns `window`'s input method off or back on. Off, a composition the
/// user had open is dropped first, so the IME's own window closes with
/// it; winit's `Ime::Disabled` then ends it in the view.
pub(crate) fn apply_ime_off(window: &Window, off: bool) {
    #[cfg(target_os = "macos")]
    if off {
        crate::gui::macos_text_input::discard_marked_text(window);
    }
    window.set_ime_allowed(!off);
}

/// The held-key record behind `Pane::ime_off_held`: a press made with the
/// IME off is recorded, its release forgets it, a repeat changes nothing.
/// Returns whether the record emptied — the moment the IME may come back.
pub(crate) fn note_ime_key(
    held: &mut Vec<PhysicalKey>,
    ime_off: bool,
    key: PhysicalKey,
    pressed: bool,
    repeat: bool,
) -> bool {
    if pressed {
        if ime_off && !repeat && !held.contains(&key) {
            held.push(key);
        }
        return false;
    }
    let before = held.len();
    held.retain(|k| *k != key);
    before > 0 && held.is_empty()
}

/// Whether the Option key held for this press is Alt under the window's
/// applied setting: an Option down on a side it covers.
/// winit has already given such a press the layout's unmodified character
/// in place of the composed one; this is what keeps that character from
/// being typed as text too — an Option that is Alt types nothing, as
/// Control types nothing. `held` is which Options are down, left and
/// right, as winit's own reading says (`Pane::alt_held`) — the one its
/// rewrite of the press was decided on.
pub(crate) fn option_is_alt(applied: kui_core::OptionAsAlt, held: (bool, bool)) -> bool {
    use kui_core::KeyLocation::{Left, Right};
    (held.0 && applied.covers(Left)) || (held.1 && applied.covers(Right))
}

/// Whether the window's platform has a level to set: every backend winit
/// 0.30 supports here but Wayland, which the raw handle tells apart from
/// X11 on the one target that builds both.
pub(crate) fn level_supported(window: &Window) -> bool {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    !matches!(
        window.window_handle().map(|h| h.as_raw()),
        Ok(RawWindowHandle::Wayland(_))
    )
}

pub(crate) fn cursor_icon(shape: CursorShape) -> CursorIcon {
    match shape {
        CursorShape::Default => CursorIcon::Default,
        CursorShape::Text => CursorIcon::Text,
        CursorShape::Pointer => CursorIcon::Pointer,
        CursorShape::Grab => CursorIcon::Grab,
        CursorShape::Grabbing => CursorIcon::Grabbing,
        CursorShape::NotAllowed => CursorIcon::NotAllowed,
        CursorShape::EwResize => CursorIcon::EwResize,
        CursorShape::NsResize => CursorIcon::NsResize,
        CursorShape::NwseResize => CursorIcon::NwseResize,
        CursorShape::NeswResize => CursorIcon::NeswResize,
    }
}

/// One window: the OS surface, its renderer, its `Core`, and every piece
/// of input state that belongs to a window rather than to the app — the
/// cursor, the click counter, the caret blink, the resize band, the cursor
/// icon last set, the accessibility adapter. The main window is the pane
/// with `WindowId::MAIN`; the rest are what frames declared.
pub(crate) struct Pane {
    pub(crate) id: WindowId,
    /// What kind of surface this is, from the `Open` that created it. A
    /// [`WindowKind::Popup`] is the one the runner treats differently after
    /// it is open: it takes the owner's keys while it is up, and Escape or
    /// a press anywhere else asks it to go away.
    pub(crate) kind: WindowKind,
    /// The window whose frame declared this one — itself for the main
    /// window, and for a popup the surface its anchor was measured against
    /// and whose keyboard it borrows.
    pub(crate) owner: WindowId,
    /// Whether it took OS focus when it opened. False is the popup default
    /// and what makes the borrowing necessary.
    pub(crate) activates: bool,
    /// Who draws this window's chrome: the launcher's choice for the
    /// app's windows, [`Chrome::Native`] for the devtools' own — which
    /// the core declares and nothing in the app draws a titlebar for.
    pub(crate) chrome: Chrome,
    /// What shows through this window, as the platform gave it
    /// (`backdrop::apply`, backlog F126): what `env.window.backdrop`
    /// reports, and whether a frame is cleared to nothing rather than to
    /// the theme's `bg`. `Opaque` for every window of an app that never
    /// asked, and for a popup and the devtools' window of one that did.
    pub(crate) backdrop: Backdrop,
    /// The wallpaper kui draws as the window's ground, where the backdrop
    /// is kui's own (`mod ground`); `None` everywhere else.
    pub(crate) ground: Option<crate::gui::ground::Ground>,
    /// What keeps the OS's effect alive for as long as the window (a
    /// Linux compositor's blur objects).
    pub(crate) _backdrop_keep: Option<Box<dyn std::any::Any>>,
    /// The keep-out rect `env.window.native_controls` reports: measured
    /// from the window before each frame (`macos_chrome`), on the one
    /// platform whose custom chrome keeps controls of the OS's over the
    /// content. `None` in fullscreen, everywhere else, and under native chrome.
    pub(crate) native_controls: Option<Rect>,
    #[cfg(target_os = "macos")]
    pub(super) displays: displays::Reading,
    /// The main window only: the minimum inner size last handed to the
    /// OS — the launcher's, plus what a docked devtools pane takes
    /// (`Core::devtools_inset`), re-applied when either changes.
    pub(crate) applied_min: Option<(f64, f64)>,
    /// A popup's anchor as its `Open` carried it, in the **owner's** logical
    /// coordinates: the rect an `onLayout` node reported. `popup_position`
    /// turned it into a screen position once; classifying the release needs it
    /// again, to tell a release on the field that opened the menu from a
    /// release on nothing. Zero-sized for a window that is not a popup, and
    /// so a rect nothing lands in.
    pub(crate) anchor: Rect,
    /// A non-activating popup only: whether the keyboard has already been
    /// asked back for since this window last took it. One request per
    /// acquisition — the ask is advisory, so repeating it every batch until
    /// the platform agrees would be a request storm.
    pub(crate) handed_back: bool,
    /// Whether the OS says *this* window holds the keyboard — what winit
    /// last reported, before the borrowing in [`Shell::settle_focus`] is
    /// applied. `core.env.focused`, which is what a view reads, is derived
    /// from every pane's copy of this and is not always the same answer.
    pub(crate) os_focused: bool,
    /// The OS light/dark setting for *this* window, read once when it was
    /// created and thereafter from `WindowEvent::ThemeChanged`, which
    /// carries the new theme. Per-window because it is: winit reports a
    /// theme per surface, and an app may override one.
    pub(crate) appearance: Appearance,
    pub(crate) core: Core,
    /// Retire the native drop receiver before releasing its window.
    #[cfg(target_os = "linux")]
    pub(crate) linux_drop: crate::gui::linux_drop::Target,
    pub(crate) window: Arc<Window>,
    /// The wgpu renderer. Absent while the shell presents via D3D11 and
    /// during recovery from device loss (`Shell::reopen_device`).
    pub(crate) renderer: Option<kui_wgpu::Renderer>,
    /// Frames in a row the surface refused for being configured wrong,
    /// each answered by configuring it to the window's size again; past
    /// `SURFACE_TRIES`, the device is reopened instead. Saturating: while
    /// that reopen waits out its second, every frame input asks for is
    /// refused again and counted, and the count has nowhere to go but
    /// back to zero when a frame lands or a new renderer is made.
    pub(crate) surface_tries: u8,
    /// This window's last frame asked for a new device (`Shell::
    /// reopen_owed`) and has not been given a renderer on one since.
    /// Nothing it draws can land until then, so an animation in it does
    /// not ask for frames — the reopen asks when it has made one.
    pub(crate) awaits_device: bool,
    /// Apply a replacement GPU's AA policy before building the next list.
    pub(crate) pending_subpixel: Option<bool>,
    /// Last title actually set on the window; views declare per frame and
    /// we only touch the window on change.
    pub(crate) applied_title: String,
    /// Whether the window's level is `AlwaysOnTop` as far as this runner
    /// has asked: the frame declares per frame, and
    /// [`level_change`] touches the window only when this differs. A popup
    /// opens at that level and stays there — its owner's ask never
    /// reaches it — so it starts true.
    pub(crate) applied_on_top: bool,
    /// Whether the platform has a window level at all. winit documents
    /// `set_window_level` as unsupported on Wayland and every level as "a
    /// hint to the OS"; a runner there still asks, harmlessly, and reports
    /// `env.window.always_on_top` false however often the app asks — which
    /// is the case the report exists for.
    pub(crate) level_supported: bool,
    /// Which Option keys are Alt on this window as far as this runner has
    /// told winit: the frame declares per frame, and
    /// [`option_as_alt_change`] touches the window only when this differs.
    /// Kept on every platform, called on macOS only.
    pub(crate) applied_option_as_alt: kui_core::OptionAsAlt,
    /// Whether this window's input method is off as far as this runner
    /// has told winit; [`ime_off_change`] touches the window only when
    /// the frame's ask differs.
    pub(crate) applied_ime_off: bool,
    /// Keys that went down while this window's IME was off and are still
    /// held. Turning the IME back on under one hands its repeats to an
    /// input method that never saw the press: on a Mac, press-and-hold
    /// opens its accent picker over them while winit still forwards each
    /// one as typed — a modal editor's held `i`, whose first press is the
    /// switch to insert mode, typed `iiii` under the picker. So the IME
    /// stays off until the last of these comes up, and a held key keeps
    /// repeating as it began.
    pub(crate) ime_off_held: Vec<PhysicalKey>,
    /// Whether the key target was last told of a composition still open —
    /// a non-empty preedit since the last commit or empty one — so the
    /// IME going away mid-composition ends it with an empty preedit, and
    /// going away with nothing open says nothing.
    pub(crate) preedit_open: bool,
    pub(crate) modifiers: ModifiersState,
    /// The modifier keys down in this window, by side — what a modifier
    /// key's release reads its own bit from while its twin is still held
    /// (`Pane::modifier_key`).
    pub(crate) modifier_keys_down: Vec<crate::gui::keys::HeldModifier>,
    /// Which Option keys are down, left and right, from winit's
    /// `ModifiersChanged` — the device-dependent flags of the event on
    /// macOS, which winit rewrites a press under Option-as-Alt by, and
    /// which it sends before the first key after the window comes back
    /// with an Option already held. Mirrored to a popup
    /// borrowing the keyboard as `modifiers` is.
    pub(crate) alt_held: (bool, bool),
    /// Time of the last titlebar press, for double-click maximize. Not on
    /// a Mac, where the press's own click count says.
    #[cfg(not(target_os = "macos"))]
    pub(crate) last_titlebar_press: Option<std::time::Instant>,
    pub(crate) close_hides: bool,
    pub(crate) hidden_by_app: bool,
    /// Last cursor position (logical px), for multi-click distance checks.
    pub(crate) cursor: Vec2,
    /// The last Force Touch stage this window reported (0 none, 1 a
    /// press, 2 a force click). Kept so only the *edge* into 2 counts:
    /// AppKit reports the whole ramp, many events a press.
    pub(crate) pressure_stage: i64,
    /// The trackpad swipe under way and the axis it keeps to (`mod
    /// axis_lock`).
    pub(crate) axis_lock: crate::gui::axis_lock::AxisLock,
    /// Where the scroll gesture under way began, for the core's latch
    /// (`mod scroll_gesture`).
    pub(crate) scroll_gesture: crate::gui::scroll_gesture::Gesture,
    /// The paths winit's per-file drag events built this batch, and
    /// whether the batch was a drop (`Some(true)`), a hover
    /// (`Some(false)`) or nothing (`None`) — dispatched at the batch's
    /// end. Unused where the platform override answers.
    pub(crate) file_drag: Vec<String>,
    pub(crate) file_drag_pending: Option<bool>,
    #[cfg(windows)]
    pub(crate) ole_drop: Option<crate::gui::windows_drop::Target>,
    /// Last primary press: time, position, and its click count.
    pub(crate) last_click: Option<(std::time::Instant, Vec2, u8)>,
    /// Caret blink phase mirror + next toggle time; the clock lives here,
    /// the core only stores the visible flag.
    pub(crate) blink_visible: bool,
    pub(crate) blink_deadline: Option<std::time::Instant>,
    pub(crate) caret_stamp_seen: u64,
    /// Resize edge currently under the cursor (undecorated windows only).
    pub(crate) resize_edge: Option<ResizeDirection>,
    /// Cursor icon last set on the window, so a shape that did not change
    /// costs nothing.
    pub(crate) cursor_icon: CursorIcon,
    /// A frame the surface skipped, owed until one lands (`mod retry`):
    /// the window's first, and any after it that an occluded or timed-out
    /// acquire dropped. See the `Skip` arm of [`Shell::redraw`].
    pub(crate) retry: crate::gui::retry::Retry,
    /// The stills and the recording the app asked of this window (ADR
    /// 0055), served after every frame it draws; a recording running when
    /// the window goes is written as it drops.
    pub(crate) captures: crate::Captures,
    /// Whether the last redraw this pane was asked for was let wait for
    /// the host's answer (`Launcher::deferred_events`). It is what bounds
    /// the wait to a single frame: never two in a row, so no stream of
    /// input and no platform modal loop can stop this window painting.
    pub(crate) deferred_frame: bool,
    /// Why the runner asked this window for a frame since its last one
    /// began: handed to the core before the view runs,
    /// where it joins the input the core recorded itself. A `Cell`, since
    /// most of the places that ask hold the pane shared.
    pub(crate) cause: Causes,
    /// Whether a redraw draws now or waits for the display (`mod pacer`).
    pub(crate) pacer: crate::gui::pacer::Pacer,
    /// The frames built for this window while it cannot draw, and not
    /// drawn (`mod unseen`).
    pub(crate) unseen: crate::gui::unseen::Unseen,
    /// What the app's [`crate::App::view_state`] said after the last
    /// frame built with its view (backlog C138).
    pub(crate) view_state: Option<u64>,
    /// This window is a context menu's popup, or one of its submenus'
    /// (`mod menu_popup`, backlog F210): its frame is the menu and no
    /// view, and what its core says goes back to the window the menu is
    /// in. `None` for every window the app declared.
    pub(crate) menu_pane: Option<crate::gui::menu_popup::MenuPane>,
    /// A window kept off the screen until its first frame is presented
    /// (`menu_popup::cloak`), so it never shows the OS's empty surface.
    pub(crate) cloaked: bool,
    /// The platform accessibility bridge.
    pub(crate) access: Option<access_bridge::Bridge>,
    /// Windows: the timer that keeps an animation running while the modal
    /// move/resize loop owns the message pump (`mod windows_anim`).
    #[cfg(target_os = "windows")]
    pub(crate) anim_timer: Option<windows_anim::AnimTimer>,
    /// Windows: answers WM_NCHITTEST from the frame's chrome regions, which
    /// enables snap layouts + native caption behavior over drawn controls.
    #[cfg(target_os = "windows")]
    pub(crate) nc: Option<windows_nc::NcHitTest>,
}

fn ime_off_wanted(core: &Core, held: &[PhysicalKey]) -> bool {
    core.ime_off() || !held.is_empty() || (cfg!(target_os = "macos") && core.ime_rect().is_none())
}

impl Pane {
    /// Whether this window's IME should be off now: the frame asked, a key
    /// pressed while it was off is still down (`ime_off_held`), or on macOS
    /// there is no focused caret to compose at. The last keeps AppKit from
    /// showing its input-source bubble at the window's default text origin.
    pub(crate) fn ime_off_wanted(&self) -> bool {
        ime_off_wanted(&self.core, &self.ime_off_held)
    }

    /// Applies [`Self::ime_off_wanted`] to the window if it changed —
    /// for the moments between frames that can change it: the last held
    /// key coming up, the keyboard going away.
    pub(crate) fn sync_ime(&mut self) {
        if let Some(off) = ime_off_change(self.ime_off_wanted(), &mut self.applied_ime_off) {
            apply_ime_off(&self.window, off);
        }
    }

    /// Records a key event against [`Self::ime_off_held`], and gives the
    /// IME back when the last key held from under it comes up and the
    /// frame no longer asks for it off.
    pub(crate) fn note_ime_key(&mut self, key: PhysicalKey, pressed: bool, repeat: bool) {
        if note_ime_key(
            &mut self.ime_off_held,
            self.applied_ime_off,
            key,
            pressed,
            repeat,
        ) {
            self.sync_ime();
        }
    }

    /// Whether the window is minimized, on Windows: an animation there
    /// asks for no frames, where it built every one at the display's rate
    /// into a surface nobody could see (RG45). Restoring the window is a
    /// `WM_SIZE`, whose `Resized` asks for the frame that picks the
    /// animation up where its clock has got to. False elsewhere: macOS
    /// says a miniaturized window is covered (`Occluded`), and
    /// [`Self::animates_now`] reads that.
    pub(crate) fn minimized(&self) -> bool {
        cfg!(target_os = "windows") && self.window.is_minimized() == Some(true)
    }

    /// Whether the window's animation asks for its next frame: it is
    /// animating, and where it could be seen — not waiting for a device
    /// (RG40), not minimized on Windows (RG45), and not dark, covered or
    /// minimized where the platform says so (`Occluded`, macOS and X11).
    /// A dark window's every frame is skipped by its surface, and nothing
    /// presented meant nothing paced the next: macOS drew 2 800 skipped
    /// frames a second from the minimize until it stopped delivering
    /// redraws. The frame that brings the window back
    /// ([`Self::came_back`]) picks the animation up where its clock has
    /// got to.
    pub(crate) fn animates_now(&self) -> bool {
        self.core.animating() && !self.awaits_device && !self.minimized() && !self.cause.is_dark()
    }

    /// Asks for a frame, and says why: `why` is among the
    /// reasons the frame is handed (`Core::frame_cause`).
    pub(crate) fn redraw_for(&self, why: FrameCause) {
        self.cause.note(why);
        #[cfg(target_os = "macos")]
        if why
            .intersects(FrameCause::WAKE | FrameCause::CARET | FrameCause::KEY | FrameCause::BUTTON)
        {
            self.pacer.prepare_input();
        }
        self.window.request_redraw();
    }

    /// Whether a frame asked of this window now would be drawn: it is not
    /// minimized on Windows, where no redraw comes (RG45), nor dark where
    /// the platform says so (`Occluded`).
    pub(crate) fn can_draw(&self) -> bool {
        !self.minimized() && !self.cause.is_dark()
    }

    /// Asks for the frame the app's own work runs in (`unseen::ASKS`: a
    /// wake, a time the view asked for, the answer to the last frame's
    /// events): drawn where the window can draw, and where it cannot,
    /// built at a turn's end and not drawn (`mod unseen`, backlog F169) —
    /// at once when minimized on Windows, where no redraw comes, and
    /// elsewhere only if the redraw asked for here does not come within
    /// `unseen::GAP`.
    pub(crate) fn run_for(&mut self, why: FrameCause) {
        debug_assert!(
            crate::gui::unseen::ASKS.contains(why),
            "not an unseen frame's reason"
        );
        if self.can_draw() {
            self.redraw_for(why);
            return;
        }
        if self.minimized() {
            self.cause.note(why);
        } else {
            self.redraw_for(why);
        }
        self.unseen.ask(std::time::Instant::now());
    }

    /// A timer can rearm itself every frame. Requesting an OS redraw on
    /// a dark surface can run it without vsync while redraws still arrive.
    /// Let the paced unseen build handle both expiry and its response.
    pub(crate) fn run_for_timer(&mut self, why: FrameCause) {
        if self.can_draw() {
            self.redraw_for(why);
        } else {
            self.cause.note(why);
            self.unseen.ask(std::time::Instant::now());
        }
    }

    /// How long an unseen frame waits for a redraw the platform may yet
    /// deliver (`Unseen::poll`): not at all for a window minimized on
    /// Windows, which is delivered none.
    pub(crate) fn unseen_grace(&self) -> std::time::Duration {
        if self.minimized() {
            std::time::Duration::ZERO
        } else {
            crate::gui::unseen::GAP
        }
    }

    /// The window is back where it draws, from where it was dark
    /// ([`Causes::came_back`]): asks for the frame that says `why`, which
    /// answers what an unseen frame was still held for.
    pub(crate) fn came_back(&mut self, why: FrameCause) {
        self.cause.came_back(why);
        self.unseen.answered();
        self.window.request_redraw();
    }

    pub(crate) fn went_dark(&mut self) {
        self.cause.went_dark();
        #[cfg(target_os = "macos")]
        self.pacer.reset_acquire();
    }

    /// A continuing animation can wait for the display link directly.
    /// Other frames take the usual redraw path, including during resize.
    pub(crate) fn request_animation(&mut self, _now: std::time::Instant) {
        self.cause.note(FrameCause::OWED);
        #[cfg(target_os = "macos")]
        {
            let px = self.window.inner_size();
            self.pacer.refresh_rate(self.core.env.refresh_hz);
            if self.pacer.hold_animation(_now, (px.width, px.height)) {
                return;
            }
        }
        self.window.request_redraw();
    }

    /// Whether a redraw draws now or waits for the display (`mod pacer`).
    pub(crate) fn admit_frame(
        &mut self,
        _proxy: Option<&winit::event_loop::EventLoopProxy<crate::gui::access_bridge::UserEvent>>,
    ) -> bool {
        self.pacer.refresh_rate(self.core.env.refresh_hz);
        #[cfg(target_os = "macos")]
        if self.can_draw() {
            self.pacer
                .attach_acquire(self.renderer.as_ref(), &self.window, _proxy);
        }
        let px = self.window.inner_size();
        self.pacer
            .admit(std::time::Instant::now(), (px.width, px.height))
    }

    /// Inner size in logical px plus the scale factor.
    pub(crate) fn size(&self) -> (Size, f32) {
        self.logical_size(self.window.inner_size())
    }

    pub(super) fn logical_size(&self, size: winit::dpi::PhysicalSize<u32>) -> (Size, f32) {
        let scale = self.window.scale_factor() as f32;
        (
            Size::new(size.width as f32 / scale, size.height as f32 / scale),
            scale,
        )
    }

    /// This window as retargeting sees it (`retarget::Surface`): where its
    /// client area sits on the screen in **physical** pixels, its scale, and
    /// its logical size. `None` when the platform will not say where the
    /// window is — the same thing `popup_position` gives up on, and the same
    /// answer: leave the pointer where it was.
    pub(crate) fn surface(&self) -> Option<retarget::Surface> {
        let origin = self.window.inner_position().ok()?;
        let (size, scale) = self.size();
        // The common frame (`retarget`'s module doc): physical pixels
        // where the platform positions windows in them, points on macOS,
        // where `inner_position` is points times this window's own scale
        // and two windows on displays of different scale would otherwise
        // be in two frames (backlog AR33).
        if cfg!(target_os = "macos") {
            let origin = origin.to_logical::<f64>(scale as f64);
            return Some(retarget::Surface {
                origin: (origin.x, origin.y),
                scale: 1.0,
                size,
            });
        }
        Some(retarget::Surface {
            origin: (origin.x as f64, origin.y as f64),
            scale: scale as f64,
            size,
        })
    }

    /// Undecorated windows get no OS resize borders; the runner synthesizes
    /// them from a band inside the window edges (macOS custom chrome keeps
    /// native edge resizing, and on Windows the non-client subclass answers
    /// WM_NCHITTEST with real border codes instead, so neither synthesizes).
    pub(crate) fn synthesizes_resize(&self) -> bool {
        #[cfg(target_os = "windows")]
        if self.nc.is_some() {
            return false;
        }
        // A popup is not resizable at all (backlog AR32).
        self.chrome != Chrome::Native
            && self.kind != WindowKind::Popup
            && !cfg!(target_os = "macos")
    }

    pub(crate) fn resize_edge_at(&self, p: Vec2) -> Option<ResizeDirection> {
        let w = &self.window;
        if w.is_maximized() || w.fullscreen().is_some() {
            return None;
        }
        let (size, _) = self.size();
        let (sw, sh) = (size.w, size.h);
        let (l, r) = (p.x < RESIZE_BAND, p.x > sw - RESIZE_BAND);
        let (t, b) = (p.y < RESIZE_BAND, p.y > sh - RESIZE_BAND);
        Some(match (l, r, t, b) {
            (true, _, true, _) => ResizeDirection::NorthWest,
            (_, true, true, _) => ResizeDirection::NorthEast,
            (true, _, _, true) => ResizeDirection::SouthWest,
            (_, true, _, true) => ResizeDirection::SouthEast,
            (true, ..) => ResizeDirection::West,
            (_, true, ..) => ResizeDirection::East,
            (_, _, true, _) => ResizeDirection::North,
            (_, _, _, true) => ResizeDirection::South,
            _ => return None,
        })
    }

    /// Applies the pointer shape the core derived for this frame, with the
    /// synthesized resize band on top: the band is the runner's own edge,
    /// invisible to the core, and a press there resizes the window rather
    /// than reaching the UI, so what it says wins. Only touches the window
    /// when the answer changes.
    pub(crate) fn apply_cursor(&mut self) {
        let icon = match self.resize_edge {
            Some(ResizeDirection::West | ResizeDirection::East) => CursorIcon::EwResize,
            Some(ResizeDirection::North | ResizeDirection::South) => CursorIcon::NsResize,
            Some(ResizeDirection::NorthWest | ResizeDirection::SouthEast) => CursorIcon::NwseResize,
            Some(ResizeDirection::NorthEast | ResizeDirection::SouthWest) => CursorIcon::NeswResize,
            None => cursor_icon(self.core.cursor_shape()),
        };
        if icon == self.cursor_icon {
            return;
        }
        self.cursor_icon = icon;
        self.window.set_cursor(icon);
    }

    /// Hands the frame's access tree to the platform when assistive
    /// technology is attached and the tree changed, and whatever the frame
    /// asked to say (`ui.announce`) with it.
    ///
    /// The queue is drained **every frame, attached or not**, and what a
    /// silent window cannot deliver is dropped here: an announcement kept
    /// is an announcement said minutes after the thing it describes.
    pub(crate) fn publish_access(&mut self) {
        let said = self.core.take_announcements();
        let Some(bridge) = self.access.as_mut() else {
            return;
        };
        if !bridge.active() {
            return;
        }
        let scale = self.window.scale_factor() as f32;
        bridge.publish(self.core.access_snapshot(), scale, &said);
    }

    /// The platform primary shortcut modifier (Cmd on macOS, Ctrl elsewhere).
    pub(crate) fn primary(&self) -> bool {
        if cfg!(target_os = "macos") {
            self.modifiers.super_key()
        } else {
            self.modifiers.control_key()
        }
    }

    /// `mods` for a key event, with a modifier key's own bit set to
    /// the state after it (`keys::modifier_after`).
    pub(crate) fn modifier_key(
        &mut self,
        code: kui_core::KeyCode,
        at: kui_core::KeyCode,
        location: kui_core::KeyLocation,
        pressed: bool,
        mods: KeyMods,
    ) -> KeyMods {
        crate::gui::keys::modifier_after(
            &mut self.modifier_keys_down,
            code,
            at,
            location,
            pressed,
            mods,
        )
    }

    pub(crate) fn kmods(&self) -> KeyMods {
        KeyMods {
            shift: self.modifiers.shift_key(),
            ctrl: self.modifiers.control_key(),
            alt: self.modifiers.alt_key(),
            super_key: self.modifiers.super_key(),
        }
    }
}

/// Why the runner asked a window for a frame since its last one began
///, and what of that it asked while the window could not
/// draw. `Cell`s, since most of the places that ask hold
/// the pane shared.
#[derive(Default)]
pub(crate) struct Causes {
    noted: std::cell::Cell<FrameCause>,
    /// Between [`Self::went_dark`] and [`Self::came_back`]: the window is
    /// covered, minimized or hidden.
    dark: std::cell::Cell<bool>,
    /// What was noted while dark that no frame has taken. The platform
    /// delivers no redraw to a minimized window, so these are for frames
    /// that never came.
    noted_dark: std::cell::Cell<FrameCause>,
}

impl Causes {
    pub(crate) fn new(first: FrameCause) -> Causes {
        let c = Causes::default();
        c.noted.set(first);
        c
    }

    /// `why` is among the reasons the next frame is handed.
    pub(crate) fn note(&self, why: FrameCause) {
        self.noted.set(self.noted.get() | why);
        if self.dark.get() {
            self.noted_dark.set(self.noted_dark.get() | why);
        }
    }

    /// The reasons for the frame beginning now, and none left over.
    pub(crate) fn take(&self) -> FrameCause {
        self.noted_dark.take();
        self.noted.take()
    }

    /// The window went where it may not draw: covered, minimized or
    /// hidden.
    pub(crate) fn went_dark(&self) {
        self.dark.set(true);
    }

    pub(crate) fn is_dark(&self) -> bool {
        self.dark.get()
    }

    /// The window is back where it draws, and the next frame says `why`.
    /// What was noted while it was dark and no frame took is left out: a
    /// minimized window noted `elsewhere`, `wake` or `appearance` for
    /// frames that never came, and the restore frame reported them from
    /// long before. A frame that ran while it was covered — macOS builds
    /// them through the minimize animation, and the surface skips — took
    /// what was noted before it, as any frame does, and what was noted
    /// before the window went dark stays.
    pub(crate) fn came_back(&self, why: FrameCause) {
        let stale = self.noted_dark.take().bits();
        self.dark.set(false);
        self.noted
            .set(FrameCause::from_bits(self.noted.get().bits() & !stale) | why);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frame that brings a window back names the return, not what was
    /// asked while it could not draw; a frame that ran in
    /// the dark took what came before it, and what was asked before the
    /// window went dark stays asked.
    #[test]
    fn the_frame_back_from_the_dark_names_the_return() {
        let c = Causes::new(FrameCause::FIRST);
        assert_eq!(c.take(), FrameCause::FIRST);
        // Minimized with a key unanswered; another window's input and the
        // appearance reach it there, and no frame comes.
        c.note(FrameCause::KEY);
        c.went_dark();
        c.note(FrameCause::ELSEWHERE);
        c.note(FrameCause::APPEARANCE);
        c.came_back(FrameCause::OCCLUSION);
        assert_eq!(c.take(), FrameCause::KEY | FrameCause::OCCLUSION);
        // A frame through the minimize animation takes what was noted
        // before it; only what came after is left out.
        c.went_dark();
        c.note(FrameCause::WAKE);
        assert_eq!(c.take(), FrameCause::WAKE);
        c.note(FrameCause::ELSEWHERE);
        c.came_back(FrameCause::OCCLUSION);
        assert_eq!(c.take(), FrameCause::OCCLUSION);
        // Back in the light, a reason is kept as before.
        assert!(!c.is_dark());
        c.note(FrameCause::HOST);
        c.note(FrameCause::HOST);
        assert_eq!(c.take(), FrameCause::HOST);
    }

    /// The pin is laid over the OS's answer field by field: a launcher that
    /// pinned `motion` reads reduced motion whatever the machine says, and
    /// the appearance, accent and locale are still the OS's — so a real
    /// change to those still reaches the view.
    #[test]
    fn a_pinned_field_beats_the_query_and_the_rest_stay_the_oss() {
        let queried = system_env::Queried {
            accent: Some(Color::hex(0x0a84ffff)),
            motion: MotionPref::Full,
            locale: Locale::new("en-US"),
            contrast: kui_core::ContrastPref::Normal,
        };
        let none = SystemEnv::default();
        // Nothing pinned: the reading is the query plus the window's
        // appearance, as before the pin existed.
        assert_eq!(
            system_reading(Appearance::Light, &queried, none, Assistive::Unknown),
            SystemEnv {
                appearance: Appearance::Light,
                accent: queried.accent,
                motion: MotionPref::Full,
                locale: queried.locale,
                assistive: Assistive::Unknown,
                contrast: kui_core::ContrastPref::Normal,
            }
        );
        // The bridge's reading rides the query, and the pin cannot say
        // anything about it: a pin on `assistive` is meaningless and stays
        // Unknown, so the bridge's answer is what the view reads (F48
        // over F47).
        assert_eq!(
            system_reading(Appearance::Light, &queried, none, Assistive::Listening).assistive,
            Assistive::Listening
        );
        let less_motion = SystemEnv {
            motion: MotionPref::Reduced,
            ..Default::default()
        };
        let read = system_reading(Appearance::Light, &queried, less_motion, Assistive::Unknown);
        assert_eq!(
            read.motion,
            MotionPref::Reduced,
            "the pin wins over a real Full"
        );
        assert_eq!(read.appearance, Appearance::Light);
        assert_eq!(read.accent, queried.accent);
        assert_eq!(read.locale, queried.locale);
        // The OS moved on an unpinned field: the reading follows it, and
        // the pin is still there.
        let dark = system_reading(Appearance::Dark, &queried, less_motion, Assistive::Unknown);
        assert_eq!(dark.appearance, Appearance::Dark);
        assert_eq!(dark.motion, MotionPref::Reduced);
        // A pin on a field the platform cannot answer is the reading.
        let mute = system_env::Queried::default();
        assert_eq!(
            system_reading(Appearance::Unknown, &mute, less_motion, Assistive::Unknown).motion,
            MotionPref::Reduced
        );
    }

    /// The level reaches the OS once per change and never per frame
    ///: a frame that keeps declaring what is applied costs
    /// nothing, a frame that stops declaring lowers the window, and a
    /// popup's level is never touched whatever its frame says.
    #[test]
    fn a_level_is_applied_on_change_and_never_for_a_popup() {
        use winit::window::WindowLevel;
        let mut applied = false;
        assert_eq!(
            level_change(WindowKind::Normal, true, &mut applied),
            Some(WindowLevel::AlwaysOnTop)
        );
        assert!(applied);
        // The next frames declare the same thing: no call.
        assert_eq!(level_change(WindowKind::Normal, true, &mut applied), None);
        assert_eq!(level_change(WindowKind::Normal, true, &mut applied), None);
        // A frame that stops declaring it is the lowering.
        assert_eq!(
            level_change(WindowKind::Normal, false, &mut applied),
            Some(WindowLevel::Normal)
        );
        assert!(!applied);
        assert_eq!(level_change(WindowKind::Normal, false, &mut applied), None);

        // A popup opened on top and stays there: its record is untouched.
        let mut popup = true;
        assert_eq!(level_change(WindowKind::Popup, false, &mut popup), None);
        assert_eq!(level_change(WindowKind::Popup, true, &mut popup), None);
        assert!(popup);
    }

    /// Option as Alt reaches winit once per change and never per frame
    ///: a window starts at winit's default and an app that
    /// never declares it never makes the call; a frame that keeps
    /// declaring what is applied costs nothing; a frame that stops
    /// declaring it gives the Option keys back.
    #[test]
    fn option_as_alt_is_applied_on_change() {
        use kui_core::OptionAsAlt::{Both, Left, None as Off};
        let mut applied = Off;
        assert_eq!(option_as_alt_change(Off, &mut applied), None);
        assert_eq!(option_as_alt_change(Left, &mut applied), Some(Left));
        assert_eq!(applied, Left);
        assert_eq!(option_as_alt_change(Left, &mut applied), None);
        assert_eq!(option_as_alt_change(Left, &mut applied), None);
        assert_eq!(option_as_alt_change(Both, &mut applied), Some(Both));
        assert_eq!(option_as_alt_change(Off, &mut applied), Some(Off));
        assert_eq!(applied, Off);
        assert_eq!(option_as_alt_change(Off, &mut applied), None);
    }

    /// The input method reaches winit once per change and never per
    /// frame: a window opens with it allowed and an app that never asks
    /// never makes the call; a mode that keeps asking costs nothing; the
    /// frame that stops asking turns it back on.
    #[test]
    fn ime_off_is_applied_on_change() {
        let mut applied = false;
        assert_eq!(ime_off_change(false, &mut applied), None);
        assert_eq!(ime_off_change(true, &mut applied), Some(true));
        assert!(applied);
        assert_eq!(ime_off_change(true, &mut applied), None);
        assert_eq!(ime_off_change(true, &mut applied), None);
        assert_eq!(ime_off_change(false, &mut applied), Some(false));
        assert!(!applied);
        assert_eq!(ime_off_change(false, &mut applied), None);
    }

    /// On macOS, a window with no caret has no input method to show a
    /// composition or an input-source bubble. A focused editor's caret turns
    /// it back on; an explicit `ime_off` still wins over that caret.
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_ime_follows_the_focused_caret() {
        use kui_core::{NodeSpec, Role, Size, TextStyle};
        let mut core = Core::new();
        assert!(ime_off_wanted(&core, &[]));

        let mut ui = core.frame(Size::new(200.0, 100.0), 1.0);
        let sink = ui.with_keyed("editor", NodeSpec::column().fill().key_sink(), |ui| {
            ui.with(NodeSpec::row().role(Role::Line).caret(1), |ui| {
                ui.text("a", TextStyle::new(14.0))
            });
        });
        ui.take_key_focus(sink);
        ui.finish();
        assert!(core.ime_rect().is_some());
        assert!(!ime_off_wanted(&core, &[]));

        core.set_ime_off(true);
        assert!(ime_off_wanted(&core, &[]));
    }

    /// A terminal has a cell cursor rather than a `line` caret. It must
    /// still turn the input method on, including under a wrapper sink.
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_ime_follows_the_terminal_cursor() {
        use kui_core::{CellCursor, CellGrid, Color, NodeSpec, Size, TextStyle};
        let mut core = Core::new();
        for cursor in [Some((1, 2)), None] {
            let mut ui = core.frame(Size::new(200.0, 100.0), 1.0);
            let sink = ui.with_keyed("terminal", NodeSpec::column().key_sink(), |ui| {
                ui.cells(
                    &CellGrid {
                        rows: 2,
                        cols: 4,
                        cells: &[],
                        style: TextStyle::new(14.0).mono().line_height(20.0),
                        cursor: cursor.map(|(r, c)| (r, c, CellCursor::Block, Color::WHITE)),
                        origin_line: 0,
                    },
                    NodeSpec::column(),
                );
            });
            ui.take_key_focus(sink);
            ui.finish();
            assert_eq!(ime_off_wanted(&core, &[]), cursor.is_none());
            core.set_ime_off(true);
            assert!(ime_off_wanted(&core, &[]), "an explicit request still wins");
        }
    }

    /// A key that went down with the IME off holds it off until it comes
    /// up: recorded on its press, kept through its repeats, forgotten on
    /// its release — and the release of the last one is the moment the
    /// IME may come back. A press made with the IME on is never recorded.
    #[test]
    fn a_key_pressed_with_the_ime_off_holds_it_off_until_released() {
        use winit::keyboard::{KeyCode, PhysicalKey::Code};
        let mut held = Vec::new();
        assert!(!note_ime_key(
            &mut held,
            true,
            Code(KeyCode::KeyI),
            true,
            false
        ));
        assert_eq!(held, [Code(KeyCode::KeyI)]);
        assert!(!note_ime_key(
            &mut held,
            false,
            Code(KeyCode::KeyI),
            true,
            true
        ));
        assert!(!note_ime_key(
            &mut held,
            true,
            Code(KeyCode::ShiftLeft),
            true,
            false
        ));
        assert!(!note_ime_key(
            &mut held,
            true,
            Code(KeyCode::ShiftLeft),
            false,
            false
        ));
        assert_eq!(
            held,
            [Code(KeyCode::KeyI)],
            "a repeat records nothing twice"
        );
        assert!(note_ime_key(
            &mut held,
            false,
            Code(KeyCode::KeyI),
            false,
            false
        ));
        assert!(held.is_empty());
        // With the IME on, a press is the IME's own business.
        assert!(!note_ime_key(
            &mut held,
            false,
            Code(KeyCode::KeyE),
            true,
            false
        ));
        assert!(!note_ime_key(
            &mut held,
            false,
            Code(KeyCode::KeyE),
            false,
            false
        ));
        assert!(held.is_empty());
    }

    /// Which held Option makes a press Alt: the side the
    /// setting names, both under `Both`, neither under `None` — so the
    /// right Option still types `ü`'s accent while the left one is Alt.
    #[test]
    fn only_a_covered_option_is_alt() {
        use kui_core::OptionAsAlt;
        let (left, right, neither) = ((true, false), (false, true), (false, false));
        assert!(option_is_alt(OptionAsAlt::Left, left));
        assert!(!option_is_alt(OptionAsAlt::Left, right));
        assert!(option_is_alt(OptionAsAlt::Right, right));
        assert!(option_is_alt(OptionAsAlt::Both, left));
        assert!(option_is_alt(OptionAsAlt::Both, right));
        assert!(!option_is_alt(OptionAsAlt::None, left));
        assert!(!option_is_alt(OptionAsAlt::None, (true, true)));
        assert!(!option_is_alt(OptionAsAlt::Both, neither));
    }
}
