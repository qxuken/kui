//! The runner adapter for native file jobs. Lua owns the task and its
//! result adapter. Only a ticket, a completion slot and an inbox handle
//! cross threads. In particular, no Lua reference is sent to a worker.

use std::sync::{Arc, Mutex};

use kui_core::channel::{Channel, lua::LuaChannel};
use kui_native::system::io::{DEFAULT_MAX_BYTES, Job, Options, Output, Request};
use mlua::{IntoLua, Lua, Table, Value};

use super::{fail_as, shared, try_fn, writable};
use crate::modules::coded;

pub(super) fn install(lua: &Lua, fs: &Table) -> mlua::Result<()> {
    fs.set("__try_start", try_fn(lua, start)?)?;
    fs.set(
        "try_bytes",
        try_fn(lua, |lua, data: mlua::AnyUserData| {
            let channel = data.borrow::<LuaChannel>()?;
            let bytes = channel
                .0
                .as_bytes()
                .ok_or_else(|| fail_as("invalid", "expected a byte channel"))?;
            lua.create_string(bytes)
        })?,
    )
}

fn parse(lua: &Lua, opts: &Table) -> mlua::Result<Request> {
    let op: String = opts.get("op")?;
    let name: String = opts.get("path")?;
    if name.is_empty() {
        return Err(fail_as("invalid", "a file request needs a nonempty path"));
    }
    for pair in opts.clone().pairs::<String, Value>() {
        let (k, value) = pair?;
        if matches!(k.as_str(), "progress" | "create_dirs") && !value.is_boolean() {
            return Err(fail_as(
                "invalid",
                format!("fs.start: {k} must be a boolean"),
            ));
        }
        let allowed = match k.as_str() {
            "op" | "path" | "progress" | "after" => true,
            "data" | "create_dirs" => op == "write",
            "to" => op == "rename",
            "max_bytes" => op == "read",
            _ => false,
        };
        if !allowed {
            return Err(fail_as(
                "invalid",
                format!("fs.start: unknown option {k} for {op}"),
            ));
        }
    }
    let path = match op.as_str() {
        "read" | "list" | "stat" => shared(lua).path(&name),
        "write" | "remove" | "mkdir" | "rename" => writable(lua, &name)?,
        _ => return Err(fail_as("invalid", format!("fs.start: unknown op {op}"))),
    };
    let mut args = serde_json::json!({"path": path.to_string_lossy()});
    let request = match op.as_str() {
        "read" => Request::Read {
            path,
            max_bytes: opts
                .get::<Option<u64>>("max_bytes")?
                .unwrap_or(DEFAULT_MAX_BYTES),
        },
        "write" => {
            let data = match opts.get::<Value>("data")? {
                Value::String(s) => Channel::bytes(s.as_bytes().to_vec()),
                Value::UserData(u) if u.is::<LuaChannel>() => u.borrow::<LuaChannel>()?.0.clone(),
                _ => {
                    return Err(fail_as(
                        "invalid",
                        "write requires a string or byte channel",
                    ));
                }
            };
            Request::Write {
                path,
                data,
                create_dirs: opts.get::<Option<bool>>("create_dirs")?.unwrap_or(false),
            }
        }
        "list" => Request::List(path),
        "stat" => Request::Stat(path),
        "remove" => Request::DeleteFile(path),
        "rename" => {
            let to: String = opts.get("to")?;
            if to.is_empty() {
                return Err(fail_as("invalid", "rename requires a destination"));
            }
            let to = writable(lua, &to)?;
            args["to"] = to.to_string_lossy().into();
            Request::Rename { from: path, to }
        }
        "mkdir" => Request::CreateDir(path),
        _ => unreachable!(),
    };
    crate::effects::check(lua, "fs", &op, args)?;
    Ok(request)
}

fn ticket(lua: &Lua, job: Job) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("id", job.id())?;
    let handle = job.clone();
    t.set(
        "cancel",
        lua.create_function(move |_, _: Table| Ok(handle.cancel()))?,
    )?;
    let handle = job.clone();
    t.set(
        "pending",
        lua.create_function(move |_, _: Table| Ok(handle.pending()))?,
    )?;
    t.set(
        "progress",
        lua.create_function(move |_, _: Table| Ok(job.progress()))?,
    )?;
    Ok(t)
}

fn start(lua: &Lua, opts: Table) -> mlua::Result<(Table, u64, mlua::Function)> {
    let request = parse(lua, &opts)?;
    let s = shared(lua);
    let mut options = Options {
        after: opts.get("after")?,
        ..Default::default()
    };
    if opts.get::<Option<bool>>("progress")?.unwrap_or(false) {
        let ops = s.ops.clone();
        options.progress = Some(Box::new(move |_, _| ops.file_progress()));
    }
    let id = s.ops.id();
    let complete = s.ops.file_completion(id);
    let slot = Arc::new(Mutex::new(None));
    let result = slot.clone();
    let take = lua.create_function(move |lua, ()| {
        let output = slot
            .lock()
            .unwrap()
            .take()
            .ok_or_else(|| fail_as("invalid", "missing file result"))?;
        match output {
            Output::Data(channel) => LuaChannel(channel).into_lua(lua),
            Output::Done => Ok(Value::Boolean(true)),
            Output::Stat(m) => super::stat_table(lua, &m)?.into_lua(lua),
        }
    })?;
    let job = s
        .run
        .files
        .0
        .submit(request, options, move |answer| {
            complete(
                answer
                    .map(|out| {
                        *result.lock().unwrap() = Some(out);
                        kui_core::Value::Null
                    })
                    .map_err(|e| coded(e.code, e.message)),
            );
        })
        .map_err(|e| fail_as(e.code, e.message))?;
    Ok((ticket(lua, job)?, id, take))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::{self, Shared};
    use std::time::{Duration, Instant};

    fn drain(lua: &Lua, s: &Shared) {
        let start = Instant::now();
        while !lua.globals().get::<bool>("finished").unwrap() {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "file tasks timed out"
            );
            s.ops.wait_any(Duration::from_millis(20));
            modules::drain(lua).unwrap();
            assert!(s.errors.lock().unwrap().entries.is_empty());
        }
        assert!(s.ops.wait_idle(Duration::from_secs(1)));
        assert_eq!(lua.load("return kui.pending()").eval::<usize>().unwrap(), 0);
    }

    #[test]
    fn lua_tasks_receive_ordered_file_results_and_binary_channels() {
        let dir = tempfile::tempdir().unwrap();
        let s = Shared::new(dir.path().into(), None);
        let lua = Lua::new();
        modules::install(&lua, s.clone()).unwrap();
        lua.load(
            r#"
            local fs = kui.fs
            local bad, _, code = fs.try_start({op='remove',path='a',recursive=true}, function() end)
            assert(not bad and code == 'invalid')
            bad, _, code = fs.try_start({op='write',path='a',data='',create_dirs='false'}, function() end)
            assert(not bad and code == 'invalid')
            bad, _, code = fs.try_start({op='read',path='a',after=1}, function() end)
            assert(not bad and code == 'invalid')
            local previous, count = nil, 0
            local bytes = 'a\0\255b'
            local function schedule(req, n, check)
                if previous then req.after = previous.id end
                local job
                job = fs.start(req, function(ok, result, why)
                    count = count + 1
                    assert(n == count and not job:pending() and not job:cancel())
                    if check then check(ok, result, why, job) else assert(ok and result == true) end
                end)
                previous = job
            end
            schedule({op='mkdir',path='sub'}, 1)
            schedule({op='write',path='sub/a',data=bytes,progress=true}, 2, function(ok, _, _, job)
                local done, total = job:progress()
                assert(ok and done == #bytes and total == #bytes)
            end)
            schedule({op='read',path='sub/a'}, 3, function(ok, result)
                assert(ok and fs.bytes(result) == bytes)
                restored = result
            end)
            schedule({op='list',path='sub'}, 4, function(ok, result)
                assert(ok and #result == 1 and result:get(0, 'name') == 'a')
            end)
            schedule({op='stat',path='sub/a'}, 5, function(ok, result)
                assert(ok and result.file and result.size == #bytes)
            end)
            schedule({op='rename',path='sub/a',to='sub/b'}, 6)
            schedule({op='remove',path='sub/b'}, 7)
            schedule({op='stat',path='sub/b'}, 8, function(ok, _, why)
                assert(not ok and why == 'not_found')
                schedule({op='write',path='sub/c',data=restored}, 9, function(wrote)
                    assert(wrote)
                    finished = true
                end)
            end)
            assert(count == 0 and kui.pending() == 8)
        "#,
        )
        .exec()
        .unwrap();
        drain(&lua, &s);
        assert!(s.ops.take_frame(), "progress requested a host redraw");
        assert_eq!(
            std::fs::read(dir.path().join("sub/c")).unwrap(),
            b"a\0\xffb"
        );
        s.shutdown();
        s.run.cleanup();
    }

    #[test]
    fn queued_lua_cancel_is_delivered_once_while_the_owner_can_keep_working() {
        use std::sync::mpsc;
        let dir = tempfile::tempdir().unwrap();
        let s = Shared::new(dir.path().into(), None);
        let lua = Lua::new();
        modules::install(&lua, s.clone()).unwrap();
        let (tx, rx) = mpsc::channel();
        let first = s
            .run
            .files
            .0
            .submit(
                Request::Stat(dir.path().into()),
                Options::default(),
                move |_| {
                    rx.recv_timeout(Duration::from_secs(5)).unwrap();
                },
            )
            .unwrap();
        lua.globals().set("first", first.id()).unwrap();
        lua.load(
            r#"
            local job = kui.fs.start({ op='write', path='later', after=first, data='no' },
              function(ok, _, code)
                assert(not ok and code == 'cancelled' and not finished)
                finished = true
              end)
            assert(job:pending() and job:cancel() and not job:cancel())
            -- A task awaiting the file has yielded. Another can still run.
            local ran = false
            kui.spawn(function() ran = true end)
            assert(ran and not finished)
        "#,
        )
        .exec()
        .unwrap();
        tx.send(()).unwrap();
        drain(&lua, &s);
        assert!(!dir.path().join("later").exists());
        s.shutdown();
        s.run.cleanup();
    }
}
