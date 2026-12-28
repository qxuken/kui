//! The part of F274 that kui controls. scripts/ax-scroll-probe.m checks
//! what the macOS adapter does with this same six-row fixture.

use kui_access::{
    accesskit::{Action, ActionRequest, NodeId, Role, TreeId, TreeUpdate},
    request_of, tree_update,
};
use kui_core::{Core, InputEvent, Key, NodeSpec, Size};

fn draw(core: &mut Core) -> (Key, TreeUpdate) {
    let mut ui = core.frame(Size::new(320., 200.), 1.);
    let key = ui.open_keyed(
        "results",
        NodeSpec::column()
            .size(240., 72.)
            .scroll_y()
            .label("Results"),
    );
    for i in 1..=6 {
        ui.leaf(
            NodeSpec::row()
                .size(200., 32.)
                .role(kui_core::Role::Button)
                .label(format!("Result {i}"))
                .on_click("open"),
        );
    }
    ui.close();
    ui.finish();
    (key, tree_update(core.access_tree(), 1., &[]))
}

fn request(target_node: NodeId, action: Action) -> InputEvent {
    InputEvent::Access(
        request_of(ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node,
            data: None,
        })
        .unwrap(),
    )
}

#[test]
fn scroll_view_keeps_its_actions_and_offscreen_buttons() {
    let mut core = Core::new();
    let (key, update) = draw(&mut core);
    let id = NodeId(key.0);
    let node = |id| &update.nodes.iter().find(|(k, _)| *k == id).unwrap().1;
    let scroll = node(id);
    assert_eq!(scroll.role(), Role::ScrollView);
    assert_eq!(scroll.label(), Some("Results"));
    assert_eq!(scroll.scroll_y(), Some(0.));
    assert_eq!(scroll.scroll_y_max(), Some(120.));
    assert!(scroll.supports_action(Action::ScrollDown));
    assert!(scroll.supports_action(Action::ScrollUp));
    assert!(!scroll.supports_action(Action::ScrollRight));
    let children = scroll.children();
    assert_eq!(children.len(), 6);
    for (i, &child) in children.iter().enumerate() {
        let item = node(child);
        assert_eq!(item.role(), Role::Button);
        assert_eq!(item.label().unwrap(), format!("Result {}", i + 1));
        assert!(item.supports_action(Action::Click));
        assert!(item.supports_action(Action::ScrollIntoView));
    }

    core.handle_input(request(id, Action::ScrollDown));
    assert!(core.scroll_offset(key).y > 0.);
    core.handle_input(request(id, Action::ScrollUp));
    assert_eq!(core.scroll_offset(key).y, 0.);
    let last = children[5];
    core.handle_input(request(last, Action::ScrollIntoView));
    let (_, after) = draw(&mut core);
    let scroll = &after.nodes.iter().find(|(k, _)| *k == id).unwrap().1;
    assert_eq!(scroll.scroll_y(), Some(120.));
    assert_eq!(scroll.children(), children);
    let click = core.handle_input(request(last, Action::Click));
    assert!(
        click
            .iter()
            .any(|e| e.key.0 == last.0 && e.payload.get_str("tag") == Some("open"))
    );
}
