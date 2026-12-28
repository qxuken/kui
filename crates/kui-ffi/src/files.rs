//! File jobs have one owner per run. Only owned Rust data crosses threads.
//! The owner keeps tickets until delivery and drains the inbox on each wake.
use super::*;
use kui_core::channel::Channel;
use kui_native::system::io::{
    DEFAULT_MAX_BYTES, Error, FileService, Job, Options, Output, Request,
};
use std::collections::HashMap;
use std::ptr::null_mut;
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

#[derive(Default)]
struct Inbox {
    ready: VecDeque<(u64, Result<Output, Error>)>,
    #[cfg(feature = "runner")]
    wake: Option<kui_native::Waker>,
}

/// An opaque file pool with a single consumer. No worker holds a C pointer.
#[derive(Default)]
pub struct KuiFiles {
    pool: FileService,
    jobs: HashMap<u64, Job>,
    inbox: Arc<Mutex<Inbox>>,
}

fn invalid(message: &str) -> Error {
    Error {
        code: "invalid",
        message: message.into(),
    }
}

fn request(value: &Value, data: Option<&KuiChannel>) -> Result<(Request, Options), Error> {
    let text = |key| match value.get(key) {
        Some(Value::Str(s)) if !s.is_empty() && !s.contains('\0') => Ok(s.as_str()),
        _ => Err(invalid(&format!("expected nonempty {key} string"))),
    };
    let after = match value.get("after") {
        None => None,
        Some(Value::Int(id)) if *id > 0 => Some(*id as u64),
        _ => return Err(invalid("expected positive after ID")),
    };
    let path = text("path")?.into();
    let request = match text("op")? {
        "read" => Request::Read {
            path,
            max_bytes: match value.get("max_bytes") {
                None => DEFAULT_MAX_BYTES,
                Some(Value::Int(n)) if *n >= 0 => *n as u64,
                _ => return Err(invalid("expected nonnegative max_bytes")),
            },
        },
        "write" => Request::Write {
            path,
            data: data
                .ok_or_else(|| invalid("write needs a byte channel"))?
                .0
                .clone(),
            create_dirs: match value.get("create_dirs") {
                None => false,
                Some(Value::Bool(b)) => *b,
                _ => return Err(invalid("expected boolean create_dirs")),
            },
        },
        "list" => Request::List(path),
        "stat" => Request::Stat(path),
        "remove" => Request::DeleteFile(path),
        "rename" => Request::Rename {
            from: path,
            to: text("to")?.into(),
        },
        "mkdir" => Request::CreateDir(path),
        _ => return Err(invalid("unknown file operation")),
    };
    Ok((
        request,
        Options {
            after,
            progress: None,
        },
    ))
}

impl KuiFiles {
    fn start(&mut self, value: &Value, data: Option<&KuiChannel>) -> Result<u64, Error> {
        let (request, options) = request(value, data)?;
        let inbox = Arc::downgrade(&self.inbox);
        let job = self
            .pool
            .submit_with_id(request, options, move |id, result| {
                if let Some(inbox) = inbox.upgrade() {
                    let mut inbox = inbox.lock().unwrap();
                    inbox.ready.push_back((id, result));
                    #[cfg(feature = "runner")]
                    if inbox.ready.len() == 1
                        && let Some(w) = &inbox.wake
                    {
                        w.wake();
                    }
                }
            })?;
        let id = job.id();
        self.jobs.insert(id, job);
        Ok(id)
    }
}

fn failure(e: Error) -> Value {
    Value::Map(vec![
        ("ok".into(), Value::Bool(false)),
        ("code".into(), Value::Str(e.code.into())),
        ("message".into(), Value::Str(e.message)),
    ])
}

fn answer(result: Result<Output, Error>) -> (Value, Option<Channel>) {
    let mut entries = vec![("ok".into(), Value::Bool(true))];
    let mut data = None;
    match result {
        Err(e) => return (failure(e), None),
        Ok(Output::Done) => {}
        Ok(Output::Data(ch)) => data = Some(ch),
        Ok(Output::Stat(meta)) => {
            let kind = if meta.is_file() {
                "file"
            } else if meta.is_dir() {
                "dir"
            } else {
                "other"
            };
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as i64);
            entries.extend([
                ("kind".into(), Value::Str(kind.into())),
                ("size".into(), Value::Int(meta.len() as i64)),
                ("modified".into(), Value::Int(modified)),
            ]);
        }
    }
    (Value::Map(entries), data)
}

/// Clone the optional runner waker. With NULL the host polls its own loop.
#[unsafe(no_mangle)]
pub extern "C" fn kui_files_new(wake: *const KuiWaker) -> *mut KuiFiles {
    guard(null_mut(), || {
        let files = KuiFiles::default();
        #[cfg(feature = "runner")]
        if let Some(w) = unsafe { wake.as_ref() } {
            files.inbox.lock().unwrap().wake = Some(w.0.clone());
        }
        #[cfg(not(feature = "runner"))]
        let _ = wake;
        Box::into_raw(Box::new(files))
    })
}

/// Accept a request or return zero and an optional owned error map.
#[unsafe(no_mangle)]
pub extern "C" fn kui_files_start(
    files: *mut KuiFiles,
    request: *const KuiValue,
    data: *const KuiChannel,
    error: *mut *mut KuiValue,
) -> u64 {
    guard(0, || {
        let error = unsafe { error.as_mut() };
        let result = match unsafe { (files.as_mut(), request.as_ref()) } {
            (Some(f), Some(v)) => f.start(&v.0, unsafe { data.as_ref() }),
            _ => Err(invalid("missing file service or request")),
        };
        if let Some(out) = error {
            *out = null_mut();
            if let Err(e) = result {
                *out = Box::into_raw(Box::new(KuiValue(failure(e))));
                return 0;
            }
        }
        result.unwrap_or(0)
    })
}

/// Consume one reply. The caller owns both outputs. Zero means empty.
#[unsafe(no_mangle)]
pub extern "C" fn kui_files_poll(
    files: *mut KuiFiles,
    result: *mut *mut KuiValue,
    data: *mut *mut KuiChannel,
) -> u64 {
    guard(0, || {
        let mut result = unsafe { result.as_mut() };
        let mut data = unsafe { data.as_mut() };
        if let Some(p) = &mut result {
            **p = null_mut();
        }
        if let Some(p) = &mut data {
            **p = null_mut();
        }
        let Some(files) = (unsafe { files.as_mut() }) else {
            return 0;
        };
        let Some((id, reply)) = files.inbox.lock().unwrap().ready.pop_front() else {
            return 0;
        };
        files.jobs.remove(&id);
        let (value, channel) = answer(reply);
        if let Some(out) = result {
            *out = Box::into_raw(Box::new(KuiValue(value)));
        }
        if let (Some(out), Some(ch)) = (data, channel) {
            *out = Box::into_raw(Box::new(KuiChannel(ch)));
        }
        id
    })
}

/// True only if this call prevented commitment.
#[unsafe(no_mangle)]
pub extern "C" fn kui_files_cancel(files: *const KuiFiles, id: u64) -> bool {
    guard(false, || {
        unsafe { files.as_ref() }
            .and_then(|f| f.jobs.get(&id))
            .is_some_and(Job::cancel)
    })
}

/// Counts are available until the poll that consumes this ID.
#[unsafe(no_mangle)]
pub extern "C" fn kui_files_progress(
    files: *const KuiFiles,
    id: u64,
    done: *mut u64,
    total: *mut u64,
) -> bool {
    guard(false, || {
        let Some(job) = (unsafe { files.as_ref() }).and_then(|f| f.jobs.get(&id)) else {
            return false;
        };
        let (d, t) = job.progress();
        if let Some(out) = unsafe { done.as_mut() } {
            *out = d;
        }
        if let Some(out) = unsafe { total.as_mut() } {
            *out = t;
        }
        true
    })
}

/// Close submission, wait up to the budget and cancel on timeout. Poll remains valid.
#[unsafe(no_mangle)]
pub extern "C" fn kui_files_shutdown(files: *const KuiFiles, ms: u32) -> bool {
    guard(false, || {
        unsafe { files.as_ref() }.is_some_and(|f| f.pool.shutdown(Duration::from_millis(ms.into())))
    })
}

/// Retire delivery before dropping the pool, including after a timeout.
#[unsafe(no_mangle)]
pub extern "C" fn kui_files_free(files: *mut KuiFiles) {
    guard((), || {
        if !files.is_null() {
            let files = unsafe { Box::from_raw(files) };
            #[cfg(feature = "runner")]
            {
                files.inbox.lock().unwrap().wake = None;
            }
            drop(files);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn ask(op: &str, path: &str) -> KuiValue {
        KuiValue(Value::map([("op", op.into()), ("path", path.into())]))
    }

    fn poll(f: *mut KuiFiles, id: u64) -> (Value, *mut KuiChannel) {
        let (mut result, mut data) = (null_mut(), null_mut());
        assert_eq!(kui_files_poll(f, &mut result, &mut data), id);
        assert!(!result.is_null());
        (unsafe { Box::from_raw(result) }.0, data)
    }

    // Occupy all workers so a cancellation or retirement is deterministic.
    fn pause(f: *mut KuiFiles) -> Vec<mpsc::Sender<()>> {
        (0..4)
            .map(|_| {
                let (send, receive) = mpsc::channel();
                unsafe { &*f }
                    .pool
                    .execute(move || {
                        let _ = receive.recv();
                    })
                    .unwrap();
                send
            })
            .collect()
    }

    #[test]
    fn cancellation_timeout_and_retirement() {
        for cancel in [true, false] {
            let f = kui_files_new(null_mut());
            let gate = pause(f);
            let stat = ask("stat", ".");
            let id = kui_files_start(f, &stat, null_mut(), null_mut());
            assert_ne!(id, 0);
            if cancel {
                assert!(kui_files_cancel(f, id));
            }
            assert!(!kui_files_shutdown(f, 0));
            assert!(!kui_files_cancel(f, id));
            let mut e = null_mut();
            assert_eq!(kui_files_start(f, &stat, null_mut(), &mut e), 0);
            assert_eq!(
                unsafe { Box::from_raw(e) }.0.get("code").unwrap().as_str(),
                Some("closed")
            );
            drop(gate);
            assert!(kui_files_shutdown(f, 5000));
            let (reply, data) = poll(f, id);
            assert_eq!(reply.get("code").unwrap().as_str(), Some("cancelled"));
            assert!(data.is_null());
            assert_eq!(kui_files_poll(f, null_mut(), null_mut()), 0);
            kui_files_free(f);
        }
        let f = kui_files_new(null_mut());
        let gate = pause(f);
        let inbox = Arc::downgrade(&unsafe { &*f }.inbox);
        assert_ne!(
            kui_files_start(f, &ask("stat", "."), null_mut(), null_mut()),
            0
        );
        kui_files_free(f);
        assert!(inbox.upgrade().is_none());
        drop(gate);
    }

    #[test]
    fn binary_channel_survives_submitter_and_service() {
        let root = std::env::temp_dir().join(format!("kui-ffi-files-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let dir = root.join("jobs");
        let file = dir.join("binary");
        let dest = dir.join("renamed");
        let f = kui_files_new(null_mut());
        let bytes = [0u8, 255, 42];
        let mut after = 0;
        let mut start = |op: &str, path: &std::path::Path| {
            let mut req = ask(op, path.to_str().unwrap());
            let Value::Map(args) = &mut req.0 else {
                unreachable!()
            };
            if after != 0 {
                args.push(("after".into(), Value::Int(after)));
            }
            if op == "rename" {
                args.push(("to".into(), dest.to_str().unwrap().into()));
            }
            let data = if op == "write" {
                kui_channel_bytes(bytes.as_ptr(), bytes.len())
            } else {
                null_mut()
            };
            let id = kui_files_start(f, &req, data, null_mut());
            kui_channel_free(data);
            assert_ne!(id, 0, "{op}");
            after = id as i64;
            id
        };
        let mkdir = start("mkdir", &dir);
        let write = start("write", &file);
        let id = start("read", &file);
        let rename = start("rename", &file);
        let list = start("list", &dir);
        let stat = start("stat", &dest);
        let remove = start("remove", &dest);
        assert!(kui_files_shutdown(f, 5000));
        std::fs::remove_dir(dir).unwrap();
        std::fs::remove_dir(root).unwrap();
        let done_ok = |id| {
            let (value, ch) = poll(f, id);
            assert_eq!(value.get("ok"), Some(&Value::Bool(true)), "{value:?}");
            assert!(ch.is_null());
            value
        };
        done_ok(mkdir);
        done_ok(write);
        let (mut done, mut total) = (0, 0);
        assert!(kui_files_progress(f, id, &mut done, &mut total));
        assert_eq!((done, total), (3, 3));
        let (result, ch) = poll(f, id);
        assert_eq!(result.get("ok"), Some(&Value::Bool(true)));
        assert!(!kui_files_progress(f, id, &mut done, &mut total));
        done_ok(rename);
        let (_, table) = poll(f, list);
        assert_eq!(kui_channel_len(table), 1);
        assert!(kui_channel_get_bytes(table, null_mut()).is_null());
        kui_channel_free(table);
        assert_eq!(done_ok(stat).get("size"), Some(&Value::Int(3)));
        done_ok(remove);
        assert_eq!(kui_files_poll(f, null_mut(), null_mut()), 0);
        kui_files_free(f);
        let mut len = 0;
        let p = kui_channel_get_bytes(ch, &mut len);
        assert_eq!(len, bytes.len());
        assert_eq!(unsafe { std::slice::from_raw_parts(p, len) }, bytes);
        kui_channel_free(ch);
    }

    #[cfg(feature = "runner")]
    #[test]
    fn failure_wakes_a_sleeping_runner() {
        struct Host;
        impl kui_native::App for Host {
            fn view(&mut self, _: &mut kui_native::Ui<'_>) {}
        }
        let mut runner = kui_native::app("files").open_headless(Host, 100., 80., 1.);
        runner.turn();
        assert!(runner.idle());
        let w = Box::into_raw(Box::new(KuiWaker(runner.waker())));
        let f = kui_files_new(w);
        kui_waker_free(w);
        let id = kui_files_start(
            f,
            &ask("stat", "./nonexistent-kui-file/subdir"),
            null_mut(),
            null_mut(),
        );
        assert_ne!(id, 0);
        assert!(kui_files_shutdown(f, 5000));
        assert!(!runner.idle());
        let before = runner.frames();
        runner.turn();
        assert!(runner.frames() > before);
        let (reply, data) = poll(f, id);
        assert_eq!(reply.get("code").unwrap().as_str(), Some("not_found"));
        assert!(data.is_null());
        kui_files_free(f);
    }
}
