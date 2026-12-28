use super::{FontBytes, Revision, Snapshots};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, OnceLock, Weak, mpsc};

// Most font files contain just one face. Keep its index in the space
// otherwise occupied by a collection's boxed slice.
enum Indices {
    One(u32),
    Collection(Box<[u32]>),
}

impl AsRef<[u32]> for Indices {
    fn as_ref(&self) -> &[u32] {
        match self {
            Self::One(index) => std::slice::from_ref(index),
            Self::Collection(indices) => indices,
        }
    }
}

// A single negative entry per face bounds memory even if the input
// contains thousands of different unassigned code points.
pub(super) struct Coverage {
    index: u32,
    range: std::ops::Range<usize>,
    missing: std::sync::atomic::AtomicU32,
}

impl Coverage {
    pub(super) fn new(bytes: &[u8], index: u32) -> Option<Self> {
        let range = super::FontCatalog::cmap_range(bytes, index)?;
        (range.len() <= 1024 * 1024).then(|| Self {
            index,
            range,
            missing: std::sync::atomic::AtomicU32::new(u32::MAX),
        })
    }
}

pub(super) struct Source {
    // fontdb asks for bytes through &self. Keep a weak handle so we
    // can hand the worker a strong reference without a second Arc.
    handle: Weak<Self>,
    path: Arc<Path>,
    indices: Indices,
    coverage: Box<[Coverage]>,
    revision: Option<Revision>,
    // Revision and face indices are checked on load. Keep only the
    // bytes here. Even an unopened file reserves space for this cell.
    mapping: OnceLock<Option<FontBytes>>,
    priority: AtomicU8,
}

impl Source {
    #[cfg(test)]
    pub(super) fn new(path: Arc<Path>, indices: Vec<u32>, revision: Option<Revision>) -> Arc<Self> {
        Self::with_coverage(path, indices, revision, Box::default())
    }

    pub(super) fn with_coverage(
        path: Arc<Path>,
        indices: Vec<u32>,
        revision: Option<Revision>,
        coverage: Box<[Coverage]>,
    ) -> Arc<Self> {
        let indices = match *indices {
            [index] => Indices::One(index),
            _ => Indices::Collection(indices.into_boxed_slice()),
        };
        Arc::new_cyclic(|handle| Self {
            handle: handle.clone(),
            path,
            indices,
            revision,
            coverage,
            mapping: OnceLock::new(),
            priority: AtomicU8::new(2),
        })
    }

    pub(super) fn may_cover(&self, index: u32, ch: char) -> bool {
        let Some(cmap) = self.coverage.iter().find(|t| t.index == index) else {
            return true;
        };
        if cmap.missing.load(Ordering::Relaxed) == ch as u32 {
            return false;
        }
        let Some(table) = self.table(cmap.range.clone()) else {
            return true;
        };
        if super::FontCatalog::cmap_may_cover(&table, ch) {
            return true;
        }
        cmap.missing.store(ch as u32, Ordering::Relaxed);
        false
    }

    fn table(&self, range: std::ops::Range<usize>) -> Option<std::borrow::Cow<'_, [u8]>> {
        use std::io::{Read, Seek, SeekFrom};
        if let Some(bytes) = self.mapping.get() {
            return Some(bytes.as_ref()?.as_ref().as_ref().get(range)?.into());
        }
        let revision = self.revision.as_ref()?;
        let mut file = std::fs::File::open(&self.path).ok()?;
        if &Revision::read(&file)? != revision {
            return None;
        }
        file.seek(SeekFrom::Start(range.start as u64)).ok()?;
        let mut data = vec![0; range.len()];
        file.read_exact(&mut data).ok()?;
        (&Revision::read(&file)? == revision).then(|| data.into())
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn can_reuse(&self, revision: Option<&Revision>, indices: &[u32]) -> bool {
        revision.is_some()
            && self.revision.as_ref() == revision
            && self.indices.as_ref() == indices
            && !self.failed()
    }

    pub(super) fn contains_index(&self, index: u32) -> bool {
        self.indices.as_ref().contains(&index)
    }

    fn failed(&self) -> bool {
        matches!(self.mapping.get(), Some(None))
    }

    #[cfg(test)]
    pub(super) fn prepared(&self) -> bool {
        self.mapping.get().is_some_and(Option::is_some)
    }

    pub(super) fn request(&self, urgent: bool) {
        if self.mapping.get().is_some() {
            return;
        }
        let priority = u8::from(!urgent);
        if self.priority.fetch_min(priority, Ordering::Relaxed) <= priority {
            return;
        }
        if let Some(sender) = requests() {
            let _ = sender.send(Request {
                source: self.handle.upgrade().expect("font source is alive"),
                urgent,
            });
        } else {
            self.load(&mut Snapshots::default());
        }
    }

    pub(super) fn prepare(&self) -> bool {
        self.request(true);
        self.mapping.wait().is_some()
    }
}

impl AsRef<[u8]> for Source {
    fn as_ref(&self) -> &[u8] {
        self.prepare();
        self.mapping
            .wait()
            .as_ref()
            .map_or(&[], |bytes| bytes.as_ref().as_ref())
    }
}

impl Source {
    fn load(&self, snapshots: &mut Snapshots) {
        self.mapping.get_or_init(|| {
            super::map(&self.path, self.indices.as_ref(), snapshots)
                .filter(|mapping| {
                    (self.revision.is_none() || mapping.revision == self.revision)
                        && mapping.measurable == self.indices.as_ref()
                })
                .map(|mapping| mapping.bytes)
        });
    }
}

struct Request {
    source: Arc<Source>,
    urgent: bool,
}

impl Drop for Request {
    fn drop(&mut self) {
        // A stopped worker also completes its queued requests. A caller
        // waiting for font bytes must be able to fall back after failure.
        let _ = self.source.mapping.set(None);
    }
}

fn requests() -> Option<&'static mpsc::Sender<Request>> {
    static REQUESTS: OnceLock<Option<mpsc::Sender<Request>>> = OnceLock::new();
    REQUESTS
        .get_or_init(|| {
            let (sender, receiver) = mpsc::channel();
            std::thread::Builder::new()
                .name("kui-fonts".into())
                .spawn(move || {
                    let mut pending = VecDeque::new();
                    let mut snapshots = Snapshots::default();
                    while let Some(request) = next_request(&mut pending, &receiver) {
                        request.source.load(&mut snapshots);
                    }
                })
                .ok()
                .map(|_| sender)
        })
        .as_ref()
}

fn next_request(
    pending: &mut VecDeque<Request>,
    receiver: &mpsc::Receiver<Request>,
) -> Option<Request> {
    if pending.is_empty() {
        pending.push_back(receiver.recv().ok()?);
    }
    pending.extend(receiver.try_iter());
    let index = pending
        .iter()
        .position(|request| request.urgent)
        .unwrap_or(0);
    pending.remove(index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn source_preserves_single_and_collection_face_indices() {
        for indices in [vec![3], vec![0, 2, 4]] {
            let source = Source::new(Path::new("font").into(), indices.clone(), None);
            assert_eq!(source.indices.as_ref(), indices);
            assert!(!source.contains_index(1));
        }
    }

    #[test]
    fn coverage_defers_snapshots_and_fails_open_if_the_file_changes() {
        let bytes = kui_core::testing::liga_font();
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(&bytes).unwrap();
        let source = Source::with_coverage(
            file.path().into(),
            vec![0],
            Revision::read(file.as_file()),
            Box::new([Coverage::new(&bytes, 0).unwrap()]),
        );
        assert!(source.may_cover(0, 'a'));
        assert!(!source.may_cover(0, '字'));
        assert!(!source.prepared());
        file.as_file().set_len(0).unwrap();
        // The one known miss remains valid for the original revision.
        // Further probes must leave loading and validation to the loader.
        assert!(!source.may_cover(0, '字'));
        assert!(source.may_cover(0, '漢'));
        assert!(!source.prepared());
    }

    #[test]
    fn snapshots_wait_for_a_request_and_survive_source_truncation() {
        let bytes = include_bytes!("../../../../kui-cli/assets/fonts/NotoSans-Regular.ttf");
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(bytes).unwrap();
        let source = Source::new(file.path().into(), vec![0], Revision::read(file.as_file()));
        assert!(!source.prepared());
        assert_eq!(source.as_ref().as_ref(), bytes);
        assert!(source.prepared());
        file.as_file().set_len(0).unwrap();
        assert_eq!(source.as_ref().as_ref(), bytes);
    }

    #[test]
    fn requested_fonts_run_ahead_of_prefetches() {
        let low = Source::new(Path::new("low").into(), vec![0], None);
        let high = Source::new(Path::new("high").into(), vec![0], None);
        let (sender, receiver) = mpsc::channel();
        sender
            .send(Request {
                source: low.clone(),
                urgent: false,
            })
            .unwrap();
        sender
            .send(Request {
                source: high.clone(),
                urgent: true,
            })
            .unwrap();
        let mut pending = VecDeque::new();
        let next = next_request(&mut pending, &receiver).unwrap();
        assert!(Arc::ptr_eq(&next.source, &high));
        assert!(Arc::ptr_eq(
            &next_request(&mut pending, &receiver).unwrap().source,
            &low
        ));
    }

    #[test]
    fn cancelled_requests_release_waiters() {
        let source = Source::new(Path::new("missing").into(), vec![0], None);
        drop(Request {
            source: source.clone(),
            urgent: true,
        });
        assert!(source.mapping.wait().is_none());
    }

    #[test]
    fn changed_sources_fail_without_exposing_a_different_revision() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(include_bytes!(
            "../../../../kui-cli/assets/fonts/NotoSans-Regular.ttf"
        ))
        .unwrap();
        let source = Source::new(file.path().into(), vec![0], Revision::read(file.as_file()));
        file.as_file().set_len(0).unwrap();
        assert!(source.as_ref().as_ref().is_empty());
        assert!(source.failed());
    }
}
