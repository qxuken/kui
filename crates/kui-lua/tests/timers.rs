//! A timer travels through the same script and component event path as a click.

use kui_core::{Core, EventKind, Extensions, NodeSpec, Size, Value};
use kui_lua::LuaExtension;

#[test]
fn lua_schedules_and_cancels_its_own_messages() {
    let alarm = LuaExtension::from_source(
        "alarm.lua",
        r#"
        armed, heard = false, ""
        components = {
          alarm = function(env, props, inst)
            if not armed then
              armed = true
              assert(env.after("expire", 500, { kind = "expire" }))
              assert(env.at("old", 4.25, { kind = "old" }))
              assert(env.cancel_timer("old") and not env.cancel_timer("old"))
              assert(env.next_frame("report", { kind = "report" }))
            end
            return column { width = 10, height = 10 }
          end
        }
        function on_event(ev)
          assert(ev.event == "timer" and ev.instance == ev.node_key)
          heard = heard .. ev.kind
          if ev.kind == "expire" then return emit("on_done", {}) end
        end
    "#,
    )
    .unwrap();
    let lua = alarm.lua().clone();
    let mut exts = Extensions::new();
    exts.push_as("demo", Box::new(alarm)).unwrap();
    let mut core = Core::new();
    let mut host = Vec::new();
    for (now, heard) in [
        (4., ""),
        (4.25, "report"),
        (4.5, "reportexpire"),
        (5., "reportexpire"),
    ] {
        core.set_time(now);
        let mut ui = core.frame_with(Size::new(120., 80.), 1.0, &mut exts);
        ui.configure_root(NodeSpec::column().fill());
        ui.component(
            "demo/alarm",
            &Value::map([("onDone", Value::map([("kind", Value::str("done"))]))]),
        );
        ui.finish();
        exts.route(core.take_pending_events(), |ev| host.push(ev));
        assert_eq!(lua.globals().get::<String>("heard").unwrap(), heard);
        assert_eq!(core.next_frame_at(), (now < 4.5).then_some(4.5));
        assert!(core.take_warnings().is_empty());
    }
    assert_eq!(host.len(), 1);
    assert_eq!(host[0].event, EventKind::Component);
    assert_eq!(host[0].payload.get("kind"), Some(&Value::str("done")));
}

#[test]
fn a_placed_flow_sleeps_emits_once_and_closes_on_unmount() {
    let ext = LuaExtension::from_source(
        "flow.lua",
        r#"
        local flow = require("kui.flow")
        starts, closes, releases = 0, 0, 0
        components = { delayed = flow.component(function(props)
          starts = starts + 1
          local guard <close> = setmetatable({}, { __close = function() closes = closes + 1 end })
          flow.sleep(500)
          return emit("on_done", { answer = props.value })
        end) }
        function on_unmount(_, key)
          if key then releases = releases + 1 end
        end
        "#,
    )
    .unwrap();
    let lua = ext.lua().clone();
    let mut exts = Extensions::new();
    exts.push_as("demo", Box::new(ext)).unwrap();
    let mut core = Core::new();
    let mut host = Vec::new();
    for (now, mounted) in [
        (4., true),
        (4., true),
        (4., true),
        (4.25, true),
        (4.5, true),
        (5., true),
        (5.1, false),
        (6., true),
        (6., true),
        (6., true),
        (6.1, false),
        (7., false),
    ] {
        core.set_time(now);
        let mut ui = core.frame_with(Size::new(120., 80.), 1.0, &mut exts);
        ui.configure_root(NodeSpec::column().fill());
        if mounted {
            ui.component(
                "demo/delayed",
                &Value::map([
                    ("value", Value::str("ready")),
                    ("onDone", Value::map([("kind", Value::str("done"))])),
                ]),
            );
        }
        ui.finish();
        exts.route(core.take_pending_events(), |ev| host.push(ev));
        assert_eq!(host.len(), usize::from(now >= 4.5), "at {now}");
        assert!(core.take_warnings().is_empty());
    }
    for key in ["starts", "closes", "releases"] {
        assert_eq!(lua.globals().get::<u32>(key).unwrap(), 2, "{key}");
    }
    assert_eq!(
        host[0].payload.get("done").unwrap().get("answer"),
        Some(&Value::str("ready"))
    );
}
