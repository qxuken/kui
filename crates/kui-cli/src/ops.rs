//! What a waiting call waits on (ADR 0064, decision 4): an operation the
//! Rust side runs on another thread and answers by id. The answer goes in
//! the inbox, the loop is woken, and the Lua side resumes the task that
//! waited on that id — or, outside a task, the caller blocks on the inbox
//! until its own answer is there.
//!
//! One `Ops` per Lua state: the app's, woken through the window's (or the
//! headless runner's) `Waker`, and each worker's, woken by its own
//! condition variable.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use kui_core::Value;

/// An operation's answer: a plain value, or what went wrong.
pub type Answer = Result<Value, String>;

/// Something that arrived for the Lua state besides an answer: a message a
/// worker dispatched, a request the server took, a file that changed.
pub enum Inbound {
    Dispatch(Value),
    WorkerDispatch {
        from: u64,
        msg: kui_lua::QueuedValue,
    },
    /// A request the server took: the handler runs as a task.
    Request {
        server: u64,
        id: u64,
        req: Value,
    },
    /// A worker's state changed: it threw, or its module returned.
    WorkerExit {
        id: u64,
        error: Option<String>,
    },
    /// A message for a worker's `on_message`, from the app.
    Message(kui_lua::QueuedValue),
}

#[derive(Default)]
struct Inbox {
    active: usize,
    answers: VecDeque<(u64, Answer)>,
    inbound: VecDeque<Inbound>,
}

/// How the loop that owns the Lua state is told something arrived.
pub type Wake = Box<dyn Fn() + Send + Sync>;

type Observer = dyn Fn(&str, u64, Option<&Value>) + Send + Sync;

struct Inner {
    next: AtomicU64,
    closed: AtomicBool,
    inbox: Mutex<Inbox>,
    ready: Condvar,
    wake: Mutex<Option<Wake>>,
    observer: Mutex<Option<Box<Observer>>>,
    /// The owning loop is draining the inbox and the dispatch queue right
    /// now: a dispatch queued from Lua meanwhile is drained before the
    /// drain returns, so it rings nothing (`queued`).
    draining: AtomicBool,
    dispatch: AtomicBool,
    frame: AtomicBool,
}

/// The inbox of one Lua state; cheap to clone into the threads that answer.
#[derive(Clone)]
pub struct Ops(Arc<Inner>);

impl Default for Ops {
    fn default() -> Self {
        Ops(Arc::new(Inner {
            next: AtomicU64::new(1),
            closed: AtomicBool::new(false),
            inbox: Mutex::new(Inbox::default()),
            ready: Condvar::new(),
            wake: Mutex::new(None),
            observer: Mutex::new(None),
            draining: AtomicBool::new(false),
            dispatch: AtomicBool::new(false),
            frame: AtomicBool::new(false),
        }))
    }
}

impl Ops {
    /// A fresh id for an operation about to start.
    pub fn id(&self) -> u64 {
        let id = self.0.next.fetch_add(1, Ordering::Relaxed);
        if let Some(f) = self.0.observer.lock().unwrap().as_ref() {
            f("operation", id, None);
        }
        id
    }

    pub fn wait_idle(&self, timeout: std::time::Duration) -> bool {
        let start = std::time::Instant::now();
        let mut inbox = self.0.inbox.lock().unwrap();
        while inbox.active > 0 {
            let Some(left) = timeout.checked_sub(start.elapsed()) else {
                return false;
            };
            inbox = self.0.ready.wait_timeout(inbox, left).unwrap().0;
        }
        true
    }
    pub fn same_state(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn close(&self) {
        let mut inbox = self.0.inbox.lock().unwrap();
        inbox.inbound.clear();
        inbox.answers.clear();
        self.0.closed.store(true, Ordering::Relaxed);
        drop(inbox);
        self.ring();
    }
    pub fn closed(&self) -> bool {
        self.0.closed.load(Ordering::Relaxed)
    }
    pub fn observe(&self, f: impl Fn(&str, u64, Option<&Value>) + Send + Sync + 'static) {
        *self.0.observer.lock().unwrap() = Some(Box::new(f));
    }
    pub fn try_answer(&self, id: u64) -> Option<Answer> {
        let mut inbox = self.0.inbox.lock().unwrap();
        inbox
            .answers
            .iter()
            .position(|(i, _)| *i == id)
            .map(|i| inbox.answers.remove(i).unwrap().1)
    }
    /// What rings the owning loop: the window's waker, set once it exists.
    pub fn set_wake(&self, wake: Wake) {
        *self.0.wake.lock().unwrap() = Some(wake);
    }

    fn ring(&self) {
        self.0.ready.notify_all();
        if let Some(w) = self.0.wake.lock().unwrap().as_ref() {
            w();
        }
    }

    /// Answers operation `id`, from any thread.
    pub fn answer(&self, id: u64, answer: Answer) {
        if let Some(f) = self.0.observer.lock().unwrap().as_ref() {
            match &answer {
                Ok(v) => f("answer", id, Some(v)),
                Err(e) => f("error", id, Some(&Value::Str(e.clone()))),
            }
        }
        let mut inbox = self.0.inbox.lock().unwrap();
        if self.closed() {
            return;
        }
        let wake = inbox.answers.is_empty() && inbox.inbound.is_empty();
        inbox.answers.push_back((id, answer));
        drop(inbox);
        // One host wake covers a burst. A blocking caller, however, may
        // be waiting for a specific answer anywhere in the queue.
        if wake {
            self.ring();
        } else {
            self.0.ready.notify_all();
        }
    }

    /// Leaves something for the Lua state, from any thread.
    pub fn send(&self, msg: Inbound) {
        let mut inbox = self.0.inbox.lock().unwrap();
        if self.closed() {
            return;
        }
        let wake = inbox.answers.is_empty() && inbox.inbound.is_empty();
        inbox.inbound.push_back(msg);
        drop(inbox);
        if wake {
            self.ring();
        }
    }

    /// External signals (watcher, shutdown) can race a drain.
    pub fn poke(&self) {
        self.ring();
    }

    /// Only the owner can enqueue Lua-local work. Dispatch during a drain
    /// runs in that same turn, and its wake already covers the next view.
    pub fn queued(&self, frame: bool) {
        if frame {
            self.0.frame.store(true, Ordering::Relaxed);
        }
        if !self.0.draining.load(Ordering::Relaxed) {
            if !frame {
                self.0.dispatch.store(true, Ordering::Relaxed);
            }
            self.ring();
        }
    }

    pub fn take_frame(&self) -> bool {
        self.0.frame.swap(false, Ordering::Relaxed)
    }

    pub fn needs_drain(&self) -> bool {
        if self.0.dispatch.swap(false, Ordering::Relaxed) {
            return true;
        }
        let inbox = self.0.inbox.lock().unwrap();
        !inbox.answers.is_empty() || !inbox.inbound.is_empty()
    }

    /// Marks the owning loop draining until the guard drops (see `queued`).
    pub fn draining(&self) -> Draining<'_> {
        let was = self.0.draining.swap(true, Ordering::Relaxed);
        Draining { ops: self, was }
    }

    /// Everything that arrived since the last call.
    pub fn take(&self) -> (Vec<(u64, Answer)>, VecDeque<Inbound>) {
        self.take_batch(usize::MAX)
    }

    pub fn take_batch(&self, limit: usize) -> (Vec<(u64, Answer)>, VecDeque<Inbound>) {
        let mut inbox = self.0.inbox.lock().unwrap();
        let answers = inbox.answers.len().min(limit);
        let inbound = inbox.inbound.len().min(limit);
        (
            if answers == inbox.answers.len() {
                std::mem::take(&mut inbox.answers).into()
            } else {
                inbox.answers.drain(..answers).collect()
            },
            if inbound == inbox.inbound.len() {
                std::mem::take(&mut inbox.inbound)
            } else {
                inbox.inbound.drain(..inbound).collect()
            },
        )
    }

    /// Blocks until operation `id` is answered, leaving every other answer
    /// where it is: a waiting call made outside a task.
    pub fn block_on(&self, id: u64) -> Answer {
        let mut inbox = self.0.inbox.lock().unwrap();
        loop {
            if self.closed() {
                return Err("[closed] app run ended".into());
            }
            if let Some(i) = inbox.answers.iter().position(|(a, _)| *a == id) {
                return inbox.answers.remove(i).unwrap().1;
            }
            inbox = self.0.ready.wait(inbox).unwrap();
        }
    }

    /// An idle worker has no polling deadline. Both messages and close
    /// signal the same condition under the inbox lock.
    pub fn wait_for_work(&self) {
        let mut inbox = self.0.inbox.lock().unwrap();
        while !self.closed()
            && !self.0.dispatch.load(Ordering::Relaxed)
            && inbox.answers.is_empty()
            && inbox.inbound.is_empty()
        {
            inbox = self.0.ready.wait(inbox).unwrap();
        }
    }

    /// Blocks until anything arrives or `timeout` passes: a worker's idle.
    pub fn wait_any(&self, timeout: std::time::Duration) {
        let inbox = self.0.inbox.lock().unwrap();
        if !self.closed() && inbox.answers.is_empty() && inbox.inbound.is_empty() {
            let _ = self.0.ready.wait_timeout(inbox, timeout);
        }
    }
}

/// Runs `work` on a thread of its own and answers `id` with what it
/// returns: the shape of every blocking call (a request, a process, a
/// sleep) the modules make.
pub fn run(ops: &Ops, id: u64, work: impl FnOnce() -> Answer + Send + 'static) {
    let target = ops.clone();
    background(ops, move || answer_job(&target, id, work));
}

fn answer_job(ops: &Ops, id: u64, work: impl FnOnce() -> Answer) {
    let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err("[failed] operation panicked".into()));
    ops.answer(id, answer);
}

struct Active(Ops);
impl Active {
    fn new(ops: &Ops) -> Self {
        ops.0.inbox.lock().unwrap().active += 1;
        Self(ops.clone())
    }
}
impl Drop for Active {
    fn drop(&mut self) {
        let inner = &self.0.0;
        let mut inbox = inner.inbox.lock().unwrap();
        inbox.active -= 1;
        if inbox.active == 0 {
            inner.ready.notify_all();
        }
    }
}

/// Stream readers and subprocess waiters need independent progress.
pub fn background(ops: &Ops, work: impl FnOnce() + Send + 'static) {
    background_owned(Some(ops), work)
}

/// Detached subprocesses may outlive the run and must not delay shutdown.
pub fn background_owned(owner: Option<&Ops>, work: impl FnOnce() + Send + 'static) {
    let active = owner.map(Active::new);
    std::thread::spawn(move || {
        let _active = active;
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
    });
}

type FileJob = Box<dyn FnOnce() + Send>;

/// Shared per run, only for directory walks and batch reads. Do not
/// schedule subprocess pipes, HTTP handlers or SQLite waits here.
#[derive(Default)]
pub struct FileJobs(Mutex<Option<FileThreads>>);
struct FileThreads {
    send: std::sync::mpsc::Sender<FileJob>,
    recv: Arc<Mutex<std::sync::mpsc::Receiver<FileJob>>>,
    threads: Vec<std::thread::JoinHandle<()>>,
}
impl FileJobs {
    pub fn submit(&self, ops: &Ops, id: u64, work: impl FnOnce() -> Answer + Send + 'static) {
        let mut pool = self.0.lock().unwrap();
        let pool = pool.get_or_insert_with(|| {
            let (send, recv) = std::sync::mpsc::channel();
            FileThreads {
                send,
                recv: Arc::new(Mutex::new(recv)),
                threads: Vec::new(),
            }
        });
        if pool.threads.len() < 4 {
            let recv = pool.recv.clone();
            let thread = std::thread::Builder::new()
                .name("kui-files".into())
                .spawn(move || {
                    loop {
                        let job = recv.lock().unwrap().recv();
                        let Ok(job) = job else {
                            break;
                        };
                        job();
                    }
                });
            match thread {
                Ok(handle) => pool.threads.push(handle),
                Err(error) if pool.threads.is_empty() => {
                    ops.answer(id, Err(error.to_string()));
                    return;
                }
                Err(_) => {}
            }
        }
        let active = Active::new(ops);
        let _ = pool.send.send(Box::new(move || {
            if !active.0.closed() {
                answer_job(&active.0, id, work);
            }
        }));
    }
    pub fn shutdown(&self) {
        if let Some(FileThreads { send, threads, .. }) = self.0.lock().unwrap().take() {
            drop(send);
            for thread in threads {
                let _ = thread.join();
            }
        }
    }
}

/// [`Ops::draining`]'s guard: the flag as it was, put back when dropped.
pub struct Draining<'a> {
    ops: &'a Ops,
    was: bool,
}

impl Drop for Draining<'_> {
    fn drop(&mut self) {
        self.ops.0.draining.store(self.was, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::time::Duration;

    #[test]
    fn concurrent_close_and_last_completion_release_waiters() {
        let ops = Ops::default();
        let gate = Arc::new(Barrier::new(3));
        let work = gate.clone();
        background(&ops, move || {
            work.wait();
        });
        let waiter = ops.clone();
        let ready = gate.clone();
        let blocked = std::thread::spawn(move || {
            ready.wait();
            waiter.block_on(1)
        });
        gate.wait();
        ops.close();
        assert!(ops.wait_idle(Duration::from_secs(2)));
        assert!(blocked.join().unwrap().unwrap_err().contains("closed"));
    }
}

#[test]
fn a_burst_wakes_once_and_file_work_stops_with_its_owner() {
    use std::sync::atomic::AtomicUsize;
    let ops = Ops::default();
    let count = Arc::new(AtomicUsize::new(0));
    let wakes = count.clone();
    ops.set_wake(Box::new(move || {
        wakes.fetch_add(1, Ordering::Relaxed);
    }));
    let files = FileJobs::default();
    for id in 0..256 {
        files.submit(&ops, id, move || Ok(Value::Int(id as i64)));
    }
    assert!(ops.wait_idle(std::time::Duration::from_secs(5)));
    assert_eq!(count.load(Ordering::Relaxed), 1);
    assert_eq!(ops.take().0.len(), 256);
    assert!(files.0.lock().unwrap().as_ref().unwrap().threads.len() <= 4);
    ops.close();
    files.shutdown();
}
