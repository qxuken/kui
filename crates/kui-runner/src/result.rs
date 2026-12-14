//! Shared Lua result conventions for runner modules.
use mlua::Lua;

/// A Lua error carrying `msg` as it is.
pub fn fail(msg: String) -> mlua::Error {
    mlua::Error::runtime(msg)
}

/// A failure's message with its code in front, `[code] message`: what a
/// `try_` form answers as its second and third values, the code split off
/// by [`failure`] or by the host handling a waiting call. The codes
/// are one set across the runner, listed in its README.
pub fn coded(code: &str, msg: impl std::fmt::Display) -> String {
    format!("[{code}] {msg}")
}

/// [`fail`] with a code.
pub fn fail_as(code: &str, msg: impl std::fmt::Display) -> mlua::Error {
    fail(coded(code, msg))
}

/// The code an I/O error goes by: what the OS said, named alike on every
/// OS, where the message is each OS's own.
pub fn io_code(e: &std::io::Error) -> &'static str {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::NotFound => "not_found",
        K::PermissionDenied | K::ReadOnlyFilesystem => "denied",
        K::AlreadyExists => "exists",
        K::DirectoryNotEmpty => "not_empty",
        K::IsADirectory | K::NotADirectory | K::InvalidInput | K::InvalidFilename => "invalid",
        K::InvalidData => "encoding",
        K::TimedOut => "timeout",
        K::ConnectionRefused
        | K::ConnectionReset
        | K::ConnectionAborted
        | K::NotConnected
        | K::HostUnreachable
        | K::NetworkUnreachable
        | K::NetworkDown => "refused",
        K::AddrInUse | K::AddrNotAvailable => "in_use",
        K::BrokenPipe => "closed",
        K::StorageFull | K::QuotaExceeded | K::FileTooLarge => "full",
        _ => "failed",
    }
}

/// `msg` and its code, split: `failed` when it carries none.
pub fn split(msg: &str) -> (String, String) {
    if let Some(rest) = msg.strip_prefix('[')
        && let Some((code, text)) = rest.split_once("] ")
        && !code.is_empty()
        && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
    {
        return (text.to_string(), code.to_string());
    }
    (msg.to_string(), "failed".to_string())
}

/// A runner call's `try_` form, the runner's convention for a call that
/// can fail on its input or on the world: `true` and what `f` returns, or
/// `false` and the error's message. Only an argument of the wrong type
/// raises, before `f` runs. runtime.lua makes the plain call from it,
/// raising the message at its caller's line.
pub fn try_fn<A, R, F>(lua: &Lua, f: F) -> mlua::Result<mlua::Function>
where
    A: mlua::FromLuaMulti,
    R: mlua::IntoLuaMulti,
    F: Fn(&Lua, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
{
    lua.create_function(move |lua, a: A| tried(lua, f(lua, a)))
}

/// `f`'s result as a `try_` form answers it (see `try_fn`): for a method.
pub fn tried(
    lua: &Lua,
    r: mlua::Result<impl mlua::IntoLuaMulti>,
) -> mlua::Result<mlua::MultiValue> {
    match r {
        Ok(v) => {
            let mut out = v.into_lua_multi(lua)?;
            out.push_front(mlua::Value::Boolean(true));
            Ok(out)
        }
        Err(e) => mlua::IntoLuaMulti::into_lua_multi(
            {
                let (msg, code) = failure(&e);
                (false, msg, code)
            },
            lua,
        ),
    }
}

/// An error's message and code: the code its message carries, an I/O
/// error's kind, `invalid` for a value Lua could not convert.
pub fn failure(e: &mlua::Error) -> (String, String) {
    match e {
        mlua::Error::CallbackError { cause, .. } => failure(cause),
        mlua::Error::RuntimeError(m) => split(m),
        mlua::Error::ExternalError(x) => match x.downcast_ref::<std::io::Error>() {
            Some(io) => (io.to_string(), io_code(io).to_string()),
            None => split(&x.to_string()),
        },
        mlua::Error::FromLuaConversionError { .. } | mlua::Error::BadArgument { .. } => {
            (e.to_string(), "invalid".to_string())
        }
        other => (other.to_string(), "failed".to_string()),
    }
}
