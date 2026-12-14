//! `kui.json`, `kui.toml`, `kui.yaml`: `decode(text)` into plain tables and
//! `encode(value, opts?)` back, through `kui_core::Value` so every format
//! reads the same tables. An object's keys come out sorted, so an encoded
//! file diffs well; `{ pretty = true }` indents.

use kui_core::Value;
use mlua::{Lua, Table};

use super::{fail_as, try_fn};

use kui_runner::json::sorted;
pub use kui_runner::json::write_json;

pub fn install(lua: &Lua, kui: &Table) -> mlua::Result<()> {
    kui_runner::json::install(lua, kui)?;
    let toml = lua.create_table()?;
    toml.set(
        "try_decode",
        try_fn(lua, |lua, text: mlua::LuaString| {
            let v: toml::Table = toml::from_str(&text.to_str()?)
                .map_err(|e| fail_as("parse", format!("toml: {e}")))?;
            kui_lua::value_to_lua(lua, &from_toml(toml::Value::Table(v)))
        })?,
    )?;
    toml.set(
        "try_encode",
        try_fn(lua, |_, v: mlua::Value| {
            let t = to_toml(&kui_lua::lua_to_value(&v)?)?;
            toml::to_string_pretty(&t).map_err(|e| fail_as("invalid", format!("toml: {e}")))
        })?,
    )?;
    kui.set("toml", toml)?;

    let yaml = lua.create_table()?;
    yaml.set(
        "try_decode",
        try_fn(lua, |lua, text: mlua::LuaString| {
            let docs = yaml_rust2::YamlLoader::load_from_str(&text.to_str()?)
                .map_err(|e| fail_as("parse", format!("yaml: {e}")))?;
            let first = docs.into_iter().next().unwrap_or(yaml_rust2::Yaml::Null);
            kui_lua::value_to_lua(lua, &from_yaml(first))
        })?,
    )?;
    yaml.set(
        "try_encode",
        try_fn(lua, |_, v: mlua::Value| {
            let y = to_yaml(&kui_lua::lua_to_value(&v)?);
            let mut out = String::new();
            yaml_rust2::YamlEmitter::new(&mut out)
                .dump(&y)
                .map_err(|e| fail_as("invalid", format!("yaml: {e}")))?;
            // The emitter opens with a document marker; a file reads cleaner without it.
            Ok(out.strip_prefix("---\n").unwrap_or(&out).to_string() + "\n")
        })?,
    )?;
    kui.set("yaml", yaml)?;
    Ok(())
}

fn from_toml(v: toml::Value) -> Value {
    match v {
        toml::Value::String(s) => Value::Str(s),
        toml::Value::Integer(i) => Value::Int(i),
        toml::Value::Float(f) => Value::Float(f),
        toml::Value::Boolean(b) => Value::Bool(b),
        toml::Value::Datetime(d) => Value::Str(d.to_string()),
        toml::Value::Array(a) => Value::List(a.into_iter().map(from_toml).collect()),
        toml::Value::Table(t) => {
            Value::Map(t.into_iter().map(|(k, v)| (k, from_toml(v))).collect())
        }
    }
}

fn to_toml(v: &Value) -> mlua::Result<toml::Value> {
    Ok(match v {
        Value::Null => return Err(fail_as("invalid", "toml has no null; leave the key out")),
        Value::Bool(b) => toml::Value::Boolean(*b),
        Value::Int(i) => toml::Value::Integer(*i),
        Value::Float(f) => toml::Value::Float(*f),
        Value::Str(s) => toml::Value::String(s.clone()),
        Value::List(items) => {
            toml::Value::Array(items.iter().map(to_toml).collect::<mlua::Result<_>>()?)
        }
        Value::Map(entries) => {
            let mut t = toml::Table::new();
            for (k, v) in sorted(entries) {
                if !matches!(v, Value::Null) {
                    t.insert(k.clone(), to_toml(v)?);
                }
            }
            toml::Value::Table(t)
        }
    })
}

fn from_yaml(y: yaml_rust2::Yaml) -> Value {
    use yaml_rust2::Yaml;
    match y {
        Yaml::Real(s) => s.parse().map(Value::Float).unwrap_or(Value::Str(s)),
        Yaml::Integer(i) => Value::Int(i),
        Yaml::String(s) => Value::Str(s),
        Yaml::Boolean(b) => Value::Bool(b),
        Yaml::Array(a) => Value::List(a.into_iter().map(from_yaml).collect()),
        Yaml::Hash(h) => Value::Map(
            h.into_iter()
                .map(|(k, v)| {
                    let key = match k {
                        Yaml::String(s) => s,
                        Yaml::Integer(i) => i.to_string(),
                        Yaml::Real(s) => s,
                        Yaml::Boolean(b) => b.to_string(),
                        other => format!("{other:?}"),
                    };
                    (key, from_yaml(v))
                })
                .collect(),
        ),
        Yaml::Alias(_) | Yaml::Null | Yaml::BadValue => Value::Null,
    }
}

fn to_yaml(v: &Value) -> yaml_rust2::Yaml {
    use yaml_rust2::Yaml;
    match v {
        Value::Null => Yaml::Null,
        Value::Bool(b) => Yaml::Boolean(*b),
        Value::Int(i) => Yaml::Integer(*i),
        Value::Float(f) => Yaml::Real(f.to_string()),
        Value::Str(s) => Yaml::String(s.clone()),
        Value::List(items) => Yaml::Array(items.iter().map(to_yaml).collect()),
        Value::Map(entries) => {
            let mut h = yaml_rust2::yaml::Hash::new();
            for (k, v) in sorted(entries) {
                h.insert(Yaml::String(k.clone()), to_yaml(v));
            }
            Yaml::Hash(h)
        }
    }
}
