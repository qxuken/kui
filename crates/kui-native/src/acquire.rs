//! Acquire the next drawable without blocking AppKit input delivery.
use crate::gui::access_bridge::UserEvent;
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};
use std::sync::{Arc, Mutex, mpsc};
use winit::event_loop::EventLoopProxy;
use winit::window::Window;

pub(crate) struct Drawable(pub(crate) Retained<ProtocolObject<dyn CAMetalDrawable>>);
// SAFETY: Metal drawables and CAMetalLayer support acquisition/presentation on
// different threads. Ownership crosses once; no encoding happens in the worker.
unsafe impl Send for Drawable {}
struct Layer(Retained<CAMetalLayer>);
// SAFETY: the worker only calls the thread-safe nextDrawable API. AppKit view
// and window queries remain on the native event-loop thread.
unsafe impl Send for Layer {}

pub(crate) struct Acquire {
    ready: Arc<Mutex<Slot<Drawable>>>,
    ask: mpsc::SyncSender<Request>,
    layer: Retained<CAMetalLayer>,
    buffers: Buffers,
}

enum Request {
    Now,
    Spare,
}

/// An idle window needs its front buffer and one to draw into. Allow
/// the extra queued frame only while animation is asking for the next
/// vsync. A launcher requesting a single queued frame always keeps two.
struct Buffers {
    triple: bool,
    animating: bool,
}

impl Buffers {
    fn desired(&self) -> usize {
        if self.triple && self.animating { 3 } else { 2 }
    }

    /// A new cap takes effect at the next acquisition. On the way
    /// down fetch immediately to retire the third surface. A window
    /// that opened idle can wait until the last present settles.
    fn present(&mut self, animating: bool) -> (Option<usize>, bool) {
        let previous = self.desired();
        self.animating = animating;
        let desired = self.desired();
        let change = (previous != desired).then_some(desired);
        (change, animating || change.is_some())
    }
}

struct Slot<T> {
    // A completed attempt can time out. Keep that outcome for the runner.
    outcome: Option<Option<T>>,
    pending: bool,
    waiting: bool,
}
impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self {
            outcome: None,
            pending: false,
            waiting: false,
        }
    }
}
impl<T> Slot<T> {
    fn request(&mut self) -> bool {
        if self.pending || self.ready() {
            return false;
        }
        self.pending = true;
        true
    }
    fn complete(&mut self, drawable: Option<T>) -> bool {
        self.outcome = Some(drawable);
        self.pending = false;
        self.waiting
    }
    fn ready(&self) -> bool {
        self.outcome.is_some()
    }
    fn has_drawable(&self) -> bool {
        // A timeout is a completed attempt for retries. It cannot
        // justify drawing the first frame ahead of the event loop.
        matches!(self.outcome, Some(Some(_)))
    }
    fn take(&mut self) -> Option<Option<T>> {
        self.waiting = false;
        self.outcome.take()
    }
}
// A present can still own its old surface for a refresh or two. Give
// Core Animation time to retire it before prefetching the spare. This is
// a one-shot wait on the worker, interruptible by any real redraw.
fn next_request<T>(
    requests: &mpsc::Receiver<Request>,
    slot: &Mutex<Slot<T>>,
    delay: std::time::Duration,
) -> bool {
    while let Ok(request) = requests.recv() {
        if matches!(request, Request::Now) {
            return true;
        }
        loop {
            match requests.recv_timeout(delay) {
                Ok(Request::Now) => return true,
                Ok(Request::Spare) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return false,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // A concurrent redraw may already own the slot and
                    // have queued Now between the timeout and the lock.
                    if slot.lock().unwrap().request() {
                        return true;
                    }
                    break;
                }
            }
        }
    }
    false
}

impl Acquire {
    pub(crate) fn new(
        renderer: &kui_wgpu::Renderer,
        window: &Arc<Window>,
        proxy: EventLoopProxy<UserEvent>,
    ) -> Option<Self> {
        let layer = renderer.metal_layer()?;
        layer.setAllowsNextDrawableTimeout(true);
        let worker_layer = Layer(layer.clone());
        // At most one delayed spare and one immediate request.
        let (ask, requests) = mpsc::sync_channel(2);
        let ready = Arc::new(Mutex::new(Slot::default()));
        let answer = ready.clone();
        let window = window.id();
        unsafe extern "C" {
            fn qos_class_self() -> u32;
            fn pthread_set_qos_class_self_np(class: u32, priority: i32) -> i32;
        }
        let qos = unsafe { qos_class_self() };
        std::thread::Builder::new()
            .name("kui drawable".into())
            .spawn(move || {
                // The drawable wake-up serves the same UI deadline as its
                // caller, rather than a lower-priority background task.
                unsafe {
                    pthread_set_qos_class_self_np(qos, 0);
                }
                // Capture the wrapper, not its non-Send Objective-C field.
                fn acquire(layer: &Layer) -> Option<Drawable> {
                    objc2::rc::autoreleasepool(|_| layer.0.nextDrawable().map(Drawable))
                }
                while next_request(&requests, &answer, std::time::Duration::from_millis(25)) {
                    let value = acquire(&worker_layer);
                    let notify = {
                        let mut slot = answer.lock().unwrap();
                        slot.complete(value)
                    };
                    if notify && proxy.send_event(UserEvent::DrawableReady(window)).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        let this = Self {
            ready,
            ask,
            layer,
            buffers: Buffers {
                triple: renderer.frame_latency() > 1,
                animating: false,
            },
        };
        this.request();
        Some(this)
    }
    pub(crate) fn presented(&mut self, animating: bool) {
        let (count, prefetch) = self.buffers.present(animating);
        if let Some(count) = count {
            self.layer.setMaximumDrawableCount(count);
        }
        if prefetch {
            self.request();
        } else {
            self.configure();
            let _ = self.ask.try_send(Request::Spare);
        }
    }

    fn configure(&self) {
        // Surface reconfiguration restores the full drawable count.
        // Keep the active path free of an extra layer query.
        if !self.buffers.animating && self.layer.maximumDrawableCount() != 2 {
            self.layer.setMaximumDrawableCount(2);
        }
        // wgpu reconfiguration resets this property. Restore bounded
        // acquisition on the UI thread before each new request.
        self.layer.setAllowsNextDrawableTimeout(true);
    }

    pub(crate) fn request(&self) {
        let mut slot = self.ready.lock().unwrap();
        if slot.request() {
            self.configure();
            if self.ask.try_send(Request::Now).is_err() {
                slot.pending = false;
            }
        }
    }
    pub(super) fn animating(&self) -> bool {
        self.buffers.animating
    }

    pub(crate) fn admit(&self) -> bool {
        let mut slot = self.ready.lock().unwrap();
        if slot.ready() {
            return true;
        }
        slot.waiting = true;
        drop(slot);
        self.request();
        false
    }
    pub(crate) fn ready(&self) -> bool {
        self.ready.lock().unwrap().ready()
    }
    pub(crate) fn has_drawable(&self) -> bool {
        self.ready.lock().unwrap().has_drawable()
    }
    pub(crate) fn take(&self) -> Option<Drawable> {
        self.ready.lock().unwrap().take().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::{Buffers, Slot};

    #[test]
    fn delayed_spare_reserves_once_and_yields_to_requested_draws() {
        use super::{Mutex, Request, mpsc, next_request};
        use std::time::Duration;
        let (send, recv) = mpsc::sync_channel(2);
        let slot = Mutex::new(Slot::default());
        send.send(Request::Spare).unwrap();
        assert!(next_request(&recv, &slot, Duration::ZERO));
        assert!(!slot.lock().unwrap().request());
        assert!(!slot.lock().unwrap().complete(Some(1)));
        assert_eq!(slot.lock().unwrap().take(), Some(Some(1)));
        send.send(Request::Spare).unwrap();
        assert!(slot.lock().unwrap().request());
        send.send(Request::Now).unwrap();
        assert!(next_request(&recv, &slot, Duration::from_secs(1)));
        assert!(recv.try_recv().is_err());
        send.send(Request::Spare).unwrap();
        drop(send);
        assert!(!next_request(&recv, &slot, Duration::from_secs(1)));
    }

    #[test]
    fn an_idle_layer_only_fetches_immediately_to_retire_a_third_surface() {
        let mut buffers = Buffers {
            triple: true,
            animating: false,
        };
        assert_eq!(buffers.desired(), 2);
        assert_eq!(buffers.present(false), (None, false));
        for _ in 0..2 {
            assert_eq!(buffers.present(true), (Some(3), true));
            assert_eq!(buffers.present(true), (None, true));
            assert_eq!(buffers.present(false), (Some(2), true));
            assert_eq!(buffers.present(false), (None, false));
        }
    }

    #[test]
    fn a_single_queued_frame_never_uses_a_third_surface() {
        let mut buffers = Buffers {
            triple: false,
            animating: false,
        };
        assert_eq!(buffers.present(true), (None, true));
        assert_eq!(buffers.desired(), 2);
        assert_eq!(buffers.present(false), (None, false));
    }

    #[test]
    fn a_timeout_is_an_admitted_attempt() {
        let mut slot = Slot::<u8>::default();
        assert!(slot.request());
        slot.waiting = true;
        assert!(slot.complete(None), "wake the frame waiting on the worker");
        assert!(slot.ready(), "consume the timeout as a skipped frame");
        assert!(!slot.has_drawable(), "never draw early on a timeout");
        assert_eq!(slot.take(), Some(None));
        assert!(!slot.ready());
        assert!(slot.request(), "the runner can schedule a new attempt");
    }

    #[test]
    fn prefetch_is_bounded_and_does_not_wake_an_idle_window() {
        let mut slot = Slot::default();
        assert!(slot.request());
        assert!(!slot.has_drawable(), "pending draws follow the event loop");
        assert!(!slot.request(), "only one acquisition in flight");
        assert!(
            !slot.complete(Some(1)),
            "idle prefetch never requests a frame"
        );
        assert!(!slot.request(), "one ready drawable is enough");
        assert!(slot.has_drawable(), "a completed prefetch can draw early");
        assert_eq!(slot.take(), Some(Some(1)));
        assert!(
            !slot.has_drawable(),
            "consuming the drawable clears readiness"
        );
        assert!(slot.request());
    }

    #[test]
    fn waiting_frame_is_notified_and_timeout_can_retry() {
        let mut slot = Slot::<u8> {
            waiting: true,
            ..Default::default()
        };
        assert!(slot.request());
        assert!(slot.complete(None));
        assert!(!slot.request(), "consume the result before another attempt");
        assert_eq!(slot.take(), Some(None));
        assert!(slot.request());
        assert!(!slot.complete(Some(2)), "no frame waits for prefetch");
        assert_eq!(slot.take(), Some(Some(2)));
        assert!(!slot.waiting);
        assert!(slot.request());
        assert!(
            !slot.complete(Some(3)),
            "a completed frame clears its wake request"
        );
    }
}
