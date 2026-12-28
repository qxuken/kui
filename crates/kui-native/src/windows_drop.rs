//! File drags on Windows (ADR 0031, W19). winit 0.30 opens OLE but
//! drops the coordinates of all three callbacks. Replace its target on
//! the window thread and queue the actual client points, including the
//! release. OLE asks for the effect synchronously, so keep a snapshot
//! of the last frame's drop geometry and hit-test the actual point.

use kui_core::{InputEvent, Vec2};

#[cfg(windows)]
pub use native::Target;

#[derive(Default)]
struct Drag {
    paths: Vec<String>,
    queue: Vec<InputEvent>,
    zones: kui_core::input::DropRegions,
}

impl Drag {
    fn enter(&mut self, paths: Vec<String>) {
        self.paths = paths;
    }

    fn point(&mut self, client: (i32, i32), scale: f32, dropped: bool) -> bool {
        if self.paths.is_empty() {
            return false;
        }
        let at = Vec2::new(client.0 as f32 / scale, client.1 as f32 / scale);
        let accepts = self.zones.contains(at);
        if dropped && !accepts {
            self.leave();
            return false;
        }
        self.queue.push(if dropped {
            InputEvent::DropFiles {
                paths: std::mem::take(&mut self.paths),
                at,
            }
        } else {
            InputEvent::DragFiles {
                paths: self.paths.clone(),
                at,
            }
        });
        accepts
    }

    fn leave(&mut self) {
        if !self.paths.is_empty() {
            self.paths.clear();
            self.queue.push(InputEvent::DragCancel);
        }
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::{Arc, Weak};

    use windows::Win32::Foundation::{HWND, POINT, POINTL};
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
    use windows::Win32::System::Ole::{
        CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl,
        RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
    };
    use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
    use windows::core::{Ref, Result, implement};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;

    use crate::Waker;

    pub struct Target(Rc<RefCell<Drag>>);

    impl Target {
        pub fn attach(window: &Arc<Window>, wake: Waker) -> Option<Self> {
            Self::register(window, wake).map(|(target, _)| target)
        }

        fn register(window: &Arc<Window>, wake: Waker) -> Option<(Self, IDropTarget)> {
            let RawWindowHandle::Win32(h) = window.window_handle().ok()?.as_raw() else {
                return None;
            };
            let hwnd = HWND(h.hwnd.get() as _);
            let drag = Rc::new(RefCell::new(Drag::default()));
            let target: IDropTarget = Receiver {
                hwnd,
                window: Arc::downgrade(window),
                drag: Rc::downgrade(&drag),
                wake,
            }
            .into();
            // SAFETY: this is the HWND's thread. winit has initialized
            // OLE and registered its own target here. RegisterDragDrop
            // retains ours until winit's RevokeDragDrop at WM_DESTROY.
            unsafe {
                RevokeDragDrop(hwnd).ok()?;
                if let Err(error) = RegisterDragDrop(hwnd, &target) {
                    eprintln!("kui: cannot register file drop target: {error}");
                    return None;
                }
            }
            Some((Self(drag), target))
        }

        pub fn take(&self) -> Vec<InputEvent> {
            std::mem::take(&mut self.0.borrow_mut().queue)
        }

        pub fn update(&self, core: &kui_core::Core) {
            self.0.borrow_mut().zones.update(core);
        }
    }

    #[implement(IDropTarget)]
    struct Receiver {
        hwnd: HWND,
        window: Weak<Window>,
        // Winit posts its destruction message asynchronously. OLE can
        // retain this interface beyond the pane's lifetime, even while
        // another owner still holds a strong reference to the window.
        drag: std::rc::Weak<RefCell<Drag>>,
        wake: Waker,
    }

    impl Receiver {
        fn point(&self, pt: &POINTL, effect: *mut DROPEFFECT, dropped: bool) {
            // SAFETY: the OLE callback provides a writable in/out effect.
            let Some(effect) = (unsafe { effect.as_mut() }) else {
                return;
            };
            let allowed = effect.0 & DROPEFFECT_COPY.0 != 0;
            *effect = DROPEFFECT_NONE;
            let Some(drag) = self.drag.upgrade() else {
                return;
            };
            if drag.borrow().paths.is_empty() {
                return;
            }
            let Some(window) = self.window.upgrade() else {
                return;
            };
            let mut p = POINT { x: pt.x, y: pt.y };
            // SAFETY: the callback's own window is alive. Use precisely
            // the point OLE gave us, never a later GetCursorPos sample.
            if !allowed || !unsafe { ScreenToClient(self.hwnd, &mut p) }.as_bool() {
                drag.borrow_mut().leave();
            } else if drag
                .borrow_mut()
                .point((p.x, p.y), window.scale_factor() as f32, dropped)
            {
                *effect = DROPEFFECT_COPY;
            }
            self.wake.wake();
        }
    }

    impl IDropTarget_Impl for Receiver_Impl {
        fn DragEnter(
            &self,
            data: Ref<IDataObject>,
            _: MODIFIERKEYS_FLAGS,
            pt: &POINTL,
            effect: *mut DROPEFFECT,
        ) -> Result<()> {
            // GetData can call back into the application. Hold no
            // RefCell borrow while talking to the drag source.
            // SAFETY: OLE supplies an in/out effect for this callback.
            let copy = unsafe { effect.as_ref() }.is_some_and(|e| e.0 & DROPEFFECT_COPY.0 != 0);
            if let Some(drag) = self.drag.upgrade() {
                let paths = if copy && !drag.borrow().zones.is_empty() {
                    data.as_ref().map(paths).unwrap_or_default()
                } else {
                    Vec::new()
                };
                drag.borrow_mut().enter(paths);
            }
            self.point(pt, effect, false);
            Ok(())
        }

        fn DragOver(
            &self,
            _: MODIFIERKEYS_FLAGS,
            pt: &POINTL,
            effect: *mut DROPEFFECT,
        ) -> Result<()> {
            self.point(pt, effect, false);
            Ok(())
        }

        fn DragLeave(&self) -> Result<()> {
            if let Some(drag) = self.drag.upgrade() {
                drag.borrow_mut().leave();
                self.wake.wake();
            }
            Ok(())
        }

        fn Drop(
            &self,
            _: Ref<IDataObject>,
            _: MODIFIERKEYS_FLAGS,
            pt: &POINTL,
            effect: *mut DROPEFFECT,
        ) -> Result<()> {
            self.point(pt, effect, true);
            Ok(())
        }
    }

    fn paths(data: &IDataObject) -> Vec<String> {
        let format = FORMATETC {
            cfFormat: CF_HDROP.0,
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        // SAFETY: request CF_HDROP in an HGLOBAL and pass that handle
        // only to DragQueryFileW. OLE owns the medium until the matching
        // ReleaseStgMedium, including when it supplied a release object.
        unsafe {
            let Ok(mut medium) = data.GetData(&format) else {
                return Vec::new();
            };
            let mut paths = Vec::new();
            if medium.tymed == format.tymed {
                let drop = HDROP(medium.u.hGlobal.0);
                for i in 0..DragQueryFileW(drop, u32::MAX, None) {
                    let len = DragQueryFileW(drop, i, None);
                    let mut buf = vec![0; len as usize + 1];
                    if len > 0 && DragQueryFileW(drop, i, Some(&mut buf)) == len {
                        paths.push(String::from_utf16_lossy(&buf[..len as usize]));
                    }
                }
            }
            ReleaseStgMedium(&mut medium);
            paths
        }
    }

    /// Exercise the registered COM interface on Windows without moving
    /// the desktop pointer or relying on a shell drag in progress.
    #[test]
    fn hidden_window_ole_callbacks_use_the_release_point_and_retire_with_the_pane() {
        use kui_core::{Core, NodeSpec, Size};
        use windows::Win32::Graphics::Gdi::ClientToScreen;
        use windows::Win32::System::Ole::DROPEFFECT_MOVE;
        use windows::Win32::UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName};
        use windows::core::HSTRING;
        use winit::event_loop::EventLoop;
        use winit::platform::windows::EventLoopBuilderExtWindows;

        let event_loop = EventLoop::builder().with_any_thread(true).build().unwrap();
        // The test does not run a UI loop. The hidden window supplies
        // OLE initialization, a real HWND and the monitor's DPI.
        #[allow(deprecated)]
        let window = Arc::new(
            event_loop
                .create_window(Window::default_attributes().with_visible(false))
                .unwrap(),
        );
        let RawWindowHandle::Win32(h) = window.window_handle().unwrap().as_raw() else {
            panic!("expected a Windows HWND")
        };
        let (target, receiver) =
            Target::register(&window, Waker::headless(Default::default())).unwrap();
        let scale = window.scale_factor() as f32;
        let mut core = Core::new();
        let mut ui = core.frame(Size::new(200., 100.), scale);
        ui.configure_root(NodeSpec::row().fill());
        for label in ["Left", "Right"] {
            ui.leaf_keyed(label, NodeSpec::column().size(100., 100.).on_drop(label));
        }
        ui.finish();
        target.update(&core);
        let screen = |x: f32| {
            let mut p = POINT {
                x: (x * scale).round() as i32,
                y: (40. * scale).round() as i32,
            };
            // SAFETY: the test owns the window and point on this thread.
            assert!(unsafe { ClientToScreen(HWND(h.hwnd.get() as _), &mut p) }.as_bool());
            POINTL { x: p.x, y: p.y }
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("two 二.txt");
        std::fs::write(&path, b"test").unwrap();
        let keys = MODIFIERKEYS_FLAGS::default();
        // SAFETY: winit initialized OLE on this thread. The shell item,
        // target, window and writable effect all outlive the callbacks.
        unsafe {
            let item: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(path.as_path()), None).unwrap();
            let data: IDataObject = item.BindToHandler(None, &BHID_DataObject).unwrap();
            let mut effect = DROPEFFECT_COPY;
            receiver
                .DragEnter(&data, keys, screen(20.), &mut effect)
                .unwrap();
            assert_eq!(effect, DROPEFFECT_COPY);
            receiver.DragOver(keys, screen(80.), &mut effect).unwrap();
            receiver
                .Drop(&data, keys, screen(160.), &mut effect)
                .unwrap();
            assert_eq!(effect, DROPEFFECT_COPY);
            let events = target.take();
            assert_eq!(events.len(), 3);
            let InputEvent::DropFiles { paths, at } = &events[2] else {
                panic!("missing drop")
            };
            assert_eq!(paths.len(), 1);
            assert!(std::path::Path::new(&paths[0]).ends_with("two 二.txt"));
            assert!((at.x - 160.).abs() < 1. && (at.y - 40.).abs() < 1.);
            receiver
                .DragEnter(&data, keys, screen(20.), &mut effect)
                .unwrap();
            receiver.DragLeave().unwrap();
            assert!(matches!(
                target.take().as_slice(),
                [InputEvent::DragFiles { .. }, InputEvent::DragCancel]
            ));
            receiver
                .DragEnter(&data, keys, screen(20.), &mut effect)
                .unwrap();
            effect = DROPEFFECT_MOVE;
            receiver
                .Drop(&data, keys, screen(160.), &mut effect)
                .unwrap();
            assert_eq!(effect, DROPEFFECT_NONE);
            assert!(matches!(target.take().last(), Some(InputEvent::DragCancel)));
            drop(target);
            effect = DROPEFFECT_COPY;
            receiver
                .DragEnter(&data, keys, screen(20.), &mut effect)
                .unwrap();
            assert_eq!(effect, DROPEFFECT_NONE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kui_core::{Core, NodeSpec, Size, Value};

    #[test]
    fn one_drag_crosses_two_zones_and_releases_at_its_own_point() {
        let mut core = Core::new();
        let mut ui = core.frame(Size::new(200.0, 100.0), 2.0);
        ui.configure_root(NodeSpec::row().fill());
        let [first, second] = ["first", "second"].map(|name| {
            let key = ui.child_key(name);
            ui.leaf_keyed(
                name,
                NodeSpec::column()
                    .size(100.0, 100.0)
                    .radius(12.0)
                    .on_drop(name),
            );
            key
        });
        ui.finish();

        let mut drag = Drag::default();
        drag.zones.update(&core);
        assert!(!drag.zones.is_empty());
        assert!(!drag.zones.contains(Vec2::new(1.0, 1.0)));
        drag.enter(vec!["one".into(), "二".into()]);
        // OLE's screen points have already been converted to client
        // pixels. Queue the whole crossing before the runner wakes.
        for x in [-10, 20, 80, 240] {
            assert_eq!(drag.point((x, 30), 2.0, false), x >= 0);
        }
        assert!(drag.point((310, 42), 2.0, true));
        drag.leave();
        let events: Vec<_> = drag
            .queue
            .drain(..)
            .flat_map(|input| core.handle_input(input))
            .collect();
        let expected = [
            (first, "enter", Some(10.0)),
            (first, "move", Some(40.0)),
            (first, "leave", None),
            (second, "enter", Some(120.0)),
            (second, "drop", Some(155.0)),
        ];
        assert_eq!(events.len(), expected.len());
        for (event, (zone, phase, x)) in events.iter().zip(expected) {
            let data = event.data().unwrap();
            assert_eq!(event.key, zone);
            assert_eq!(data.get_str("phase"), Some(phase));
            assert_eq!(data.get_float("x"), x);
            assert_eq!(
                data.get("paths"),
                Some(&Value::list(vec![Value::str("one"), Value::str("二")]))
            );
        }
        assert_eq!(
            events.last().unwrap().data().unwrap().get_float("y"),
            Some(21.0)
        );
        assert_eq!(core.drop_target(), None);

        drag.enter(vec!["three".into()]);
        drag.point((90, 30), 2.0, false);
        drag.leave();
        let events: Vec<_> = drag
            .queue
            .drain(..)
            .flat_map(|input| core.handle_input(input))
            .collect();
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].data().unwrap().get_str("phase"), Some("leave"));
        assert_eq!(core.drop_target(), None);

        // The last feedback was Copy but the release is outside both
        // zones. A stale effect must not accept a file.
        drag.enter(vec!["four".into()]);
        assert!(drag.point((110, 30), 2.0, false));
        assert!(!drag.point((420, 30), 2.0, true));
        assert!(matches!(drag.queue.last(), Some(InputEvent::DragCancel)));
        let ui = core.frame(Size::new(200.0, 100.0), 2.0);
        ui.finish();
        drag.zones.update(&core);
        assert!(drag.zones.is_empty());
    }
}
