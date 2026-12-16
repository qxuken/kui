use kui_core::{BarMenu, Color, Core, Enter, MenuBar, MenuItem, NodeSpec, Size, Value};

#[path = "support/allocations.rs"]
mod allocations;
use allocations::requests;

#[test]
fn optional_groups_reuse_storage_without_accessibility_or_stale_state() {
    let mut core = Core::new();
    let empty = NodeSpec::row();
    for pass in 0..4 {
        let mut ui = core.frame(Size { w: 640., h: 480. }, 1.);
        for i in 0..24 {
            let mut spec = NodeSpec::row();
            let before = requests();
            assert_eq!(spec.events_mut(), empty.events());
            assert_eq!(spec.interact_mut(), empty.interact());
            assert_eq!(spec.anim_mut(), empty.anim());
            if pass >= 2 {
                assert_eq!(requests() - before, 0);
            }
            ui.leaf(
                spec.on_click(Value::Int(i))
                    .hover_bg(Color::WHITE)
                    .enter(Enter::from(0., 8.)),
            );
        }
        ui.finish();
    }
}

#[test]
fn warm_bar_text_reuses_capacity_through_changes_and_submenus() {
    let mut core = Core::new();
    for pass in 0..8 {
        let name = if pass % 2 == 0 { "Edit" } else { "File" };
        let before = requests();
        let item = MenuItem::new(name).accel("mod+s");
        let mut cost = requests() - before;
        let items = vec![item];
        let before = requests();
        let sub = MenuItem::submenu("More", items);
        cost += requests() - before;
        let items = vec![sub];
        let before = requests();
        let menu = BarMenu::new("Menu", items);
        cost += requests() - before;
        if pass >= 4 {
            assert_eq!(cost, 0);
        }
        let bar = MenuBar::new(vec![menu]);
        core.declare_menu_bar(bar.clone());
        let revision = core.menu_bar_revision();
        core.declare_menu_bar(bar);
        assert_eq!(core.menu_bar_revision(), revision);
        let item = &core.menu_bar().unwrap().menus[0].items[0].submenu[0];
        assert_eq!(item.label, name);
        assert_eq!(item.accel, Some(String::from("Ctrl+S")));
    }
}

#[test]
fn warm_table_rules_do_not_allocate_per_row() {
    let mut core = Core::new();
    for pass in 0..6 {
        let mut ui = core.frame(Size { w: 640., h: 480. }, 1.);
        ui.with(
            NodeSpec::table().width(300.).gap(4.).rules(Color::WHITE),
            |ui| {
                for _ in 0..20 {
                    ui.with(NodeSpec::row().gap(2.), |ui| {
                        for _ in 0..5 {
                            ui.leaf(NodeSpec::row().size(25., 10.));
                        }
                    });
                }
            },
        );
        let before = requests();
        ui.finish();
        let cost = requests() - before;
        assert_eq!(
            core.output()
                .0
                .quads
                .iter()
                .filter(|q| q.color == Color::WHITE)
                .count(),
            23
        );
        if pass >= 3 {
            assert_eq!(cost, 0);
        }
    }
}

#[test]
fn painting_keeps_the_paragraph_layout_even_when_the_lines_are_narrower() {
    let mut core = Core::new();
    let paragraph = "The words on these lines leave a little space before the next line starts.";
    for widths in [&[120.][..], &[120., 80.], &[120., 80.]] {
        let mut ui = core.frame(Size::new(640., 480.), 1.);
        for &width in widths {
            ui.with(NodeSpec::column().width(width), |ui| {
                ui.text(paragraph, kui_core::TextStyle::new(14.));
            });
        }
        ui.finish();
        assert_eq!(core.text_cache_len(), widths.len());
    }
}
