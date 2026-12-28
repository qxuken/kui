//! Off-thread file operations for hosts, including the desktop Lua runner.
//! One service per run. Submitters share four workers, a dependency queue
//! and path reservations. Only the completion callback crosses back to the
//! host. It should post to the owner's inbox and return, never touch a UI.
//!
//! [`Job::cancel`] and the commit of a mutation race for the same state.
//! Once cancellation succeeds the destination cannot change. Replacing a
//! file writes a sibling temporary and publishes by rename only after all
//! bytes and permissions have been written and the file synced.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use kui_core::channel::{Channel, Column};

const CHUNK: usize = 1024 * 1024;
const WORKERS: usize = 4;
pub const DEFAULT_MAX_BYTES: u64 = 256 * 1024 * 1024;

/// A path is interpreted from the working directory at submission.
/// Hosts with an app directory resolve relative names before submitting.
pub enum Request {
    Read {
        path: PathBuf,
        max_bytes: u64,
    },
    Write {
        path: PathBuf,
        data: Channel,
        create_dirs: bool,
    },
    List(PathBuf),
    Stat(PathBuf),
    DeleteFile(PathBuf),
    Rename {
        from: PathBuf,
        to: PathBuf,
    },
    CreateDir(PathBuf),
}

/// Reads return a byte channel. Listings return a table with name, kind,
/// size and modified (Unix milliseconds) columns. Stat follows symlinks.
#[derive(Debug)]
pub enum Output {
    Data(Channel),
    Stat(fs::Metadata),
    Done,
}

/// A stable code for control flow and an explanation for the user.
#[derive(Debug)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
}

impl Error {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    fn cancelled() -> Self {
        Self::new("cancelled", "file operation cancelled")
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        use io::ErrorKind::*;
        let code = match error.kind() {
            NotFound => "not_found",
            PermissionDenied | ReadOnlyFilesystem => "denied",
            AlreadyExists => "exists",
            DirectoryNotEmpty => "not_empty",
            IsADirectory | NotADirectory | InvalidInput | InvalidFilename => "invalid",
            InvalidData => "encoding",
            TimedOut => "timeout",
            BrokenPipe => "closed",
            StorageFull | QuotaExceeded | FileTooLarge => "full",
            _ => "failed",
        };
        Self::new(code, error.to_string())
    }
}

/// A predecessor orders both execution and notification, even when it
/// fails. IDs belong to one service. A progress hook runs on the worker
/// after each chunk and must not block. The latest counts are always
/// available through [`Job::progress`].
#[derive(Default)]
pub struct Options {
    pub after: Option<u64>,
    pub progress: Option<Box<dyn Fn(u64, u64) + Send>>,
}

const RUNNING: u8 = 0;
const CANCELLED: u8 = 1;
const COMMITTING: u8 = 2;
const FINISHED: u8 = 3;

#[derive(Default)]
struct Status {
    phase: AtomicU8,
    done: AtomicU64,
    total: AtomicU64,
}

/// A cheap ticket. Dropping it does not cancel the job.
#[derive(Clone)]
pub struct Job {
    id: u64,
    status: Arc<Status>,
}

impl Job {
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Returns true only when this call prevented commitment.
    pub fn cancel(&self) -> bool {
        self.status
            .phase
            .compare_exchange(RUNNING, CANCELLED, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub fn pending(&self) -> bool {
        self.status.phase.load(Ordering::Acquire) != FINISHED
    }

    /// Bytes copied so far and expected bytes (zero when unknown). A list
    /// counts entries. Only a completion reports successful publication.
    pub fn progress(&self) -> (u64, u64) {
        (
            self.status.done.load(Ordering::Acquire),
            self.status.total.load(Ordering::Acquire),
        )
    }

    fn check(&self) -> Result<(), Error> {
        if self.status.phase.load(Ordering::Acquire) == CANCELLED {
            return Err(Error::cancelled());
        }
        Ok(())
    }

    fn commit(&self) -> Result<(), Error> {
        self.status
            .phase
            .compare_exchange(RUNNING, COMMITTING, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| Error::cancelled())
    }

    fn advanced(&self, options: &Options, done: u64) -> Result<(), Error> {
        self.status.done.store(done, Ordering::Release);
        if let Some(report) = &options.progress {
            report(done, self.progress().1);
        }
        self.check()
    }
}

struct Flight {
    job: Job,
    after: Option<u64>,
    paths: Vec<PathBuf>,
}

struct Task {
    id: Option<u64>,
    after: Option<u64>,
    run: Box<dyn FnOnce() + Send>,
}

#[derive(Default)]
struct State {
    closed: bool,
    workers: Vec<std::thread::JoinHandle<()>>,
    joiner: Option<std::thread::JoinHandle<()>>,
    joining: bool,
    next: u64,
    active: HashMap<u64, Flight>,
    queue: VecDeque<Task>,
}

#[derive(Default)]
struct Pool {
    state: Mutex<State>,
    ready: Condvar,
}

/// A lazy, bounded pool shared by every file user of a run.
#[derive(Default)]
pub struct FileService(Arc<Pool>);

impl FileService {
    /// An accepted job has exactly one notification, including on
    /// cancellation. Unrelated jobs have no relative completion order.
    pub fn submit(
        &self,
        request: Request,
        options: Options,
        complete: impl FnOnce(Result<Output, Error>) + Send + 'static,
    ) -> Result<Job, Error> {
        self.submit_with_id(request, options, move |_, result| complete(result))
    }

    /// Include the ticket ID when posting to a shared host inbox. A worker
    /// can finish before the submitting thread has received its ticket.
    pub fn submit_with_id(
        &self,
        mut request: Request,
        options: Options,
        complete: impl FnOnce(u64, Result<Output, Error>) + Send + 'static,
    ) -> Result<Job, Error> {
        let paths = request.prepare()?;
        let after = options.after;
        let mut state = self.0.state.lock().unwrap();
        if state.closed {
            return Err(Error::new("closed", "file service is shut down"));
        }
        if after.is_some_and(|id| id == 0 || id > state.next) {
            return Err(Error::new("invalid", "unknown file operation id"));
        }
        for (&id, flight) in &state.active {
            if flight.job.pending()
                && paths.iter().any(|a| {
                    flight
                        .paths
                        .iter()
                        .any(|b| a.starts_with(b) || b.starts_with(a))
                })
            {
                let mut predecessor = after;
                while let Some(prior) = predecessor {
                    if id == prior {
                        break;
                    }
                    predecessor = state.active.get(&prior).and_then(|p| p.after);
                }
                if predecessor.is_none() {
                    return Err(Error::new(
                        "busy",
                        "a file operation on this path is pending",
                    ));
                }
            }
        }
        self.ensure_worker(&mut state)?;
        state.next += 1;
        let id = state.next;
        let job = Job {
            id,
            status: Arc::default(),
        };
        state.active.insert(
            id,
            Flight {
                job: job.clone(),
                after,
                paths,
            },
        );
        let worker = job.clone();
        state.queue.push_back(Task {
            id: Some(id),
            after,
            run: Box::new(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    worker.check()?;
                    request.run(&worker, &options)
                }))
                .unwrap_or_else(|_| Err(Error::new("failed", "file operation panicked")));
                let phase = worker.status.phase.swap(FINISHED, Ordering::AcqRel);
                complete(
                    id,
                    if phase == CANCELLED {
                        Err(Error::cancelled())
                    } else {
                        result
                    },
                );
            }),
        });
        self.0.ready.notify_one();
        Ok(job)
    }

    /// Submit existing host-side read-only work (walks and batch reads)
    /// to the same workers. These closures have no ticket or dependencies.
    pub fn execute(&self, work: impl FnOnce() + Send + 'static) -> Result<(), Error> {
        let mut state = self.0.state.lock().unwrap();
        self.ensure_worker(&mut state)?;
        state.queue.push_back(Task {
            id: None,
            after: None,
            run: Box::new(work),
        });
        self.0.ready.notify_one();
        Ok(())
    }

    fn ensure_worker(&self, state: &mut State) -> Result<(), Error> {
        if state.closed {
            return Err(Error::new("closed", "file service is shut down"));
        }
        if state.workers.len() < WORKERS {
            let pool = self.0.clone();
            match std::thread::Builder::new()
                .name("kui-files".into())
                .spawn(move || pool.work())
            {
                Ok(handle) => state.workers.push(handle),
                Err(e) if state.workers.is_empty() => return Err(e.into()),
                Err(_) => {}
            }
        }
        Ok(())
    }

    /// Accepted requests whose completion callbacks have not yet returned.
    pub fn pending(&self) -> usize {
        self.0.state.lock().unwrap().active.len()
    }

    /// Stop accepting work and drain up to the budget. On timeout, cancel
    /// outstanding requests before returning false. A blocked syscall,
    /// committed change or legacy closure can finish later on its worker.
    /// A subsequent call can wait for those workers to leave. A successful
    /// drain also joins the threads before the host can unload its library.
    pub fn shutdown(&self, budget: Duration) -> bool {
        let start = Instant::now();
        let mut state = self.0.state.lock().unwrap();
        state.closed = true;
        self.0.ready.notify_all();
        // Leaving work() can still run arbitrary thread-local destructors.
        // Join off the caller's thread so their time counts against the
        // budget too. Keep one joiner across timeouts and concurrent waits.
        if !state.workers.is_empty() && state.joiner.is_none() {
            let pool = self.0.clone();
            let Ok(joiner) = std::thread::Builder::new()
                .name("kui-files-drain".into())
                .spawn(move || pool.join_workers())
            else {
                state.cancel_all();
                return false;
            };
            state.joiner = Some(joiner);
            state.joining = true;
        }
        while state.joining {
            let Some(left) = budget.checked_sub(start.elapsed()).filter(|d| !d.is_zero()) else {
                state.cancel_all();
                return false;
            };
            state = self.0.ready.wait_timeout(state, left).unwrap().0;
        }
        // The helper runs no user code and has released its last lock.
        // Confirm its exit too before any caller can unload the library.
        if let Some(joiner) = state.joiner.take() {
            let _ = joiner.join();
        }
        true
    }
}

impl State {
    fn cancel_all(&self) {
        for flight in self.active.values() {
            flight.job.cancel();
        }
    }
}

impl Drop for FileService {
    fn drop(&mut self) {
        // Dropping without a drain detaches workers. No waiter remains.
        let mut state = self.0.state.lock().unwrap();
        state.closed = true;
        state.cancel_all();
        self.0.ready.notify_all();
    }
}

impl Pool {
    fn join_workers(&self) {
        let workers = std::mem::take(&mut self.state.lock().unwrap().workers);
        for worker in workers {
            let _ = worker.join();
        }
        let mut state = self.state.lock().unwrap();
        state.joining = false;
        self.ready.notify_all();
    }

    fn work(&self) {
        let mut state = self.state.lock().unwrap();
        loop {
            if let Some(pos) = state
                .queue
                .iter()
                .position(|t| t.after.is_none_or(|id| !state.active.contains_key(&id)))
            {
                let task = state.queue.remove(pos).unwrap();
                drop(state);
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task.run));
                state = self.state.lock().unwrap();
                if let Some(id) = task.id {
                    state.active.remove(&id);
                    self.ready.notify_all();
                }
            } else if state.closed && state.queue.is_empty() {
                return;
            } else {
                state = self.ready.wait(state).unwrap();
            }
        }
    }
}

mod files;
#[cfg(test)]
mod tests;
