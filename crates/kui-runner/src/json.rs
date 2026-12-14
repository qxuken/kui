//! JSON as plain Lua tables, including the array marker for empty lists.
use crate::result::{fail_as, try_fn};
use kui_core::Value;
use mlua::{Lua, Table};

pub fn install(lua: &Lua, kui: &Table) -> mlua::Result<()> {
    let json = lua.create_table()?;
    json.set(
        "try_decode",
        try_fn(lua, |lua, text: mlua::LuaString| {
            let v = kui_core::json::parse(&text.to_str()?)
                .map_err(|e| fail_as("parse", format!("json: {e}")))?;
            kui_lua::value_to_lua(lua, &v)
        })?,
    )?;
    json.set(
        "try_encode",
        try_fn(lua, |_, (v, opts): (mlua::Value, Option<Table>)| {
            let pretty = opts
                .map(|o| o.get::<Option<bool>>("pretty"))
                .transpose()?
                .flatten()
                == Some(true);
            let mut out = String::new();
            write_json(&mut out, &kui_lua::lua_to_value(&v)?, pretty, 0);
            Ok(out)
        })?,
    )?;
    // `kui.json.array(t)`: `t` (or a new table) marked a list, so that
    // empty it encodes as `[]`; a decoded empty list comes back marked.
    json.set(
        "array",
        lua.create_function(|lua, t: Option<Table>| {
            let t = match t {
                Some(t) => t,
                None => lua.create_table()?,
            };
            kui_lua::mark_array(lua, &t)?;
            Ok(t)
        })?,
    )?;
    kui.set("json", json)?;

    Ok(())
}

pub fn sorted(entries: &[(String, Value)]) -> Vec<&(String, Value)> {
    let mut v: Vec<_> = entries.iter().collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

fn quote(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `v` as JSON onto `out`.
pub fn write_json(out: &mut String, v: &Value, pretty: bool, depth: usize) {
    let nl = |out: &mut String, d: usize| {
        if pretty {
            out.push('\n');
            out.push_str(&"  ".repeat(d));
        }
    };
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Float(f) if f.is_finite() => {
            if f.fract() == 0.0 && f.abs() < 1e15 {
                out.push_str(&format!("{f:.1}"));
            } else {
                out.push_str(&f.to_string());
            }
        }
        Value::Float(_) => out.push_str("null"),
        Value::Str(s) => quote(out, s),
        Value::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                nl(out, depth + 1);
                write_json(out, item, pretty, depth + 1);
            }
            if !items.is_empty() {
                nl(out, depth);
            }
            out.push(']');
        }
        Value::Map(entries) => {
            out.push('{');
            for (i, (k, item)) in sorted(entries).into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                nl(out, depth + 1);
                quote(out, k);
                out.push_str(if pretty { ": " } else { ":" });
                write_json(out, item, pretty, depth + 1);
            }
            if !entries.is_empty() {
                nl(out, depth);
            }
            out.push('}');
        }
    }
}
