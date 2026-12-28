//! XdndProxy preserves the position in the protocol, even if the pointer
//! has already moved when a thread gets to the release. A private, unmapped
//! proxy and its own connection leave winit's Xlib event queue untouched.
//! Only panes with zones bind a proxy. Destroying it wakes the receiver
//! and ends its thread, including when no drag was ever started.

use std::os::fd::AsRawFd;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kui_core::{Core, InputEvent, Vec2, input::DropRegions};
use x11rb::connection::Connection;
use x11rb::errors::{ConnectionError, ReplyError};
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ClientMessageEvent, ConnectionExt, CreateWindowAux, EventMask, PropMode,
    SelectionNotifyEvent, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        XdndProxy, XdndAware, XdndEnter, XdndPosition, XdndStatus, XdndDrop,
        XdndLeave, XdndFinished, XdndSelection, XdndActionCopy, XdndActionList,
        XdndTypeList, Uri: b"text/uri-list",
    }
}

#[derive(Default)]
struct View {
    zones: DropRegions,
    scale: f32,
    events: Vec<InputEvent>,
}

struct Receiver {
    conn: RustConnection,
    atoms: Atoms,
    root: Window,
    window: Window,
    proxy: Window,
    view: Mutex<View>,
    wake: crate::Waker,
}

pub(super) struct Target(Arc<Receiver>);

impl Target {
    pub(super) fn attach(window: Window, wake: crate::Waker) -> Option<Self> {
        Self::open(window, wake).ok()
    }

    fn open(window: Window, wake: crate::Waker) -> Result<Self, Box<dyn std::error::Error>> {
        let (conn, _) = x11rb::connect(None)?;
        let atoms = Atoms::new(&conn)?.reply()?;
        let prop = atoms.XdndProxy;
        if conn
            .get_property(false, window, prop, AtomEnum::ANY, 0, 1)?
            .reply()?
            .type_
            != 0
        {
            return Err("window already has an XdndProxy".into());
        }
        let root = conn.get_geometry(window)?.reply()?.root;
        let proxy = conn.generate_id()?;
        conn.create_window(
            0,
            proxy,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new().event_mask(EventMask::STRUCTURE_NOTIFY),
        )?
        .check()?;
        conn.change_property32(
            PropMode::REPLACE,
            proxy,
            atoms.XdndAware,
            AtomEnum::ATOM,
            &[5],
        )?
        .check()?;
        // Sources validate that a proxy names itself before trusting it.
        for id in [proxy, window] {
            conn.change_property32(PropMode::REPLACE, id, prop, AtomEnum::WINDOW, &[proxy])?
                .check()?;
        }
        let target = Self(Arc::new(Receiver {
            conn,
            atoms,
            root,
            window,
            proxy,
            wake,
            view: Mutex::default(),
        }));
        let receiver = target.0.clone();
        std::thread::Builder::new()
            .name("kui-xdnd".into())
            .spawn(move || receiver.run())?;
        Ok(target)
    }

    pub(super) fn update(&mut self, core: &Core, scale: f32) {
        let mut view = self.0.view.lock().unwrap();
        view.zones.update(core);
        view.scale = scale;
    }

    pub(super) fn take(&mut self) -> Vec<InputEvent> {
        std::mem::take(&mut self.0.view.lock().unwrap().events)
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        let r = &self.0;
        let _ = r.conn.delete_property(r.window, r.atoms.XdndProxy);
        let _ = r.conn.destroy_window(r.proxy);
        let _ = r.conn.flush();
    }
}

#[derive(Default)]
struct Drag {
    source: Window,
    version: u32,
    offers_files: bool,
    offers_copy: bool,
    accepts: bool,
    at: Option<Vec2>,
    requested: Option<(u32, Instant)>,
    paths: Vec<String>,
    dropped: bool,
}

fn client_point(packed: u32, origin: (i16, i16), scale: f32) -> Vec2 {
    let x = (packed >> 16) as i16;
    let y = packed as i16;
    Vec2::new(
        (x as f32 - origin.0 as f32) / scale,
        (y as f32 - origin.1 as f32) / scale,
    )
}

impl Receiver {
    /// An unresponsive source must not leave a pending drop forever.
    /// Check x11rb's queue before sleeping on its socket. Idle windows
    /// wait indefinitely and wake when the proxy is destroyed.
    fn next(&self, drag: &Drag) -> Result<Option<Event>, ConnectionError> {
        let Some((_, deadline)) = drag.requested else {
            return self.conn.wait_for_event().map(Some);
        };
        let mut fd = libc::pollfd {
            fd: self.conn.stream().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            if let Some(event) = self.conn.poll_for_event()? {
                return Ok(Some(event));
            }
            // SAFETY: one live pollfd borrowing the receiver's connection.
            if unsafe { libc::poll(&mut fd, 1, left.as_millis() as i32 + 1) } < 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() != std::io::ErrorKind::Interrupted {
                    return Err(e.into());
                }
            }
        }
        Ok(None)
    }

    fn run(&self) {
        let mut drag = Drag::default();
        while let Ok(ev) = self.next(&drag) {
            let result = match ev {
                Some(Event::DestroyNotify(e)) if e.window == self.proxy => break,
                Some(Event::ClientMessage(e)) if e.window == self.window && e.format == 32 => {
                    self.message(&mut drag, e)
                }
                Some(Event::SelectionNotify(e)) => self.selection(&mut drag, e),
                None => self.received(&mut drag),
                _ => continue,
            };
            if result.is_err() {
                self.cancel(&mut drag);
            }
            if self.conn.flush().is_err() {
                break;
            }
        }
    }

    fn emit(&self, event: InputEvent) {
        self.view.lock().unwrap().events.push(event);
        self.wake.wake();
    }

    fn cancel(&self, drag: &mut Drag) {
        if !drag.paths.is_empty() {
            self.emit(InputEvent::DragCancel);
        }
        *drag = Drag::default();
    }

    fn offered(&self, source: Window, property: Atom, needle: Atom) -> bool {
        let Some(reply) = self
            .conn
            .get_property(false, source, property, AtomEnum::ATOM, 0, 256)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        else {
            return false;
        };
        reply
            .value32()
            .is_some_and(|mut atoms| atoms.any(|a| a == needle))
    }

    fn reply(&self, source: Window, kind: Atom, data: [u32; 5]) -> Result<(), ReplyError> {
        let event = ClientMessageEvent::new(32, source, kind, data);
        self.conn
            .send_event(false, source, EventMask::NO_EVENT, event)?;
        Ok(())
    }

    fn message(&self, drag: &mut Drag, event: ClientMessageEvent) -> Result<(), ReplyError> {
        let a = &self.atoms;
        let d = event.data.as_data32();
        let source = d[0];
        let kind = event.type_;
        if source == 0 {
            return Ok(());
        }
        if kind == a.XdndEnter {
            self.cancel(drag);
            drag.source = source;
            drag.version = d[1] >> 24;
            drag.offers_files = if d[1] & 1 == 0 {
                d[2..].contains(&a.Uri)
            } else {
                self.offered(source, a.XdndTypeList, a.Uri)
            };
            drag.offers_copy = self.offered(source, a.XdndActionList, a.XdndActionCopy);
        } else if source != drag.source {
            return Ok(());
        } else if kind == a.XdndLeave {
            self.cancel(drag);
        } else if kind == a.XdndPosition && !drag.dropped {
            // Translate the window's origin, not the pointer. The position
            // in data[2] is two signed screen coordinates, in physical px.
            let origin = self
                .conn
                .translate_coordinates(self.window, self.root, 0, 0)?
                .reply()?;
            let view = self.view.lock().unwrap();
            let at = client_point(d[2], (origin.dst_x, origin.dst_y), view.scale);
            let copy = drag.offers_files
                && (drag.offers_copy || d[4] == a.XdndActionCopy)
                && origin.same_screen
                && !view.zones.is_empty();
            drag.accepts = copy && view.zones.contains(at);
            drop(view);
            drag.at = Some(at);
            if !copy {
                // A source may change its action when a modifier changes.
                // Do not request or highlight data we cannot accept.
                drag.requested = None;
                if !drag.paths.is_empty() {
                    drag.paths.clear();
                    self.emit(InputEvent::DragCancel);
                }
            } else if drag.requested.is_none() && drag.paths.is_empty() {
                drag.requested = Some((d[3], Instant::now() + Duration::from_secs(5)));
                self.conn.convert_selection(
                    self.proxy,
                    a.XdndSelection,
                    a.Uri,
                    a.XdndSelection,
                    d[3],
                )?;
            }
            if !drag.paths.is_empty() {
                self.emit(InputEvent::DragFiles {
                    paths: drag.paths.clone(),
                    at,
                });
            }
            // Bit 1 asks for all motion, including within a single zone.
            let action = if drag.accepts { a.XdndActionCopy } else { 0 };
            self.reply(
                source,
                a.XdndStatus,
                [self.window, 2 | u32::from(drag.accepts), 0, 0, action],
            )?;
        } else if kind == a.XdndDrop {
            drag.dropped = true;
            if !drag.accepts || drag.requested.is_none() {
                self.finish(drag)?;
            }
        }
        Ok(())
    }

    fn selection(&self, drag: &mut Drag, e: SelectionNotifyEvent) -> Result<(), ReplyError> {
        let a = &self.atoms;
        if e.requestor != self.proxy
            || e.selection != a.XdndSelection
            || e.target != a.Uri
            || drag.requested.map(|(time, _)| time) != Some(e.time)
        {
            return Ok(());
        }
        if e.property == a.XdndSelection {
            // Up to 1 MiB. Chunked INCR transfers are not accepted.
            let reply = self
                .conn
                .get_property(true, self.proxy, e.property, AtomEnum::ANY, 0, 256 * 1024)?
                .reply()?;
            if reply.bytes_after == 0 && reply.type_ == a.Uri && reply.format == 8 {
                drag.paths = super::paths(&reply.value);
            }
        }
        self.received(drag)
    }

    fn received(&self, drag: &mut Drag) -> Result<(), ReplyError> {
        drag.requested = None;
        if drag.paths.is_empty() {
            drag.offers_files = false;
            drag.accepts = false;
        } else if let Some(at) = drag.at {
            self.emit(InputEvent::DragFiles {
                paths: drag.paths.clone(),
                at,
            });
        }
        if drag.dropped {
            self.finish(drag)?;
        }
        Ok(())
    }

    fn finish(&self, drag: &mut Drag) -> Result<(), ReplyError> {
        let source = drag.source;
        let mut reply = [self.window, 0, 0, 0, 0];
        if let Some(at) = drag.at
            && drag.accepts
            && !drag.paths.is_empty()
            && self.view.lock().unwrap().zones.contains(at)
        {
            self.emit(InputEvent::DropFiles {
                paths: std::mem::take(&mut drag.paths),
                at,
            });
            if drag.version >= 5 {
                reply[1] = 1;
                reply[2] = self.atoms.XdndActionCopy;
            }
        }
        self.cancel(drag);
        self.reply(source, self.atoms.XdndFinished, reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xdnd_position_uses_signed_screen_pixels_and_the_window_scale() {
        let packed = u32::from((-20i16) as u16) << 16 | u32::from((-60i16) as u16);
        assert_eq!(client_point(packed, (-620, -100), 2.), Vec2::new(300., 20.));
        assert_eq!(
            client_point((700 << 16) | 295, (400, 200), 1.),
            Vec2::new(300., 95.)
        );
    }
}
