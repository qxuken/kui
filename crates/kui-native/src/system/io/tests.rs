use super::*;
use std::sync::mpsc::{self, Receiver, Sender};

const TIMEOUT: Duration = Duration::from_secs(5);

fn save(path: &Path, bytes: Vec<u8>) -> Request {
    Request::Write {
        path: path.to_owned(),
        data: Channel::bytes(bytes),
        create_dirs: false,
    }
}

fn run(files: &FileService, request: Request) -> Result<Output, Error> {
    let (tx, rx) = mpsc::channel();
    files.submit(request, Options::default(), move |r| tx.send(r).unwrap())?;
    rx.recv_timeout(TIMEOUT).unwrap()
}

// Hold the worker after the first physical write. No disk speed, sleep or
// assumption about when a fast filesystem will finish enters these tests.
fn hold_save(
    files: &FileService,
    path: &Path,
    complete: impl FnOnce(Result<Output, Error>) + Send + 'static,
) -> (Job, Sender<()>) {
    let (started, recv) = mpsc::channel();
    let (resume, pause) = mpsc::channel();
    let progress = move |copied, _| {
        if copied == CHUNK as u64 {
            started.send(()).unwrap();
            pause.recv_timeout(TIMEOUT).unwrap();
        }
    };
    let job = files
        .submit(
            save(path, vec![55; CHUNK * 16]),
            Options {
                progress: Some(Box::new(progress)),
                after: None,
            },
            complete,
        )
        .unwrap();
    recv.recv_timeout(TIMEOUT).unwrap();
    assert_eq!(job.progress(), (CHUNK as u64, 16 * CHUNK as u64));
    assert!(job.pending());
    (job, resume)
}

fn unchanged(folder: &Path, target: &Path) {
    assert_eq!(fs::read(target).unwrap(), b"old");
    assert_eq!(folder.read_dir().unwrap().count(), 1, "no temporary left");
}

#[test]
fn large_save_reports_progress_allows_an_independent_read_and_cancels_before_publish() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet");
    fs::write(&path, b"old").unwrap();
    let files = FileService::default();
    let (tx, rx) = mpsc::channel();
    let (job, resume) = hold_save(&files, &path, move |result| tx.send(result).unwrap());
    assert_eq!(files.pending(), 1);
    let Output::Data(data) = run(
        &files,
        Request::Read {
            path: path.clone(),
            max_bytes: 3,
        },
    )
    .unwrap() else {
        panic!("expected a byte channel");
    };
    assert_eq!(data.as_bytes().unwrap(), b"old");
    assert!(job.cancel());
    assert!(!job.cancel());
    resume.send(()).unwrap();
    assert_eq!(
        rx.recv_timeout(TIMEOUT).unwrap().unwrap_err().code,
        "cancelled"
    );
    assert!(files.shutdown(TIMEOUT));
    assert!(!job.pending());
    assert!(rx.try_recv().is_err());
    assert_eq!(files.pending(), 0);
    unchanged(dir.path(), &path);
}

#[test]
fn failure_after_partial_write_removes_temporary_and_preserves_original() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet");
    fs::write(&path, b"old").unwrap();
    let job = Job {
        id: 1,
        status: Arc::default(),
    };
    let result = files::replace(&path, &job, |file| {
        file.write_all(b"partial")?;
        Err(io::Error::from(io::ErrorKind::StorageFull).into())
    });
    assert_eq!(result.unwrap_err().code, "full");
    unchanged(dir.path(), &path);
}

#[test]
fn reservations_include_both_rename_paths_and_only_predecessors_allow_overlap() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet");
    let files = FileService::default();
    let (tx, rx) = mpsc::channel();
    let first = tx.clone();
    let (job, resume) = hold_save(&files, &path, move |r| first.send((1, r)).unwrap());
    for request in [
        Request::Rename {
            from: dir.path().join("other"),
            to: path.clone(),
        },
        Request::Rename {
            from: path.clone(),
            to: dir.path().join("other"),
        },
        Request::DeleteFile(dir.path().join("folder/../sheet")),
        Request::CreateDir(dir.path().into()),
    ] {
        assert_eq!(run(&files, request).unwrap_err().code, "busy");
    }
    let mut after = job.id();
    for n in 2..=3 {
        let tx = tx.clone();
        let next = files
            .submit(
                save(&path, vec![n]),
                Options {
                    after: Some(after),
                    ..Default::default()
                },
                move |r| tx.send((n, r)).unwrap(),
            )
            .unwrap();
        after = next.id();
    }
    assert!(rx.try_recv().is_err());
    assert!(job.cancel());
    resume.send(()).unwrap();
    assert!(files.shutdown(TIMEOUT));
    assert_eq!(
        rx.try_iter()
            .map(|(id, r)| (id, r.err().map(|e| e.code)))
            .collect::<Vec<_>>(),
        [(1, Some("cancelled")), (2, None), (3, None)]
    );
    assert_eq!(fs::read(path).unwrap(), [3]);
}

#[test]
fn exhausted_shutdown_budget_cancels_running_and_queued_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet");
    fs::write(&path, b"old").unwrap();
    let files = FileService::default();
    let (tx, rx): (_, Receiver<Result<Output, Error>>) = mpsc::channel();
    let first = tx.clone();
    let (job, resume) = hold_save(&files, &path, move |answer| first.send(answer).unwrap());
    files
        .submit(
            save(&path, b"late".to_vec()),
            Options {
                after: Some(job.id()),
                ..Default::default()
            },
            move |answer| tx.send(answer).unwrap(),
        )
        .unwrap();
    assert!(!files.shutdown(Duration::ZERO));
    assert_eq!(
        run(&files, Request::Stat(path.clone())).unwrap_err().code,
        "closed"
    );
    resume.send(()).unwrap();
    assert!(files.shutdown(TIMEOUT));
    assert_eq!(
        rx.try_iter()
            .map(|r| r.unwrap_err().code)
            .collect::<Vec<_>>(),
        ["cancelled", "cancelled"]
    );
    unchanged(dir.path(), &path);
}

#[test]
#[cfg(unix)]
fn replace_refuses_links_and_read_only_files_and_preserves_ordinary_modes() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet");
    let link = dir.path().join("link");
    fs::write(&path, b"old").unwrap();
    symlink(&path, &link).unwrap();
    let files = FileService::default();
    assert_eq!(
        run(&files, save(&link, vec![1])).unwrap_err().code,
        "invalid"
    );
    assert!(link.is_symlink());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
    assert_eq!(
        run(&files, save(&path, vec![1])).unwrap_err().code,
        "denied"
    );
    assert_eq!(fs::read(&path).unwrap(), b"old");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
    run(&files, save(&path, vec![2])).unwrap();
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o750);
    assert_eq!(fs::read(&link).unwrap(), [2]);
    assert!(files.shutdown(TIMEOUT));
}

#[test]
fn completed_large_save_and_read_limit_and_pool_bound() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet");
    fs::write(&path, b"old").unwrap();
    let files = FileService::default();
    let data = vec![0x80; 16 * CHUNK + 23];
    run(&files, save(&path, data.clone())).unwrap();
    assert_eq!(fs::read(&path).unwrap(), data);
    assert_eq!(
        run(
            &files,
            Request::Read {
                path,
                max_bytes: 10
            }
        )
        .unwrap_err()
        .code,
        "too_large"
    );
    for _ in 0..10 {
        files.execute(|| {}).unwrap();
    }
    assert_eq!(files.0.state.lock().unwrap().workers.len(), WORKERS);
    assert!(files.shutdown(TIMEOUT));
}

#[test]
fn a_successful_drain_joins_the_workers_before_unload() {
    struct Exiting(Sender<()>);
    impl Drop for Exiting {
        fn drop(&mut self) {
            self.0.send(()).unwrap();
        }
    }
    thread_local! {
        static EXIT: std::cell::OnceCell<Exiting> = const { std::cell::OnceCell::new() };
    }
    let files = FileService::default();
    let (tx, rx) = mpsc::channel();
    files
        .execute(move || EXIT.with(|slot| assert!(slot.set(Exiting(tx)).is_ok())))
        .unwrap();
    assert!(files.shutdown(TIMEOUT));
    assert_eq!(rx.try_recv(), Ok(()));
    assert!(files.shutdown(Duration::ZERO));
}

#[test]
fn thread_teardown_obeys_the_same_budget_and_can_be_polled_again() {
    let files = FileService::default();
    let (release, wait) = mpsc::channel();
    // Simulate a worker past its last queue operation but not yet
    // through thread teardown. Never block an actual TLS destructor.
    let exiting = std::thread::spawn(move || {
        let _ = wait.recv_timeout(TIMEOUT);
    });
    files.0.state.lock().unwrap().workers.push(exiting);
    assert!(!files.shutdown(Duration::from_millis(10)));
    assert!(!files.shutdown(Duration::ZERO));
    release.send(()).unwrap();
    assert!(files.shutdown(TIMEOUT));
    assert!(files.shutdown(Duration::ZERO));
}
