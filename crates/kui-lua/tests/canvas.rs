use kui_core::{Core, Extension, Extensions, FillAnswer, ImageId, Instance, QuadKind, Size, Value};
use kui_lua::LuaExtension;

fn frame(core: &mut Core, app: &mut LuaExtension) {
    let mut ui = core.frame(Size::new(100., 100.), 1.);
    app.view(&Instance::root(), &mut ui).unwrap();
    ui.finish();
    assert!(core.take_warnings().is_empty());
}

#[test]
fn layer_owns_the_commands_and_the_pen_expires() {
    let mut ext = LuaExtension::from_source(
        "canvas",
        r#"
        local pen
        local layer=drawing(function(p)
            pen=p
            p:rect(2,2,10,10,0x010203ff,2)
            p:segment(0,0,3,3,2,0xffffffff)
        end)
        assert(not pcall(function() pen:rect(0,0,1,1,0) end))
        assert(not pcall(drawing,function(p) p:rect(0,0,-1,1,0) end))
        assert(not pcall(drawing,function(p) pen=p; error("failed") end))
        assert(not pcall(function() pen:rect(0,0,1,1,0) end))
        function view(env)
          return canvas { key="world", width=80, height=60, layers={layer} }
        end
    "#,
    )
    .unwrap();
    let mut core = Core::new();
    for _ in 0..2 {
        frame(&mut core, &mut ext);
        assert_eq!(core.output().0.quads.len(), 2);
    }
}

#[test]
fn rectangle_arguments_keep_lua_conversions_and_reject_partial_drawings() {
    let mut ext = LuaExtension::from_source(
        "rect",
        r#"
        local layer = drawing(function(p)
            p:rect(1.25,2,10,8,0xffffffff)
            p:rect(1.25,2,10,8,0xffffffff,1.5)
            p:rect("1.25",2,10,"8","4294967295",nil)
            p:rect(1.25,2,10,8,0xffffffff,1.5,"ignored")
            p:rect("1.25","2","10","8","4294967295")
            p:rect("1.25","2","10","8","4294967295","1.5")
        end)
        local function invalid(...)
            local args = table.pack(...)
            local ok, err = pcall(drawing, function(p)
                p:rect(0,0,1,1,0xffffffff)
                local accepted, reason = pcall(p.rect,p,table.unpack(args,1,args.n))
                assert(not accepted and tostring(reason):find("argument"))
            end)
            assert(not ok and tostring(err):find("drawing command failed"))
        end
        invalid(1,2,3,4)
        invalid({},2,3,4,0xff)
        invalid(1,false,3,4,0xff)
        invalid(1,2,nil,4,0xff,2)
        invalid(1,2,3,"bad",0xff)
        invalid(1,2,3,4,false)
        invalid(1,2,3,4,-1)
        invalid(1,2,3,4,0x100000000)
        invalid(1,2,3,4,0.5)
        invalid(1,2,3,4,0xff,{})
        for _, args in ipairs({
            {0/0,2,3,4,0xff}, {1,math.huge,3,4,0xff}, {1,2,-1,4,0xff},
            {1,2,3,1e13,0xff}, {1,2,3,4,0xff,-1}, {1,2,3,4,0xff,0/0},
        }) do
            local ok, err = pcall(drawing, function(p)
                p:rect(0,0,1,1,0xffffffff)
                p:rect(table.unpack(args))
            end)
            assert(not ok and tostring(err):find("drawing operation 2"))
        end
        function view() return canvas { width=80, height=60, layers={layer} } end
        "#,
    )
    .unwrap();
    let mut core = Core::new();
    frame(&mut core, &mut ext);
    let quads = &core.output().0.quads;
    assert_eq!(quads.len(), 6);
    for (i, q) in quads.iter().enumerate() {
        assert_eq!(q.rect, kui_core::Rect::new(1.25, 2., 10., 8.));
        assert_eq!(q.color, kui_core::Color::WHITE);
        assert_eq!(q.radius, [if i % 2 == 0 { 0. } else { 1.5 }; 4]);
    }
}

#[test]
fn image_authority_and_lifetime_follow_the_script() {
    let mut core = Core::new();
    let host = core.resources.add_image(1, 1, vec![255; 4]);
    let mut ext = LuaExtension::from_source(
        "canvas",
        r#"
        function view(env)
            local rgba=string.char(5,10,15,255)
            assert(not pcall(env.add_image,1,2,rgba))
            assert(not pcall(env.add_image,1.5,1,rgba))
            assert(not pcall(env.add_image,1,1,1234))
            assert(not pcall(env.update_image,host,1,1,rgba))
            assert(not pcall(env.remove_image,host))
            local temp=env.add_image(1,1,rgba)
            assert(not pcall(env.update_image,temp,1,1,1234))
            env.remove_image(temp)
            assert(not pcall(env.remove_image,temp))
            if not id then
                id=env.add_image(1,1,rgba)
                layer=drawing(function(p) p:sprite(id,0,0,1,1,10,10,20,20) end)
            else
                env.update_image(id,1,1,string.rep("a",4))
            end
            return canvas {width=50,height=50,layers={layer}}
        end
    "#,
    )
    .unwrap();
    ext.lua().globals().set("host", host.to_ffi()).unwrap();
    frame(&mut core, &mut ext);
    assert_eq!(core.output().0.quads[0].kind, QuadKind::Image);
    frame(&mut core, &mut ext);
    let id = ImageId::from_ffi(ext.lua().globals().get("id").unwrap());
    assert_eq!(core.output().0.texture_pixels[0].rgba.as_slice(), b"aaaa");
    drop(ext);
    assert!(core.resources.image_size(id).is_none());
    assert_eq!(core.resources.image_size(host), Some((1, 1)));
}

#[test]
fn host_children_share_image_ownership_with_the_outer_component() {
    let ext = LuaExtension::from_source(
        "paint",
        r#"
        local sheet
        components = {
            outer = function(env)
                sheet = env.add_image(1, 1, "aaaa")
                return column { children() }
            end,
            inner = function(env)
                env.update_image(sheet, 1, 1, "bbbb")
                env.remove_image(sheet)
                removed = true
                return row {}
            end,
        }
    "#,
    )
    .unwrap();
    let lua = ext.lua().clone();
    let mut exts = Extensions::new();
    exts.push_as("paint", Box::new(ext)).unwrap();
    let mut core = Core::new();
    let mut ui = core.frame_with(Size::new(100., 100.), 1., &mut exts);
    ui.component_with("paint/outer", &Value::Null, |_, ui| {
        ui.component("paint/inner", &Value::Null);
    });
    ui.finish();
    assert!(lua.globals().get::<bool>("removed").unwrap());
}

#[test]
fn replay_preserves_the_last_component_write_to_a_shared_sheet() {
    let ext = LuaExtension::from_source(
        "paint",
        r#"
        local sheet
        components = {
            first = function(env,p)
                sheet = sheet or env.add_image(1,1,"aaaa")
                env.update_image(sheet,1,1,p.pixels)
                return row{}
            end,
            last = function(env)
                env.update_image(sheet,1,1,"last")
                local layer=drawing(function(p) p:sprite(sheet,0,0,1,1,0,0,1,1) end)
                return canvas{width=10,height=10,layers={layer}}
            end,
        }
    "#,
    )
    .unwrap();
    let mut exts = Extensions::new();
    exts.push_as("paint", Box::new(ext)).unwrap();
    let mut core = Core::new();
    for pixels in ["aaaa", "bbbb"] {
        let mut ui = core.frame_with(Size::new(100., 100.), 1., &mut exts);
        ui.component(
            "paint/first",
            &Value::map([("key", "first".into()), ("pixels", pixels.into())]),
        );
        ui.component("paint/last", &Value::map([("key", "last".into())]));
        ui.finish();
        assert!(core.take_warnings().is_empty());
        assert_eq!(core.output().0.texture_pixels[0].rgba.as_slice(), b"last");
    }
}

#[test]
fn cached_component_replays_an_owned_drawing() {
    let mut core = Core::new();
    let ext = LuaExtension::from_source(
        "paint",
        r#"
        components = { plot = function()
            return canvas {width=40,height=40,layers={
               drawing(function(p) p:rect(0,0,15,15,0xffffffff) end)
            }}
        end }
    "#,
    )
    .unwrap();
    let mut exts = Extensions::new();
    exts.push_as("paint", Box::new(ext)).unwrap();
    for i in 0..2 {
        let mut ui = core.frame_with(Size::new(100., 100.), 1., &mut exts);
        let answer = ui.component("paint/plot", &Value::map([("key", "plot".into())]));
        ui.finish();
        if i == 1 {
            assert_eq!(answer, Some(FillAnswer::Replayed));
        }
        assert_eq!(core.output().0.quads.len(), 1);
    }
}

#[test]
fn transient_drawings_contribute_to_gc_pressure() {
    LuaExtension::from_source(
        "canvas",
        r#"
        local weak = setmetatable({}, {__mode="v"})
        local function scene(p)
            for i=1,4096 do p:rect(i,0,1,1,0xffffffff) end
        end
        collectgarbage("collect")
        collectgarbage("stop")
        weak[1] = drawing(scene)
        weak[2] = drawing(scene)
        assert(weak[1] and not collectgarbage("isrunning"))
        collectgarbage("restart")
        for i=3,64 do weak[i] = drawing(scene) end
        assert(weak[1] == nil, "transient layers should be reclaimable without forcing collection")
        function view() return row{} end
    "#,
    )
    .unwrap();
}

#[test]
fn sprite_arrays_are_snapshotted_and_validated() {
    let mut app = LuaExtension::from_source(
        "sprites",
        r#"
        local frames = {0,0,1,1,4,5, 1,0,1,1,6,7}
        local rows = {2,1,3, 1,5,8}
        local layer
        function view(env)
            if not layer then
                local sheet = env.add_image(2,1,string.rep("a",8))
                local function check(f,i)
                    assert(not pcall(drawing, function(p) p:sprites(sheet,f,i) end))
                end
                check({1},rows)
                check({0.5,0,1,1,4,5},rows)
                check(frames,{1,0})
                check(frames,{0,0,1})
                check(frames,{1.5,0,1})
                check(frames,{3,0,1})
                check(frames,{1,math.huge,1})
                check(frames,{1,0/0,1})
                check(frames,{1,false,0})
                check(frames,{1,"bad",0})
                -- A foreign key balances a hole. Counting keys alone would accept it.
                check(frames,setmetatable({1,nil,0,extra=9},{__index=function() return 0 end}))
                check(frames,{1,0,0,[1000]=99})
                check(frames,{[0]=0,1,0,0})
                check(frames,{1,0,0,[2.5]=1})
                check({0,0,1,1,4,5,[1000]=1},rows)
                assert(not pcall(sprite_buffer,frames,{[1000]=1}))
                local reverse = table.create(0,6)
                for i = #rows,1,-1 do reverse[i] = rows[i] end
                layer = drawing(function(p)
                    p:sprites(sheet,{},{})
                    p:sprites(sheet,frames,reverse)
                    reverse[2],rows[2],frames[11]=1000,1000,2000
                end)
            end
            return canvas{width=60,height=60,layers={layer}}
        end
    "#,
    )
    .unwrap();
    let mut core = Core::new();
    for _ in 0..2 {
        frame(&mut core, &mut app);
        let q = &core.output().0.quads;
        assert_eq!(q.len(), 2);
        assert_eq!(q[0].rect, kui_core::Rect::new(1., 3., 6., 7.));
        assert_eq!(q[1].rect, kui_core::Rect::new(5., 8., 4., 5.));
        assert_eq!(q[0].uv[0], q[1].uv[0] + 1);
    }
}

#[test]
fn compact_sprites_validate_and_snapshot_the_entire_stream_on_every_frame() {
    let mut app = LuaExtension::from_source(
        "stream",
        r#"
        local sheet, x = nil, 0
        local frames = {0,0,1,1,2,2}
        local rows = {}
        for i=1,4096*3 do rows[i]=1 end
        function view(env)
            sheet = sheet or env.add_image(1,1,string.rep("a",4))
            local function batch()
                return drawing(function(p) p:sprites(sheet,frames,rows) end)
            end
            rows[100000] = 1
            assert(not pcall(batch))
            rows[100000] = nil
            rows[#rows-2] = 2
            assert(not pcall(batch))
            rows[#rows-2] = 1
            rows[#rows] = math.huge
            assert(not pcall(batch))
            x = x + 1
            rows[#rows] = tostring(x) -- retain Lua numeric coercion
            local layer = batch()
            rows[#rows] = 99
            return canvas{width=60,height=60,layers={layer}}
        end
        "#,
    )
    .unwrap();
    let mut core = Core::new();
    core.set_compact_sprites(true);
    for y in [1., 2.] {
        frame(&mut core, &mut app);
        let dl = core.output().0;
        assert_eq!(dl.quads.len(), 1);
        assert_eq!(dl.quads[0].kind, QuadKind::Sprites);
        let items = dl.sprite_draws[0].draw.buffer.instances();
        assert_eq!(items.len(), 4096);
        assert_eq!(items.last().unwrap().position.y, y);
    }
}

#[test]
fn persistent_sprite_data_survives_lua_changes_and_keeps_one_marker() {
    let mut app = LuaExtension::from_source("buffer",r#"
        local f, rows = {0,0,1,1,1,1}, {}
        for i=1,100000 do
            local j = 3*i
            rows[j-2],rows[j-1],rows[j] = 1,i,1
        end
        local b = sprite_buffer(f,rows)
        f[1],rows[2]=50,7
        assert(not pcall(sprite_buffer,f,{2,1,1}))
        assert(not pcall(vertex_shader,"invalid"))
        local shader = vertex_shader([[
            fn vertex(v: SpriteVertex, p: array<vec4<f32>,4>) -> SpriteVertex {
                var out = v;
                out.position.x += p[0].x;
                return out;
            }
        ]])
        local id, tick = nil, 0
        function view(env)
            id=id or env.add_image(1,1,string.rep("a",4))
            tick=tick+1
            assert(not pcall(drawing,function(p) p:buffer(id,b,shader,{0/0}) end))
            assert(not pcall(drawing,function(p) p:buffer(id,b,shader,{[1000]=math.huge}) end))
            assert(not pcall(drawing,function(p) p:buffer(id,sprite_buffer({},{}),shader,{0/0}) end))
            assert(not pcall(drawing,function(p) p:buffer(id,b,shader,{table.unpack(rows,1,17)}) end))
            return canvas{width=20,height=20,layers={
                drawing(function(p) p:buffer(id,b,shader,{tick}) end)
            }}
        end
    "#).unwrap();
    let mut core = Core::new();
    let mut prev = None;
    for tick in 1..=3 {
        frame(&mut core, &mut app);
        let dl = core.output().0;
        assert_eq!(dl.quads.len(), 1);
        assert_eq!(dl.quads[0].kind, QuadKind::Sprites);
        let draw = &dl.sprite_draws[0].draw;
        assert_eq!(draw.params[0], tick as f32);
        assert_eq!(draw.buffer.instances().len(), 100000);
        assert_eq!(draw.buffer.instances()[0].position.x, 1.);
        assert_eq!(draw.buffer.frames()[0].src[0], 0);
        if let Some(old) = prev.replace(draw.buffer.clone()) {
            assert!(std::sync::Arc::ptr_eq(&old, &draw.buffer));
        }
    }
}

#[test]
fn sparse_layers_and_invalid_short_areas_are_rejected() {
    let mut app = LuaExtension::from_source(
        "canvas",
        r#"
        local layer = drawing(function(p) p:rect(0,0,1,1,0xffffffff) end)
        for _,fill in ipairs({0/0,math.huge,-1,1.5,0x100000000}) do
            assert(not pcall(drawing,function(p) p:area({{0,0},{1,1}},2,fill) end))
        end
        assert(not pcall(drawing,function(p) p:area({{0,0,[100]=9},{1,1}},2,0xff) end))
        assert(not pcall(drawing,function(p) p:area({{0,1},{10,2},{3,1}},8,0xff) end))
        assert(not pcall(drawing,function(p) p:area({{16777217,0},{16777216,1}},2,0xff,-16777216) end))
        local epoch = 1700000000000000000
        assert(not pcall(drawing,function(p) p:area({{epoch+1,0},{epoch,1}},2,0xff,-epoch) end))
        drawing(function(p) p:area({{0,1},{0,2},{3,1}},8,0xff) end)
        assert(not pcall(drawing,function(p) p:area({},0/0,0xff) end))
        assert(not pcall(drawing,function(p) p:area({},0,0xff,0/0) end))
        assert(not pcall(drawing,function(p) p:area({},0,0xff,0,math.huge) end))
        assert(not pcall(drawing,function(p) p:area({{0,0/0}},0,0xff) end))
        assert(not pcall(drawing,function(p) p:area({{0,0},[1000]={1,1}},0,0xff) end))
        function view()
            return canvas { width=10, height=10, layers={layer,[1000]=layer} }
        end
    "#,
    )
    .unwrap();
    let mut core = Core::new();
    let mut ui = core.frame(Size::new(100., 100.), 1.);
    let error = app.view(&Instance::root(), &mut ui).unwrap_err();
    assert!(
        error.contains("canvas layers") && error.contains("dense array"),
        "{error}"
    );
}

#[test]
fn area_owns_points_resolves_tokens_and_preserves_paint_order() {
    let mut app = LuaExtension::from_source(
        "area",
        r##"
        tokens = { colors = { fill = 0x12345678 } }
        assert(not pcall(drawing, function(p) p:area({{0,0},{1,0/0}}, 2, 0xff) end))
        assert(not pcall(drawing, function(p) p:area({{0,0},{1}}, 2, 0xff) end))
        local layer
        function view(env)
          if not layer then
            local pts = {{0,4},{4,2},{8,6}}
            layer = drawing(function(p)
              p:rect(0,0,40,12,0xffffffff)
              p:area(pts,10,"$fill",2)
              local epoch = 1700000000000000000
              p:area({{epoch+13,epoch+4},{epoch+15,epoch+2}},10,"#113355",-epoch,-epoch)
              p:area({},10,0xff)
              p:segment(2,4,6,2,1,0xff)
            end)
            pts[1][1]=60
          end
          return canvas {width=40, height=12, layers={layer}}
        end
    "##,
    )
    .unwrap();
    let mut core = Core::new();
    for _ in 0..2 {
        frame(&mut core, &mut app);
        let list = core.output().0;
        let [back, first, second, line] = list.quads.as_slice() else {
            panic!("two disjoint area fills")
        };
        assert_eq!(back.kind, QuadKind::Solid);
        assert_eq!(first.kind, QuadKind::Fragment);
        assert_eq!(second.kind, QuadKind::Fragment);
        assert_eq!(line.kind, QuadKind::Segment);
        assert_eq!(first.rect, kui_core::Rect::new(1., 1., 10., 10.));
        assert_eq!(second.rect, kui_core::Rect::new(12., 1., 4., 10.));
        assert_eq!(first.color, kui_core::Color::hex(0x12345678));
        assert_eq!(second.color, kui_core::Color::hex(0x113355ff));
    }
}

#[test]
fn native_channel_runs_feed_both_lines_and_areas_after_the_window_is_gone() {
    let mut ext = LuaExtension::from_source(
        "series",
        r#"
        local ch = channel { t = {1,2,3,4,5}, v = {4,1,0/0,2,3} }
        local opts = { x="t", from=0, to=5, x_min=1, x_max=5, y_min=0, y_max=5,
                       width=80, height=50 }
        opts.width = 200000
        assert(#series_window(ch, opts):runs("v") == 2)
        opts.width = 80
        local window = series_window(ch, opts)
        assert(not pcall(function() window:runs("missing") end))
        local runs = window:runs("v")
        assert(#runs == 2 and #runs[1] == 2 and #runs[2] == 2)
        window, ch = nil, nil
        collectgarbage("collect")
        local fill = drawing(function(p)
            for _,run in ipairs(runs) do p:area(run,50,0x123456ff,2) end
        end)
        function view(env)
            return column { width=100, height=100,
                canvas { width=82, height=50, layers={fill} },
                line { points=runs[1], width=1.5 },
                line { points=runs[2], width=1.5 },
            }
        end
    "#,
    )
    .unwrap();
    let mut core = Core::new();
    frame(&mut core, &mut ext);
    let quads = &core.output().0.quads;
    assert_eq!(
        quads.iter().filter(|q| q.kind == QuadKind::Segment).count(),
        2
    );
    assert_eq!(
        quads
            .iter()
            .filter(|q| q.kind == QuadKind::Fragment)
            .count(),
        2
    );
}

#[test]
fn cached_runs_keep_their_points_when_the_chart_pans() {
    let mut ext = LuaExtension::from_source(
        "series",
        r#"
        local ch = channel { t = {0,1,2,3,4,5,6,7}, a = {100,2,3,4,5,6,7,50} }
        local cache = series_cache()
        local opts = { x="t", fields={"a"}, from=1, drawn_from=0, to=7, width=6 }
        local ok, message = pcall(cache.update, cache, ch, {x="missing"})
        assert(not ok and tostring(message):find("no column") and not tostring(message):find("series_window"))
        local lo, hi = cache:update(ch, opts)
        assert(lo == 2 and hi == 7)
        local axes = { x_min=0, x_max=6, y_min=0, y_max=100, height=60 }
        assert(not pcall(function() cache:runs(0, axes) end))
        assert(not pcall(function() cache:runs(2, axes) end))
        local old = cache:runs(1, axes)[1]
        opts.from, opts.drawn_from, opts.to = 3, 2, 8
        lo, hi = cache:update(ch, opts)
        assert(lo == 4 and hi == 50)
        axes.x_min, axes.x_max = 2, 7
        local new = cache:runs(1, axes)[1]
        assert(#old == 6 and #new == 6)
        opts.to, opts.drawn_to = 7, 8
        lo, hi = cache:update(ch, opts)
        assert(lo == 4 and hi == 7)
        for _, invalid in ipairs({
            {}, false, {x="invalid"}, {x="t", fields={"missing"}},
            {x="t", fields={"a",[1000]="a"}, width=6, from=0, to=8},
            {x="t", fields={"a"}, width=-1, from=0, to=8},
            {x="t", fields={"a"}, width=6, from=0, to=8, drawn_to=5},
        }) do
            cache:update(ch, opts)
            assert(not pcall(cache.update, cache, ch, invalid))
            assert(not pcall(cache.runs, cache, 1, axes))
        end
        function view(env)
            return column { line { points=old }, line { points=new } }
        end
    "#,
    )
    .unwrap();
    let mut core = Core::new();
    frame(&mut core, &mut ext);
    let quads = &core.output().0.quads;
    assert_eq!(
        quads.iter().filter(|q| q.kind == QuadKind::Segment).count(),
        10
    );
}

#[test]
fn caught_malformed_sprite_rows_still_discard_the_drawing() {
    LuaExtension::from_source(
        "canvas",
        r#"
        local ok = pcall(drawing, function(p)
            p:rect(0,0,1,1,0xffffffff)
            assert(not pcall(function() p:sprites(1,{0},{}) end))
        end)
        assert(not ok)
        local valid = pcall(drawing, function(p)
            p:rect(0,0,1,1,0xffffffff)
            assert(not pcall(function() p:sprite(1,0.5,0,1,1,0,0,1,1) end))
        end)
        assert(not valid)
        function view() return row{} end
    "#,
    )
    .unwrap();
}
