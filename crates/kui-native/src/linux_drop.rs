//! Winit 0.30 discards XDnD coordinates and has no Wayland data device.
//! Bind a receiver only for panes that have declared a drop zone. Each
//! receiver is retired before its winit window is dropped (ADR 0031).

use kui_core::{Core, InputEvent, input::DropRegions};
use std::sync::Arc;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

mod wayland;
mod x11;

#[derive(Default)]
pub(crate) struct Target(Receiver);

#[derive(Default)]
enum Receiver {
    #[default]
    Dormant,
    Unavailable,
    X11(Box<x11::Target>),
    Wayland(Box<wayland::Target>),
}

impl Target {
    pub(super) fn update(
        &mut self,
        window: &Arc<Window>,
        core: &Core,
        scale: f32,
        wake: impl FnOnce() -> Option<crate::Waker>,
    ) {
        if matches!(self.0, Receiver::Dormant) {
            let mut zones = DropRegions::default();
            zones.update(core);
            if zones.is_empty() {
                return;
            }
            let Some(wake) = wake() else { return };
            self.0 =
                match window.window_handle().map(|h| h.as_raw()) {
                    Ok(RawWindowHandle::Xlib(x)) => x11::Target::attach(x.window as u32, wake)
                        .map(|t| Receiver::X11(Box::new(t))),
                    Ok(RawWindowHandle::Xcb(x)) => x11::Target::attach(x.window.get(), wake)
                        .map(|t| Receiver::X11(Box::new(t))),
                    Ok(RawWindowHandle::Wayland(_)) => wayland::Target::attach(window, wake)
                        .map(|t| Receiver::Wayland(Box::new(t))),
                    _ => None,
                }
                .unwrap_or(Receiver::Unavailable);
        }
        match &mut self.0 {
            Receiver::X11(t) => t.update(core, scale),
            Receiver::Wayland(t) => t.update(core, scale),
            Receiver::Dormant | Receiver::Unavailable => {}
        }
    }

    pub(super) fn take(&mut self) -> Vec<InputEvent> {
        match &mut self.0 {
            Receiver::X11(t) => t.take(),
            Receiver::Wayland(t) => t.take(),
            Receiver::Dormant | Receiver::Unavailable => Vec::new(),
        }
    }

    pub(super) fn deadline(&self) -> Option<std::time::Instant> {
        match &self.0 {
            Receiver::Wayland(t) => t.deadline(),
            _ => None,
        }
    }

    pub(super) fn installed(&self) -> bool {
        matches!(self.0, Receiver::X11(_) | Receiver::Wayland(_))
    }
}

/// text/uri-list can contain comments and non-file URLs. Do not turn a
/// remote authority into an absolute path on the local machine.
fn paths(data: &[u8]) -> Vec<String> {
    fn decoded(path: &str) -> Option<String> {
        let mut bytes = path.bytes();
        let mut out = Vec::with_capacity(path.len());
        while let Some(b) = bytes.next() {
            let b = if b == b'%' {
                let hi = char::from(bytes.next()?).to_digit(16)?;
                let lo = char::from(bytes.next()?).to_digit(16)?;
                (hi * 16 + lo) as u8
            } else {
                b
            };
            if b == 0 {
                return None;
            }
            out.push(b);
        }
        String::from_utf8(out).ok()
    }
    data.split(|&b| b == b'\n')
        .filter_map(|line| {
            let line = std::str::from_utf8(line).ok()?.trim_end_matches('\r');
            let path = line.strip_prefix("file:")?;
            let path = if let Some(rest) = path.strip_prefix("//") {
                let (host, _) = rest.split_once('/')?;
                if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
                    return None;
                }
                &rest[host.len()..]
            } else {
                path
            };
            if !path.starts_with('/') || path.contains(['?', '#']) {
                return None;
            }
            decoded(path)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_file_uris_become_paths() {
        let files = paths(b"#comment\r\nfile:///tmp/a%20b%23c\r\nfile://localhost/tmp/%C3%A9\nfile:/tmp/c\n\
                            file://other/tmp/wrong\nhttps://example.org/\nfile:relative\nfile:///a%00b");
        assert_eq!(files, ["/tmp/a b#c", "/tmp/é", "/tmp/c"]);
    }

    #[test]
    fn malformed_entries_never_become_replacement_paths() {
        let invalid = b"file:///a%\nfile:///b%0\nfile:///c%gg\nfile:///d%ff\nfile:///\xff\nfile:///x%00y\nfile:///tmp/a#b\nfile://host/tmp";
        assert!(paths(invalid).is_empty());
    }
}
