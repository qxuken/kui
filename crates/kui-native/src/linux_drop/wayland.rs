//! Wayland file drops. Winit owns the display and the surfaces. Their
//! data devices live on a separate queue, shared by all target windows.
//! A device receives clipboard offers as well. Discard our copy without
//! requesting its data or changing the selection.

use crate::Waker;
use kui_core::{Core, InputEvent, Vec2, input::DropRegions};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::io::{ErrorKind, Read};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::net::UnixStream;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use wayland_backend::client::Backend;
use wayland_client::protocol::{
    wl_data_device::{self, WlDataDevice},
    wl_data_device_manager::{DndAction, WlDataDeviceManager},
    wl_data_offer::{self, WlDataOffer},
    wl_registry::{self, WlRegistry},
    wl_seat::WlSeat,
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child,
};
use winit::raw_window_handle::{
    HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
};
use winit::window::Window;

const URI: &str = "text/uri-list";

thread_local! {
    static SHARED: RefCell<Weak<RefCell<Receiver>>> = const { RefCell::new(Weak::new()) };
}

pub(super) struct Target {
    receiver: Rc<RefCell<Receiver>>,
    surface: usize,
    // Keep winit's display alive through receiver shutdown.
    _window: Arc<Window>,
}

impl Target {
    pub(super) fn attach(window: &Arc<Window>, wake: Waker) -> Option<Self> {
        let RawDisplayHandle::Wayland(d) = window.display_handle().ok()?.as_raw() else {
            return None;
        };
        let RawWindowHandle::Wayland(w) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        let surface = w.surface.as_ptr().addr();
        let receiver = SHARED.with_borrow_mut(|slot| {
            if let Some(receiver) = slot.upgrade() {
                return Some(receiver);
            }
            // SAFETY: each Target holds a strong reference to a window
            // on this display. The final Target joins the reader before
            // dropping its queue and then its window.
            let receiver = Rc::new(RefCell::new(Receiver::new(
                d.display.as_ptr().addr(),
                || {
                    Connection::from_backend(unsafe {
                        Backend::from_foreign_display(d.display.as_ptr().cast())
                    })
                },
                wake,
            )?));
            *slot = Rc::downgrade(&receiver);
            Some(receiver)
        })?;
        receiver
            .borrow_mut()
            .state
            .targets
            .insert(surface, Client::default());
        Some(Self {
            receiver,
            surface,
            _window: window.clone(),
        })
    }

    pub(super) fn update(&mut self, core: &Core, _scale: f32) {
        if let Some(target) = self
            .receiver
            .borrow_mut()
            .state
            .targets
            .get_mut(&self.surface)
        {
            target.zones.update(core);
        }
    }

    // Only the front release is polled. Later offers and active drags
    // resume once it completes, so their elapsed retries must not spin.
    pub(super) fn deadline(&self) -> Option<Instant> {
        let receiver = self.receiver.borrow();
        let client = receiver.state.targets.get(&self.surface)?;
        // Another pane may have pumped the shared queue after this
        // client drained its own events. Do not sleep past that delivery.
        if !client.events.is_empty() {
            return Some(Instant::now());
        }
        if let Some(drag) = client.released.front() {
            return drag.next_read;
        }
        receiver
            .state
            .seats
            .values()
            .filter_map(|seat| seat.drag.as_ref())
            .filter(|d| d.surface == self.surface)
            .filter_map(|d| d.next_read)
            .min()
    }

    pub(super) fn take(&mut self) -> Vec<InputEvent> {
        let mut receiver = self.receiver.borrow_mut();
        receiver.dispatch();
        std::mem::take(
            &mut receiver
                .state
                .targets
                .get_mut(&self.surface)
                .unwrap()
                .events,
        )
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        let mut receiver = self.receiver.borrow_mut();
        receiver.state.targets.remove(&self.surface);
        for seat in receiver.state.seats.values_mut() {
            if seat
                .drag
                .as_ref()
                .is_some_and(|d| d.surface == self.surface)
            {
                seat.drag = None;
            }
        }
    }
}

#[derive(Default)]
struct Client {
    zones: DropRegions,
    events: Vec<InputEvent>,
    // A release can precede the writer closing its stream. Keep released
    // offers out of the seat's active gesture so leave or the next enter
    // cannot cancel an already accepted drop.
    released: VecDeque<Drag>,
}

#[derive(Default)]
struct State {
    targets: HashMap<usize, Client>,
    seats: HashMap<u32, Seat>,
    manager: Option<WlDataDeviceManager>,
}

// wl_display.get_registry allocates server resources until disconnect.
// Keep the globals and their queue across successive target windows.
// As in linux_blur, winit owns one display for the event loop's lifetime.
// The static must never release a foreign queue after that display dies.
struct Idle {
    display: usize,
    conn: Connection,
    queue: EventQueue<State>,
    state: State,
}
static IDLE: Mutex<Option<Idle>> = Mutex::new(None);

struct Receiver {
    display: usize,
    conn: Connection,
    queue: Option<EventQueue<State>>,
    state: State,
    stop: UnixStream,
    reader: Option<thread::JoinHandle<()>>,
}

impl Receiver {
    fn new(display: usize, connect: impl FnOnce() -> Connection, wake: Waker) -> Option<Self> {
        let mut idle = IDLE.lock().unwrap();
        if idle.as_ref().is_some_and(|saved| saved.display != display) {
            return None;
        }
        let (conn, queue, state) = if let Some(saved) = idle.take() {
            (saved.conn, saved.queue, saved.state)
        } else {
            let conn = connect();
            let queue = conn.new_event_queue();
            conn.display().get_registry(&queue.handle(), ());
            conn.flush().ok()?;
            (conn, queue, State::default())
        };
        let (stop, signal) = UnixStream::pair().ok()?;
        let watch_conn = conn.clone();
        let reader = thread::Builder::new()
            .name("kui-wayland-drop".into())
            .spawn(move || watch(watch_conn, signal, wake))
            .ok()?;
        Some(Self {
            display,
            conn,
            queue: Some(queue),
            state,
            stop,
            reader: Some(reader),
        })
    }

    fn dispatch(&mut self) {
        let queue = self.queue.as_mut().unwrap();
        let _ = queue.dispatch_pending(&mut self.state);
        self.state.bind_devices(&queue.handle());
        self.reader.as_ref().unwrap().thread().unpark();
        let State { seats, targets, .. } = &mut self.state;
        for client in targets.values_mut() {
            while let Some(drag) = client.released.front_mut() {
                if !drag.poll(&mut client.events, &client.zones, true) {
                    break;
                }
                client.released.pop_front();
            }
        }
        for seat in seats.values_mut() {
            if let Some(drag) = &mut seat.drag
                && let Some(client) = targets.get_mut(&drag.surface)
                && client.released.is_empty()
                && drag.poll(&mut client.events, &client.zones, false)
            {
                seat.drag = None;
            }
        }
        let _ = queue.flush();
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let _ = self.stop.shutdown(std::net::Shutdown::Both);
        let reader = self.reader.take().unwrap();
        reader.thread().unpark();
        let _ = reader.join();
        for seat in self.state.seats.values_mut() {
            if let Some(device) = seat.device.take() {
                device.release();
            }
        }
        let queue = self.queue.take().unwrap();
        let _ = queue.flush();
        *IDLE.lock().unwrap() = Some(Idle {
            display: self.display,
            conn: self.conn.clone(),
            queue,
            state: std::mem::take(&mut self.state),
        });
    }
}

// Winit sleeps through events that belong only to another Wayland queue.
// Join libwayland's synchronized read without dispatching either queue on
// this thread. Wake the GUI only for a pending event on ours.
fn watch(conn: Connection, stop: UnixStream, wake: Waker) {
    let mut fds = [stop.as_raw_fd(), conn.as_fd().as_raw_fd()].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    loop {
        let guard = conn.prepare_read();
        // SAFETY: both descriptors are borrowed for this function's life.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, if guard.is_some() { -1 } else { 0 }) };
        if n < 0 && std::io::Error::last_os_error().kind() == ErrorKind::Interrupted {
            continue;
        }
        if n < 0 || fds[0].revents != 0 || fds[1].revents & (libc::POLLERR | libc::POLLHUP) != 0 {
            return;
        }
        if let Some(guard) = guard {
            if guard.read_without_dispatch().is_err() {
                return;
            }
        } else {
            wake.wake();
            thread::park();
        }
    }
}

struct Seat {
    seat: WlSeat,
    device: Option<WlDataDevice>,
    drag: Option<Drag>,
}

impl Drop for Seat {
    fn drop(&mut self) {
        if let Some(device) = &self.device {
            device.release()
        }
        if self.seat.version() >= 5 {
            self.seat.release()
        }
    }
}

delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: WlDataDeviceManager);

impl Dispatch<WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        reg: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use wl_registry::Event;
        match event {
            Event::Global {
                name,
                interface,
                version,
            } if interface == "wl_data_device_manager" && version >= 3 => {
                state.manager = Some(reg.bind(name, 3, qh, ()));
            }
            Event::Global {
                name,
                interface,
                version,
            } if interface == "wl_seat" => {
                let seat = reg.bind(name, version.min(5), qh, ());
                state.seats.insert(
                    name,
                    Seat {
                        seat,
                        device: None,
                        drag: None,
                    },
                );
            }
            Event::GlobalRemove { name } => {
                if let Some(mut seat) = state.seats.remove(&name) {
                    seat.cancel(&mut state.targets);
                }
            }
            _ => {}
        }
    }
}

impl State {
    fn bind_devices(&mut self, qh: &QueueHandle<Self>) {
        if let Some(manager) = &self.manager {
            for (&name, seat) in &mut self.seats {
                seat.device
                    .get_or_insert_with(|| manager.get_data_device(&seat.seat, qh, name));
            }
        }
    }
}

#[derive(Default)]
struct Offer {
    uri: AtomicBool,
    copy: AtomicBool,
}

impl Dispatch<WlDataOffer, Offer> for State {
    fn event(
        _: &mut Self,
        _: &WlDataOffer,
        event: wl_data_offer::Event,
        data: &Offer,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_offer::Event::Offer { mime_type } if mime_type == URI => {
                data.uri.store(true, Ordering::Relaxed)
            }
            wl_data_offer::Event::Action { dnd_action } => data.copy.store(
                dnd_action == WEnum::Value(DndAction::Copy),
                Ordering::Relaxed,
            ),
            _ => {}
        }
    }
}

impl Seat {
    fn cancel(&mut self, targets: &mut HashMap<usize, Client>) {
        if let Some(drag) = self.drag.take()
            && !drag.paths.is_empty()
            && let Some(client) = targets.get_mut(&drag.surface)
        {
            client.events.push(InputEvent::DragCancel);
        }
    }
}

impl Dispatch<WlDataDevice, u32> for State {
    event_created_child!(State, WlDataDevice, [0 => (WlDataOffer, Offer::default())]);
    fn event(
        state: &mut Self,
        device: &WlDataDevice,
        event: wl_data_device::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_data_device::Event;
        let Some(seat) = state
            .seats
            .get_mut(name)
            .filter(|s| s.device.as_ref() == Some(device))
        else {
            // A late offer from a device released with the last target.
            if let Event::Selection { id: Some(offer) }
            | Event::Enter {
                id: Some(offer), ..
            } = event
            {
                offer.destroy();
            }
            return;
        };
        match event {
            Event::Selection { id: Some(offer) } => offer.destroy(),
            Event::Enter {
                serial,
                surface,
                x,
                y,
                id,
            } => {
                seat.cancel(&mut state.targets);
                let Some(offer) = id else { return };
                let surface = surface.id().as_ptr().addr();
                if !offer
                    .data::<Offer>()
                    .is_some_and(|data| data.uri.load(Ordering::Relaxed))
                    || state
                        .targets
                        .get(&surface)
                        .is_none_or(|target| target.zones.is_empty() || target.released.len() >= 8)
                {
                    offer.destroy();
                    return;
                }
                let Some((input, output)) = UnixStream::pair()
                    .ok()
                    .filter(|(input, _)| input.set_nonblocking(true).is_ok())
                else {
                    offer.destroy();
                    return;
                };
                offer.set_actions(DndAction::Copy, DndAction::Copy);
                let mut drag = Drag {
                    offer,
                    serial,
                    surface,
                    at: Vec2::default(),
                    accepted: false,
                    next_read: None,
                    stream: Some(input),
                    bytes: Vec::new(),
                    paths: Vec::new(),
                    started: Instant::now(),
                };
                drag.motion(&mut state.targets, x, y);
                drag.offer.receive(URI.into(), output.as_fd());
                seat.drag = Some(drag);
            }
            Event::Motion { x, y, .. } => {
                if let Some(drag) = &mut seat.drag {
                    drag.motion(&mut state.targets, x, y);
                }
            }
            Event::Drop => {
                if let Some(drag) = seat.drag.take()
                    && let Some(client) = state.targets.get_mut(&drag.surface)
                {
                    client.released.push_back(drag);
                }
            }
            Event::Leave => seat.cancel(&mut state.targets),
            _ => {}
        }
    }
}

struct Drag {
    offer: WlDataOffer,
    serial: u32,
    surface: usize,
    at: Vec2,
    accepted: bool,
    next_read: Option<Instant>,
    stream: Option<UnixStream>,
    bytes: Vec<u8>,
    paths: Vec<String>,
    started: Instant,
}

impl Drop for Drag {
    fn drop(&mut self) {
        self.offer.destroy()
    }
}

impl Drag {
    fn motion(&mut self, targets: &mut HashMap<usize, Client>, x: f64, y: f64) {
        let Some(client) = targets.get_mut(&self.surface) else {
            return;
        };
        // Surface coordinates are already logical pixels at every scale.
        self.at = Vec2::new(x as f32, y as f32);
        self.accepted = client.zones.contains(self.at);
        self.offer
            .accept(self.serial, self.accepted.then(|| URI.into()));
        if !self.paths.is_empty() {
            client.events.push(InputEvent::DragFiles {
                paths: self.paths.clone(),
                at: self.at,
            });
        }
    }

    // Wayland allows reading the URI list on enter. Leave may follow
    // Drop immediately, before the source has finished writing the list.
    fn poll(&mut self, events: &mut Vec<InputEvent>, zones: &DropRegions, dropped: bool) -> bool {
        if let Some(stream) = &mut self.stream {
            // Keep stream retries separate from the host's wake_at slot.
            let now = Instant::now();
            if self.next_read.is_some_and(|at| at > now) {
                return false;
            }
            const LIMIT: usize = 1 << 20;
            let result = stream
                .take((LIMIT + 1 - self.bytes.len()) as u64)
                .read_to_end(&mut self.bytes);
            if self.bytes.len() > LIMIT || self.started.elapsed() >= Duration::from_secs(5) {
                return true;
            }
            match result {
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    let at = now + Duration::from_millis(10);
                    self.next_read = Some(at);
                    return false;
                }
                Err(_) => return true,
                Ok(_) => {}
            }
            self.next_read = None;
            self.stream = None;
            self.paths = super::paths(&self.bytes);
            self.bytes = Vec::new();
            if self.paths.is_empty() {
                return true;
            }
            events.push(InputEvent::DragFiles {
                paths: self.paths.clone(),
                at: self.at,
            });
        }
        if !dropped {
            return false;
        }
        if self.accepted
            && zones.contains(self.at)
            && self
                .offer
                .data::<Offer>()
                .is_some_and(|o| o.copy.load(Ordering::Relaxed))
        {
            self.offer.finish();
            events.push(InputEvent::DropFiles {
                paths: std::mem::take(&mut self.paths),
                at: self.at,
            });
        } else {
            events.push(InputEvent::DragCancel);
        }
        true
    }
}
