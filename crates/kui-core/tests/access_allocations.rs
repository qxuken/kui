//! Measure declaration construction separately from building an access tree.
use kui_core::{Core, NodeSpec, Role, Size, spec::AccessSpec};

#[path = "support/allocations.rs"]
mod allocations;
use allocations::requests;

const VIEW: Size = Size { w: 640., h: 480. };

#[test]
fn warm_access_declarations_reuse_boxes_and_text() {
    let mut core = Core::new();
    for pass in 0..4 {
        let mut ui = core.frame(VIEW, 1.);
        let mut costs = [0; 3];
        for i in 0..32 {
            let name = format!("Cell {}", if pass % 2 == 0 { i } else { 31 - i });
            let before = requests();
            let spec = NodeSpec::row().role(Role::Slider);
            let role = requests();
            let spec = spec.label(name);
            let label = requests();
            let spec = spec.description("Zoom").value_text("25%");
            let text = requests();
            costs[0] += role - before;
            costs[1] += label - role;
            costs[2] += text - label;
            ui.leaf(spec);
        }
        ui.finish();
        if pass >= 2 {
            assert_eq!(costs, [0; 3]);
        }
    }
}

#[test]
fn replacing_a_control_resets_every_access_property() {
    let mut core = Core::new();
    let mut ui = core.frame(VIEW, 1.);
    ui.leaf(
        NodeSpec::row()
            .size(28., 28.)
            .role(Role::Slider)
            .label("Volume")
            .tooltip("Adjust")
            .value_text("quiet")
            .checked(true)
            .selected(true)
            .caret(5),
    );
    ui.finish();
    let previous = core.access_tree().clone();
    let mut ui = core.frame(VIEW, 1.);
    let mut next = NodeSpec::row().size(28., 28.);
    assert_eq!(next.access_mut(), &AccessSpec::EMPTY);
    ui.leaf(next.role(Role::Button).label("音量").description("Open"));
    ui.finish();
    let current = core.access_tree();
    let button = current
        .nodes
        .iter()
        .find(|n| n.role == Role::Button)
        .unwrap();
    assert_eq!(button.name.as_deref(), Some("音量"));
    assert_eq!(button.description.as_deref(), Some("Open"));
    assert!(button.value.is_none());
    let slider = previous
        .nodes
        .iter()
        .find(|n| n.role == Role::Slider)
        .unwrap();
    assert_eq!(slider.name.as_deref(), Some("Volume"));
    assert_eq!(slider.value.as_deref(), Some("quiet"));
}

#[test]
fn unused_names_expire_and_large_editor_data_is_never_cached() {
    use std::sync::Arc;
    let mut core = Core::new();
    let mut ui = core.frame(VIEW, 1.);
    let name: Arc<str> = "Short name".into();
    let description: Arc<str> = "long text ".repeat(100).into();
    let lines: Arc<[Arc<str>]> = vec![Arc::from("private line")].into();
    let short = Arc::downgrade(&name);
    let long = Arc::downgrade(&description);
    let editor = Arc::downgrade(&lines);
    let mut spec = NodeSpec::row().label(name).description(description);
    spec.access_mut().virtual_lines = Some(lines);
    ui.leaf(spec);
    ui.finish();

    let ui = core.frame(VIEW, 1.);
    assert!(long.upgrade().is_none());
    assert!(editor.upgrade().is_none());
    ui.finish();
    assert!(short.upgrade().is_none());
}

#[test]
fn interleaved_builds_and_changed_labels_match_a_fresh_tree() {
    fn build(core: &mut Core, labels: &[&str], nested: Option<&mut Core>) -> u64 {
        let mut ui = core.frame(VIEW, 1.);
        for label in labels {
            ui.leaf(
                NodeSpec::row()
                    .size(16., 16.)
                    .role(Role::Button)
                    .label(*label)
                    .description(format!("Open {label}")),
            );
        }
        if let Some(other) = nested {
            build(other, &["other"], None);
        }
        ui.finish();
        core.access_tree().hash
    }

    let mut core = Core::new();
    let mut other = Core::new();
    for labels in [
        &["File", "Edit", "File"][..],
        &["Edit", "File"],
        &["Fîle", "File", ""],
    ] {
        assert_eq!(
            build(&mut core, labels, Some(&mut other)),
            build(&mut Core::new(), labels, None)
        );
    }
}

#[test]
fn same_length_names_stay_exact_when_storage_overflows() {
    let mut core = Core::new();
    for pass in 0..3 {
        let mut ui = core.frame(VIEW, 1.);
        for i in 0..300 {
            let name = format!("Row {:03}", (i + pass * 7) % 300);
            let spec = NodeSpec::row().label(name.as_str()).description("Details");
            assert_eq!(spec.access().label.as_deref(), Some(name.as_str()));
            assert_eq!(spec.access().description.as_deref(), Some("Details"));
            ui.leaf(spec);
        }
        ui.finish();
    }
}
