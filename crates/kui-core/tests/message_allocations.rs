//! Derived payload construction at declaration time, before hit emission.
#![cfg(feature = "derive")]

use kui_core::{BarMenu, Core, MenuBar, MenuItem, Message, NodeSpec, Value};

#[path = "support/allocations.rs"]
mod allocations;
use allocations::requests;

#[derive(Debug, PartialEq, Message)]
#[message(crate = "kui_core")]
enum Action {
    Save,
    Select { index: u64 },
    Move { row: u64 },
    Rename { text: String },
}

#[test]
fn warm_handlers_cost_no_more_requests_than_integers() {
    let build = |typed, i| {
        let start = requests();
        let node = if typed {
            NodeSpec::row()
                .on_click(Action::Save)
                .on_drag(Action::Select { index: i })
        } else {
            NodeSpec::row()
                .on_click(Value::Int(1))
                .on_drag(Value::Int(i as i64))
        };
        let count = requests() - start;
        std::hint::black_box(node);
        count
    };
    build(true, 0);
    for i in 1..8 {
        assert_eq!(build(true, i), build(false, i));
    }
}

#[test]
fn reused_maps_overwrite_the_variant_keys_and_data() {
    let node = NodeSpec::row().on_click(Action::Rename {
        text: "keep".into(),
    });
    let kept = node.events().on_click().unwrap().clone();
    drop(node);
    let new = NodeSpec::row().on_click(Action::Move { row: 17 });
    let value = new.events().on_click().unwrap();
    assert_eq!(
        value,
        &Value::map([("kind", Value::str("move")), ("row", Value::Int(17))])
    );
    assert_eq!(Action::try_from(value), Ok(Action::Move { row: 17 }));
    assert_eq!(
        Action::try_from(&kept),
        Ok(Action::Rename {
            text: "keep".into()
        })
    );
}

#[test]
fn unchanged_and_replaced_bars_release_only_discarded_ids() {
    let mut core = Core::new();
    for (i, index) in [1, 1, 2, 2].into_iter().enumerate() {
        let start = requests();
        let id = Value::from(Action::Select { index });
        let on_menu = Value::from(Action::Save);
        let count = requests() - start;
        let sub = MenuItem::submenu("More", vec![MenuItem::new("Pick").id(id)]);
        core.declare_menu_bar(MenuBar::new(vec![BarMenu::new("File", vec![sub])]).on_menu(on_menu));
        if i >= 2 {
            assert_eq!(count, 0);
        }
        let bar = core.menu_bar().unwrap();
        let active = bar.menus[0].items[0].submenu[0].id.as_ref().unwrap();
        assert_eq!(Action::try_from(active), Ok(Action::Select { index }));
        assert_eq!(core.menu_bar_revision(), index);
    }
}
