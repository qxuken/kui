//! The type files committed under `packages/lua` — the `---@meta` file for
//! lua-language-server and the `kui.d.tl` for Teal — are what the crate
//! writes today, so a script's author who copies them, rather than calling
//! `luals_meta()` or `teal_decls()` from Rust, gets the DSL this version
//! parses. `cargo xtask gen` writes them again.

use std::path::Path;

#[test]
fn the_committed_type_files_are_current() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/lua");
    let mut stale = Vec::new();
    for (name, want) in [
        ("kui.lua", kui_lua::luals_meta()),
        ("kui.d.tl", kui_lua::teal_decls()),
        ("kui/flow.lua", kui_lua::FLOW_META.to_owned()),
        ("kui/flow.d.tl", kui_lua::FLOW_DECLS.to_owned()),
    ] {
        let got = std::fs::read_to_string(dir.join(name)).unwrap_or_default();
        if got != want {
            stale.push(name);
        }
    }
    assert!(
        stale.is_empty(),
        "packages/lua/{} is stale: run `cargo xtask gen`",
        stale.join(", packages/lua/")
    );
}

#[test]
fn canvas_methods_are_available_in_lua_and_both_type_files() {
    let ext = kui_lua::LuaExtension::from_source(
        "methods",
        r#"
        local ch = channel{t={1,2},y={3,4}}
        local objects = {
          SeriesCache=series_cache(),
          SeriesWindow=series_window(ch,{x="t",from=0,to=2,x_min=1,x_max=2,
                                         y_min=0,y_max=5,width=80,height=50})
        }
        function has_method(class, name)
          local found
          local function check(obj) found = type(obj[name]) == "function" end
          if class == "Recorder" then drawing(check) else check(objects[class]) end
          return found
        end
        function view() return column{} end
        "#,
    )
    .unwrap();
    let has: mlua::Function = ext.lua().globals().get("has_method").unwrap();
    let lua = kui_lua::luals_meta();
    let teal = kui_lua::teal_decls();
    for (class, names) in [
        ("Recorder", "area buffer rect segment sprite sprites"),
        ("SeriesWindow", "runs"),
        ("SeriesCache", "update runs"),
    ] {
        for name in names.split_whitespace() {
            assert!(has.call::<bool>((class, name)).unwrap(), "{class}.{name}");
            assert!(lua.contains(&format!("---@field {name} fun(self: kui.{class},")));
            assert!(teal.contains(&format!("{name}: function(self: {class},")));
        }
    }
}
