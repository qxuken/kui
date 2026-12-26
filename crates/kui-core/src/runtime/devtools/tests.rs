//! The panel in a bare core: where it is in the frame, what it takes back
//! and what it hands on, and the four tabs' controls.

use super::*;
use crate::access::{AccessAction, AccessRequest};
use crate::input::{KeyMods, KeyPress};
use crate::spec::{Align, TextStyle};
use crate::testing::click_at;
use crate::ui::Ui;
use crate::widgets;

const VIEWPORT: Size = Size { w: 800.0, h: 600.0 };

/// The app under test: a column with one button, and a root it may
/// configure.
fn view(ui: &mut Ui<'_>, root: Option<NodeSpec>) {
    if let Some(spec) = root {
        ui.configure_root(spec);
    }
    ui.with(NodeSpec::column().fill(), |ui| {
        widgets::button(ui, "press", Value::map([("kind", Value::str("pressed"))]));
        ui.text("hello", TextStyle::new(12.0));
    });
}

fn frame(core: &mut Core) {
    frame_with(core, None);
}

fn frame_with(core: &mut Core, root: Option<NodeSpec>) {
    let mut ui = core.frame(VIEWPORT, 1.0);
    view(&mut ui, root);
    ui.finish();
}

fn with_clock() -> Core {
    use crate::perf::{PerfClock, PerfHost};
    use std::{cell::Cell, rc::Rc};

    #[derive(Default)]
    struct Tick(Cell<u64>);
    impl PerfClock for Tick {
        fn now_us(&self) -> u64 {
            self.0.replace(self.0.get() + 10)
        }
    }

    let mut core = Core::new();
    core.supply_perf_host(PerfHost::new(Some(Rc::new(Tick::default())), None));
    core
}

fn on() -> Core {
    let mut core = with_clock();
    core.set_devtools(true);
    frame(&mut core);
    frame(&mut core);
    core
}

fn chord(c: char) -> InputEvent {
    InputEvent::KeyDown(KeyPress::new(
        KeyCode::Char(c),
        KeyMods::NONE.with_ctrl().with_shift(),
    ))
}

fn access_click(core: &mut Core, key: Key) -> Vec<UiEvent> {
    core.handle_input(InputEvent::Access(AccessRequest::new(
        key,
        AccessAction::Click,
    )))
}

/// A node of the snapshot as the panel reads it — window px, the frame
/// the dock's own geometry is asserted in. `Core::nodes()` is the host's
/// reading, shifted into its viewport (backlog AR36).
fn node(core: &Core, key: Key) -> NodeInfo {
    core.snapshot()
        .iter()
        .find(|n| n.key == key)
        .cloned()
        .unwrap_or_else(|| panic!("no node {:016x}", key.0))
}

fn state<T>(core: &Core, f: impl FnOnce(&State) -> T) -> T {
    f(&core.session().state().devtools)
}

/// A placement button, which lives in the strip's "⋮" menu: the menu
/// opened and a frame drawn, then the button's key.
fn dock_button(core: &mut Core, name: &str) -> Key {
    let label = format!("kui-devtools/dock:{name}");
    if core.key_of(&label).is_none() {
        core.devtools_act("more");
        let mut ui = core.frame(VIEWPORT, 1.0);
        view(&mut ui, None);
        ui.finish();
    }
    core.key_of(&label)
        .expect("the placement button in the menu")
}

/// Off, the frame is what it always was: no wrap, no panel, the app's
/// keys as they were. On, the panel is beside the app and the app's keys
/// have not moved.
#[test]
fn the_app_s_keys_do_not_move_when_the_panel_comes() {
    let mut off = Core::new();
    frame(&mut off);
    let press_off = off.key_of("press").unwrap();
    assert!(off.key_of(DEVTOOLS_KEY).is_none());
    assert_eq!(off.nodes().len(), 0, "no snapshot unless asked");

    let mut core = on();
    let press = core.key_of("press").unwrap();
    assert_eq!(
        press, press_off,
        "the container does not rename the app's nodes"
    );
    assert!(core.key_of(DEVTOOLS_KEY).is_some());
    assert!(core.key_of("kui-devtools/stream").is_some());
    assert!(
        core.key_of("kui-devtools/app").is_none(),
        "the container is not the app's to find"
    );
    // The button is laid out in the app's area, left of the dock.
    core.set_inspect(true);
    frame(&mut core);
    let b = node(&core, press);
    assert!(b.rect.x + b.rect.w <= VIEWPORT.w - DOCK_SIDE_W);
    let dock_key = core.key_of(DEVTOOLS_KEY).unwrap();
    let dock = node(&core, dock_key);
    assert_eq!(dock.rect.x, VIEWPORT.w - DOCK_SIDE_W);
    assert_eq!(dock.origin, OriginId::DEVTOOLS);
    assert_eq!(b.origin, OriginId::HOST);
}

/// A panel turned on mid-frame — an app's `set_devtools(true)` from its
/// `view`, kawoosh's `:kui_debugger` — is built from the next frame,
/// which the frame asks for: `begin_frame` did not wrap the root for
/// it, and built into that column the panel sat in the bottom-left
/// corner, 340 wide and half the height, until something else drew a
/// frame (kawoosh's idle-frame report, 2026-09-16). Moving the dock
/// mid-frame waits the same way. A left dock is built at `begin_frame`,
/// so the panel a door moves, turns off or puts on another tab
/// mid-frame is already in the tree, as it was: that frame draws it and
/// asks for the next one, which is right (backlog RG4).
#[test]
fn a_panel_turned_on_mid_frame_is_built_from_the_next_frame() {
    let mut core = Core::new();
    core.set_inspect(true);
    frame(&mut core);
    // On, from inside the frame.
    let mut ui = core.frame(VIEWPORT, 1.0);
    ui.core().set_devtools(true);
    view(&mut ui, None);
    ui.finish();
    assert!(
        core.key_of(DEVTOOLS_KEY).is_none(),
        "not built into a root laid out without it"
    );
    assert!(
        core.owed().requested,
        "the frame it is built in is asked for"
    );
    frame(&mut core);
    let key = core.key_of(DEVTOOLS_KEY).unwrap();
    let dock = node(&core, key);
    assert_eq!((dock.rect.x, dock.rect.y), (VIEWPORT.w - DOCK_SIDE_W, 0.0));
    assert_eq!(dock.rect.h, VIEWPORT.h);
    // The panel's scrollers are read before its first frame lays them
    // out, so that frame asks for one more, and then it settles.
    assert!(core.owed().requested, "its first frame asks for the next");
    frame(&mut core);
    assert!(!core.owed().requested, "and then it settles");
    // Re-docked mid-frame: the row root this frame began with is the
    // right dock's, so the bottom one waits a frame too.
    let mut ui = core.frame(VIEWPORT, 1.0);
    ui.core().set_devtools_dock(Dock::Bottom);
    view(&mut ui, None);
    ui.finish();
    assert!(core.key_of(DEVTOOLS_KEY).is_none());
    assert!(core.owed().requested);
    frame(&mut core);
    let key = core.key_of(DEVTOOLS_KEY).unwrap();
    let dock = node(&core, key);
    assert_eq!(
        (dock.rect.x, dock.rect.y),
        (0.0, VIEWPORT.h - DOCK_BOTTOM_H)
    );
    assert_eq!(dock.rect.w, VIEWPORT.w);

    // The left dock, built before the app: a settled frame owes nothing.
    core.set_devtools_dock(Dock::Left);
    frame(&mut core);
    frame(&mut core);
    let key = core.key_of(DEVTOOLS_KEY).unwrap();
    let left = node(&core, key);
    assert_eq!((left.rect.x, left.rect.w), (0.0, DOCK_SIDE_W));
    assert!(!core.owed().requested);
    // Moved mid-frame: this frame's panel is the left one `begin_frame`
    // built, and the frame that moves it is asked for.
    let mut ui = core.frame(VIEWPORT, 1.0);
    ui.core().set_devtools_dock(Dock::Right);
    view(&mut ui, None);
    ui.finish();
    let key = core.key_of(DEVTOOLS_KEY).unwrap();
    let stale = node(&core, key);
    assert_eq!(stale.rect.x, 0.0, "this frame's panel is the one built");
    assert!(
        core.owed().requested,
        "the frame that moves it is asked for"
    );
    frame(&mut core);
    let key = core.key_of(DEVTOOLS_KEY).unwrap();
    let right = node(&core, key);
    assert_eq!(right.rect.x, VIEWPORT.w - DOCK_SIDE_W);
    assert!(!core.owed().requested);
    // Another tab mid-frame: the strip built at `begin_frame` marks the
    // old one, so the frame that marks the new one is asked for.
    core.set_devtools_dock(Dock::Left);
    frame(&mut core);
    frame(&mut core);
    assert!(!core.owed().requested);
    let mut ui = core.frame(VIEWPORT, 1.0);
    ui.core().set_devtools_tab("tree");
    view(&mut ui, None);
    ui.finish();
    assert!(core.key_of(DEVTOOLS_KEY).is_some());
    assert!(
        core.owed().requested,
        "the frame that marks the tab is asked for"
    );
    frame(&mut core);
    // The tree tab's list asks for one more on its own first frame.
    frame(&mut core);
    assert!(!core.owed().requested);
    // The same tab again mid-frame changes nothing and owes nothing.
    let mut ui = core.frame(VIEWPORT, 1.0);
    ui.core().set_devtools_tab("tree");
    view(&mut ui, None);
    ui.finish();
    assert!(!core.owed().requested);
    // Off mid-frame: the panel built before the app is drawn once more,
    // and the frame without it is asked for.
    let mut ui = core.frame(VIEWPORT, 1.0);
    ui.core().set_devtools(false);
    view(&mut ui, None);
    ui.finish();
    assert!(
        core.key_of(DEVTOOLS_KEY).is_some(),
        "built before it went off"
    );
    assert!(core.owed().requested, "the frame without it is asked for");
    frame(&mut core);
    assert!(core.key_of(DEVTOOLS_KEY).is_none());
    assert!(!core.owed().requested);
}

/// The host's `configure_root` is split: layout and paint on the
/// container, what is addressed on the root (decision 2).
#[test]
fn configure_root_is_split_between_root_and_container() {
    let mut core = Core::new();
    core.set_devtools(true);
    core.set_inspect(true);
    let root = || {
        NodeSpec::row()
            .pad(20.0)
            .gap(7.0)
            .bg(Color::hex(0x112233ff))
            .on_key("sink")
            .focusable()
    };
    frame_with(&mut core, Some(root()));
    frame_with(&mut core, Some(root()));
    let nodes = core.nodes();
    let r = &nodes[0];
    assert_eq!(r.key, Key::ROOT);
    assert!(
        r.events.iter().any(|(n, _)| *n == "key"),
        "the sink stays on the root"
    );
    assert!(r.flags.contains(&"focusable"));
    // The root itself is the side-by-side row; the app's padding and
    // direction are the container's.
    let app = nodes
        .iter()
        .find(|n| n.key == Key::ROOT.str(APP_KEY))
        .unwrap();
    assert_eq!(app.padding.t, 20.0);
    assert_eq!(app.gap, 7.0);
    assert_eq!(format!("{:?}", app.dir), "Row");
    assert_eq!(app.bg.to_hex(), 0x112233ff);
    assert!(app.events.is_empty());
    // The app's column is the container's child, and the root sink still
    // hears a key with nothing focused: it is addressed by `Key::ROOT`.
    let press = core.key_of("press").unwrap();
    let column = node(&core, press).parent.unwrap();
    assert_eq!(node(&core, column).parent, Some(app.key));
    let evs = core.handle_input(InputEvent::KeyDown(KeyPress::new(
        KeyCode::Char('x'),
        KeyMods::default(),
    )));
    assert_eq!(evs.len(), 1);
    assert_eq!(evs[0].key, Key::ROOT);
    assert_eq!(evs[0].payload.get_str("tag"), Some("sink"));
}

/// The dock is a focus region: out of the app's ring, entered by
/// `Ctrl+Shift+I` — a chord the core acts on before routing, so it lands
/// with nothing focused and no sink — walked by Tab on its own, and left
/// by the same chord.
#[test]
fn the_dock_is_out_of_the_app_s_ring_and_entered_by_the_chord() {
    let mut core = on();
    let dock = core.key_of(DEVTOOLS_KEY).unwrap();
    let button = core.key_of("press").unwrap();
    core.focus_next(true);
    assert_eq!(core.focus(), Some(button));
    core.focus_next(true);
    assert_eq!(core.focus(), Some(button), "the ring has one member");
    assert_eq!(core.region(), None);
    core.set_focus(None);
    assert!(
        core.handle_input(chord('I')).is_empty(),
        "the chord is nobody's"
    );
    frame(&mut core);
    assert_eq!(core.region(), Some(dock), "Ctrl+Shift+I enters the dock");
    let first = core.focus().expect("the dock's first stop is focused");
    assert!(core.focus_visible());
    core.focus_next(true);
    let second = core.focus().unwrap();
    assert_ne!(second, first);
    assert_ne!(second, button, "Tab walks the dock, not the app");
    assert_eq!(core.region(), Some(dock));
    core.set_focus(Some(button));
    core.set_focus(Some(second));
    core.handle_input(chord('I'));
    frame(&mut core);
    assert_eq!(core.region(), None, "Ctrl+Shift+I leaves");
    assert_eq!(core.focus(), Some(button));
    core.handle_input(chord('I'));
    frame(&mut core);
    assert_eq!(
        core.focus(),
        Some(second),
        "and in again, where the dock had it"
    );
    // Hidden, the chord brings the dock back to have something to enter.
    core.set_devtools_dock(Dock::Off);
    frame(&mut core);
    assert!(core.key_of("kui-devtools/stream").is_none());
    core.handle_input(chord('I'));
    frame(&mut core);
    assert_eq!(core.devtools_dock(), Dock::Right);
    assert_eq!(core.region(), Some(core.key_of(DEVTOOLS_KEY).unwrap()));
}

/// The inspect chord is the app's to respell: with `F12` set, `F12` does
/// what `Ctrl+Shift+I` did — enters the dock, leaves it, brings a hidden
/// panel back — and `Ctrl+Shift+I` is no longer the panel's, so it
/// reaches the app like any other press. The other chords do not move.
#[test]
fn the_inspect_chord_is_the_app_s_to_respell() {
    let mut core = on();
    let dock = core.key_of(DEVTOOLS_KEY).unwrap();
    assert_eq!(
        core.devtools_key().spelling(),
        "ctrl+shift+i",
        "the default"
    );
    core.set_devtools_key(Accel::parse("f12").unwrap());
    assert_eq!(core.devtools_key().spelling(), "f12");
    let f12 = || InputEvent::KeyDown(KeyPress::new(KeyCode::F(12), KeyMods::default()));

    // The old chord goes through to the app now (the app has no sink for
    // it, so nothing comes out — but nothing happens in the panel either).
    core.handle_input(chord('I'));
    frame(&mut core);
    assert_eq!(core.region(), None, "Ctrl+Shift+I is the app's");

    assert!(core.handle_input(f12()).is_empty(), "the chord is nobody's");
    frame(&mut core);
    assert_eq!(core.region(), Some(dock), "F12 enters the dock");
    core.handle_input(f12());
    frame(&mut core);
    assert_eq!(core.region(), None, "F12 leaves");

    // A modifier held that the chord does not name is another chord.
    core.handle_input(InputEvent::KeyDown(KeyPress::new(
        KeyCode::F(12),
        KeyMods::NONE.with_shift(),
    )));
    frame(&mut core);
    assert_eq!(core.region(), None, "Shift+F12 is not F12");

    // The facts row names the chord in force, the way a person reads it
    // — as *painted*, since the main window's build collects the facts
    // with the panel's state taken out of the session, where a reader of
    // the door would see the default (a real window showed `^⇧I` over
    // an `F12` the chord already answered to).
    core.set_inspect(true);
    core.handle_input(chord('N'));
    core.handle_input(chord('N'));
    core.handle_input(chord('N'));
    frame(&mut core);
    frame(&mut core);
    assert_eq!(state(&core, |s| s.tab), Tab::Facts);
    let painted: Vec<String> = core.nodes().iter().filter_map(|n| n.text.clone()).collect();
    assert!(
        painted.iter().any(|s| s == "main · F12 enters the dock"),
        "{painted:?}"
    );
    core.set_inspect(false);

    // Hidden, the respelled chord brings the dock back too.
    core.set_devtools_dock(Dock::Off);
    frame(&mut core);
    core.handle_input(f12());
    frame(&mut core);
    assert_eq!(core.devtools_dock(), Dock::Right);
    assert_eq!(core.region(), Some(core.key_of(DEVTOOLS_KEY).unwrap()));

    // The rest of the family is where it was.
    core.handle_input(chord('D'));
    assert_eq!(
        core.devtools_dock(),
        Dock::Bottom,
        "Ctrl+Shift+D still walks the dock"
    );

    // A chord spelled with a letter matches the layout's character
    // case-blind and the physical position as a fallback, like the
    // family's own.
    core.set_devtools_key(Accel::parse("mod+shift+d").unwrap());
    let mods = KeyMods {
        shift: true,
        ctrl: !cfg!(target_os = "macos"),
        super_key: cfg!(target_os = "macos"),
        ..Default::default()
    };
    // The keyboard is still in the dock from the F12 above: this leaves.
    core.handle_input(InputEvent::KeyDown(KeyPress::new(KeyCode::Char('D'), mods)));
    frame(&mut core);
    assert_eq!(core.region(), None, "D for d");
    let mut cyrillic = KeyPress::new(KeyCode::Char('в'), mods);
    cyrillic.physical = KeyCode::Char('d');
    core.handle_input(InputEvent::KeyDown(cyrillic));
    frame(&mut core);
    assert_eq!(
        core.region(),
        Some(core.key_of(DEVTOOLS_KEY).unwrap()),
        "the physical position when the layout's character is not it"
    );
}

/// A press on the app's dead space focuses nothing — the panel declares
/// no root sink — so the Tab after it walks the app's ring; a press in
/// the dock's dead space settles the region there, and Tab enters it.
#[test]
fn a_tab_after_a_dead_space_click_walks_the_ring_under_the_pointer() {
    let mut core = on();
    let button = core.key_of("press").unwrap();
    let dock = core.key_of(DEVTOOLS_KEY).unwrap();
    // The Tab a driver sends: the raw press, and the editor channel's
    // key, which is the one that walks the ring.
    let tab = |core: &mut Core| {
        core.handle_input(InputEvent::KeyDown(KeyPress::new(
            KeyCode::Tab,
            KeyMods::default(),
        )));
        core.handle_input(InputEvent::Key(crate::EditKey::Tab, crate::Mods::default()));
        frame(core);
    };
    click_at(&mut core, 5.0, 590.0);
    frame(&mut core);
    assert_eq!(core.focus(), None);
    assert_eq!(core.region(), None);
    tab(&mut core);
    assert_eq!(core.focus(), Some(button));
    click_at(&mut core, 795.0, 590.0);
    frame(&mut core);
    assert_eq!(
        core.region(),
        Some(dock),
        "a press in the dock settles the region"
    );
    tab(&mut core);
    let inside = core.focus().expect("Tab entered the dock");
    assert_ne!(inside, button);
}

/// The menus override remembers the host's own mode and puts it back:
/// `platform` after `drawn` is native again where the driver said
/// native, not whatever was set last.
#[test]
fn the_platform_menu_choice_restores_the_hosts_own_mode() {
    let mut core = Core::new();
    core.set_native_menus(true);
    core.set_native_menu_bar(true);
    core.set_devtools(true);
    frame(&mut core);
    core.devtools_act("menus:drawn");
    frame(&mut core);
    assert!(!core.native_menus() && !core.native_menu_bar());
    core.devtools_act("menus:default");
    frame(&mut core);
    assert!(
        core.native_menus() && core.native_menu_bar(),
        "the host's own again"
    );
    core.devtools_act("menus:drawn");
    frame(&mut core);
    assert!(!core.native_menus());
    // The panel off lifts it too.
    core.set_devtools(false);
    frame(&mut core);
    assert!(core.native_menus() && core.native_menu_bar());
}

/// `Ctrl+Shift+M` walks the select's three choices in the select's
/// order and over the select's state — platform, native, drawn, and
/// round to the host's own mode again — whatever that mode is: it was a
/// two-way toggle from a compile-time guess at the host, which on a
/// drawn-menu host on macOS "toggled" to drawn and could never come back
/// (backlog RG12).
#[test]
fn the_menus_chord_cycles_the_selects_three_choices_from_the_hosts_own_mode() {
    let walk = |host: bool| {
        let mut core = Core::new();
        core.set_native_menus(host);
        core.set_native_menu_bar(host);
        core.set_devtools(true);
        frame(&mut core);
        assert_eq!(state(&core, |s| s.native_menus), None, "platform to start");
        assert!(core.handle_input(chord('M')).is_empty());
        frame(&mut core);
        assert_eq!(state(&core, |s| s.native_menus), Some(true));
        assert!(core.native_menus() && core.native_menu_bar(), "native");
        assert!(core.handle_input(chord('M')).is_empty());
        frame(&mut core);
        assert_eq!(state(&core, |s| s.native_menus), Some(false));
        assert!(!core.native_menus() && !core.native_menu_bar(), "drawn");
        assert!(core.handle_input(chord('M')).is_empty());
        frame(&mut core);
        assert_eq!(state(&core, |s| s.native_menus), None, "round to platform");
        assert_eq!(core.native_menus(), host, "the host's own again");
        assert_eq!(core.native_menu_bar(), host);
        // The select and the chord share the state: a choice made in one
        // is where the other goes on from.
        core.devtools_act("menus:drawn");
        frame(&mut core);
        assert!(core.handle_input(chord('M')).is_empty());
        frame(&mut core);
        assert_eq!(core.native_menus(), host, "drawn, then the chord: platform");
        state(&core, |s| {
            let notes: Vec<_> = s
                .stream
                .iter()
                .filter(|e| e.kind == EntryKind::Note)
                .map(|e| e.payload.as_str().unwrap_or("").to_string())
                .collect();
            assert_eq!(
                notes,
                [
                    "menus: native",
                    "menus: drawn",
                    "menus: platform",
                    "menus: drawn",
                    "menus: platform"
                ]
            );
        });
    };
    walk(true);
    walk(false);
}

/// A reader's click on the select's field while its menu is open closes
/// the menu, as the pointer's press there does: the field is behind the
/// menu's modal, and a click naming a node outside the modal is the
/// press outside (ADR 0003 decision 6). It used to be dropped, the menu
/// left open and the reader with no way to close it but Escape (backlog
/// RG13).
#[test]
fn a_readers_second_click_on_an_open_selects_field_closes_its_menu() {
    let mut core = on();
    let facts = core.key_of("kui-devtools/tab-facts").unwrap();
    access_click(&mut core, facts);
    frame(&mut core);
    let base = core.key_of("kui-devtools/base").unwrap();
    assert!(access_click(&mut core, base).is_empty());
    assert!(core.menu().is_some());
    frame(&mut core);
    // The pointer's press on the field: the menu goes, nothing is heard.
    let mut twin = on();
    access_click(&mut twin, facts);
    frame(&mut twin);
    access_click(&mut twin, base);
    frame(&mut twin);
    let r = twin
        .access_tree()
        .get(base)
        .expect("the field is in the tree")
        .rect;
    let evs = click_at(&mut twin, r.x + 2.0, r.y + 2.0);
    assert!(evs.is_empty(), "{evs:?}");
    assert!(twin.menu().is_none());
    // The reader's click on it: the same.
    let evs = access_click(&mut core, base);
    assert!(evs.is_empty(), "{evs:?}");
    assert!(core.menu().is_none(), "the menu closed");
    assert_eq!(state(&core, |s| s.base), None, "no row was chosen");
    frame(&mut core);
    assert!(
        !core
            .access_tree()
            .nodes
            .iter()
            .any(|n| n.role == crate::access::Role::MenuItem),
        "no row drawn"
    );
    // And a third click opens it again, as the first did.
    assert!(access_click(&mut core, base).is_empty());
    assert!(core.menu().is_some());
}

/// The same select answered by a host's own menu: `activate_menu_item`
/// is not an input, and its events take the same way out, so the row
/// is the panel's action there too and the app hears nothing.
#[test]
fn a_select_chosen_from_a_native_menu_is_the_panels_action_too() {
    let mut core = on();
    core.set_native_menus(true);
    let facts = core.key_of("kui-devtools/tab-facts").unwrap();
    access_click(&mut core, facts);
    frame(&mut core);
    let base = core.key_of("kui-devtools/base").unwrap();
    assert!(access_click(&mut core, base).is_empty());
    assert!(core.menu().is_some(), "held as state for the host to show");
    frame(&mut core);
    let evs = core.activate_menu_item(2).expect("the row is enabled");
    assert!(evs.is_empty(), "{evs:?}");
    assert_eq!(state(&core, |s| s.base), Some(Appearance::Dark));
    assert!(core.menu().is_none());
}

/// The Facts select's menu is the panel's: the panel going off takes it
/// with it, and a row that was still drawn when the panel went — the
/// frame the input owes has not been drawn yet — is the panel's action
/// or nothing, never a `menu` event the app hears from an origin it did
/// not declare (backlog RG2).
#[test]
fn a_selects_menu_goes_with_the_panel_and_its_rows_never_reach_the_app() {
    let open_base = |core: &mut Core| {
        let facts = core.key_of("kui-devtools/tab-facts").unwrap();
        access_click(core, facts);
        frame(core);
        let base = core.key_of("kui-devtools/base").unwrap();
        assert!(access_click(core, base).is_empty());
        frame(core);
        core.access_tree()
            .nodes
            .iter()
            .find(|n| n.role == crate::access::Role::MenuItem && n.name.as_deref() == Some("light"))
            .map(|n| n.key)
            .expect("the row is drawn")
    };
    // The app's door.
    let mut core = on();
    let light = open_base(&mut core);
    assert!(core.menu().is_some());
    core.set_devtools(false);
    // The row is still in the tree the input resolves against, and the
    // click on it is swallowed: no event for the app, no override.
    let evs = access_click(&mut core, light);
    assert!(evs.is_empty(), "{evs:?}");
    assert_eq!(state(&core, |s| s.base), None);
    frame(&mut core);
    assert!(core.menu().is_none(), "the menu went with the panel");
    assert!(
        !core
            .access_tree()
            .nodes
            .iter()
            .any(|n| n.role == crate::access::Role::MenuItem),
        "no row drawn"
    );
    // The header's `off` (the chord's too) hides the panel with `on`
    // still set; the menu goes the same way. The dock going is a
    // `resize` to the app, drained here so what the row's click returns
    // is its own.
    let mut core = on();
    let light = open_base(&mut core);
    core.devtools_act("dock:off");
    frame(&mut core);
    core.take_pending_events();
    assert!(core.menu().is_none());
    let evs = access_click(&mut core, light);
    assert!(evs.is_empty(), "{evs:?}");
    // Popped out: the field is in the other window, the main one's menu
    // has nothing to hang under.
    let mut core = on();
    let light = open_base(&mut core);
    core.devtools_act("dock:window");
    frame(&mut core);
    core.take_pending_events();
    assert!(core.menu().is_none());
    let evs = access_click(&mut core, light);
    assert!(evs.is_empty(), "{evs:?}");
    assert_eq!(state(&core, |s| s.base), None);
    // The app's own menu is not the panel's to close.
    let mut core = on();
    let press = core.key_of("press").unwrap();
    core.open_menu(crate::menu::Menu::new(
        press,
        Vec2::new(10.0, 10.0),
        vec![crate::menu::MenuItem::new("one")],
    ));
    core.set_devtools(false);
    frame(&mut core);
    assert!(core.menu().is_some(), "the app's menu stays");
}

/// A click on the app reaches the host and lands in the stream; a click
/// on a panel control is the core's and does not; a chord is the core's
/// whatever has focus, and a named key under the same modifiers is not
/// one.
#[test]
fn events_flow_to_the_host_and_into_the_stream_and_the_panel_s_do_not() {
    let mut core = on();
    let press = core.key_of("press").unwrap();
    // The overrides are selects on the Facts rows they change, off the
    // tab strip: the base's opens the panel's menu of three, and the
    // row chosen is the panel's action, not the app's event.
    assert!(core.key_of("kui-devtools/base").is_none());
    let facts = core.key_of("kui-devtools/tab-facts").unwrap();
    access_click(&mut core, facts);
    frame(&mut core);
    let base = core.key_of("kui-devtools/base").unwrap();
    assert_eq!(state(&core, |s| s.base), None);
    let evs = access_click(&mut core, base);
    assert!(evs.is_empty(), "the panel's click never leaves the core");
    let menu = core.menu().expect("the select's menu");
    assert_eq!(menu.target, base);
    assert_eq!(menu.items.len(), 3);
    assert!(menu.items[0].checked, "the app's own is in force");
    frame(&mut core);
    let (light, row) = core
        .access_tree()
        .nodes
        .iter()
        .find(|n| n.role == crate::access::Role::MenuItem && n.name.as_deref() == Some("light"))
        .map(|n| (n.key, n.rect))
        .expect("the row is drawn");
    // Drawn in the dock, under the field — fitted to the window, not
    // pushed into the app's area by the host viewport's clamp.
    let rect_of = |core: &mut Core, key: Key| {
        core.access_tree()
            .nodes
            .iter()
            .find(|n| n.key == key)
            .map(|n| n.rect)
            .unwrap()
    };
    let field = rect_of(&mut core, base);
    // The dock's left edge: the window less the side width.
    let dock_x = core.viewport().w - state(&core, |s| s.side_w);
    assert!(
        row.x >= dock_x && row.y >= field.y + field.h,
        "menu row {row:?} in the dock from {dock_x}, under field {field:?}"
    );
    let evs = access_click(&mut core, light);
    assert!(evs.is_empty(), "nor the row's: {evs:?}");
    assert_eq!(state(&core, |s| s.base), Some(Appearance::Light));
    assert!(core.menu().is_none());
    // The frame the input owes, without the menu's modal over the app.
    frame(&mut core);
    let evs = access_click(&mut core, press);
    assert_eq!(evs.len(), 1);
    assert_eq!(evs[0].key, press);
    state(&core, |s| {
        let last = s.stream.back().expect("logged");
        assert!(matches!(last.kind, EntryKind::Event(_)));
        assert_eq!(last.key, press);
        assert_eq!(last.label.as_deref(), Some("press"));
        assert_eq!(last.payload.get_str("kind"), Some("pressed"));
        // The theme note came before it.
        assert!(s.stream.iter().any(|e| e.kind == EntryKind::Note));
    });
    // Chords, with the button focused: nothing reaches it.
    core.set_focus(Some(press));
    assert!(core.handle_input(chord('D')).is_empty());
    assert_eq!(core.devtools_dock(), Dock::Bottom);
    assert!(core.handle_input(chord('M')).is_empty());
    assert!(state(&core, |s| s.native_menus.is_some()));
    // Ctrl+Shift+Tab is not Ctrl+Shift+T.
    let named = InputEvent::KeyDown(KeyPress::new(
        KeyCode::Tab,
        KeyMods::NONE.with_ctrl().with_shift(),
    ));
    core.handle_input(named);
    assert_eq!(state(&core, |s| s.base), Some(Appearance::Light));
    // Off, nothing is intercepted and nothing logged.
    core.set_devtools(false);
    let before = state(&core, |s| s.stream.len());
    assert!(
        core.handle_input(chord('D')).is_empty(),
        "no sink: nobody hears it"
    );
    assert_eq!(
        core.devtools_dock(),
        Dock::Bottom,
        "and the panel did not act"
    );
    frame(&mut core);
    access_click(&mut core, press);
    assert_eq!(state(&core, |s| s.stream.len()), before);
}

/// The theme override is applied at every frame's start and taken away
/// again, restoring the app's own source.
#[test]
fn the_theme_override_comes_and_goes_around_the_app_s_own() {
    let mut core = Core::new();
    core.set_devtools(true);
    core.set_theme_source(ThemeSource::DerivedWithAccent(Color::hex(0x00ff00ff)));
    frame(&mut core);
    core.handle_input(chord('T'));
    frame(&mut core);
    assert!(matches!(core.theme_source(), ThemeSource::Pinned(_)));
    assert_eq!(core.theme().appearance, Appearance::Light);
    core.handle_input(chord('T'));
    frame(&mut core);
    assert_eq!(core.theme().appearance, Appearance::Dark);
    core.handle_input(chord('T'));
    frame(&mut core);
    assert_eq!(
        core.theme_source(),
        ThemeSource::DerivedWithAccent(Color::hex(0x00ff00ff)),
        "back to the app's own"
    );
}

/// An override replaces one half and keeps the app's other half — the
/// app's, not the OS's. An app that pinned dark on a light desktop stays
/// dark under an accent override (the pomodoro's report of 2026-09-12:
/// `Ctrl+Shift+A` flipped it light, because the override went out as
/// `DerivedWithAccent`, which follows `env.system`); an app with a brand
/// accent keeps it under a base override; and a source the app sets
/// *under* an override is what the override is lifted back to.
#[test]
fn an_override_keeps_the_half_the_app_chose() {
    let mut core = Core::new();
    core.set_devtools(true);
    core.env.system.appearance = Appearance::Light;
    core.env.system.accent = Some(Color::hex(0x007affff));
    let brand = Color::hex(0xd2691eff);
    // Pinned dark, with the OS's accent — `setTheme({ appearance: "dark" })`.
    core.set_theme(Theme::derive(Appearance::Dark, core.env.system.accent));
    frame(&mut core);
    assert_eq!(core.theme().appearance, Appearance::Dark);
    // The accent override: kui's blue, still on the app's dark.
    core.handle_input(chord('A'));
    frame(&mut core);
    assert_eq!(core.theme().accent, Theme::ACCENT);
    assert_eq!(
        core.theme().appearance,
        Appearance::Dark,
        "the app pinned dark; the OS's light is not its base"
    );
    assert_eq!(
        state(&core, |s| s.facts.app_appearance),
        Appearance::Dark,
        "and the base toggle can say so"
    );
    // The base override on top: light, with the override's accent.
    core.handle_input(chord('T'));
    frame(&mut core);
    assert_eq!(core.theme().appearance, Appearance::Light);
    assert_eq!(core.theme().accent, Theme::ACCENT);
    // The accent override off (five more presses walk the list round):
    // the base override alone keeps the app's own accent, which is the
    // OS's here, since that is what the app pinned.
    for _ in 0..5 {
        core.handle_input(chord('A'));
    }
    frame(&mut core);
    assert_eq!(state(&core, |s| s.accent), None);
    assert_eq!(core.theme().appearance, Appearance::Light);
    assert_eq!(core.theme().accent, Color::hex(0x007affff));
    // Under the override, the app sets a brand accent that follows the
    // OS's base. Both overrides off: that is what comes back, not the
    // source from before the override.
    core.set_accent(brand);
    core.handle_input(chord('T'));
    core.handle_input(chord('T'));
    frame(&mut core);
    assert_eq!(state(&core, |s| s.base), None);
    assert_eq!(core.theme_source(), ThemeSource::DerivedWithAccent(brand));
    assert_eq!(core.theme().appearance, Appearance::Light);
    // And a base override on a brand accent keeps the brand.
    core.handle_input(chord('T'));
    core.handle_input(chord('T'));
    frame(&mut core);
    assert_eq!(core.theme().appearance, Appearance::Dark);
    assert_eq!(core.theme().accent, brand, "the app's accent, not the OS's");
}

/// The panel paints the accent as ink, so it holds it to what can be
/// read on its surface: a navy on the dark base — Windows' automatic
/// accent off a dark wallpaper — is lifted; one that already reads is
/// painted as it is. The facts row still prints the accent in force.
#[test]
fn the_panel_s_ink_is_a_readable_accent() {
    let navy = Color::hex(0x101a30ff);
    let dark = Theme::derive(Appearance::Dark, Some(navy));
    let ink = super::panel::ink(dark);
    assert!(navy.contrast(dark.surface) < 1.5, "the case it exists for");
    assert!(ink.accent.contrast(dark.surface) >= 3.0);
    assert_ne!(ink.accent, navy);
    assert_eq!(ink.bg, dark.bg, "an accent is not a repaint");
    assert!(
        ink.focus_ring.contrast(ink.bg) >= 3.0,
        "the family came with it"
    );
    // kui's own blue on the light base already reads.
    let light = Theme::derive(Appearance::Light, Some(Theme::ACCENT));
    assert_eq!(super::panel::ink(light), light);
    // And on the dark base it is a hair short, so it moves a hair.
    let dark = Theme::derive(Appearance::Dark, Some(Theme::ACCENT));
    let ink = super::panel::ink(dark);
    assert!(ink.accent.contrast(dark.surface) >= 3.0);
    assert!(
        ink.accent.contrast(dark.surface) < 3.5,
        "moved as little as it must"
    );
    // In a frame: the facts print the core's accent, not the panel's.
    let mut core = Core::new();
    core.set_devtools(true);
    core.set_theme(Theme::derive(Appearance::Dark, Some(navy)));
    core.handle_input(chord('N'));
    core.handle_input(chord('N'));
    frame(&mut core);
    frame(&mut core);
    let printed = state(&core, |s| {
        s.facts
            .rows
            .iter()
            .find(|(k, _)| *k == "accent")
            .map(|(_, v)| v.clone())
            .unwrap()
    });
    assert_eq!(printed, "#101a30");
}

/// The picker raised from the panel's own window asks the main window
/// for the keyboard, since that is where the picking happens (the
/// pomodoro's report, 2026-09-12); raised in the main window it asks
/// nothing, and the second press, which lowers it, asks nothing either.
#[test]
fn a_pick_from_the_panel_s_window_focuses_the_main_window() {
    let mut core = on();
    core.handle_input(chord('P'));
    assert!(
        !core
            .take_window_commands()
            .contains(&WindowCommand::Focus(WindowId::MAIN)),
        "docked: the pointer is already in the main window"
    );
    core.handle_input(chord('P'));
    core.take_window_commands();
    core.set_devtools_dock(Dock::Window);
    frame(&mut core);
    let id = core
        .take_window_commands()
        .into_iter()
        .find_map(|c| match c {
            WindowCommand::Open { id, .. } => Some(id),
            _ => None,
        })
        .unwrap();
    let mut panel = Core::new_in(core.session());
    panel.env.window.id = id;
    frame(&mut panel);
    let pick = panel.key_of("kui-devtools/pick").unwrap();
    assert!(access_click(&mut panel, pick).is_empty());
    assert!(state(&core, |s| s.pick));
    let cmds = panel.take_window_commands();
    assert!(
        cmds.contains(&WindowCommand::Focus(WindowId::MAIN)),
        "{cmds:?}"
    );
    // Lowering it asks nothing of the windows.
    access_click(&mut panel, pick);
    assert!(!state(&core, |s| s.pick));
    assert!(
        !panel
            .take_window_commands()
            .contains(&WindowCommand::Focus(WindowId::MAIN))
    );
}

/// What a docked pane adds to the window's minimum size: its extent as
/// the handle left it, in the axis it takes; nothing popped out, off, or
/// asked of a window that is not the main one.
#[test]
fn the_dock_s_inset_is_what_a_driver_adds_to_the_minimum_size() {
    let mut core = Core::new();
    assert_eq!(core.devtools_inset(), Size::ZERO, "off");
    core.set_devtools(true);
    core.set_devtools_dock(Dock::Right);
    assert_eq!(core.devtools_inset(), Size::new(DOCK_SIDE_W, 0.0));
    core.set_devtools_dock(Dock::Left);
    assert_eq!(core.devtools_inset(), Size::new(DOCK_SIDE_W, 0.0));
    core.set_devtools_dock(Dock::Bottom);
    assert_eq!(core.devtools_inset(), Size::new(0.0, DOCK_BOTTOM_H));
    core.set_devtools_dock(Dock::Window);
    assert_eq!(core.devtools_inset(), Size::ZERO);
    core.set_devtools_dock(Dock::Off);
    assert_eq!(core.devtools_inset(), Size::ZERO);
    // The handle's drag moves it.
    core.set_devtools_dock(Dock::Right);
    core.set_inspect(true);
    frame(&mut core);
    frame(&mut core);
    let k = core.key_of("kui-devtools/resize").unwrap();
    let r = node(&core, k).rect;
    core.handle_input(InputEvent::CursorMoved(Vec2::new(
        r.x + r.w / 2.0,
        r.y + r.h / 2.0,
    )));
    core.handle_input(InputEvent::mouse_down(1));
    core.handle_input(InputEvent::CursorMoved(Vec2::new(
        VIEWPORT.w - 300.0,
        100.0,
    )));
    core.handle_input(InputEvent::mouse_up());
    assert_eq!(state(&core, |s| s.side_w), 300.0);
    assert_eq!(core.devtools_inset(), Size::new(300.0, 0.0));
    // A window that is not the main one adds nothing.
    let mut other = Core::new_in(core.session());
    other.env.window.id = WindowId(7);
    assert_eq!(other.devtools_inset(), Size::ZERO);
}

/// The tree tab lists the app's nodes and not the panel's; a row's hover
/// lights its node over the app with its box model and a badge; a click
/// selects it and the inspector opens, the app outlined only while the
/// highlight toggle is on; the disclosure folds a subtree.
#[test]
fn the_tree_tab_lists_the_app_and_outlines_what_is_picked() {
    let mut core = on();
    core.handle_input(chord('N'));
    frame(&mut core);
    assert_eq!(state(&core, |s| s.tab), Tab::Tree);
    frame(&mut core);
    frame(&mut core);
    let press = core.key_of("press").unwrap();
    let dock_key = core.key_of(DEVTOOLS_KEY).unwrap();
    let rows: Vec<NodeInfo> = core
        .nodes()
        .iter()
        .filter(|n| n.label.as_deref().is_some_and(|l| l.starts_with("node:")))
        .cloned()
        .collect();
    assert!(
        rows.len() >= 3,
        "root, column, button, text: {}",
        rows.len()
    );
    assert!(
        !rows.iter().any(|n| n
            .label
            .as_deref()
            .unwrap()
            .contains(&format!("{:016x}", dock_key.0))),
        "no row lists the dock"
    );
    let press_row = core
        .key_of(&format!("node:{:016x}", press.0))
        .expect("the app's button has a row");
    let r = node(&core, press_row).rect;
    core.handle_input(InputEvent::CursorMoved(Vec2::new(
        r.x + r.w / 2.0,
        r.y + r.h / 2.0,
    )));
    frame(&mut core);
    let hover = core
        .key_of("kui-devtools/outline-hover")
        .expect("the hovered row outlines its node");
    assert_eq!(node(&core, hover).rect.x, node(&core, press).rect.x);
    assert!(
        core.key_of("kui-devtools/outline-hover/content").is_some(),
        "lit as a browser lights it: the content box"
    );
    assert!(core.key_of("kui-devtools/badge").is_some(), "and named");
    assert!(core.key_of("kui-devtools/outline-selected").is_none());
    assert!(access_click(&mut core, press_row).is_empty());
    assert_eq!(state(&core, |s| s.selected), Some(press));
    frame(&mut core);
    // The click hands the keyboard to the list, its cursor on the row.
    let list = core.key_of("kui-devtools/nodes").unwrap();
    assert!(core.is_focused(list), "the arrows walk on from the click");
    assert_eq!(state(&core, |s| s.tree_cursor), Some(press));
    // The inspector reads the spec past the snapshot's columns — the
    // button's cursor — and, changed only, leaves the rows the
    // node leaves at their defaults out until asked.
    let texts = |core: &Core| -> Vec<String> {
        core.nodes().iter().filter_map(|n| n.text.clone()).collect()
    };
    frame(&mut core);
    let shown = texts(&core);
    assert!(shown.iter().any(|t| t == "cursor"), "{shown:?}");
    assert!(
        !shown.iter().any(|t| t == "aspect"),
        "a default is left out"
    );
    core.devtools_act("changed-only");
    frame(&mut core);
    assert!(texts(&core).iter().any(|t| t == "aspect"), "all fields");
    core.devtools_act("changed-only");
    frame(&mut core);
    // A selection opens the inspector and leaves the app alone: what is
    // lit is what the pointer is on, until the eye holds the selection.
    assert!(
        core.key_of("kui-devtools/outline-selected").is_none(),
        "a selection alone is not outlined"
    );
    core.devtools_act("highlight");
    frame(&mut core);
    let outline = core
        .key_of("kui-devtools/outline-selected")
        .expect("outlined while the highlight is on");
    let (o, b) = (node(&core, outline), node(&core, press));
    assert_eq!(
        (o.rect.x, o.rect.y, o.rect.w),
        (b.rect.x, b.rect.y, b.rect.w)
    );
    assert!(core.key_of("kui-devtools/inspector").is_some());
    // The inspector's breadcrumb lights the ancestor under the pointer,
    // as a row does.
    let column = b.parent.unwrap();
    let crumb = core
        .key_of(&format!("crumb:{:016x}", column.0))
        .expect("the column is in the breadcrumb");
    let c = node(&core, crumb).rect;
    core.handle_input(InputEvent::CursorMoved(Vec2::new(
        c.x + c.w / 2.0,
        c.y + c.h / 2.0,
    )));
    frame(&mut core);
    assert_eq!(state(&core, |s| s.hovered_row), Some(column));
    let lit = core.key_of("kui-devtools/outline-hover").expect("lit");
    assert_eq!(node(&core, lit).rect, node(&core, column).rect);
    // Fold the app's column: its rows go, the count on the row says so.
    let fold = core
        .key_of(&format!("fold:{:016x}", column.0))
        .expect("the column's disclosure");
    access_click(&mut core, fold);
    frame(&mut core);
    assert!(
        core.key_of(&format!("node:{:016x}", press.0)).is_none(),
        "folded away"
    );
    assert!(state(&core, |s| s.collapsed.contains(&column)));
    // A filter shows the match and its ancestors, folded or not.
    let filter = core.key_of("kui-devtools/tree-filter").unwrap();
    core.set_edit_text(filter, "press");
    frame(&mut core);
    frame(&mut core);
    assert!(core.key_of(&format!("node:{:016x}", press.0)).is_some());
    assert!(core.key_of(&format!("node:{:016x}", column.0)).is_some());
    let hello = core
        .nodes()
        .iter()
        .find(|n| n.text.as_deref() == Some("hello"))
        .map(|n| n.key)
        .unwrap();
    assert!(core.key_of(&format!("node:{:016x}", hello.0)).is_none());
}

/// The tree's keyboard (backlog D1a): the list is one sink with a cursor
/// of its own. Down walks the rows from the top and selects as it goes,
/// Enter puts the selection down and picks it up again, Left folds it (and then goes to its parent), Right
/// unfolds it, Home and End go to the ends, and the keys reach nobody
/// else — the app under it hears nothing.
#[test]
fn the_tree_walks_by_keyboard_through_the_list_s_own_cursor() {
    let mut core = on();
    core.handle_input(chord('N'));
    frame(&mut core);
    frame(&mut core);
    let list = core.key_of("kui-devtools/nodes").expect("the list");
    core.set_focus(Some(list));
    frame(&mut core);
    assert!(core.is_focused(list));
    let rows = |core: &Core| -> Vec<Key> {
        core.nodes()
            .iter()
            .filter(|n| n.label.as_deref().is_some_and(|l| l.starts_with("node:")))
            .map(|n| n.key)
            .collect()
    };
    let key = |core: &mut Core, code: KeyCode| {
        let evs = core.handle_input(InputEvent::KeyDown(KeyPress::new(code, KeyMods::default())));
        core.handle_input(InputEvent::KeyUp(KeyPress::new(code, KeyMods::default())));
        frame(core);
        evs
    };
    let row_of = |core: &mut Core, k: Key| core.key_of(&format!("node:{:016x}", k.0));
    // Nothing selected, no cursor: the first Down lands on the first row.
    assert_eq!(state(&core, |s| s.tree_cursor), None);
    assert!(
        key(&mut core, KeyCode::Down).is_empty(),
        "the app hears nothing"
    );
    let first = state(&core, |s| s.tree_cursor).expect("a cursor");
    assert_eq!(row_of(&mut core, first), Some(rows(&core)[0]));
    key(&mut core, KeyCode::Down);
    key(&mut core, KeyCode::Down);
    let third = state(&core, |s| s.tree_cursor).unwrap();
    assert_eq!(row_of(&mut core, third), Some(rows(&core)[2]));
    // The arrows select as they walk, as a browser's tree does, and the
    // inspector follows; Enter puts the selection down and picks it up.
    assert_eq!(state(&core, |s| s.selected), Some(third));
    assert!(core.key_of("kui-devtools/inspector").is_some());
    key(&mut core, KeyCode::Enter);
    assert_eq!(state(&core, |s| s.selected), None);
    assert_eq!(state(&core, |s| s.tree_cursor), Some(third));
    key(&mut core, KeyCode::Enter);
    assert_eq!(state(&core, |s| s.selected), Some(third));
    // Up to the app's column, Left folds it: its rows go and the cursor
    // stays on it; Left again goes to its parent; Right on the folded
    // column unfolds it.
    key(&mut core, KeyCode::Up);
    let column = state(&core, |s| s.tree_cursor).unwrap();
    let before = rows(&core).len();
    key(&mut core, KeyCode::Left);
    assert!(state(&core, |s| s.collapsed.contains(&column)));
    assert!(rows(&core).len() < before, "folded away");
    assert_eq!(state(&core, |s| s.tree_cursor), Some(column));
    key(&mut core, KeyCode::Left);
    let parent = state(&core, |s| s.tree_cursor).unwrap();
    assert_ne!(parent, column);
    key(&mut core, KeyCode::Down);
    assert_eq!(state(&core, |s| s.tree_cursor), Some(column));
    key(&mut core, KeyCode::Right);
    assert!(!state(&core, |s| s.collapsed.contains(&column)));
    assert_eq!(rows(&core).len(), before);
    // End and Home.
    key(&mut core, KeyCode::End);
    let last = *rows(&core).last().unwrap();
    let at = state(&core, |s| s.tree_cursor).unwrap();
    assert_eq!(row_of(&mut core, at), Some(last));
    key(&mut core, KeyCode::Home);
    assert_eq!(state(&core, |s| s.tree_cursor), Some(first));
    // A chord bubbles to the list like any other (ADR 0011) and is not a
    // bare arrow: Cmd+Down and Ctrl+Down each leave the cursor alone.
    for mods in [KeyMods::NONE.with_super(), KeyMods::NONE.with_ctrl()] {
        core.handle_input(InputEvent::KeyDown(KeyPress::new(KeyCode::Down, mods)));
        core.handle_input(InputEvent::KeyUp(KeyPress::new(KeyCode::Down, mods)));
        frame(&mut core);
        assert_eq!(
            state(&core, |s| s.tree_cursor),
            Some(first),
            "a chord is not an arrow"
        );
    }
}

/// The picker: an overlay over the app's area, the node under the pointer
/// outlined and named, a press selecting it and reaching nobody else, and
/// Escape leaving.
#[test]
fn the_picker_finds_the_node_under_the_pointer() {
    let mut core = on();
    core.handle_input(chord('P'));
    frame(&mut core);
    assert!(state(&core, |s| s.pick && s.tab == Tab::Tree));
    let overlay = core
        .key_of("kui-devtools/picker")
        .expect("the overlay is up");
    frame(&mut core);
    let o = node(&core, overlay);
    assert_eq!((o.rect.x, o.rect.w), (0.0, VIEWPORT.w - DOCK_SIDE_W));
    let press = core.key_of("press").unwrap();
    let b = node(&core, press).rect;
    core.handle_input(InputEvent::CursorMoved(Vec2::new(
        b.x + b.w / 2.0,
        b.y + b.h / 2.0,
    )));
    frame(&mut core);
    assert_eq!(state(&core, |s| s.pick_hover), Some(press));
    let pick = core.key_of("kui-devtools/outline-pick").expect("outlined");
    assert_eq!(node(&core, pick).rect.x, b.x);
    assert!(core.key_of("kui-devtools/badge").is_some());
    // The press lands on the overlay, not the button.
    let evs = click_at(&mut core, b.x + b.w / 2.0, b.y + b.h / 2.0);
    assert!(evs.is_empty(), "nothing reached the host: {evs:?}");
    assert_eq!(state(&core, |s| (s.selected, s.pick)), (Some(press), false));
    frame(&mut core);
    assert!(core.key_of("kui-devtools/picker").is_none());
    assert!(
        core.key_of("kui-devtools/outline-selected").is_none(),
        "the pick is selected, and lit only while the highlight is on"
    );
    assert!(core.key_of("kui-devtools/inspector").is_some());
    // Escape leaves without picking — both halves of the press a driver
    // sends, so the editor channel's does not go on to the app.
    core.handle_input(chord('P'));
    let escape = InputEvent::KeyDown(KeyPress::new(KeyCode::Escape, KeyMods::default()));
    assert!(core.handle_input(escape).is_empty());
    assert!(!state(&core, |s| s.pick));
    assert!(
        core.devtools_intercept(&InputEvent::Key(
            crate::EditKey::Escape,
            crate::Mods::default()
        )),
        "the editor channel's Escape is owed to the picker"
    );
    assert!(
        !core.devtools_intercept(&InputEvent::Key(
            crate::EditKey::Escape,
            crate::Mods::default()
        )),
        "and only once"
    );
    // A headless core never reads the environment for the panel.
    assert!(!Core::new().devtools());
}

/// The events tab: a row per entry, a click opening one into its payload,
/// the filter narrowing the rows, pause holding the stream.
#[test]
fn the_events_tab_opens_a_row_into_its_payload_and_filters() {
    let mut core = on();
    core.set_inspect(true);
    let press = core.key_of("press").unwrap();
    access_click(&mut core, press);
    frame(&mut core);
    let (seq, len) = state(&core, |s| (s.stream.back().unwrap().seq, s.stream.len()));
    assert_eq!(state(&core, |s| s.rows.len()), len);
    let row = core.key_of(&format!("row:{seq}")).expect("the click's row");
    assert!(access_click(&mut core, row).is_empty());
    assert!(state(&core, |s| s.expanded.contains(&seq)));
    frame(&mut core);
    // Open, the row is taller than a closed one, and its payload's line
    // is a text of its own.
    let h = state(&core, |s| s.heights.get(s.rows.len() - 1));
    assert!(h > STREAM_ROW_H, "{h}");
    assert!(
        core.nodes()
            .iter()
            .any(|n| n.text.as_deref() == Some("kind: pressed")),
        "the payload's line"
    );
    // The filter.
    let filter = core.key_of("kui-devtools/stream-filter").unwrap();
    core.set_edit_text(filter, "pressed");
    frame(&mut core);
    frame(&mut core);
    assert_eq!(state(&core, |s| s.rows.len()), 1);
    core.set_edit_text(filter, "");
    // Pause.
    let pause = core.key_of("kui-devtools/pause").unwrap();
    access_click(&mut core, pause);
    let before = state(&core, |s| s.stream.len());
    access_click(&mut core, press);
    assert_eq!(state(&core, |s| s.stream.len()), before, "paused");
    access_click(&mut core, pause);
    access_click(&mut core, press);
    assert_eq!(state(&core, |s| s.stream.len()), before + 1);
    // Clear, by chord.
    core.handle_input(chord('C'));
    assert_eq!(state(&core, |s| s.stream.len()), 0);
    // The cap: the stream is a ring.
    for _ in 0..(STREAM_CAP + 10) {
        access_click(&mut core, press);
    }
    assert!(state(&core, |s| s.stream.len() <= STREAM_CAP));
}

/// Popped out: the main window declares the panel's window under the
/// devtools origin, a core for that window builds nothing the host asks
/// for and the panel instead, events there are the core's, and each side
/// asks the other to redraw.
#[test]
fn the_panel_pops_out_into_a_window_of_its_own() {
    let mut core = on();
    core.set_devtools_dock(Dock::Window);
    frame(&mut core);
    let cmds = core.take_window_commands();
    let open = cmds
        .iter()
        .find_map(|c| match c {
            WindowCommand::Open {
                id, origin, config, ..
            } => Some((*id, *origin, *config)),
            _ => None,
        })
        .expect("the panel's window opens");
    assert_eq!(open.1, OriginId::DEVTOOLS);
    assert_eq!(open.2.size, WINDOW_SIZE);
    assert!(
        core.key_of(DEVTOOLS_KEY).is_some(),
        "the holder for the outlines"
    );
    assert!(core.key_of("kui-devtools/stream").is_none(), "but no dock");
    // The panel's window's core: the host's view builds nothing there.
    let mut panel = Core::new_in(core.session());
    panel.env.window.id = open.0;
    panel.set_inspect(true);
    let mut ui = panel.frame(VIEWPORT, 1.0);
    view(&mut ui, None);
    ui.canvas(&[], NodeSpec::column().fill());
    ui.canvas_keyed("app-canvas", &[], NodeSpec::column().fill());
    assert!(ui.core().tree.is_empty());
    ui.finish();
    assert!(panel.key_of("app-canvas").is_none());
    assert!(panel.devtools_window());
    assert_eq!(&*panel.window_name(), DEVTOOLS_WINDOW);
    assert!(
        panel.key_of("press").is_none(),
        "the app's button is not there"
    );
    assert!(
        panel.key_of("kui-devtools/stream").is_some(),
        "the panel is"
    );
    assert_eq!(panel.window_title(), Some("kui devtools — kui"));
    // An event in the main window is logged and asks the panel to redraw.
    let press = core.key_of("press").unwrap();
    // The click, and the `resize` the dock's leaving owed the app.
    let evs = access_click(&mut core, press);
    assert!(evs.iter().any(|e| e.key == press));
    assert!(
        core.take_window_commands()
            .contains(&WindowCommand::Redraw(open.0))
    );
    frame(&mut panel);
    let seq = state(&core, |s| s.stream.back().unwrap().seq);
    assert!(
        panel.key_of(&format!("row:{seq}")).is_some(),
        "the stream in the panel's window has the click"
    );
    // A control in the panel's window acts, reaches no host, and asks the
    // main window to redraw; a resize there is nobody's.
    let tab = panel.key_of("kui-devtools/tab-tree").unwrap();
    assert!(access_click(&mut panel, tab).is_empty());
    assert_eq!(state(&core, |s| s.tab), Tab::Tree);
    assert!(
        panel
            .take_window_commands()
            .contains(&WindowCommand::Redraw(WindowId::MAIN))
    );
    let mut ui = panel.frame(Size::new(500.0, 500.0), 1.0);
    view(&mut ui, None);
    ui.finish();
    assert!(
        panel.take_pending_events().is_empty(),
        "no resize reaches the host"
    );
    // The tree tab in the panel's window lists the main window's nodes.
    frame(&mut core);
    frame(&mut panel);
    assert!(
        panel.key_of(&format!("node:{:016x}", press.0)).is_some(),
        "the main window's button has a row in the panel's window"
    );
    // Closing the window hides the panel and tells the host nothing.
    core.window_closed(open.0);
    let evs = core.take_pending_events();
    assert!(evs.is_empty(), "{evs:?}");
    assert_eq!(core.devtools_dock(), Dock::Off);
}

/// `KUI_DEVTOOLS` spells the switch and the placement.
#[test]
fn the_environment_variable_is_parsed() {
    let parse = |v: &str| {
        let s = State::from_var(Some(v));
        (s.on, s.dock)
    };
    assert_eq!(parse("1"), (true, Dock::Right));
    assert_eq!(parse("true"), (true, Dock::Right));
    assert_eq!(parse("bottom"), (true, Dock::Bottom));
    assert_eq!(parse("window"), (true, Dock::Window));
    assert_eq!(parse("off"), (true, Dock::Off));
    assert_eq!(parse("0"), (false, Dock::Right));
    assert_eq!(parse("nope"), (false, Dock::Right));
    assert!(!State::from_var(None).on);
}

/// `NodeInfo` says which layer a node paints in, and the picker prefers
/// the topmost.
#[test]
fn node_info_carries_the_layer_and_the_picker_reads_it() {
    let mut core = Core::new();
    core.set_inspect(true);
    let build = |core: &mut Core| {
        let mut ui = core.frame(VIEWPORT, 1.0);
        ui.with(NodeSpec::column().fill(), |ui| {
            ui.leaf_keyed("under", NodeSpec::row().size(200.0, 200.0));
            ui.leaf_keyed(
                "over",
                NodeSpec::row()
                    .float(
                        crate::spec::FloatConfig::viewport()
                            .inside(Align::Start, Align::Start)
                            .offset(50.0, 50.0),
                    )
                    .size(50.0, 50.0),
            );
        });
        ui.finish();
    };
    build(&mut core);
    build(&mut core);
    let under = core.key_of("under").unwrap();
    let over = core.key_of("over").unwrap();
    assert_eq!(node(&core, under).layer, 0);
    assert_eq!(node(&core, over).layer, 1);
    assert_eq!(
        tree::pick_target(&core.nodes(), Vec2::new(60.0, 60.0)),
        Some(over)
    );
    assert_eq!(
        tree::pick_target(&core.nodes(), Vec2::new(10.0, 10.0)),
        Some(under)
    );
}

/// The header has a button per placement, and a docked pane's inner edge
/// is a handle: dragged, the pane follows the pointer on its axis, and the
/// app's area is what is left.
/// A driver makes the app's declared minimum plus the pane the window's
/// own (`devtools_inset`). A pane dragged past what that minimum leaves
/// asked for a wider window, the window grew, the pane could grow again,
/// and a drag to the far edge grew the window off the screen (backlog
/// RG167). With the minimum heard, the drag stops where the app would go
/// under it, and the window the driver asks for is the one it has.
#[test]
fn a_dragged_pane_never_asks_for_a_wider_window() {
    let mut core = on();
    core.set_inspect(true);
    let app_min = Size::new(VIEWPORT.w - 400.0, 100.0);
    core.set_app_min_size(app_min);
    let right = dock_button(&mut core, "right");
    access_click(&mut core, right);
    // The driver's loop: a frame at the window's width, then the window
    // grown to the minimum it would set from the inset.
    let mut vw = VIEWPORT.w;
    let frame_at = |core: &mut Core, vw: f32| {
        let mut ui = core.frame(Size::new(vw, VIEWPORT.h), 1.0);
        view(&mut ui, None);
        ui.finish();
    };
    frame_at(&mut core, vw);
    frame_at(&mut core, vw);
    for _ in 0..5 {
        let k = core.key_of("kui-devtools/resize").unwrap();
        let r = node(&core, k).rect;
        let at = Vec2::new(r.x + r.w / 2.0, r.y + r.h / 2.0);
        core.handle_input(InputEvent::CursorMoved(at));
        core.handle_input(InputEvent::mouse_down(1));
        core.handle_input(InputEvent::CursorMoved(Vec2::new(0.0, at.y)));
        core.handle_input(InputEvent::mouse_up());
        frame_at(&mut core, vw);
        frame_at(&mut core, vw);
        vw = vw.max(app_min.w + core.devtools_inset().w);
    }
    assert_eq!(vw, VIEWPORT.w, "the window was never asked to grow");
    assert_eq!(core.devtools_inset().w, VIEWPORT.w - app_min.w);
}

#[test]
fn the_placement_buttons_and_the_resize_handle() {
    let mut core = on();
    core.set_inspect(true);
    let dock_rect = |core: &mut Core| {
        let k = core.key_of(DEVTOOLS_KEY).unwrap();
        node(core, k).rect
    };
    let drag = |core: &mut Core, from: Vec2, to: Vec2| {
        core.handle_input(InputEvent::CursorMoved(from));
        core.handle_input(InputEvent::mouse_down(1));
        core.handle_input(InputEvent::CursorMoved(to));
        core.handle_input(InputEvent::mouse_up());
        frame(core);
        frame(core);
    };
    let handle_center = |core: &mut Core| {
        let k = core.key_of("kui-devtools/resize").unwrap();
        let r = node(core, k).rect;
        Vec2::new(r.x + r.w / 2.0, r.y + r.h / 2.0)
    };
    // Left: the pane precedes the app, and its handle is on its right edge.
    let left = dock_button(&mut core, "left");
    assert!(access_click(&mut core, left).is_empty());
    assert_eq!(core.devtools_dock(), Dock::Left);
    frame(&mut core);
    frame(&mut core);
    let r = dock_rect(&mut core);
    assert_eq!((r.x, r.w), (0.0, DOCK_SIDE_W));
    let press = core.key_of("press").unwrap();
    assert!(
        node(&core, press).rect.x >= DOCK_SIDE_W,
        "the app is to the right of it"
    );
    let h = handle_center(&mut core);
    assert!(h.x > DOCK_SIDE_W - 8.0 && h.x < DOCK_SIDE_W);
    drag(&mut core, h, Vec2::new(300.0, h.y));
    assert_eq!(state(&core, |s| s.side_w), 300.0);
    assert_eq!(dock_rect(&mut core).w, 300.0);
    assert!(node(&core, press).rect.x >= 300.0);
    // Right: the handle is on the left edge, and the width is what is
    // left of the window past the pointer.
    let right = dock_button(&mut core, "right");
    access_click(&mut core, right);
    frame(&mut core);
    frame(&mut core);
    let r = dock_rect(&mut core);
    assert_eq!(
        (r.x, r.w),
        (VIEWPORT.w - 300.0, 300.0),
        "the width is kept across sides"
    );
    let h = handle_center(&mut core);
    assert!(h.x > r.x && h.x < r.x + 8.0);
    drag(&mut core, h, Vec2::new(VIEWPORT.w - 320.0, h.y));
    assert_eq!(dock_rect(&mut core).w, 320.0);
    // Clamped: the app keeps its minimum, the pane keeps its.
    let h = handle_center(&mut core);
    drag(&mut core, h, Vec2::new(0.0, h.y));
    assert_eq!(dock_rect(&mut core).w, VIEWPORT.w - APP_MIN);
    let h = handle_center(&mut core);
    drag(&mut core, h, Vec2::new(VIEWPORT.w, h.y));
    assert_eq!(dock_rect(&mut core).w, SIDE_MIN_W);
    // Bottom: the handle is the top edge.
    let bottom = dock_button(&mut core, "bottom");
    access_click(&mut core, bottom);
    frame(&mut core);
    frame(&mut core);
    let r = dock_rect(&mut core);
    assert_eq!((r.y, r.h), (VIEWPORT.h - DOCK_BOTTOM_H, DOCK_BOTTOM_H));
    let h = handle_center(&mut core);
    drag(&mut core, h, Vec2::new(h.x, VIEWPORT.h - 200.0));
    assert_eq!(dock_rect(&mut core).h, 200.0);
    assert!(node(&core, press).rect.y + node(&core, press).rect.h <= VIEWPORT.h - 200.0);
    // Undock and close are buttons too; a window has no handle.
    let window = dock_button(&mut core, "window");
    access_click(&mut core, window);
    assert_eq!(core.devtools_dock(), Dock::Window);
    frame(&mut core);
    assert!(core.key_of("kui-devtools/resize").is_none());
    let close = core.key_of("kui-devtools/dock:off");
    assert!(close.is_none(), "no dock in the main window while undocked");
    core.handle_input(chord('D'));
    assert_eq!(core.devtools_dock(), Dock::Off);
    core.handle_input(chord('D'));
    assert_eq!(
        core.devtools_dock(),
        Dock::Left,
        "the chord walks the same list"
    );
    // `side` still names the right, for the command lines that said it.
    assert_eq!(Dock::parse("side"), Some(Dock::Right));
}

/// The header's close button hides the panel and leaves it on, so an
/// app's toggle read `devtools()` as true, turned it off, and the press
/// after turned on a panel still hidden: it never came back. Turning a
/// hidden panel on brings it back, where it was — and so does the chord,
/// which put it on the right whatever it had been moved to (backlog F188).
#[test]
fn a_closed_panel_comes_back_where_it_was() {
    let mut core = on();
    let left = dock_button(&mut core, "left");
    access_click(&mut core, left);
    frame(&mut core);
    let close = core.key_of("kui-devtools/dock:off").unwrap();
    access_click(&mut core, close);
    frame(&mut core);
    assert_eq!(core.devtools_dock(), Dock::Off);
    assert!(
        core.devtools(),
        "closed is hidden, not off: the chords stay"
    );
    core.set_devtools(true);
    assert_eq!(
        core.devtools_dock(),
        Dock::Left,
        "turned on, it shows where it was"
    );
    frame(&mut core);
    assert!(
        core.key_of("kui-devtools/dock:off").is_some(),
        "and is drawn"
    );

    // The chord brings it back there too.
    let close = core.key_of("kui-devtools/dock:off").unwrap();
    access_click(&mut core, close);
    frame(&mut core);
    core.handle_input(chord('I'));
    assert_eq!(core.devtools_dock(), Dock::Left);

    // Off, then on: where it was, as before.
    core.set_devtools(false);
    core.set_devtools(true);
    assert_eq!(core.devtools_dock(), Dock::Left);
}

/// The host's viewport is what the dock leaves (ADR 0024): `viewport()`
/// says so, a dock coming, moving or being dragged is a `resize`, the
/// host's viewport floats resolve against it, and under a left dock the
/// coordinates the host is handed are its own.
#[test]
fn the_host_s_viewport_is_the_window_less_the_dock() {
    let mut core = Core::new();
    core.set_inspect(true);
    // A view with a centred viewport float, a context-menu box and a
    // layout report, to read the coordinates back through.
    let view = |ui: &mut Ui<'_>| {
        ui.window_events(crate::WindowEvents::default().on_resize("resized"));
        ui.with(NodeSpec::column().fill(), |ui| {
            ui.leaf_keyed(
                "target",
                NodeSpec::row()
                    .size(100.0, 50.0)
                    .on_context_menu("menu")
                    .on_layout("box"),
            );
            ui.leaf_keyed(
                "centred",
                NodeSpec::row()
                    .float(
                        crate::spec::FloatConfig::viewport().inside(Align::Center, Align::Center),
                    )
                    .size(100.0, 100.0),
            );
        });
    };
    let frame = |core: &mut Core| {
        let mut ui = core.frame(VIEWPORT, 1.0);
        view(&mut ui);
        ui.finish();
        core.take_pending_events()
    };
    frame(&mut core);
    assert_eq!(core.viewport(), VIEWPORT);
    let centred = core.key_of("centred").unwrap();
    assert_eq!(node(&core, centred).rect.x, (VIEWPORT.w - 100.0) / 2.0);
    // The dock comes: a resize to the app's area, and the float centres
    // in it.
    core.set_devtools(true);
    let evs = frame(&mut core);
    let resize = evs
        .iter()
        .find(|e| e.event.name() == "resize")
        .expect("the dock is a resize");
    assert_eq!(
        resize.data().and_then(|d| d.get_float("width")),
        Some((VIEWPORT.w - DOCK_SIDE_W) as f64)
    );
    assert_eq!(
        core.viewport(),
        Size::new(VIEWPORT.w - DOCK_SIDE_W, VIEWPORT.h)
    );
    frame(&mut core);
    assert_eq!(
        node(&core, centred).rect.x,
        (VIEWPORT.w - DOCK_SIDE_W - 100.0) / 2.0
    );
    // Dragging the pane is a resize too.
    core.set_devtools_dock(Dock::Bottom);
    let evs = frame(&mut core);
    assert!(evs.iter().any(|e| {
        e.event.name() == "resize"
            && e.data().and_then(|d| d.get_float("height"))
                == Some((VIEWPORT.h - DOCK_BOTTOM_H) as f64)
    }));
    // A left dock: the app's origin is the pane's edge, and every
    // coordinate it is handed is relative to it.
    core.set_devtools_dock(Dock::Left);
    let evs = frame(&mut core);
    let layout = evs
        .iter()
        .find(|e| e.event.name() == "layout")
        .expect("the box reports its rect again: it moved");
    assert_eq!(layout.data().unwrap().get_float("x"), Some(0.0));
    let target = core.key_of("target").unwrap();
    let r = node(&core, target).rect;
    assert_eq!(
        r.x, DOCK_SIDE_W,
        "in window coordinates it sits past the dock"
    );
    assert_eq!(
        node(&core, centred).rect.x,
        DOCK_SIDE_W + (VIEWPORT.w - DOCK_SIDE_W - 100.0) / 2.0
    );
    // What the host reads through `nodes()` is its own viewport, like
    // `layout_of` and the layout event — not the window (backlog AR36).
    let host = |key: Key| {
        core.nodes()
            .into_iter()
            .find(|n| n.key == key)
            .unwrap()
            .rect
    };
    assert_eq!(
        host(target).x,
        0.0,
        "the app's coordinates, not the window's"
    );
    assert_eq!(core.layout_of(target).map(|r| r.x), Some(0.0));
    assert_eq!(host(centred).x, (VIEWPORT.w - DOCK_SIDE_W - 100.0) / 2.0);
    // A right-click on it: the point comes back in the app's coordinates,
    // and the cursor reads the same way.
    let p = Vec2::new(r.x + 10.0, r.y + 10.0);
    core.handle_input(InputEvent::CursorMoved(p));
    assert_eq!(core.cursor(), Some(Vec2::new(10.0, 10.0)));
    let evs = core.handle_input(InputEvent::MouseDown {
        button: crate::MouseButton::Secondary,
        clicks: 1,
    });
    let menu = evs
        .iter()
        .find(|e| e.event.name() == "contextmenu")
        .expect("the context menu event");
    assert_eq!(menu.data().unwrap().get_float("x"), Some(10.0));
    // And a popup anchored where the app thinks the box is lands where
    // the box is in the window.
    {
        let mut ui = core.frame(VIEWPORT, 1.0);
        ui.window(
            "menu",
            crate::WindowConfig::popup(Rect::new(0.0, 0.0, 100.0, 50.0), 80.0, 80.0),
        );
        view(&mut ui);
        ui.finish();
    }
    let open = core
        .take_window_commands()
        .into_iter()
        .find_map(|c| match c {
            WindowCommand::Open { config, .. } => Some(config),
            _ => None,
        });
    assert_eq!(open.map(|c| c.anchor.x), Some(DOCK_SIDE_W));
}

/// Every reading of the viewport is what the dock leaves, before the first
/// frame included (backlog F43). The pomodoro under `KUI_DEVTOOLS=1` read
/// its 1040 px window from `env().viewport` and `win.size()`, sized its
/// tiers to it and was squeezed into the ~700 px the right dock left:
/// `env_facts()` filled the row from the window while its own `ENV_FIELDS`
/// entry said `Core::viewport()`, the frame's. The readback test that pins
/// `ENV_FIELDS` against the corpus could not see it, because no corpus
/// scene has a dock in its tree — with none, the two numbers are equal.
#[test]
fn the_env_reading_and_the_pre_frame_size_are_what_the_dock_leaves() {
    const WINDOW: Size = Size {
        w: 1040.0,
        h: 720.0,
    };
    let mut core = Core::new();
    // Before any frame the reading is 0×0 by design; the pre-frame answer
    // is `host_area`, from the window's size and the dock's state alone.
    assert_eq!(core.host_area(WINDOW), WINDOW, "no dock: the window");
    core.set_devtools(true);
    core.set_devtools_dock(Dock::Right);
    let expected = Size::new(WINDOW.w - DOCK_SIDE_W, WINDOW.h);
    assert_eq!(
        core.host_area(WINDOW),
        expected,
        "asked before the first frame"
    );
    assert_eq!(core.env_facts().viewport, Size::new(0.0, 0.0));

    let mut ui = core.frame(WINDOW, 1.0);
    // The frame's own reading agrees while the view runs.
    assert_eq!(ui.viewport(), expected, "Ui::viewport during the frame");
    view(&mut ui, None);
    ui.finish();
    let facts = core.env_facts();
    assert!(
        facts.viewport.w < WINDOW.w,
        "the reading is the app's, not the window's"
    );
    assert_eq!(facts.viewport, expected);
    assert_eq!(facts.viewport, core.viewport());
    assert_eq!(
        core.host_area(WINDOW),
        core.viewport(),
        "the same number after the frame"
    );
    // A bottom dock takes height instead; a window of its own takes nothing.
    core.set_devtools_dock(Dock::Bottom);
    assert_eq!(
        core.host_area(WINDOW),
        Size::new(WINDOW.w, WINDOW.h - DOCK_BOTTOM_H)
    );
    core.set_devtools_dock(Dock::Window);
    assert_eq!(core.host_area(WINDOW), WINDOW);
    // And the row a binding reads is fed from the same facts.
    let frame = |core: &mut Core| {
        let mut ui = core.frame(WINDOW, 1.0);
        view(&mut ui, None);
        ui.finish();
    };
    frame(&mut core);
    let row = crate::schema::ENV_FIELDS
        .iter()
        .find(|f| f.name == "viewport.w")
        .unwrap();
    assert_eq!((row.get)(&core.env_facts()), Value::Float(WINDOW.w as f64));
    core.set_devtools_dock(Dock::Right);
    frame(&mut core);
    assert_eq!(
        (row.get)(&core.env_facts()),
        Value::Float(expected.w as f64)
    );
}

/// The host area as a rect (backlog F92): `host_rect` is the frame's
/// viewport with its origin, and scaled into physical px it splits the
/// draw list into the app's quads and the dock's. The pomodoro's smoke
/// test under `KUI_DEVTOOLS=1` could size itself to the host area but not
/// check that nothing of its own left it, because the origin — the pane's
/// width under a left dock — reached only the Rust runner.
#[test]
fn the_host_rect_places_the_app_and_separates_its_quads_from_the_dock_s() {
    const WINDOW: Size = Size {
        w: 1040.0,
        h: 720.0,
    };
    const APP: Color = Color {
        r: 1.0,
        g: 0.0,
        b: 1.0,
        a: 1.0,
    };
    const ROOT: Color = Color {
        r: 0.0,
        g: 0.5,
        b: 0.0,
        a: 1.0,
    };
    // The app fills what it is given, with a card in its top-left and
    // bottom-right corners, over a root background of its own.
    let draw = |core: &mut Core, scale: f32| {
        let card = || NodeSpec::row().size(40.0, 30.0).bg(APP);
        let mut ui = core.frame(WINDOW, scale);
        ui.configure_root(NodeSpec::column().bg(ROOT));
        ui.with(NodeSpec::column().fill().bg(APP), |ui| {
            ui.leaf(card());
            ui.leaf(NodeSpec::column().grow_height());
            ui.with(NodeSpec::row().grow_width().main_align(Align::End), |ui| {
                ui.leaf(card());
            });
        });
        ui.finish();
    };
    // Split the list by the rect: fully inside it, or not.
    let split = |core: &mut Core| {
        let r = core.host_rect();
        let s = core.scale();
        let (x0, y0, x1, y1) = (r.x * s, r.y * s, (r.x + r.w) * s, (r.y + r.h) * s);
        let (dl, _) = core.output();
        let (inside, outside): (Vec<crate::display::Quad>, Vec<_>) =
            dl.quads.iter().partition(|q| {
                q.rect.x >= x0 - 0.01
                    && q.rect.y >= y0 - 0.01
                    && q.rect.x + q.rect.w <= x1 + 0.01
                    && q.rect.y + q.rect.h <= y1 + 0.01
            });
        (inside, outside)
    };

    let mut core = Core::new();
    assert_eq!(
        core.host_rect(),
        Rect::new(0.0, 0.0, 0.0, 0.0),
        "no frame yet"
    );
    draw(&mut core, 1.0);
    assert_eq!(
        core.host_rect(),
        Rect::new(0.0, 0.0, WINDOW.w, WINDOW.h),
        "no dock: the window"
    );

    core.set_devtools(true);
    for (dock, scale) in [(Dock::Left, 1.0), (Dock::Bottom, 1.0), (Dock::Left, 2.0)] {
        core.set_devtools_dock(dock);
        draw(&mut core, scale);
        draw(&mut core, scale);
        let r = core.host_rect();
        let expected = match dock {
            Dock::Left => Rect::new(DOCK_SIDE_W, 0.0, WINDOW.w - DOCK_SIDE_W, WINDOW.h),
            _ => Rect::new(0.0, 0.0, WINDOW.w, WINDOW.h - DOCK_BOTTOM_H),
        };
        assert_eq!(r, expected, "{dock:?} at {scale}");
        assert_eq!(
            Size::new(r.w, r.h),
            core.viewport(),
            "viewport() is its size"
        );
        assert_eq!(
            Size::new(r.w, r.h),
            core.host_area(WINDOW),
            "and so is host_area"
        );

        let (inside, outside) = split(&mut core);
        let app = inside.iter().filter(|q| q.color == APP).count();
        assert_eq!(app, 3, "{dock:?}: the fill and both cards are in the rect");
        assert!(
            outside.iter().all(|q| q.color != APP),
            "{dock:?}: nothing of the app's is outside it"
        );
        assert!(
            inside.iter().all(|q| q.color == APP || q.color == ROOT),
            "{dock:?}: and nothing but the app's is inside it: {:?}",
            inside
                .iter()
                .filter(|q| q.color != APP && q.color != ROOT)
                .collect::<Vec<_>>()
        );
        // The root's background paints the app container, inside, and
        // the window under the dock, outside (ADR 0024's split): the one
        // quad of the app's that the rect does not hold is the window's
        // own fill.
        let root_in: Vec<_> = inside.iter().filter(|q| q.color == ROOT).collect();
        let root_out: Vec<_> = outside.iter().filter(|q| q.color == ROOT).collect();
        assert_eq!(root_in.len(), 1, "{dock:?}: the container's background");
        assert_eq!(root_out.len(), 1, "{dock:?}: and the window's");
        assert_eq!(
            root_out[0].rect,
            Rect::new(0.0, 0.0, WINDOW.w * scale, WINDOW.h * scale)
        );
        assert!(outside.len() > 1, "{dock:?}: the dock drew");
        // The fill is the rect itself, in physical px.
        let fill = inside
            .iter()
            .find(|q| q.color == APP && q.rect.w == r.w * scale)
            .expect("the fill");
        assert_eq!(
            (fill.rect.x, fill.rect.y, fill.rect.h),
            (r.x * scale, r.y * scale, r.h * scale)
        );
    }
    // Off again: the window, at the window's origin.
    core.set_devtools(false);
    draw(&mut core, 1.0);
    assert_eq!(core.host_rect(), Rect::new(0.0, 0.0, WINDOW.w, WINDOW.h));
}

/// Moving the panel out of its own window by one of that window's own
/// buttons closes the window without hiding the panel: the close that
/// follows is the panel's own doing, not the user's.
#[test]
fn a_placement_chosen_in_the_panel_s_window_survives_the_window_closing() {
    let mut core = on();
    core.set_devtools_dock(Dock::Window);
    frame(&mut core);
    let id = core
        .take_window_commands()
        .into_iter()
        .find_map(|c| match c {
            WindowCommand::Open { id, .. } => Some(id),
            _ => None,
        })
        .unwrap();
    let mut panel = Core::new_in(core.session());
    panel.env.window.id = id;
    frame(&mut panel);
    let right = dock_button(&mut panel, "right");
    access_click(&mut panel, right);
    assert_eq!(core.devtools_dock(), Dock::Right);
    // The main window's next frame stops declaring the window: the diff
    // closes it, and the driver may also report the OS close.
    frame(&mut core);
    assert!(
        core.take_window_commands()
            .iter()
            .any(|c| matches!(c, WindowCommand::Close(w) if *w == id))
    );
    core.window_closed(id);
    assert!(
        !core
            .take_pending_events()
            .iter()
            .any(|e| e.event.name() == "window"),
        "the host hears nothing of the panel's window"
    );
    assert_eq!(
        core.devtools_dock(),
        Dock::Right,
        "the panel is where it was put"
    );
    frame(&mut core);
    assert!(core.key_of("kui-devtools/stream").is_some());
}

/// Tokens (ADR 0027, decision 7): the facts tab lists what the app
/// declared with the value in effect, and the inspector prints a token's
/// name after a value it painted — `bg` by colour, `gap` by length — and
/// nothing after a value no token holds.
#[test]
fn the_facts_list_the_tokens_and_the_inspector_names_a_painted_one() {
    let mut core = Core::new();
    core.set_devtools(true);
    core.set_inspect(true);
    core.set_tokens(
        crate::tokens::Tokens::new()
            .color("peach", Color::hex(0xffcc99ff))
            .color_themed("ink", Color::hex(0x111111ff), Color::hex(0xeeeeeeff))
            // A derived token (ADR 0028) lists with its recipe after the
            // hex, and its halves are computed under each base.
            .derive("inkSoft", "ink", [crate::tokens::ColorOp::Alpha(0.5)])
            .length("gap", 7.0)
            // A length token is any number (ADR 0049), printed as one.
            .length("fade", 0.4),
    );
    let view = |ui: &mut Ui<'_>| {
        ui.with(NodeSpec::column().fill().gap(7.0), |ui| {
            ui.leaf_keyed(
                "swatch",
                NodeSpec::column()
                    .size(20.0, 20.0)
                    .bg(Color::hex(0xffcc99ff))
                    .focusable(),
            );
        });
    };
    for _ in 0..2 {
        let mut ui = core.frame(VIEWPORT, 1.0);
        view(&mut ui);
        ui.finish();
    }
    // The panel opens on the events tab; `N` walks events → tree → perf
    // → facts.
    core.handle_input(chord('N'));
    core.handle_input(chord('N'));
    core.handle_input(chord('N'));
    for _ in 0..2 {
        let mut ui = core.frame(VIEWPORT, 1.0);
        view(&mut ui);
        ui.finish();
    }
    assert_eq!(state(&core, |s| s.tab), Tab::Facts);
    let texts = |core: &Core| -> Vec<String> {
        core.nodes().iter().filter_map(|n| n.text.clone()).collect()
    };
    let t = texts(&core);
    assert!(t.iter().any(|s| s == "peach"), "{t:?}");
    assert!(t.iter().any(|s| s == "#ffcc99ff"), "{t:?}");
    assert!(
        t.iter().any(|s| s == "#eeeeeeff · #111111ff"),
        "a themed colour shows the half in effect first: {t:?}"
    );
    assert!(t.iter().any(|s| s == "7"), "{t:?}");
    assert!(
        t.iter().any(|s| s == "0.4"),
        "a fraction, not rounded to 0: {t:?}"
    );
    assert!(!t.iter().any(|s| s.ends_with(" px")), "no unit: {t:?}");
    assert!(
        t.iter().any(|s| s == "#eeeeee80 · #11111180"),
        "a derived token's halves, each under its base: {t:?}"
    );
    assert!(
        t.iter().any(|s| s == "ink → alpha 0.5"),
        "the recipe: {t:?}"
    );
    // The three generic families, as installed faces (backlog C32), so a
    // mono that came out italic says which face it is.
    let [sans, serif, mono] = core.default_font_families();
    assert!(
        t.iter().any(|s| *s == format!("{sans} · {serif} · {mono}")),
        "the fonts row: {t:?}"
    );
    let facts = state(&core, |s| s.facts.tokens.clone());
    assert_eq!(facts.len(), 5);
    assert_eq!(facts[1].resolved, Color::hex(0xeeeeeeff));
    assert_eq!(facts[2].recipe.as_deref(), Some("ink → alpha 0.5"));
    assert_eq!(facts[0].recipe, None);

    // Select the swatch in the tree tab: its inspector names the colour
    // and leaves the unnamed size alone.
    core.handle_input(chord('N'));
    core.handle_input(chord('N'));
    for _ in 0..2 {
        let mut ui = core.frame(VIEWPORT, 1.0);
        view(&mut ui);
        ui.finish();
    }
    let swatch = core.key_of("swatch").unwrap();
    let row = core
        .key_of(&format!("node:{:016x}", swatch.0))
        .expect("the swatch has a row");
    access_click(&mut core, row);
    for _ in 0..2 {
        let mut ui = core.frame(VIEWPORT, 1.0);
        view(&mut ui);
        ui.finish();
    }
    let t = texts(&core);
    assert!(t.iter().any(|s| s == "#ffcc99ff · peach"), "{t:?}");
    assert!(
        t.iter().any(|s| s == "0, 0 · 20×20"),
        "the rect prints bare: {t:?}"
    );
}

/// The events tab following its newest row must not ask for a frame every
/// frame: once one event is in the stream the list exists, and a follow
/// that pinned the offset unconditionally asked for another frame each
/// time — a window that had shown one event never idled again (found on
/// screen building ADR 0029: ~130 frames/s after a Cmd-C).
#[test]
fn a_followed_event_stream_settles_instead_of_asking_for_frames_forever() {
    let mut core = on();
    let press = core.key_of("press").unwrap();
    assert!(!core.animating(), "idle before any event");
    access_click(&mut core, press);
    // The event lands: a couple of frames to lay the row out and pin the
    // list past its end, then nothing.
    let mut asked = 0;
    for _ in 0..10 {
        frame(&mut core);
        if core.animating() {
            asked += 1;
        }
    }
    assert!(
        asked <= 2,
        "following one new row asked for {asked} more frames; a follow must settle"
    );
    frame(&mut core);
    assert!(!core.animating(), "and the window idles again");
    // Another event: the same, once more.
    access_click(&mut core, press);
    for _ in 0..5 {
        frame(&mut core);
    }
    assert!(!core.animating());
}

/// The panel's need for the node snapshot is derived every frame, not
/// latched (backlog AR38): the tree tab showing asks for it, another tab
/// stops the O(nodes) copy, the tab back asks again — and the host's own
/// `set_inspect` is a separate ask neither side turns off.
#[test]
fn the_panel_s_inspect_ask_follows_its_tab_and_stays_apart_from_the_host_s() {
    let mut core = on();
    assert!(
        core.snapshot().is_empty(),
        "the facts tab needs no snapshot"
    );
    core.handle_input(chord('N'));
    frame(&mut core);
    assert_eq!(state(&core, |s| s.tab), Tab::Tree);
    frame(&mut core);
    assert!(!core.snapshot().is_empty(), "the tree tab asks for one");
    // The host says no: the panel's ask is not the host's to withdraw.
    core.set_inspect(false);
    frame(&mut core);
    assert!(
        !core.snapshot().is_empty(),
        "the tab still shows, so still asked"
    );
    // Another tab: the copy stops.
    core.handle_input(chord('N'));
    frame(&mut core);
    frame(&mut core);
    assert_ne!(state(&core, |s| s.tab), Tab::Tree);
    assert!(core.snapshot().is_empty(), "nobody asks, nothing is copied");
    // Back to the tree: asked again, where a latch would have left it blank.
    while state(&core, |s| s.tab) != Tab::Tree {
        core.handle_input(chord('N'));
        frame(&mut core);
    }
    frame(&mut core);
    assert!(!core.snapshot().is_empty());
    // The host's ask survives the panel closing.
    core.set_inspect(true);
    core.set_devtools(false);
    frame(&mut core);
    frame(&mut core);
    assert!(
        !core.nodes().is_empty(),
        "the host asked, the panel is gone"
    );
    core.set_inspect(false);
    frame(&mut core);
    assert!(core.nodes().is_empty());
}

/// RG34: a concealed paste reaches the events tab with its markers and
/// its length, never its text; an unmarked one is logged as it was.
#[test]
fn the_stream_never_keeps_a_concealed_pastes_text() {
    let mut core = on();
    let ev = |text: &str, concealed: bool| {
        let mut fields = vec![("text", Value::str(text))];
        if concealed {
            fields.push(("concealed", Value::Bool(true)));
        }
        UiEvent::declared(
            crate::input::EventKind::Text,
            OriginId::HOST,
            Key::ROOT.str("term"),
            Some(&Value::Null),
            Value::map(fields),
        )
    };
    core.devtools_log(&[ev("hunter2", true), ev("plain", false)]);
    state(&core, |s| {
        let texts: Vec<_> = s
            .stream
            .iter()
            .rev()
            .take(2)
            .map(|e| {
                let text = e.payload.get("text")?;
                text.get_str("text").map(str::to_string)
            })
            .collect();
        assert_eq!(
            texts,
            vec![Some("plain".into()), Some("‹concealed, 7 chars›".into())]
        );
        assert!(
            !s.stream
                .iter()
                .any(|e| format!("{:?}", e.payload).contains("hunter2")),
            "the text is nowhere in the stream"
        );
    });
}

/// The panel's own radios and tabs sit in their containers (backlog F96):
/// docked on every side and popped out, on each of its tabs, it raises no
/// warning of its own in the app's core or in its window's.
#[test]
fn the_panel_raises_no_warning_of_its_own() {
    let settle = |core: &mut Core| {
        for _ in 0..crate::diag::CHECK_EVERY {
            frame(core);
        }
    };
    let mut core = on();
    for dock in [Dock::Left, Dock::Right, Dock::Bottom] {
        core.set_devtools_dock(dock);
        for tab in ["facts", "events", "tree", "perf"] {
            core.devtools_act(&format!("tab:{tab}"));
            settle(&mut core);
        }
    }
    let warnings = core.take_warnings();
    assert!(warnings.is_empty(), "{warnings:#?}");
    core.set_devtools_dock(Dock::Window);
    frame(&mut core);
    let mut panel = Core::new_in(core.session());
    panel.env.window.id = core
        .take_window_commands()
        .iter()
        .find_map(|c| match c {
            WindowCommand::Open { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the panel's window opens");
    settle(&mut panel);
    assert!(panel.key_of("kui-devtools/more").is_some());
    let warnings = panel.take_warnings();
    assert!(warnings.is_empty(), "{warnings:#?}");
}

/// The Perf tab on show measures, and the panel going stops it (backlog
/// F211): turned off, or hidden by its close button, on the Perf tab,
/// nothing is measured from the next frame and the frame trace is as the
/// app had it. It was left on for the rest of the session: the panel off
/// returned from its frame's start before the tab's live view was let go.
#[test]
fn the_panel_going_on_its_perf_tab_stops_the_measuring() {
    let mut core = on();
    core.devtools_act("tab:perf");
    frame(&mut core);
    frame(&mut core);
    assert!(core.perf_measuring(), "the tab on show measures");
    core.set_devtools(false);
    frame(&mut core);
    assert!(!core.perf_measuring(), "off with the panel");
    assert!(!core.frame_trace(), "and the trace as the app had it");
    // On again, it is the Perf tab's still, and measures again.
    core.set_devtools(true);
    frame(&mut core);
    frame(&mut core);
    assert!(core.perf_measuring(), "back on the Perf tab");
    // Hidden by its close button, the panel on and drawn nowhere.
    core.set_devtools_dock(Dock::Off);
    frame(&mut core);
    assert!(core.devtools());
    assert!(!core.perf_measuring(), "off with the panel hidden");
}

/// The Perf tab's recording (ADR 0058): off, nothing is recorded and the
/// frame trace is as the app had it; recording, every frame is kept as a
/// timeline — its causes, the `request_frame` that held it, the core's
/// own spans, the driver's present, whether it drew anything new, the
/// input that arrived between frames and the event that left — and an
/// idle frame a `request_frame` asked for draws nothing new. Stopped, the
/// trace goes back and the tab reads the recording whole.
#[test]
fn the_perf_recording_keeps_each_frame_s_cause_holders_and_cost() {
    use kui_trace::analysis;
    let busy = |core: &mut Core| {
        let mut ui = core.frame(VIEWPORT, 1.0);
        view(&mut ui, None);
        ui.request_frame();
        ui.finish();
        core.push_frame_sample(crate::stats::FrameSample {
            view_ms: 1.0,
            layout_ms: 0.5,
            render_ms: 2.0,
            ..Default::default()
        });
    };
    let mut core = on();
    core.set_inspect(true);
    core.devtools_act("tab:perf");
    for _ in 0..3 {
        busy(&mut core);
    }
    assert!(!core.perf_recording(), "not recording");
    assert!(
        core.perf_measuring(),
        "the tab on show keeps the recent frames"
    );
    core.devtools_act("tab:events");
    busy(&mut core);
    busy(&mut core);
    assert!(!core.perf_measuring(), "off with the tab");
    assert!(!core.frame_trace(), "and the trace as the app had it");
    core.devtools_act("tab:perf");
    core.devtools_act("perf-record");
    busy(&mut core);
    assert!(core.perf_recording());
    assert!(core.frame_trace(), "the recording holds the trace");
    // An input and the event it makes, between two frames.
    let press = core.key_of("press").unwrap();
    let r = node(&core, press).rect;
    click_at(&mut core, r.x + 2.0, r.y + 2.0);
    for _ in 0..5 {
        busy(&mut core);
    }
    core.devtools_act("perf-record");
    busy(&mut core);
    assert!(!core.perf_recording());
    let trace = core.perf_trace_read();
    let tl = trace.timeline();
    assert!(tl.frames.len() >= 6, "{}", tl.frames.len());
    let done = &tl.frames[1..tl.frames.len() - 1];
    assert!(
        done.iter()
            .all(|f| f.present.is_some_and(|p| p.render == 2000)),
        "each frame drawn has its present"
    );
    assert!(done.iter().all(|f| f.nodes > 0 && f.end.is_some()));
    assert!(
        done.iter()
            .all(|f| f.causes.iter().any(|c| trace.name(*c) == "owed")),
        "an owed frame says so"
    );
    assert!(
        done.iter().all(|f| f
            .holders
            .iter()
            .any(|h| trace.name(h.name).starts_with("request_frame"))),
        "and who owed it"
    );
    for name in [
        analysis::BUILD,
        analysis::LAYOUT,
        analysis::EMIT,
        analysis::DEVTOOLS,
    ] {
        assert!(
            tl.spans.iter().any(|s| trace.name(s.name) == name),
            "the core's own `{name}` span"
        );
    }
    assert!(
        tl.inputs.iter().any(|i| trace.name(i.kind) == "button"),
        "the press, as it arrived"
    );
    assert!(
        tl.events
            .iter()
            .any(|e| trace.name(e.kind) == "click" && e.node == press.0),
        "the click, as it left"
    );
    assert!(
        done.iter().skip(2).any(|f| f.unchanged == Some(true)),
        "an idle frame draws what the one before drew — the panel holds still: {:?}",
        done.iter().map(|f| f.unchanged).collect::<Vec<_>>()
    );
    // Stopped: the trace goes back, the tab reads the recording whole.
    assert!(!core.frame_trace());
    let frames = state(&core, |s| s.perf.view.as_ref().map(|v| v.tl.frames.len()));
    assert_eq!(frames, Some(tl.frames.len()));
    busy(&mut core);
    let bar = core.key_of("perf-bar:3").expect("a bar per frame");
    access_click(&mut core, bar);
    busy(&mut core);
    assert_eq!(state(&core, |s| s.perf.selected), Some(3));
    let texts: Vec<String> = core.nodes().iter().filter_map(|n| n.text.clone()).collect();
    // This recording measures real wall/CPU time. A contended CI worker
    // can legitimately classify a frame as waited or slow; verify that
    // the panel renders its recorded verdict, not a timing assumption.
    let expected = state(&core, |s| {
        let v = s.perf.view.as_ref().unwrap();
        match analysis::verdict(&v.tl, 3, v.budget, &v.burns, &v.trace) {
            analysis::Verdict::Late { .. } => "late —",
            analysis::Verdict::Blocked { .. } => "blocked —",
            analysis::Verdict::Slow { .. } => "slow —",
            analysis::Verdict::Waited { .. } => "waited —",
            analysis::Verdict::Wasted => "wasted —",
            analysis::Verdict::Burn { .. } => "burn —",
            analysis::Verdict::Fine { .. } => "fine —",
        }
    });
    assert!(
        texts.iter().any(|t| t.starts_with(expected)),
        "the frame's verdict: {texts:?}"
    );
    // A range: shift-click another bar, and the summary and the tables
    // read the frames between, the bars inside it lit.
    core.devtools_act("perf-range:5");
    busy(&mut core);
    assert_eq!(state(&core, |s| s.perf.range), Some((3, 5)));
    let texts: Vec<String> = core.nodes().iter().filter_map(|n| n.text.clone()).collect();
    assert!(
        texts
            .iter()
            .any(|t| t == "range · frames 3–5 of the recording"),
        "{texts:?}"
    );
    let sliced = state(&core, |s| {
        s.perf.range_view.as_ref().map(|(_, v)| v.tl.frames.len())
    });
    assert_eq!(sliced, Some(3), "the slice holds the range's frames");
    assert!(texts.iter().any(|t| t == "whole recording"), "a way back");
    core.devtools_act("perf-range-clear");
    busy(&mut core);
    assert_eq!(state(&core, |s| s.perf.range), None);
    // The bytes read back as the same recording.
    let back = kui_trace::Trace::from_bytes(&core.perf_trace()).unwrap();
    assert_eq!(back.timeline().frames.len(), tl.frames.len());
    // An app that traced on its own keeps its trace through a recording.
    core.set_frame_trace(true);
    core.devtools_act("perf-record");
    busy(&mut core);
    core.devtools_act("perf-record");
    busy(&mut core);
    assert!(core.frame_trace(), "the app's own trace is put back on");
}

/// A span begun where no core is at hand nests where it ran — under the
/// app's span inside the build, under a handler between frames — and a
/// core span begun inside it nests under it; outside every core span it
/// is nothing, and one left open is cut with the core's last (backlog
/// F215).
#[test]
fn a_thread_span_nests_where_it_ran() {
    use crate::perf;
    let mut core = Core::new();
    assert_eq!(
        perf::span_begin("x"),
        crate::SpanId::NONE,
        "nothing listens"
    );
    core.set_perf_recording(true);
    assert!(!perf::measuring(), "no span of the core's is open");
    assert_eq!(perf::span_begin("x"), crate::SpanId::NONE);
    let deep = || {
        let _g = perf::span("plugin");
        perf::span("plugin read").id()
    };
    let mut ui = core.frame(VIEWPORT, 1.0);
    ui.with_keyed("pane", NodeSpec::column(), |ui| {
        ui.span("rows", |ui| {
            assert!(perf::measuring());
            assert_ne!(deep(), crate::SpanId::NONE);
            let outer = perf::span_begin("lua call");
            ui.span("env span", |ui| ui.text("hi", TextStyle::new(12.0)));
            perf::span_end(outer);
            // Left open: cut where the core's last span closes.
            let _ = perf::span_begin("left open");
        });
    });
    ui.finish();
    // Between frames, inside the runner's handler span.
    let h = core.span_begin(kui_trace::analysis::HANDLER);
    drop(perf::span("on key"));
    core.span_end(h);
    assert!(!perf::measuring());
    core.set_perf_recording(false);
    let trace = core.perf_trace_read();
    let tl = trace.timeline();
    let by = |n: &str| {
        tl.spans
            .iter()
            .find(|s| trace.name(s.name) == n)
            .unwrap_or_else(|| panic!("no span {n}"))
    };
    let (rows, plugin, read) = (by("rows"), by("plugin"), by("plugin read"));
    assert_eq!(plugin.parent, rows.id, "under the span it ran in");
    assert_eq!(read.parent, plugin.id, "thread spans nest in each other");
    assert_eq!(
        plugin.node,
        core.key_of("pane").unwrap().0,
        "under the pane"
    );
    assert_eq!(plugin.origin, kui_trace::Origin::Host);
    assert!(plugin.start >= rows.start && plugin.end() <= rows.end());
    assert_eq!(
        by("env span").parent,
        by("lua call").id,
        "a core span inside one"
    );
    assert!(by("left open").cut);
    assert_eq!(by("on key").parent, by(kui_trace::analysis::HANDLER).id);
    let ids: std::collections::HashSet<u32> = tl.spans.iter().map(|s| s.id).collect();
    assert_eq!(ids.len(), tl.spans.len(), "every id once");
}

/// A note lands in its frame, cut to its length; past 64 a frame they
/// are counted, not kept (backlog F216).
#[test]
fn a_note_is_kept_in_its_frame_and_bounded() {
    let mut core = with_clock();
    core.perf_note("nothing listens");
    core.set_perf_recording(true);
    let mut ui = core.frame(VIEWPORT, 1.0);
    ui.core().perf_note("editor moved, reads fs.stat");
    ui.core().perf_note(&"é".repeat(400));
    for i in 0..70 {
        ui.core().perf_note(&format!("{i}"));
    }
    ui.finish();
    core.perf_note("in the next frame's gap");
    let ui = core.frame(VIEWPORT, 1.0);
    ui.finish();
    core.set_perf_recording(false);
    let tl = core.perf_trace_read().timeline();
    assert_eq!(tl.notes.len(), 65);
    assert_eq!(tl.notes[0].1, "editor moved, reads fs.stat");
    assert_eq!(tl.notes[1].1.len(), 512, "cut at a char's edge");
    let f1 = &tl.frames[1];
    assert_eq!(tl.notes_in(f1.gap_from, f1.end_or_begin() + 1).len(), 1);
    assert_eq!(core.perf.dropped, 8);
}

/// The doors an app records through: a span nests and carries the node
/// the builder had open, a counter sums over its frame, a measure lands
/// on its own track, a named request and a named wake read as causes —
/// and with nothing listening every door is nothing.
#[test]
fn an_app_s_spans_counters_and_named_causes_reach_the_recording() {
    let mut core = Core::new();
    // Nothing listens: nothing is kept, and no id is handed out.
    assert_eq!(core.span_begin("x"), crate::SpanId::NONE);
    core.perf_count("rows", 3);
    core.set_perf_recording(true);
    let frame = |core: &mut Core| {
        let mut ui = core.frame(VIEWPORT, 1.0);
        ui.with_keyed("pane", NodeSpec::column(), |ui| {
            ui.span("rows", |ui| {
                ui.span("one row", |ui| ui.text("hi", TextStyle::new(12.0)));
            });
        });
        ui.core().perf_count("rows", 2);
        ui.core().perf_count("rows", 3);
        ui.request_frame_for("caret blink");
        ui.finish();
    };
    frame(&mut core);
    core.perf_measure("parse", 4.0);
    core.perf_gauge("footprint", 1024.0);
    core.perf_mark("opened");
    core.note_wake("parser");
    frame(&mut core);
    frame(&mut core);
    core.set_perf_recording(false);
    let trace = core.perf_trace_read();
    let tl = trace.timeline();
    let rows = tl
        .spans
        .iter()
        .find(|s| trace.name(s.name) == "rows")
        .unwrap();
    let one = tl
        .spans
        .iter()
        .find(|s| trace.name(s.name) == "one row")
        .unwrap();
    assert_eq!(one.parent, rows.id, "nested");
    assert_eq!(rows.node, core.key_of("pane").unwrap().0, "under the pane");
    assert_eq!(rows.origin, kui_trace::Origin::Host);
    let build = tl
        .spans
        .iter()
        .find(|s| trace.name(s.name) == "build" && s.start <= rows.start)
        .unwrap();
    assert_eq!(rows.parent, build.id, "inside the frame's build");
    let f = &tl.frames[0];
    assert!(
        f.counters
            .iter()
            .any(|(n, v)| trace.name(*n) == "rows" && *v == 5),
        "a frame's counter sums: {:?}",
        f.counters
    );
    let parse = tl
        .spans
        .iter()
        .find(|s| trace.name(s.name) == "parse")
        .unwrap();
    assert_eq!(parse.dur, 4000);
    assert_eq!(trace.track_name(parse.track), "parse");
    assert_eq!(tl.gauges.len(), 1);
    assert_eq!(tl.marks.len(), 1);
    let second = &tl.frames[1];
    let causes: Vec<&str> = second.causes.iter().map(|c| trace.name(*c)).collect();
    assert!(causes.contains(&"wake: parser"), "{causes:?}");
    assert!(causes.contains(&"request: caret blink"), "{causes:?}");
    assert!(
        second
            .holders
            .iter()
            .any(|h| trace.name(h.name).starts_with("caret blink")),
        "the request by its name in owed_by"
    );
}

/// The panel's captures answer the panel: the ask reaches the main
/// window's core, and its `capture` event goes into the stream as a note
/// and never to the app — while an app's capture with the same message,
/// asked with nothing of the panel's outstanding, is the app's.
#[test]
fn the_panel_s_captures_answer_the_panel_and_an_app_s_the_app() {
    let mut core = on();
    core.devtools_act("screenshot");
    frame(&mut core);
    let asks = core.take_capture_commands();
    assert_eq!(
        asks,
        [crate::CaptureCommand::Devtools(
            crate::DevtoolsCapture::Screenshot
        )]
    );
    let path = "kui-test.png".to_string();
    let message = Some(core.devtools_capture_started(&path, false));
    core.captured(
        message.clone(),
        crate::event::Captured {
            phase: crate::event::CapturePhase::Saved,
            path: path.clone(),
            width: 10,
            height: 10,
            frames: 1,
            seconds: 0.0,
            error: None,
        },
    );
    let out = core.take_pending_events();
    assert!(out.iter().all(|e| !e.is(EventKind::Capture)), "{out:?}");
    // By the file's name: the stream shows a value escaped, and a Windows
    // path's backslashes come out doubled.
    let name = std::path::Path::new(&path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap()
        .to_string();
    assert!(
        state(&core, |s| s.stream.iter().any(|e| {
            let shown = fmt_value(&e.payload);
            shown.contains("screenshot saved: ") && shown.contains(&name)
        })),
        "the path is in the stream"
    );
    // And under the Perf tab's toolbar: saved, a click on the path copies
    // it, a button opens its folder.
    assert!(state(&core, |s| s
        .perf
        .saved
        .as_ref()
        .is_some_and(|s| !s.pending)));
    core.set_inspect(true);
    core.devtools_act("tab:perf");
    frame(&mut core);
    let texts: Vec<String> = core.nodes().iter().filter_map(|n| n.text.clone()).collect();
    assert!(texts.iter().any(|t| t == "screenshot saved"), "{texts:?}");
    let name = std::path::Path::new(&path)
        .file_name()
        .unwrap()
        .to_string_lossy();
    assert!(texts.iter().any(|t| *t == name), "the file's name");
    assert!(core.key_of("kui-devtools/reveal-saved").is_some());
    let copy = core.key_of("kui-devtools/copy-saved").unwrap();
    let _ = core.take_menu_actions();
    access_click(&mut core, copy);
    assert!(
        core.take_menu_actions().iter().any(
            |a| matches!(a, crate::menu::MenuAction::SetClipboard { text, .. } if *text == path)
        ),
        "the path on the clipboard"
    );
    // Open folder asks the runner: the core touches no system.
    let reveal = core.key_of("kui-devtools/reveal-saved").unwrap();
    access_click(&mut core, reveal);
    assert!(
        core.take_menu_actions()
            .iter()
            .any(|a| matches!(a, crate::menu::MenuAction::ShowInFolder { path: p } if *p == path)),
        "the runner is asked to show it"
    );
    // The app's own, the same message: the app's.
    core.captured(
        message,
        crate::event::Captured {
            phase: crate::event::CapturePhase::Saved,
            path: "a.png".into(),
            width: 1,
            height: 1,
            frames: 1,
            seconds: 0.0,
            error: None,
        },
    );
    let out = core.take_pending_events();
    assert!(out.iter().any(|e| e.is(EventKind::Capture)), "{out:?}");
}

/// A drag across a recording's bars reads a range: it starts on a bar
/// (which takes the press for its click), and letting go is no click —
/// the frame picked before stays picked.
#[test]
fn a_drag_across_the_bars_reads_a_range() {
    let busy = |core: &mut Core| {
        let mut ui = core.frame(VIEWPORT, 1.0);
        view(&mut ui, None);
        ui.request_frame();
        ui.finish();
    };
    let mut core = on();
    core.set_inspect(true);
    core.devtools_act("tab:perf");
    core.devtools_act("perf-record");
    for _ in 0..30 {
        busy(&mut core);
    }
    core.devtools_act("perf-record");
    busy(&mut core);
    busy(&mut core);
    let (ka, kb) = (
        core.key_of("perf-bar:20").unwrap(),
        core.key_of("perf-bar:25").unwrap(),
    );
    let (a, b) = (node(&core, ka).rect, node(&core, kb).rect);
    let y = a.y + a.h / 2.0;
    click_at(&mut core, a.x + 2.0, y);
    busy(&mut core);
    assert_eq!(state(&core, |s| s.perf.selected), Some(20));
    core.handle_input(InputEvent::CursorMoved(Vec2::new(a.x + 2.0, y)));
    core.handle_input(InputEvent::mouse_down(1));
    core.handle_input(InputEvent::CursorMoved(Vec2::new(a.x + 12.0, y)));
    core.handle_input(InputEvent::CursorMoved(Vec2::new(b.x + 2.0, y)));
    core.handle_input(InputEvent::mouse_up());
    busy(&mut core);
    assert_eq!(state(&core, |s| s.perf.range), Some((20, 25)));
    assert_eq!(state(&core, |s| s.perf.selected), Some(20), "no click");
    assert_eq!(state(&core, |s| s.perf.drag), None, "the drag let go");
    // A plain click on a bar goes back to the whole recording, a
    // shift-click makes a range again, and the button clears it too.
    click_at(&mut core, b.x + 2.0, y);
    busy(&mut core);
    assert_eq!(state(&core, |s| s.perf.range), None, "a click deselects");
    assert_eq!(state(&core, |s| s.perf.selected), Some(25));
    core.handle_input(InputEvent::Modifiers(KeyMods::NONE.with_shift()));
    click_at(&mut core, a.x + 2.0, y);
    core.handle_input(InputEvent::Modifiers(KeyMods::NONE));
    busy(&mut core);
    assert_eq!(
        state(&core, |s| s.perf.range),
        Some((20, 25)),
        "shift-click"
    );
    core.devtools_act("perf-range-clear");
    busy(&mut core);
    assert_eq!(state(&core, |s| s.perf.range), None);
}

/// A range dragged to the chart's edge scrolls the bars on under the
/// held pointer, and the range keeps its start and runs on with them.
#[test]
fn a_range_dragged_to_the_edge_scrolls_the_bars() {
    let mut t = 0.0;
    let busy = |core: &mut Core, t: &mut f64| {
        *t += 1.0 / 60.0;
        core.set_time(*t);
        let mut ui = core.frame(VIEWPORT, 1.0);
        view(&mut ui, None);
        ui.request_frame();
        ui.finish();
    };
    let mut core = on();
    core.set_inspect(true);
    core.devtools_act("tab:perf");
    core.devtools_act("perf-record");
    for _ in 0..300 {
        busy(&mut core, &mut t);
    }
    core.devtools_act("perf-record");
    busy(&mut core, &mut t);
    busy(&mut core, &mut t);
    let n = state(&core, |s| s.perf.view.as_ref().unwrap().tl.frames.len());
    let bars = core.key_of("kui-devtools/perf-bars").unwrap();
    let g = core.scroll_geometry(bars).unwrap();
    assert!(g.offset.x > 0.0, "opened on its newest frames: {g:?}");
    // A few bars in from the right: the tab's own overlay bar is on the
    // last one.
    let from = n - 5;
    let last = core.key_of(&format!("perf-bar:{from}")).unwrap();
    let r = node(&core, last).rect;
    let y = r.y + r.h / 2.0;
    core.handle_input(InputEvent::CursorMoved(Vec2::new(r.x + 2.0, y)));
    core.handle_input(InputEvent::mouse_down(1));
    core.handle_input(InputEvent::CursorMoved(Vec2::new(r.x - 20.0, y)));
    core.handle_input(InputEvent::CursorMoved(Vec2::new(g.rect.x + 2.0, y)));
    for _ in 0..30 {
        busy(&mut core, &mut t);
    }
    let moved = core.scroll_geometry(bars).unwrap();
    assert!(
        moved.offset.x < g.offset.x - 50.0,
        "the bars scrolled toward the start: {} → {}",
        g.offset.x,
        moved.offset.x
    );
    core.handle_input(InputEvent::mouse_up());
    busy(&mut core, &mut t);
    let (a, b) = state(&core, |s| s.perf.range).expect("a range");
    assert_eq!(b, from, "the start it was dragged from");
    let first_seen = (g.offset.x / (g.rect.w + g.max_offset.x) * n as f32) as usize;
    assert!(
        a < first_seen,
        "the range ran on past what was in view: {a} vs {first_seen}"
    );
}

/// Clear after a recording starts the live strip again: nothing of the
/// recording in it, a fixed row of slots whose bars keep their width as
/// the ring fills, and no scroller — so no scroll state carried over
/// from the recording's chart, whose offset snapping back flashed its
/// overlay bar for a second (the user's report, 2026-10-25).
#[test]
fn clear_after_a_recording_starts_the_live_strip_again() {
    let busy = |core: &mut Core| {
        let mut ui = core.frame(VIEWPORT, 1.0);
        view(&mut ui, None);
        ui.request_frame();
        ui.finish();
    };
    let mut core = on();
    core.set_inspect(true);
    core.devtools_act("tab:perf");
    core.devtools_act("perf-record");
    for _ in 0..300 {
        busy(&mut core);
    }
    core.devtools_act("perf-record");
    busy(&mut core);
    busy(&mut core);
    assert!(
        core.key_of("kui-devtools/perf-bars").is_some(),
        "the recording's chart"
    );
    core.devtools_act("perf-clear");
    busy(&mut core);
    busy(&mut core);
    let kept = core.perf_trace_read().timeline().frames.len();
    assert!(
        kept <= 2,
        "the recording is not in the live strip: {kept} frames"
    );
    assert!(core.key_of("kui-devtools/perf-bars").is_none());
    let live = core
        .key_of("kui-devtools/perf-live")
        .expect("the live strip");
    assert!(
        core.scroll_geometry(live).is_none(),
        "the live strip never scrolls"
    );
    assert_eq!(
        node(&core, live).kind,
        crate::runtime::inspect::NodeKind::Canvas
    );
    for _ in 0..10 {
        busy(&mut core);
    }
    assert_eq!(
        node(&core, live).children,
        0,
        "the strip stays one leaf as it fills"
    );
}

/// The strip's "⋮" opens a menu with the placements — a choice moves the
/// panel and closes it, a press outside closes it — and the tabs stay on
/// one line: past the strip's width they scroll sideways and the menu
/// lists them all, a row going to its tab.
#[test]
fn the_menu_holds_the_placements_and_an_overflowing_strip_scrolls() {
    let busy = |core: &mut Core| {
        let mut ui = core.frame(VIEWPORT, 1.0);
        view(&mut ui, None);
        for i in 0..12 {
            ui.devtools_tab(
                &format!("ext{i}"),
                &format!("Extension tab {i}"),
                "ext/tab",
                &crate::value::Value::Null,
            );
        }
        ui.finish();
    };
    let mut core = on();
    core.set_inspect(true);
    busy(&mut core);
    busy(&mut core);
    assert!(
        core.key_of("kui-devtools/dock:left").is_none(),
        "in the menu"
    );
    let strip = core.key_of("kui-devtools/tabs").unwrap();
    let g = core.scroll_geometry(strip).expect("the strip scrolls");
    assert!(g.max_offset.x > 0.0, "twelve more tabs overflow it: {g:?}");
    assert!(g.rect.h <= 31.0, "on one line: {g:?}");
    // The menu: the placements, the close, and every tab.
    let more = core.key_of("kui-devtools/more").unwrap();
    access_click(&mut core, more);
    busy(&mut core);
    assert!(core.key_of("kui-devtools/more-menu").is_some());
    assert!(core.key_of("kui-devtools/more-tab:custom:ext11").is_some());
    let left = core.key_of("kui-devtools/dock:left").unwrap();
    access_click(&mut core, left);
    busy(&mut core);
    assert_eq!(state(&core, |s| s.dock), Dock::Left);
    assert!(
        core.key_of("kui-devtools/more-menu").is_none(),
        "a choice closes it"
    );
    // A tab from the menu, and a press outside closing it.
    let more = core.key_of("kui-devtools/more").unwrap();
    access_click(&mut core, more);
    busy(&mut core);
    let row = core.key_of("kui-devtools/more-tab:custom:ext11").unwrap();
    access_click(&mut core, row);
    busy(&mut core);
    assert_eq!(state(&core, |s| s.shown()), Shown::Custom(11));
    let more = core.key_of("kui-devtools/more").unwrap();
    access_click(&mut core, more);
    busy(&mut core);
    click_at(&mut core, 600.0, 500.0);
    busy(&mut core);
    assert!(!state(&core, |s| s.more_open), "a press outside closes it");
}

/// *open in kui-perf* saves the recording the tab shows and asks the runner
/// to open it in the inspector, as *open folder* asks for the folder: the
/// core starts no process (backlog F253).
#[test]
fn open_in_kui_perf_saves_the_trace_and_asks_the_runner() {
    let busy = |core: &mut Core| {
        let mut ui = core.frame(VIEWPORT, 1.0);
        view(&mut ui, None);
        ui.request_frame();
        ui.finish();
    };
    let mut core = on();
    core.set_inspect(true);
    core.devtools_act("tab:perf");
    core.devtools_act("perf-record");
    for _ in 0..5 {
        busy(&mut core);
    }
    core.devtools_act("perf-record");
    busy(&mut core);
    let button = core
        .key_of("kui-devtools/perf-inspect")
        .expect("the button");
    let _ = core.take_menu_actions();
    access_click(&mut core, button);
    busy(&mut core);
    assert!(core.take_menu_actions().is_empty());
    let asks = core.take_capture_commands();
    let [
        crate::CaptureCommand::Devtools(crate::DevtoolsCapture::Trace {
            bytes,
            inspect: true,
        }),
    ] = &asks[..]
    else {
        panic!("expected trace export, got {asks:?}");
    };
    assert!(
        kui_trace::Trace::from_bytes(bytes)
            .unwrap()
            .timeline()
            .frames
            .len()
            >= 5
    );
    core.devtools_trace_exported("test.kuitrace".into(), true, Err("write failed".into()));
    assert!(core.take_menu_actions().is_empty());
    core.devtools_trace_exported("test.kuitrace".into(), true, Ok(()));
    assert_eq!(
        core.take_menu_actions(),
        [crate::menu::MenuAction::OpenRecording {
            path: "test.kuitrace".into()
        }]
    );
}
