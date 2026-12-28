//! Several plugin namespaces over one Lua interpreter, sharing their
//! script's table but retaining separate instances and event origins.

use kui_core::testing::click_at;
use kui_core::{Contribution, Core, Extension, Extensions, NodeSpec, OriginId, Size, Value};
use kui_lua::LuaExtension;

const SCRIPT: &str = r#"
    state = { draws = {}, heard = {} }
    local function button(env, props, inst)
        local name = inst.namespace .. "/" .. inst.name
        table.insert(state.draws, name)
        return row { key = "button", role = "button", width = 64, height = 24,
            label = name, on_click = { kind = "press" } }
    end
    components = { save = button, open = button }
    contributes = { ["bar"] = "save" }
    function on_event(ev, at)
        if ev.kind ~= "press" then return end
        table.insert(state.heard, ev.from .. ":" .. at.from .. ":" .. at.component)
        return emit("on_run", { count = #state.heard })
    end
"#;

#[test]
fn a_registered_script_and_its_share_route_both_namespaces_through_one_table() {
    let source = LuaExtension::from_source("plugin", SCRIPT).unwrap();
    let lua = source.lua().clone();
    let mut exts = Extensions::new();
    // The boxed trait implementation must forward sharing for hosts that
    // load an extension before learning its type.
    let source: Box<dyn Extension> = Box::new(source);
    exts.push_as("plugins/one", Box::new(source)).unwrap();
    let mut core = Core::new();
    let mut ui = core.frame_with(Size::new(400., 100.), 1., &mut exts);
    ui.configure_root(NodeSpec::row().fill());
    let origin = ui
        .share_extension(
            "plugins/one",
            "plugins/two",
            vec!["open".into()],
            vec![Contribution::new("bar", "open")],
        )
        .unwrap();
    assert_eq!(origin, OriginId(2));
    assert_eq!(ui.slot_contributors("bar"), 2);
    assert_eq!(
        ui.slot("bar", &Value::map([("on_run", Value::str("run"))])),
        2
    );
    ui.finish();
    assert!(core.take_warnings().is_empty());
    let state: mlua::Table = lua.globals().get("state").unwrap();
    let draws: Vec<String> = state.get("draws").unwrap();
    assert_eq!(draws, ["plugins/one/save", "plugins/two/open"]);
    assert_eq!(exts.by_origin(origin).unwrap().components(), ["open"]);
    for (i, name) in draws.iter().enumerate() {
        let node = core
            .access_tree()
            .nodes
            .iter()
            .find(|n| n.name.as_ref() == Some(name))
            .unwrap();
        assert_eq!(node.origin, OriginId(i as u16 + 1));
        let rect = node.rect;
        let mut host = vec![];
        exts.route(click_at(&mut core, rect.x + 4., rect.y + 4.), |e| {
            host.push(e)
        });
        assert_eq!(host.len(), 1, "{host:?}");
        assert_eq!(
            host[0].from.as_deref(),
            name.rsplit_once('/').map(|(ns, _)| ns)
        );
        assert_eq!(
            host[0].data().unwrap().get("count"),
            Some(&Value::Int(i as i64 + 1))
        );
    }
    let heard: Vec<String> = state.get("heard").unwrap();
    assert_eq!(
        heard,
        [
            "plugins/one:plugins/one:plugins/one/save",
            "plugins/two:plugins/two:plugins/two/open",
        ]
    );
}

#[test]
fn explicit_shares_keep_independent_lists_and_reentry_remains_a_spare() {
    let source = LuaExtension::from_source("plugin", SCRIPT).unwrap();
    let mut guest = source.share(vec!["open".into()], vec![Contribution::new("bar", "open")]);
    assert_eq!(source.contributions(), [Contribution::new("bar", "save")]);
    assert_eq!(guest.contributions(), [Contribution::new("bar", "open")]);
    let spare = guest.reentry().unwrap();
    assert_eq!(spare.components(), ["open"]);
    assert!(spare.contributions().is_empty());
    let mut exts = Extensions::new();
    exts.push_as("files", Box::new(guest)).unwrap();
    assert!(
        exts.share_extension("missing", "extra", vec![], vec![])
            .is_err()
    );
    assert!(
        exts.share_extension("files", "files", vec![], vec![])
            .is_err()
    );
    assert!(
        exts.share_extension(
            "files",
            "bad",
            vec!["open".into()],
            vec![Contribution::new("bar", "save")]
        )
        .is_err()
    );
    assert_eq!(exts.len(), 1);
    assert_eq!(exts.slot_contributors("bar"), 1);
}

#[test]
fn a_rejected_share_leaves_the_single_scripts_direct_events_unchanged() {
    let source = LuaExtension::from_source("plugin", SCRIPT).unwrap();
    let lua = source.lua().clone();
    lua.load(
        r#"
        function on_event(ev, at)
            if ev.kind == "press" then
                direct = ev.from == nil and at.from == nil and at.component == "files/save"
            end
        end
    "#,
    )
    .exec()
    .unwrap();
    let mut exts = Extensions::new();
    exts.push_as("files", Box::new(source)).unwrap();
    for (namespace, components, rows) in [
        ("files", vec!["save"], vec![]),
        ("new", vec!["save"], vec![Contribution::new("bar", "open")]),
        ("new", vec!["missing"], vec![]),
        ("new", vec!["save", "save"], vec![]),
        ("new", vec!["files/save"], vec![]),
        ("new", vec![""], vec![]),
    ] {
        let names = components.into_iter().map(str::to_owned).collect();
        assert!(
            exts.share_extension("files", namespace, names, rows)
                .is_err()
        );
    }
    assert_eq!(exts.len(), 1);
    let mut core = Core::new();
    let mut ui = core.frame_with(Size::new(200., 100.), 1., &mut exts);
    assert_eq!(ui.slot("bar", &Value::Null), 1);
    ui.finish();
    exts.route(click_at(&mut core, 5., 5.), |_| {});
    assert!(lua.globals().get::<bool>("direct").unwrap());
}

#[test]
fn an_emit_to_a_shared_parent_keeps_the_childs_namespace() {
    let source = LuaExtension::from_source(
        "plugins",
        r#"
        components = {
            ["*"] = function(env, props, inst)
                if inst.name == "frame" then
                    return row { slot("actions", { on_run = { kind = "child" } }) }
                end
                return row { width = 64, height = 24, on_click = { kind = "press" } }
            end,
        }
        function on_event(ev, at)
            if ev.kind == "press" then return emit("on_run", {}) end
            if ev.kind == "child" then heard = at.from .. ":" .. at.component end
        end
    "#,
    )
    .unwrap();
    let lua = source.lua().clone();
    let mut exts = Extensions::new();
    exts.push_as("parent", Box::new(source)).unwrap();
    exts.share_extension(
        "parent",
        "child",
        vec!["button".into()],
        vec![Contribution::new("actions", "button")],
    )
    .unwrap();
    let mut core = Core::new();
    let mut ui = core.frame_with(Size::new(200., 100.), 1., &mut exts);
    ui.component("parent/frame", &Value::Null);
    ui.finish();
    exts.route(click_at(&mut core, 5., 5.), |_| {});
    assert_eq!(
        lua.globals().get::<String>("heard").unwrap(),
        "child:parent/frame"
    );
}

#[test]
fn a_shared_handle_retires_instance_names_per_window() {
    use kui_core::{EventKind, Key, UiEvent, WindowId};

    let source = LuaExtension::from_source("plugins", SCRIPT).unwrap();
    let guest = source.share(vec!["open".into()], vec![Contribution::new("bar", "open")]);
    let lua = source.lua();
    lua.load("function on_event(ev, at) last = at.component end")
        .exec()
        .unwrap();
    let mut exts = Extensions::new();
    exts.push_as("tools", Box::new(guest)).unwrap();
    let mut a = Core::new();
    let mut b = Core::new();
    b.env.window.id = WindowId(1);
    let draw = |core: &mut Core, exts: &mut Extensions| {
        let mut ui = core.frame_with(Size::new(200., 100.), 1., exts);
        ui.slot("bar", &Value::Null);
        ui.finish();
    };
    draw(&mut a, &mut exts);
    draw(&mut b, &mut exts);
    // Ask the handler what name it still holds for an old event key.
    let key = Key::ROOT.str("bar").str("tools").str("open");
    let retained = |exts: &mut Extensions, window| {
        let mut ev = UiEvent::declared(EventKind::Click, OriginId(1), key, None, Value::Null);
        ev.window = window;
        ev.instance = Some(key);
        exts.by_origin(ev.origin).unwrap().on_event(&ev);
        lua.globals().get::<Option<String>>("last").unwrap()
    };
    assert_eq!(
        retained(&mut exts, a.env.window.id).as_deref(),
        Some("tools/open")
    );
    exts.set_contributions("tools", vec![]).unwrap();
    draw(&mut a, &mut exts);
    assert_eq!(retained(&mut exts, a.env.window.id), None);
    assert_eq!(
        retained(&mut exts, b.env.window.id).as_deref(),
        Some("tools/open")
    );
    exts.forget_window(b.env.window.id);
    assert_eq!(retained(&mut exts, b.env.window.id), None);
}
