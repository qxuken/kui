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
