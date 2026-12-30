use kui_runner::app;
#[test]
fn json_and_clock_follow_the_desktop_contract() -> mlua::Result<()> {
    let mut previous = 0.0;
    for _ in 0..2 {
        let lua = mlua::Lua::new();
        app::install_web(&lua, "Test", "dev.kui.test", "1")?;
        let now: f64 = lua
            .load(
                r#"
        local ok,v=kui.json.try_decode("null")
        assert(ok and v==nil)
        assert(kui.json.encode(kui.json.array())=="[]")
        local success,text=kui.json.try_encode({z={},a=kui.json.decode("[]")})
        assert(success and text=='{"a":[],"z":{}}')
        local valid,_,code=kui.json.try_decode("{")
        assert(not valid and code=="parse")
        local cycle={}
        cycle.self=cycle
        assert(not kui.json.try_encode(cycle))
        return kui.now()
    "#,
            )
            .eval()?;
        assert!(now > 1_600_000_000_000.0 && now >= previous);
        previous = now;
    }
    Ok(())
}

#[test]
fn packaged_frames_handle_startup_static_view_and_nested_dispatch() -> mlua::Result<()> {
    use kui_core::{Core, Extensions, Fill, Size};
    use kui_runner::kit;
    for kit_first in [false, true] {
        let ext = kui_lua::LuaExtension::from_source_with(
            "main",
            r#"
          function init() kui.dispatch(1) return {count=0} end
          function update(n)
            model.count=model.count+n
            if n==2 then kui.dispatch(4) end
          end
          function view()
            if not sent then sent=true; kui.spawn(function() kui.dispatch(2) end) end
            return column{width=50,height=50,bg="$kitPanel"}
          end"#,
            |lua| app::install_web(lua, "Test", "dev.kui.test", "1"),
        )?;
        let lua = ext.lua().clone();
        let tasks = app::FrameTasks::new(&ext)?;
        let mut ex = Extensions::new();
        let palette = kit::extension()?;
        let id = if kit_first {
            let id = ex.add("kit", Box::new(palette)).unwrap();
            ex.push_as("app", Box::new(ext)).unwrap();
            id
        } else {
            ex.push_as("app", Box::new(ext)).unwrap();
            ex.add("kit", Box::new(palette)).unwrap()
        };
        for window in 0..2 {
            let mut core = Core::new();
            core.env.window.id = kui_core::WindowId(kui_core::WindowId::MAIN.0 + window);
            for frame in 0..3 {
                tasks.before_frame();
                core.build_settled(Size::new(100., 100.), 1., Some(&mut ex), |ui| {
                    tasks.view(ui, id);
                });
                assert_eq!(
                    core.drawn().0.quads.len(),
                    1,
                    "kit_first {kit_first}, window {window}, frame {frame}"
                );
                assert!(core.take_warnings().is_empty());
                let count: i32 = lua.load("return model.count").eval()?;
                assert_eq!(count, if window == 0 { [1, 3, 7][frame] } else { 7 });
                let pending = tasks.pending();
                assert_eq!(pending, window == 0 && frame < 2);
            }
        }
    }
    Ok(())
}

#[test]
fn large_batches_keep_order_and_park_after_the_last_message() -> mlua::Result<()> {
    let app = kui_lua::LuaExtension::from_source_with(
        "main",
        r#"
      model = 0
      function init() error("already initialized") end
      function update(n)
        assert(n==model+1)
        model=n
        if n<1500 then kui.dispatch(1000+n) end
      end
      for i=1,1000 do kui.dispatch(i) end
    "#,
        |lua| app::install_web(lua, "Test", "dev.kui.test", "1"),
    )?;
    let tasks = app::FrameTasks::new(&app)?;
    for expected in [512, 1024, 1536, 2048, 2499] {
        assert!(tasks.pending());
        tasks.before_frame();
        assert_eq!(app.lua().globals().get::<i32>("model")?, expected);
    }
    assert!(!tasks.pending());
    Ok(())
}

#[test]
fn image_load_uses_the_apps_reader_and_reports_both_errors() -> mlua::Result<()> {
    let lua = mlua::Lua::new();
    app::install_web(&lua, "Test", "dev.kui.test", "1")?;
    let sheet = include_bytes!("../../../examples/lua/apps/solar-shift/sprites.png");
    lua.globals().set("sheet", lua.create_string(sheet)?)?;
    lua.load(
        r#"
        kui.fs.try_read = function(path)
            if path=="sheet.png" then return true, sheet end
            return false, "missing file", "not_found"
        end
        local w,h,bytes = kui.images.load("sheet.png")
        assert(w==72 and h==16 and #bytes==4*w*h)
        local ok,_,code = kui.images.try_load("missing.png")
        assert(not ok and code=="not_found")
        ok,_,code = kui.images.try_decode("broken")
        assert(not ok and code=="parse")
        local function read(fn, value)
            local pixels = fn(value)
            return pixels
        end
        for _, fn in ipairs({kui.images.load, kui.images.decode}) do
            local success, message = pcall(read, fn, "broken")
            assert(not success and message:find("assets.lua:13:", 1, true), message)
        end
    "#,
    )
    .set_name("@assets.lua")
    .exec()
}

#[test]
fn packed_app_with_component_exports_mounts_its_flow_once() -> mlua::Result<()> {
    use kui_core::{Core, Extensions, Fill, Size};
    use kui_runner::kit;
    let ext = kui_lua::LuaExtension::from_source_with(
        "main",
        r#"
        local flow=require("kui.flow")
        launches=0
        components={job=flow.component(function()
          launches=launches+1
          flow.wait(function(reply)
            return row{label="Waiting",role="button",width=70,height=30,on_click=reply("finish")}
          end)
        end)}
        function view() return component("app/job",{key="job"}) end
    "#,
        |lua| app::install_web(lua, "Test", "dev.kui.test", "1"),
    )?;
    let lua = ext.lua().clone();

    let mut ex = Extensions::new();
    let palette = kit::extension()?;
    let id = ex.add("kit", Box::new(palette)).unwrap();
    let tasks = app::FrameTasks::mount(ext, &mut ex)?;
    let mut core = Core::new();
    for frame in 0..5 {
        core.set_time(frame as f64 * 0.1);
        tasks.before_frame();
        core.build_settled(Size::new(300., 150.), 1., Some(&mut ex), |ui| {
            tasks.view(ui, id)
        });
        ex.route(core.take_pending_events(), |_| {});
        assert!(core.take_warnings().is_empty());
    }
    assert_eq!(lua.globals().get::<u32>("launches")?, 1);
    assert_eq!(
        core.access_tree()
            .nodes
            .iter()
            .filter(|node| node.name.as_deref() == Some("Waiting"))
            .count(),
        1
    );
    Ok(())
}

#[test]
fn packed_init_exports_a_flow_to_a_different_extension() -> mlua::Result<()> {
    use kui_core::{Core, Extensions, Fill, Size};
    let ext = kui_lua::LuaExtension::from_source_with(
        "main",
        r#"
        local flow=require("kui.flow")
        launches=0
        function init()
          components={job=flow.component(function()
            launches=launches+1
            flow.wait(function() return text("Waiting") end)
          end)}
          return {}
        end
        function view() return row{component("child/box",{})} end
    "#,
        |lua| app::install_web(lua, "Test", "dev.kui.test", "1"),
    )?;
    let child = kui_lua::LuaExtension::from_source(
        "child",
        r#"
        components={box=function() return row{component("app/job",{key="stable"})} end}
    "#,
    )?;
    let lua = ext.lua().clone();
    let mut ex = Extensions::new();
    let palette = kui_runner::kit::extension()?;
    let id = ex.add("kit", Box::new(palette)).unwrap();
    let tasks = app::FrameTasks::mount(ext, &mut ex)?;
    ex.push_as("child", Box::new(child)).unwrap();
    let mut core = Core::new();
    for frame in 0..5 {
        core.set_time(frame as f64 * 0.1);
        tasks.before_frame();
        core.build_settled(Size::new(300., 150.), 1., Some(&mut ex), |ui| {
            tasks.view(ui, id)
        });
        ex.route(core.take_pending_events(), |_| {});
        assert!(core.take_warnings().is_empty());
    }
    assert_eq!(lua.globals().get::<u32>("launches")?, 1);
    Ok(())
}
