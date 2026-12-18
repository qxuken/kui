//! Frames started by the display, not by a free drawable.
//!
//! `Launcher::frame_latency` queued a second frame ahead of the one on screen, and every vsync
//! got a frame. It cost a frame of latency while frames run back to back.
//! The runner asked for the next frame as soon as the last one was handed
//! over, so the view built it at once, from the input it had then, and the
//! frame waited out a vsync in the queue before it was drawn.
//! Sampling-to-photon on the bake-off grid went from 19.2 to 27.5 ms.
//!
//! Here a window's back-to-back frames wait for its display instead: a
//! `CADisplayLink` on the window's own view (macOS 14+) fires at each
//! vsync, and only then is the frame built — from everything that arrived
//! meanwhile — drawn into a free drawable, and presented for the next
//! vsync. The queued slot is left as slack for a frame that runs late,
//! which is what gpui does with its display link and three drawables.
//! Measured the same way on the same grid, three captures a launch: 17.5–
//! 19.2 ms once the window has settled (it can read ~26 for its first
//! seconds), against 19.2–19.5 with one queued frame and 27.5–27.9 with two
//! unpaced, and every vsync still delivered. The link's tick lands ~3.7 ms
//! after its vsync; winit hands the redraw it asks for over in the same
//! turn of the run loop.
//!
//! A frame asked for from idle is not held: nothing is queued, so drawing
//! it at once is the fastest it can reach the screen, and a keystroke into
//! a still editor is exactly as quick as before. The link runs only while
//! frames are asked for, and pauses a few vsyncs after the last one, so an
//! idle window stays at no wake-ups. Where there is no link — an older
//! macOS, another platform, a view the link will not attach to — every
//! frame draws when asked, as before.
//!
//! A vsync whose tick found nothing asked for is not lost to a frame asked
//! for after it: that frame draws at once, as the frame of that vsync, and
//! the one asked for after it waits for the next (backlog RG170). In a
//! process linked against the macOS 27 SDK, AppKit hands the app its input
//! in the same turn of the run loop as the link's tick, just ahead of it —
//! and the redraw an event asks for reaches the window only at that turn's
//! end, after the tick has looked and found nothing. Held for the next
//! tick, every frame of a scroll waited out a vsync it had arrived in time
//! for, and only every other vsync drew: 53 frames a second on a 120 Hz
//! display, against 98 for the same binary marked as built against SDK 15,
//! and 99 since. A frame drawn that way keeps the link firing as a held
//! one does; when it did not, the link paused under a scroll every third
//! vsync and lost one starting again.

use std::cell::Cell;
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
#[path = "acquire.rs"]
mod acquire;

/// A frame asked for within this long of the last present is part of a
/// run and waits for the display. Wider than a 60 Hz frame (16.7 ms), so a
/// run at any common rate is paced, and far below a person's keystrokes.
// Read only where there is a link (macOS); the tests read it everywhere.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const RUN_GAP: Duration = Duration::from_millis(20);

/// A frame held for the display longer than this is drawn anyway: the link
/// stopped firing (the window left every screen, the display slept).
const HELD_MAX: Duration = Duration::from_millis(50);

/// A resize can reconfigure the Metal layer while the worker is acquiring
/// and reset its timeout. Keep the runner bounded independently of Metal.
#[cfg(target_os = "macos")]
const ACQUIRE_MAX: Duration = Duration::from_secs(2);

/// Vsyncs the link keeps firing with nothing asked for before it pauses.
// Read only where there is a link (macOS); the tests read it everywhere.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const IDLE_TICKS: u32 = 3;

/// What a tick of the link does.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, PartialEq, Eq)]
enum Tick {
    /// Ask for the held frame; the redraw it brings draws.
    Draw,
    /// Nothing is held: keep firing.
    Wait,
    /// Nothing has been held for [`IDLE_TICKS`] vsyncs: pause.
    Pause,
}

/// The link's side of pacing, kept apart from the link so the order its
/// ticks and the redraws meet in can be tested without a display.
// Driven only where there is a link (macOS); the tests drive it everywhere.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Default)]
struct Beat {
    /// A frame is held for the next vsync.
    wanted: Cell<bool>,
    /// The redraw in flight is the link's: draw it, do not hold it.
    fired: Cell<bool>,
    /// A tick found nothing held, and no frame has drawn since: the next
    /// frame asked for is that vsync's (backlog RG170).
    missed: Cell<bool>,
    idle: Cell<u32>,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl Beat {
    #[cfg(target_os = "macos")]
    fn answered(&self) {
        self.wanted.set(false);
        self.fired.set(false);
        self.missed.set(false);
        self.idle.set(0);
    }
    /// The display's vsync.
    fn tick(&self) -> Tick {
        if self.wanted.take() {
            self.idle.set(0);
            self.fired.set(true);
            return Tick::Draw;
        }
        self.missed.set(true);
        let idle = self.idle.get() + 1;
        self.idle.set(idle);
        if idle >= IDLE_TICKS {
            Tick::Pause
        } else {
            Tick::Wait
        }
    }

    /// Whether a redraw draws now; `running` is whether it is part of a run
    /// of frames ([`in_run`]). One that does not draw is held for the next
    /// tick. Either way a frame of a run keeps the link firing — drawn on a
    /// vsync the tick found empty, it is no less part of the run, and a
    /// link that paused under it lost a vsync to starting again — so the
    /// link must be running after a frame of a run.
    fn admit(&self, running: bool) -> bool {
        if running {
            self.idle.set(0);
        }
        let draws = self.fired.take() || !running || self.missed.get();
        if draws {
            self.missed.set(false);
        } else {
            self.wanted.set(true);
        }
        draws
    }

    /// An animation can go straight onto the link unless a tick is
    /// already available. Leave such a tick for the ordinary redraw.
    fn hold_animation(&self) -> bool {
        if self.fired.get() || self.missed.get() {
            return false;
        }
        self.idle.set(0);
        self.wanted.set(true);
        true
    }

    /// A held frame given up on: the redraw that draws it anyway is the
    /// link's, as if it had fired.
    fn give_up(&self) {
        self.wanted.set(false);
        self.fired.set(true);
    }
}

#[cfg(target_os = "macos")]
mod link {
    use super::{Beat, Tick};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
    use objc2_app_kit::NSView;
    use objc2_foundation::{NSObjectProtocol, NSRunLoop, NSRunLoopCommonModes};
    use objc2_quartz_core::{CADisplayLink, CAFrameRateRange};
    use std::cell::Cell;
    use std::sync::Arc;
    use winit::window::Window;

    /// What the link's target reads and writes, on the main thread.
    pub(super) struct State {
        pub(super) beat: Beat,
        window: Arc<Window>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "KuiFramePacer"]
        #[ivars = State]
        pub(super) struct Target;

        impl Target {
            #[unsafe(method(tick:))]
            fn tick(&self, link: &CADisplayLink) {
                let s = self.ivars();
                match s.beat.tick() {
                    Tick::Draw => s.window.request_redraw(),
                    Tick::Wait => {}
                    Tick::Pause => link.setPaused(true),
                }
            }
        }

        unsafe impl NSObjectProtocol for Target {}
    );

    pub(super) struct Link {
        pub(super) target: Retained<Target>,
        link: Retained<CADisplayLink>,
        rate: Cell<Option<f32>>,
        rate_override: Option<f32>,
    }

    impl Link {
        pub(super) fn new(window: &Arc<Window>) -> Option<Link> {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let mtm = MainThreadMarker::new()?;
            let RawWindowHandle::AppKit(h) = window.window_handle().ok()?.as_raw() else {
                return None;
            };
            // SAFETY: a live winit content view, on the event loop's thread.
            let view = unsafe { Retained::retain(h.ns_view.as_ptr().cast::<NSView>()) }?;
            // `-[NSView displayLinkWithTarget:selector:]` is macOS 14's.
            let responds: bool = unsafe {
                msg_send![&*view, respondsToSelector: sel!(displayLinkWithTarget:selector:)]
            };
            if !responds {
                return None;
            }
            let target = Target::alloc(mtm).set_ivars(State {
                beat: Beat::default(),
                window: window.clone(),
            });
            let target: Retained<Target> = unsafe { msg_send![super(target), init] };
            // SAFETY: `tick:` is `Target`'s, taking the link.
            let link = unsafe {
                view.displayLinkWithTarget_selector(
                    &*(Retained::as_ptr(&target) as *const AnyObject),
                    sel!(tick:),
                )
            };
            let rate_override = std::env::var("KUI_FRAME_PACING")
                .ok()
                .and_then(|value| value.parse::<f32>().ok())
                .filter(|hz| hz.is_finite() && *hz > 1.0 && *hz <= 1000.0);
            link.setPaused(true);
            // Common modes, so it fires while a resize or a menu tracks.
            unsafe { link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes) };
            let this = Link {
                target,
                link,
                rate: Cell::new(None),
                rate_override,
            };
            this.refresh_rate(super::super::pane::refresh_hz(window));
            Some(this)
        }

        pub(super) fn refresh_rate(&self, hz: Option<f32>) {
            let rate = self
                .rate_override
                .or(hz)
                .filter(|hz| hz.is_finite() && *hz > 1.0 && *hz <= 1000.0);
            if self.rate.replace(rate) != rate {
                let hz = rate.unwrap_or(0.0);
                // Request the active display's cadence. The OS may still
                // choose another rate; physical scanout must be measured.
                self.link.setPreferredFrameRateRange(CAFrameRateRange {
                    minimum: hz,
                    maximum: hz,
                    preferred: hz,
                });
            }
        }

        pub(super) fn state(&self) -> &State {
            self.target.ivars()
        }

        pub(super) fn run(&self) {
            if self.link.isPaused() {
                self.link.setPaused(false);
            }
        }
    }

    impl Drop for Link {
        /// The link retains its target and the target the window; the
        /// link is what lets go.
        fn drop(&mut self) {
            self.link.invalidate();
        }
    }
}

/// Whether a frame asked for at `now`, at surface `size`, is part of a
/// run of frames: the last one was presented less than [`RUN_GAP`] ago, at
/// the same size.
// Read only where there is a link (macOS); the tests read it everywhere.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn in_run(
    last_present: Option<Instant>,
    last_size: (u32, u32),
    now: Instant,
    size: (u32, u32),
) -> bool {
    size == last_size && last_present.is_some_and(|at| now.duration_since(at) < RUN_GAP)
}

/// One window's frame pacing; see the module docs.
#[derive(Default)]
pub(crate) struct Pacer {
    #[cfg(target_os = "macos")]
    acquire: Option<acquire::Acquire>,
    #[cfg(target_os = "macos")]
    drawable_due: Option<Instant>,
    // The display list and atlas stay in Core. Only the timing and
    // viewport need to survive a trip through the run loop.
    #[cfg(target_os = "macos")]
    prepared: Cell<Option<super::PreparedFrame>>,
    #[cfg(target_os = "macos")]
    overlap: bool,
    #[cfg(target_os = "macos")]
    check_after_view: bool,
    #[cfg(target_os = "macos")]
    link: Option<link::Link>,
    last_present: Option<Instant>,
    /// The surface size the last present had, physical px.
    last_size: (u32, u32),
    held_since: Option<Instant>,
}

impl Pacer {
    /// Pacing for `window`: a display link where the platform has one on
    /// the window's view, none elsewhere, and none when `KUI_FRAME_PACING=0`
    /// asks for frames as soon as they are asked for — how C47's numbers
    /// without it were taken.
    ///
    /// None either for a `run_loop` that is not `kui_native::run`'s own — the
    /// `PumpRunner` a Node window turns from a JavaScript timer. The link
    /// fires only while the run loop runs, which there is only inside a
    /// pump, so a held frame waited for a pump that happened to meet a
    /// vsync: an animating Node window drew 50 frames a second paced
    /// against 95 unpaced.
    pub(crate) fn new(window: &std::sync::Arc<winit::window::Window>, run_loop: bool) -> Pacer {
        let wanted =
            run_loop && std::env::var("KUI_FRAME_PACING").map_or(true, |v| v.trim() != "0");
        #[cfg(not(target_os = "macos"))]
        let _ = (window, wanted);
        Pacer {
            #[cfg(target_os = "macos")]
            // Starting on the tick tightens callback intervals but increases
            // CPU per update. Keep this opt-in for timing-sensitive apps.
            overlap: std::env::var("KUI_OVERLAP_FRAME").is_ok_and(|v| v.trim() == "1"),
            #[cfg(target_os = "macos")]
            link: if wanted {
                link::Link::new(window)
            } else {
                None
            },
            ..Self::default()
        }
    }

    /// Whether this redraw draws now. The link's own always does; one
    /// asked for from idle does, and so does one at a new surface size —
    /// a live resize wants its frame in the redraw AppKit asked for, or the
    /// old one is stretched to the new bounds — and so does the first one
    /// after a vsync that had nothing to draw (backlog RG170); one asked
    /// for while frames run back to back is held for the next vsync, and
    /// the link is started to bring it back. Without a link every redraw
    /// draws.
    pub(crate) fn admit(&mut self, now: Instant, size: (u32, u32)) -> bool {
        #[cfg(target_os = "macos")]
        if let Some(link) = &self.link {
            self.check_after_view = false;
            let running = in_run(self.last_present, self.last_size, now, size);
            let tick = link.state().beat.fired.get();
            let draws = link.state().beat.admit(running);
            if running {
                link.run();
            }
            // A continuing animation already has a drawable request in
            // flight. Start the view on the tick, overlapping the wait.
            // Defer registering a worker wake until the list is ready.
            if self.overlap
                && running
                && tick
                && self.drawable_due.is_none()
                && self.acquire.as_ref().is_some_and(|a| a.animating())
            {
                self.check_after_view = true;
                self.held_since = None;
                return true;
            }
            if !draws && self.drawable_due.is_none() {
                self.held_since.get_or_insert(now);
                return false;
            }
        }
        #[cfg(target_os = "macos")]
        if let Some(acquire) = &self.acquire {
            if !acquire.admit() {
                let since = *self.drawable_due.get_or_insert(now);
                if now < since + ACQUIRE_MAX {
                    self.held_since.get_or_insert(now);
                    return false;
                }
            }
            if self.drawable_due.is_some()
                && let Some(link) = &self.link
            {
                link.state().beat.answered();
            }
        }
        let _ = (now, size);
        self.held_since = None;
        true
    }

    /// An animation redraw during a run would only arm the link. Do
    /// that here, avoiding a second turn of the AppKit loop per frame.
    /// A resize or a tick already in hand still draws through winit.
    #[cfg(target_os = "macos")]
    pub(crate) fn hold_animation(&mut self, now: Instant, size: (u32, u32)) -> bool {
        let Some(link) = &self.link else { return false };
        // The ordinary redraw sets up the acquire worker when needed.
        if self.acquire.is_none()
            || !in_run(self.last_present, self.last_size, now, size)
            || !link.state().beat.hold_animation()
        {
            return false;
        }
        self.held_since = Some(now);
        link.run();
        true
    }

    pub(crate) fn refresh_rate(&self, hz: Option<f32>) {
        #[cfg(target_os = "macos")]
        if let Some(link) = &self.link {
            link.refresh_rate(hz);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = hz;
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn attach_acquire(
        &mut self,
        renderer: Option<&kui_wgpu::Renderer>,
        window: &std::sync::Arc<winit::window::Window>,
        proxy: Option<&winit::event_loop::EventLoopProxy<crate::gui::access_bridge::UserEvent>>,
    ) {
        if self.last_present.is_some()
            && let Some(renderer) = renderer
        {
            self.prefetch(renderer, window, proxy);
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn prefetch(
        &mut self,
        renderer: &kui_wgpu::Renderer,
        window: &std::sync::Arc<winit::window::Window>,
        proxy: Option<&winit::event_loop::EventLoopProxy<crate::gui::access_bridge::UserEvent>>,
    ) {
        if self.acquire.is_none()
            && self.link.is_some()
            && std::env::var("KUI_ACQUIRE_THREAD").map_or(true, |value| value != "0")
        {
            self.acquire = proxy.and_then(|p| acquire::Acquire::new(renderer, window, p.clone()));
        }
    }
    #[cfg(target_os = "macos")]
    pub(crate) fn first_drawable_ready(&self) -> bool {
        self.last_present.is_none() && self.acquire.as_ref().is_some_and(|a| a.has_drawable())
    }
    /// Register for exactly one completion if the animation got to
    /// submission before its drawable. A timeout admitted by the regular
    /// path already has a deadline and must proceed to the retry logic.
    #[cfg(target_os = "macos")]
    pub(super) fn defer_submit(&mut self, frame: super::PreparedFrame) -> bool {
        if !std::mem::take(&mut self.check_after_view)
            || self.acquire.as_ref().is_none_or(|a| a.admit())
        {
            return false;
        }
        self.park_submission(frame, Instant::now());
        true
    }

    #[cfg(target_os = "macos")]
    fn park_submission(&mut self, frame: super::PreparedFrame, now: Instant) {
        self.drawable_due = Some(now);
        self.held_since = Some(now);
        self.prepared.set(Some(frame));
    }

    #[cfg(target_os = "macos")]
    pub(super) fn invalidate_prepared(&self) {
        // Keep the worker and deadline. Its completion will build the
        // newest view instead of submitting the superseded one. There
        // is no present to record for the discarded list. Core carries
        // unread texture drops forward and finishes pending text
        // maintenance before beginning the replacement frame.
        self.prepared.set(None);
    }

    /// Called only for a ready drawable. A fresh redraw may already
    /// have invalidated the display list while the worker was busy.
    #[cfg(target_os = "macos")]
    pub(super) fn resume_prepared(&mut self) -> Option<super::PreparedFrame> {
        let frame = self.prepared.take()?;
        self.held_since = None;
        if let Some(link) = &self.link {
            link.state().beat.answered();
        }
        Some(frame)
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn drawable(&mut self) -> (Option<Option<acquire::Drawable>>, Option<Instant>) {
        (
            self.acquire.as_ref().map(|a| a.take()),
            self.drawable_due.take(),
        )
    }
    #[cfg(target_os = "macos")]
    pub(crate) fn drawable_ready(&self) -> bool {
        self.drawable_due.is_some() && self.acquire.as_ref().is_some_and(|a| a.ready())
    }
    #[cfg(target_os = "macos")]
    pub(crate) fn reset_acquire(&mut self) {
        self.invalidate_prepared();
        self.check_after_view = false;
        self.acquire = None;
        if self.drawable_due.take().is_some() {
            self.held_since = None;
        }
    }

    /// Whether a frame is held for the display right now: the link has
    /// been asked to bring it back, and [`Self::overdue`] is the deadline
    /// if it does not. Asking for it again meanwhile is only held again —
    /// which is how an animating window turned its run loop as fast as it
    /// would go between two presents, a core for as long as anything
    /// moved (backlog F103).
    pub(crate) fn holding(&self) -> bool {
        self.held_since.is_some()
    }

    /// Start acquisition alongside input processing or a scheduled
    /// wake. A window opened idle does not reserve the next drawable.
    #[cfg(target_os = "macos")]
    pub(crate) fn prepare_input(&self) {
        self.invalidate_prepared();
        if let Some(acquire) = &self.acquire {
            acquire.request();
        }
    }

    /// A frame reached the surface, at this size.
    pub(crate) fn presented(&mut self, now: Instant, size: (u32, u32), _animating: bool) {
        #[cfg(target_os = "macos")]
        if let Some(acquire) = &mut self.acquire {
            acquire.presented(_animating);
        }
        self.last_present = Some(now);
        self.last_size = size;
    }

    /// When a held frame should be drawn whether or not the link fired —
    /// the deadline `about_to_wait` wakes for — and whether it is past.
    pub(crate) fn overdue(&mut self, now: Instant) -> Option<(Instant, bool)> {
        // The worker normally wakes the runner. If Metal did not return,
        // admit one skipped frame and let the surface retry policy run.
        #[cfg(target_os = "macos")]
        if let Some(since) = self.drawable_due {
            let at = since + ACQUIRE_MAX;
            if now >= at {
                self.invalidate_prepared();
            }
            return Some((at, now >= at));
        }
        let since = self.held_since?;
        let at = since + HELD_MAX;
        if now >= at {
            #[cfg(target_os = "macos")]
            if let Some(link) = &self.link {
                link.state().beat.give_up();
            }
            self.held_since = None;
            return Some((at, true));
        }
        Some((at, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame right after the last present is part of a run; one from
    /// idle, one at a new size, and the first one ever are not.
    #[test]
    fn a_run_is_frames_close_together_at_one_size() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        assert!(in_run(Some(t0), (800, 600), at(8), (800, 600)));
        assert!(
            !in_run(Some(t0), (800, 600), at(25), (800, 600)),
            "from idle"
        );
        assert!(
            !in_run(Some(t0), (800, 600), at(8), (801, 600)),
            "a live resize"
        );
        assert!(!in_run(None, (0, 0), t0, (800, 600)), "the first frame");
    }

    /// A held frame is held until it is overdue, and says so, so the
    /// loop does not ask for it again in between (backlog F103).
    #[test]
    fn a_held_frame_is_holding_until_it_is_overdue() {
        let t0 = Instant::now();
        let mut p = Pacer::default();
        p.presented(t0, (800, 600), false);

        assert!(!p.holding());
        // What `admit` leaves behind when it holds a frame of a run.
        p.held_since = Some(t0 + Duration::from_millis(2));
        assert!(p.holding());
        let (at, due) = p.overdue(t0 + Duration::from_millis(10)).unwrap();
        assert!(!due && at == t0 + Duration::from_millis(2) + HELD_MAX);
        assert!(p.holding(), "still held: the deadline is not up");
        let (_, due) = p.overdue(t0 + Duration::from_millis(60)).unwrap();
        assert!(due);
        assert!(!p.holding(), "let go once it is drawn anyway");

        #[cfg(target_os = "macos")]
        {
            p.held_since = Some(t0);
            p.drawable_due = Some(t0);
            let limit = t0 + ACQUIRE_MAX;
            assert_eq!(p.overdue(t0 + HELD_MAX), Some((limit, false)));
            assert_eq!(p.overdue(limit), Some((limit, true)));
            p.reset_acquire();
            assert_eq!(p.overdue(limit), None, "occlusion clears the worker wait");
        }
    }

    /// A frame of a run asked for before the vsync is held, and the tick
    /// draws it: the order the pacer was built for, and the one AppKit
    /// keeps for a process linked against an SDK before macOS 27.
    #[test]
    fn a_frame_asked_for_before_the_vsync_is_held_for_it() {
        let b = Beat::default();
        assert!(!b.admit(true), "held");
        assert_eq!(b.tick(), Tick::Draw);
        assert!(b.admit(true), "the link's redraw draws");
        assert!(!b.admit(true), "and the next of the run is held again");
    }

    #[test]
    fn animation_arms_once_and_preserves_an_available_tick() {
        let b = Beat::default();
        assert!(b.hold_animation());
        assert_eq!(b.tick(), Tick::Draw);
        assert!(!b.hold_animation(), "a redraw is on its way");
        assert!(b.admit(true));
        assert_eq!(b.tick(), Tick::Wait);
        assert!(!b.hold_animation(), "this vsync is still available");
        assert!(b.admit(true));
        assert!(b.hold_animation());
        b.give_up();
        assert!(b.admit(true), "the overdue redraw draws");
    }

    /// Linked against the macOS 27 SDK, AppKit hands over an event in the
    /// tick's turn of the run loop, just ahead of it, and the redraw the
    /// event asks for comes after the tick has found nothing held. That
    /// frame is the vsync's own, drawn at once; held, it waited out a
    /// vsync, and only every other one drew (backlog RG170).
    #[test]
    fn a_frame_asked_for_after_an_empty_vsync_draws_at_once() {
        let b = Beat::default();
        for _ in 0..4 {
            assert_eq!(b.tick(), Tick::Wait, "nothing asked for yet");
            assert!(b.admit(true), "that vsync's frame");
            assert!(!b.admit(true), "one frame a vsync: the next is held");
            assert_eq!(b.tick(), Tick::Draw);
            assert!(b.admit(true));
        }
    }

    /// A frame drawn from idle takes the empty vsync's place too, so the
    /// one asked for after it in the same vsync is held.
    #[test]
    fn any_frame_drawn_answers_an_empty_vsync() {
        let b = Beat::default();
        assert_eq!(b.tick(), Tick::Wait);
        assert!(b.admit(false), "from idle");
        assert!(!b.admit(true), "held: the vsync has its frame");
        b.give_up();
        assert!(b.admit(true), "a held frame given up on draws");
        assert!(!b.admit(true));
    }

    /// The link pauses once no frame of a run has been asked for in a few
    /// vsyncs — and not while each vsync's frame is drawn on its empty
    /// tick, which paused it mid-scroll, and the vsync it took to start
    /// again was lost (backlog RG170).
    #[test]
    fn the_link_pauses_only_when_the_run_stops() {
        let b = Beat::default();
        for _ in 0..IDLE_TICKS * 2 {
            assert_eq!(b.tick(), Tick::Wait);
            assert!(b.admit(true));
        }
        for _ in 1..IDLE_TICKS {
            assert_eq!(b.tick(), Tick::Wait);
        }
        assert_eq!(b.tick(), Tick::Pause);
        assert!(b.admit(true), "the last vsync was empty: drawn at once");
        assert_eq!(b.tick(), Tick::Wait, "counted from nothing again");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn parked_frame_is_consumed_once_and_new_input_keeps_the_worker_deadline() {
        let now = Instant::now();
        let mut p = Pacer::default();

        let frame = super::super::PreparedFrame {
            view_ms: 0.25,
            layout_ms: 0.5,
            size: winit::dpi::PhysicalSize::new(800, 600),
        };
        p.park_submission(frame, now);
        assert!(p.holding(), "do not start a second animation");
        let ready = p.resume_prepared().unwrap();
        assert_eq!(ready.size, frame.size);
        assert_eq!((ready.view_ms, ready.layout_ms), (0.25, 0.5));
        assert!(!p.holding());
        assert!(p.resume_prepared().is_none(), "ignore duplicate wake");
        assert_eq!(p.drawable().1, Some(now));
        assert_eq!(p.overdue(now), None);

        p.park_submission(frame, now);
        p.prepare_input();
        assert!(p.resume_prepared().is_none(), "input needs a new view");
        assert_eq!(p.overdue(now), Some((now + ACQUIRE_MAX, false)));
        assert_eq!(
            p.overdue(now + ACQUIRE_MAX),
            Some((now + ACQUIRE_MAX, true))
        );
        p.reset_acquire();
        assert_eq!(p.overdue(now), None);

        p.park_submission(frame, now);
        assert_eq!(
            p.overdue(now + ACQUIRE_MAX),
            Some((now + ACQUIRE_MAX, true))
        );
        assert!(
            p.resume_prepared().is_none(),
            "timeout invalidates the frame"
        );
        p.reset_acquire();

        p.park_submission(frame, now);
        p.reset_acquire();
        assert!(p.resume_prepared().is_none(), "surface was replaced");
        assert!(!p.holding());
    }

    /// Without a link — any platform but macOS 14+, or pacing turned off —
    /// every redraw draws, and nothing is ever held.
    #[test]
    fn without_a_link_every_redraw_draws() {
        let mut p = Pacer::default();

        let t0 = Instant::now();
        p.presented(t0, (800, 600), false);
        assert!(p.admit(t0 + Duration::from_millis(4), (800, 600)));
        assert!(p.overdue(t0 + Duration::from_secs(1)).is_none());
    }
}
