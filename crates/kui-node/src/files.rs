//! Private bridge for the JS FileService. Each active burst owns a single
//! wake function. Only the empty-to-nonempty transition posts to libuv.
//! Workers leave channels in Rust and the owning JS thread wraps them.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use kui_native::system::io::{
    DEFAULT_MAX_BYTES, Error, FileService, Job, Options, Output, Request,
};
use napi::bindgen_prelude::{ClassInstance, Env, External, Function, Object, Uint8Array};
use napi::threadsafe_function::ThreadsafeFunctionCallMode;
use napi_derive::napi;
use serde_json::{Value, json};

use crate::{Result, channel::Channel, err};

type Wake = Box<dyn Fn() + Send>;

#[derive(Default)]
struct Inbox {
    results: VecDeque<(u64, std::result::Result<Output, Error>)>,
    wake: Option<Wake>,
}

#[derive(Default)]
pub struct Owner {
    files: FileService,
    inbox: Arc<Mutex<Inbox>>,
}

impl Drop for Owner {
    fn drop(&mut self) {
        // Environment teardown may retire an owner with work still in
        // flight. Workers hold only a Weak inbox and never touch this owner.
        self.inbox.lock().unwrap().wake = None;
    }
}

fn wake<const WEAK: bool>(callback: Function<'_, (), ()>) -> Result<Wake> {
    let notify = callback
        .build_threadsafe_function::<()>()
        .callee_handled::<false>()
        .weak::<WEAK>()
        .build()?;
    Ok(Box::new(move || {
        notify.call((), ThreadsafeFunctionCallMode::NonBlocking);
    }))
}

#[napi(skip_typescript)]
pub fn file_owner() -> External<Owner> {
    External::new(Owner::default())
}

fn request(opts: &Object) -> Result<Request> {
    let path = |field| {
        opts.get::<String>(field)?
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from)
            .ok_or_else(|| err("[invalid] expected a file path"))
    };
    let from = path("path")?;
    Ok(match opts.get::<String>("op")?.as_deref() {
        Some("write") => {
            let data = if let Some(channel) = opts.get::<ClassInstance<Channel>>("channel")? {
                channel.inner.clone()
            } else if let Some(text) = opts.get::<String>("text")? {
                kui_core::channel::Channel::bytes(text.into_bytes())
            } else {
                let bytes = opts
                    .get::<Uint8Array>("data")?
                    .ok_or_else(|| err("[invalid] write requires data"))?;
                kui_core::channel::Channel::bytes(bytes.to_vec())
            };
            Request::Write {
                path: from,
                data,
                create_dirs: opts.get::<bool>("createDirs")?.unwrap_or_default(),
            }
        }
        Some("read") => Request::Read {
            path: from,
            max_bytes: opts
                .get::<f64>("maxBytes")?
                .map_or(DEFAULT_MAX_BYTES, |n| n as u64),
        },
        Some("list") => Request::List(from),
        Some("stat") => Request::Stat(from),
        Some("mkdir") => Request::CreateDir(from),
        Some("remove") => Request::DeleteFile(from),
        Some("rename") => Request::Rename {
            from,
            to: path("to")?,
        },
        _ => return Err(err("[invalid] unknown file operation")),
    })
}

#[napi(skip_typescript)]
pub fn file_start(
    owner: &External<Owner>,
    opts: Object,
    callback: Function<'_, (), ()>,
) -> Result<External<Job>> {
    let request = request(&opts)?;
    let options = Options {
        after: opts.get::<f64>("after")?.map(|n| n as u64),
        ..Options::default()
    };
    let inbox = Arc::downgrade(&owner.inbox);
    // Creating the wake can run Node async hooks. Keep that outside
    // the lock and retain it only when submission succeeds.
    let first = owner.inbox.lock().unwrap().wake.is_none();
    let notify = first.then(|| wake::<false>(callback)).transpose()?;
    let mut state = owner.inbox.lock().unwrap();
    let job = owner
        .files
        .submit_with_id(request, options, move |id, result| {
            let Some(inbox) = inbox.upgrade() else { return };
            let mut state = inbox.lock().unwrap();
            state.results.push_back((id, result));
            if state.results.len() == 1
                && let Some(wake) = &state.wake
            {
                wake();
            }
        })
        .map_err(|e| err(e.to_string()))?;
    if state.wake.is_none() {
        state.wake = notify;
    }
    Ok(External::new(job))
}

#[napi(skip_typescript)]
pub fn file_job(job: &External<Job>) -> Value {
    let (done, total) = job.progress();
    json!({"id":job.id(), "pending":job.pending(), "done":done, "total":total})
}

#[napi(skip_typescript)]
pub fn file_cancel(job: &External<Job>) -> bool {
    job.cancel()
}

#[napi(skip_typescript)]
pub fn file_next(env: Env, owner: &External<Owner>) -> Result<Option<Object<'static>>> {
    let Some((id, answer)) = owner.inbox.lock().unwrap().results.pop_front() else {
        return Ok(None);
    };
    let mut out = Object::new(&env)?;
    out.set("id", id as f64)?;
    match answer {
        Ok(Output::Done) => out.set("value", true)?,
        Ok(Output::Data(inner)) => out.set("value", Channel { inner })?,
        Ok(Output::Stat(meta)) => {
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs_f64() * 1000.);
            out.set(
                "value",
                json!({
                    "file":meta.is_file(), "dir":meta.is_dir(), "size":meta.len(),
                    "modified":modified, "readonly":meta.permissions().readonly()
                }),
            )?;
        }
        Err(e) => {
            out.set("code", e.code)?;
            out.set("message", e.message)?;
        }
    }
    Ok(Some(out))
}

#[napi(skip_typescript)]
pub fn file_idle(owner: &External<Owner>) {
    owner.inbox.lock().unwrap().wake = None;
}

#[napi(skip_typescript)]
pub fn file_stop(owner: &External<Owner>, late: Option<Function<'_, (), ()>>) -> Result<()> {
    // Never join a blocked filesystem call on the JS thread. After a
    // timeout, keep delivering answers while the loop is otherwise alive.
    owner.files.shutdown(Duration::ZERO);
    let notify = late.map(wake::<true>).transpose()?;
    owner.inbox.lock().unwrap().wake = notify;
    Ok(())
}
