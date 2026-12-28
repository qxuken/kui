use super::*;

// Reserve by lexical location, without touching the filesystem on the
// submitter. Different symlink and hard-link aliases are outside the guard.
fn location(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

impl Request {
    pub(super) fn prepare(&mut self) -> Result<Vec<PathBuf>, Error> {
        let absolute = |path: &mut PathBuf| -> Result<(), Error> {
            *path = std::path::absolute(&*path)?;
            Ok(())
        };
        match self {
            Self::Write { path, data, .. } => {
                if data.as_bytes().is_none() {
                    return Err(Error::new("invalid", "write requires a byte channel"));
                }
                absolute(path)?;
                Ok(vec![location(path)])
            }
            Self::DeleteFile(path) | Self::CreateDir(path) => {
                absolute(path)?;
                Ok(vec![location(path)])
            }
            Self::Rename { from, to } => {
                absolute(from)?;
                absolute(to)?;
                Ok(vec![location(from), location(to)])
            }
            Self::Read { path, .. } | Self::List(path) | Self::Stat(path) => {
                absolute(path)?;
                Ok(vec![])
            }
        }
    }

    pub(super) fn run(self, job: &Job, options: &Options) -> Result<Output, Error> {
        match self {
            Self::Read { path, max_bytes } => return read(&path, max_bytes, job, options),
            Self::Write {
                path,
                data,
                create_dirs,
            } => {
                let bytes = data.as_bytes().expect("checked at submission");
                job.status
                    .total
                    .store(bytes.len() as u64, Ordering::Release);
                if create_dirs && let Some(dir) = path.parent() {
                    fs::create_dir_all(dir)?;
                }
                replace(&path, job, |file| {
                    let mut done = 0;
                    for chunk in bytes.chunks(CHUNK) {
                        job.check()?;
                        file.write_all(chunk)?;
                        done += chunk.len() as u64;
                        job.advanced(options, done)?;
                    }
                    Ok(())
                })?;
            }
            Self::List(path) => return list(&path, job, options),
            Self::Stat(path) => return Ok(Output::Stat(fs::metadata(path)?)),
            Self::DeleteFile(path) => {
                job.commit()?;
                fs::remove_file(path)?;
            }
            Self::Rename { from, to } => {
                job.commit()?;
                fs::rename(from, to)?;
            }
            Self::CreateDir(path) => {
                job.commit()?;
                fs::create_dir_all(path)?;
            }
        }
        Ok(Output::Done)
    }
}

pub(super) fn replace(
    path: &Path,
    job: &Job,
    write: impl FnOnce(&mut fs::File) -> Result<(), Error>,
) -> Result<(), Error> {
    let permissions = match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() => {
            return Err(Error::new("invalid", "replace requires a regular file"));
        }
        Ok(meta) if meta.permissions().readonly() => {
            return Err(Error::new("denied", "destination is read-only"));
        }
        Ok(meta) => Some(meta.permissions()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::Builder::new()
        .prefix(".kui-save-")
        .tempfile_in(dir)?;
    write(temp.as_file_mut())?;
    if let Some(mode) = permissions {
        #[cfg(unix)]
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            fs::Permissions::from_mode(mode.mode() & 0o777)
        };
        temp.as_file().set_permissions(mode)?;
    }
    temp.as_file().sync_all()?;
    job.commit()?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

fn read(path: &Path, limit: u64, job: &Job, opts: &Options) -> Result<Output, Error> {
    let meta = fs::metadata(path)?;
    if !meta.is_file() {
        return Err(Error::new("invalid", "read requires a regular file"));
    }
    let too_large = || Error::new("too_large", format!("read exceeds {limit} bytes"));
    if meta.len() > limit {
        return Err(too_large());
    }
    job.status.total.store(meta.len(), Ordering::Release);
    let mut file = fs::File::open(path)?;
    let mut bytes = Vec::new();
    let mut chunk = vec![0; meta.len().clamp(4096, CHUNK as u64) as usize];
    loop {
        job.check()?;
        let size = match file.read(&mut chunk) {
            Ok(0) => break,
            Ok(size) => size,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        if bytes.len() as u64 + size as u64 > limit {
            return Err(too_large());
        }
        bytes.try_reserve(size).map_err(|_| too_large())?;
        bytes.extend_from_slice(&chunk[..size]);
        job.advanced(opts, bytes.len() as u64)?;
    }
    Ok(Output::Data(Channel::bytes(bytes)))
}

fn list(path: &Path, job: &Job, opts: &Options) -> Result<Output, Error> {
    let mut names = Vec::new();
    let mut kinds = Vec::new();
    let mut sizes = Vec::new();
    let mut modified = Vec::new();
    for entry in fs::read_dir(path)? {
        job.check()?;
        let entry = entry?;
        let meta = entry.metadata()?;
        names.push(
            entry
                .file_name()
                .into_string()
                .map_err(|_| Error::new("encoding", "entry name is not UTF-8"))?,
        );
        kinds.push(if meta.is_file() {
            "file"
        } else if meta.is_dir() {
            "dir"
        } else if meta.is_symlink() {
            "symlink"
        } else {
            "other"
        });
        sizes.push(meta.len() as i64);
        modified.push(
            meta.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as i64),
        );
        job.advanced(opts, names.len() as u64)?;
    }
    let channel = Channel::table(vec![
        ("name".into(), Column::strs(names)),
        ("kind".into(), Column::strs(kinds)),
        ("size".into(), Column::I64(sizes)),
        ("modified".into(), Column::I64(modified)),
    ])
    .map_err(|e| Error::new("failed", e.to_string()))?;
    Ok(Output::Data(channel))
}
