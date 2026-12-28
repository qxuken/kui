//! A host draws a moving control panel into a texture and mirrors its
//! interactive areas on the HUD. Run without a window or an OS adapter:
//! cargo run -p kui-access --no-default-features --example island

use accesskit_consumer::{NodeRef, Tree, TreeChangeHandler};
use kui_access::{Feed, accesskit as ak, request_of};
use kui_core::{
    Color, Core, EditKey, EventKind, FloatConfig, InputEvent, Key, Mods, NodeSpec, Rect, Role,
    Size, TextStyle, UiEvent, Vec2, WindowCommand, WindowConfig, WindowKind,
};

const PANEL: Size = Size { w: 240., h: 48. };
const WINDOW: Size = Size { w: 400., h: 240. };
const AUTO: &str = "panel.auto";
const DOCK: &str = "panel.dock";

fn surface() -> WindowConfig {
    WindowConfig {
        kind: WindowKind::Surface,
        size: PANEL,
        ..Default::default()
    }
}

#[derive(Default)]
struct Model {
    map_open: bool,
    automatic: bool,
    docks: usize,
}

impl Model {
    // All three paths (keyboard, pointer and assistive technology) use
    // the same commands. There is no second dispatch into the island.
    fn update(&mut self, events: Vec<UiEvent>) {
        for event in events.into_iter().filter(|e| e.event == EventKind::Click) {
            match event.payload.get_str("tag") {
                Some("map") => self.map_open = !self.map_open,
                Some(AUTO) => self.automatic = !self.automatic,
                Some(DOCK) => self.docks += 1,
                _ => {}
            }
        }
    }
}

// The surface owns the artwork. It has no independent tab stops. The
// texture scale here (3) is unrelated to the main window's scale (2).
fn paint(island: &mut Core, model: &Model) -> [Rect; 2] {
    let mut ui = island.frame(PANEL, 3.);
    ui.configure_root(NodeSpec::row().fill());
    let tile = || {
        NodeSpec::row()
            .size(120., 48.)
            .track_layout()
            .pad(8.)
            .bg(Color::hex(0x153c63ff))
    };
    let style = || TextStyle::new(12.).color(Color::WHITE);
    let auto = ui.text_in_keyed(
        AUTO,
        tile(),
        if model.automatic {
            "Auto dock on"
        } else {
            "Auto dock off"
        },
        style(),
    );
    let dock = ui.text_in_keyed(DOCK, tile(), &format!("Dock ({})", model.docks), style());
    ui.finish();
    // Render island.output() into the texture here. Read the actual
    // layout, so changes to the artwork also reposition the hit targets.
    [auto, dock].map(|key| island.layout_of(key).unwrap())
}

// This host draws an axis-aligned billboard. The destination and clip
// are in window logical pixels, just like the HUD. Apply the very same
// transform and scissor as the renderer, before publishing or hit testing.
fn visible(local: Rect, destination: Rect, clip: Rect) -> Option<Rect> {
    let sx = destination.w / PANEL.w;
    let sy = destination.h / PANEL.h;
    let rect = Rect::new(
        destination.x + local.x * sx,
        destination.y + local.y * sy,
        local.w * sx,
        local.h * sy,
    )
    .intersect(&clip)
    .intersect(&Rect::new(0., 0., WINDOW.w, WINDOW.h));
    (rect.w > 0. && rect.h > 0.).then_some(rect)
}

fn hud(main: &mut Core, model: &Model, tiles: [Rect; 2], destination: Rect, clip: Rect) {
    let mut ui = main.frame(WINDOW, 2.);
    ui.configure_root(NodeSpec::column().fill());
    ui.window("panel", surface());
    let map = ui.text_in_keyed(
        "map",
        NodeSpec::row().size(80., 32.).on_click("map"),
        if model.map_open { "Close map" } else { "Map" },
        TextStyle::new(14.),
    );
    for (name, local, spec) in [
        (
            AUTO,
            tiles[0],
            NodeSpec::row()
                .role(Role::Checkbox)
                .label("Auto dock")
                .checked(model.automatic),
        ),
        (
            DOCK,
            tiles[1],
            NodeSpec::row().role(Role::Button).label("Dock now"),
        ),
    ] {
        if let Some(rect) = visible(local, destination, clip) {
            // Transparent except for the focus ring, drawn over the texture.
            // The key names the action, never its changing screen position.
            ui.leaf_keyed(
                name,
                spec.float(FloatConfig::viewport().offset(rect.x, rect.y))
                    .size(rect.w, rect.h)
                    .focus_ring(Color::hex(0xffc740ff))
                    .on_click(name),
            );
        } else if ui.focused() == Some(ui.child_key(name)) {
            ui.focus(map);
        }
    }
    ui.finish();
    // Render main.output() last and publish only main to HostBridge.
}

// Below, a headless AccessKit consumer stands in for the host's native
// adapter. Keep the same tree across frames to exercise incremental updates.
struct Changes;
impl TreeChangeHandler for Changes {
    fn node_added(&mut self, _: &NodeRef) {}
    fn node_updated(&mut self, _: &NodeRef, _: &NodeRef) {}
    fn focus_moved(&mut self, _: Option<&NodeRef>, _: Option<&NodeRef>) {}
    fn node_removed(&mut self, _: &NodeRef) {}
}

fn publish(feed: &mut Feed, main: &mut Core) -> ak::TreeUpdate {
    let mut update = None;
    let scale = main.scale();
    feed.publish_snapshot(main.access_snapshot(), scale, &[], |u| update = Some(u));
    update.expect("a change to the HUD")
}

fn action(id: ak::NodeId, action: ak::Action) -> InputEvent {
    InputEvent::Access(
        request_of(ak::ActionRequest {
            action,
            target_tree: ak::TreeId::ROOT,
            target_node: id,
            data: None,
        })
        .unwrap(),
    )
}

fn main() {
    let mut main = Core::new();
    let mut ui = main.frame(WINDOW, 2.);
    ui.window("panel", surface());
    ui.finish();
    let id = main
        .take_window_commands()
        .into_iter()
        .find_map(|cmd| match cmd {
            WindowCommand::Open { id, config, .. } if config.kind == WindowKind::Surface => {
                Some(id)
            }
            _ => None,
        })
        .unwrap();
    let mut island = Core::new_in(main.session());
    island.env.window.id = id;
    let mut model = Model::default();
    let mut feed = Feed::new();
    feed.activate();

    let first = Rect::new(40., 60., 240., 48.);
    let clip = Rect::new(0., 0., 360., 240.);
    hud(&mut main, &model, paint(&mut island, &model), first, clip);
    let mut tree = Tree::new(publish(&mut feed, &mut main), true);
    let auto = ak::NodeId(main.key_of(AUTO).unwrap().0);
    let dock = ak::NodeId(main.key_of(DOCK).unwrap().0);
    let node = |id| {
        tree.state()
            .node_by_tree_local_id(id, ak::TreeId::ROOT)
            .unwrap()
    };
    assert_eq!(node(auto).label().as_deref(), Some("Auto dock"));
    assert_eq!(node(auto).role(), ak::Role::CheckBox);
    assert_eq!(node(auto).toggled(), Some(ak::Toggled::False));
    assert_eq!(node(dock).label().as_deref(), Some("Dock now"));
    assert_eq!(node(dock).role(), ak::Role::Button);
    assert_eq!(
        node(auto).bounding_box(),
        Some(ak::Rect::new(80., 120., 320., 216.))
    );
    println!("Auto dock at {:?}", node(auto).bounding_box().unwrap());

    main.handle_input(InputEvent::Key(EditKey::Tab, Mods::default())); // Map
    main.handle_input(InputEvent::Key(EditKey::Tab, Mods::default())); // Auto dock
    assert_eq!(main.focus(), Some(Key(auto.0)));
    model.update(main.handle_input(InputEvent::Key(EditKey::Enter, Mods::default())));
    assert!(model.automatic);

    hud(&mut main, &model, paint(&mut island, &model), first, clip);
    tree.update_and_process_changes(publish(&mut feed, &mut main), &mut Changes);
    assert_eq!(
        tree.state().focus().unwrap().toggled(),
        Some(ak::Toggled::True)
    );
    assert!(
        island
            .access_tree()
            .nodes
            .iter()
            .any(|n| n.name.as_deref() == Some("Auto dock on"))
    );
    assert!(main.focus_visible());

    // Now only geometry changes. The panel moves and shrinks, and the
    // host scissor cuts the second button.
    let moved = Rect::new(220., 120., 160., 32.);
    hud(&mut main, &model, paint(&mut island, &model), moved, clip);
    tree.update_and_process_changes(publish(&mut feed, &mut main), &mut Changes);
    let focused = tree.state().focus().unwrap();
    assert_eq!(focused.label().as_deref(), Some("Auto dock"));
    assert_eq!(focused.toggled(), Some(ak::Toggled::True));
    assert_eq!(
        focused.bounding_box(),
        Some(ak::Rect::new(440., 240., 600., 304.))
    );
    let button = tree
        .state()
        .node_by_tree_local_id(dock, ak::TreeId::ROOT)
        .unwrap();
    assert_eq!(
        button.bounding_box(),
        Some(ak::Rect::new(600., 240., 720., 304.))
    );
    println!(
        "Auto dock on, focused at {:?}",
        focused.bounding_box().unwrap()
    );

    main.handle_input(action(dock, ak::Action::Focus));
    assert_eq!(main.focus(), Some(Key(dock.0)));
    model.update(main.handle_input(action(dock, ak::Action::Click)));
    assert_eq!(model.docks, 1);
    let click_at = |core: &mut Core, x, y| {
        core.handle_input(InputEvent::CursorMoved(Vec2::new(x, y)));
        core.handle_input(InputEvent::mouse_down(1));
        core.handle_input(InputEvent::mouse_up())
    };
    model.update(click_at(&mut main, 370., 132.)); // clipped away
    assert_eq!(model.docks, 1);
    model.update(click_at(&mut main, 330., 132.));
    assert_eq!(model.docks, 2);

    // Move both controls out of view. Restore focus to a real HUD control.
    let hidden = Rect::new(410., 120., 160., 32.);
    hud(&mut main, &model, paint(&mut island, &model), hidden, clip);
    tree.update_and_process_changes(publish(&mut feed, &mut main), &mut Changes);
    for id in [auto, dock] {
        assert!(
            tree.state()
                .node_by_tree_local_id(id, ak::TreeId::ROOT)
                .is_none()
        );
    }
    assert_eq!(
        tree.state().focus().unwrap().label().as_deref(),
        Some("Map")
    );
    // Even a late action for the old target cannot activate a hidden tile.
    model.update(main.handle_input(action(dock, ak::Action::Click)));
    assert_eq!(model.docks, 2);
    assert_eq!(island.focus(), None);
    println!("Panel hidden. Focus returned to Map.");
}

#[test]
fn the_moving_panel_has_one_focus_ring_and_visible_targets() {
    main();
}

#[test]
fn the_window_also_clips_a_surface_on_its_way_offscreen() {
    let tile = Rect::new(0., 0., 120., 48.);
    let clip = Rect::new(-100., -100., 600., 600.);
    let panel = Rect::new(-60., -8., 240., 48.);
    assert_eq!(
        visible(tile, panel, clip),
        Some(Rect::new(0., 0., 60., 40.))
    );
    assert_eq!(visible(tile, Rect::new(-120., 0., 240., 48.), clip), None);
}
