use fontdb::{Database, FaceInfo, Source};
use kui_core::text::{FontCatalog, FontLoader};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

mod source;
#[cfg(test)]
mod startup_tests;

// Budget fewer files per worker when we also have to snapshot the bytes.
const CATALOG_FILES_PER_WORKER: usize = 64;
const BUNDLED_FILES_PER_WORKER: usize = 8;

#[cfg(target_os = "macos")]
const FAMILIES: [&[&str]; 3] = [
    &["Helvetica Neue", "Helvetica"],
    &["Times New Roman", "Times"],
    &["SF Mono", "Menlo", "Monaco"],
];
#[cfg(target_os = "windows")]
const FAMILIES: [&[&str]; 3] = [
    &["Segoe UI", "Arial"],
    &["Times New Roman"],
    &["Cascadia Mono", "Consolas", "Courier New"],
];
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const FAMILIES: [&[&str]; 3] = [
    &["DejaVu Sans", "Noto Sans", "Liberation Sans", "Ubuntu"],
    &["DejaVu Serif", "Noto Serif", "Liberation Serif"],
    &[
        "DejaVu Sans Mono",
        "Noto Sans Mono",
        "Liberation Mono",
        "Ubuntu Mono",
    ],
];

type Sources = HashMap<Arc<Path>, Arc<source::Source>>;

struct Scan {
    fonts: Arc<FontCatalog>,
    // Only a rescan needs a path index. Keep the source references between
    // scans, including the existing path when a source was reused.
    sources: Box<[Arc<source::Source>]>,
}

static CATALOG: Mutex<Option<Scan>> = Mutex::new(None);

pub(super) fn catalog() -> Arc<FontCatalog> {
    let mut cached = CATALOG.lock().unwrap_or_else(|e| e.into_inner());
    cached.get_or_insert_with(|| scan(&[])).fonts.clone()
}

fn scan(previous: &[Arc<source::Source>]) -> Scan {
    let locale = sys_locale::get_locale().unwrap_or_else(|| "en-US".into());
    let mut db = Database::new();
    db.load_system_fonts();
    db.set_monospace_family("Noto Sans Mono");
    db.set_sans_serif_family("Open Sans");
    db.set_serif_family("DejaVu Serif");
    prepare_catalog(locale, db, previous)
}

fn prepare_catalog(locale: String, mut db: Database, previous: &[Arc<source::Source>]) -> Scan {
    let sources = install_sources(&mut db, previous);
    let coverage: HashMap<_, _> = sources
        .values()
        .map(|s| (Arc::as_ptr(s).addr(), s.clone()))
        .collect();
    let fonts = Arc::new(
        FontCatalog::from_platform_sources(locale, db, FAMILIES).with_fallback_coverage(
            move |face, ch| {
                // The catalog retains its binary sources, so these addresses
                // are unique across additions and stable when a rescan rekeys.
                let Source::Binary(source) = &face.source else {
                    return true;
                };
                coverage
                    .get(&Arc::as_ptr(source).addr())
                    .is_none_or(|s| s.may_cover(face.index, ch))
            },
        ),
    );
    Scan {
        fonts,
        sources: sources.into_values().collect(),
    }
}

fn install_sources(db: &mut Database, previous: &[Arc<source::Source>]) -> Sources {
    use fontdb::{Family, Query};

    let previous: HashMap<_, _> = previous.iter().map(|s| (s.path(), s)).collect();
    // Catalog work only reads the metadata and checks face metrics.
    let sources = by_file(db, CATALOG_FILES_PER_WORKER, |file, _| {
        // Font collections have one source for many faces. Read the
        // collection once, but validate each face's own metrics.
        let (indices, coverage) = db.with_face_data(file.representative_face, |bytes, _| {
            let indices = measurable_indices(bytes, &file.indices)?;
            let coverage = indices
                .iter()
                .filter_map(|&i| source::Coverage::new(bytes, i))
                .collect();
            Some((indices, coverage))
        })??;
        let revision = std::fs::metadata(&file.path)
            .ok()
            .and_then(Revision::from_metadata);
        if let Some(source) = previous.get(file.path.as_ref()).copied()
            && source.can_reuse(revision.as_ref(), &indices)
        {
            return Some(source.clone());
        }
        Some(source::Source::with_coverage(
            file.path.clone(),
            indices,
            revision,
            coverage,
        ))
    });
    let mut faces = Vec::with_capacity(db.len());
    let mut invalid = Vec::new();
    for face in db.faces() {
        let valid = match &face.source {
            Source::File(path) => sources
                .get(path.as_path())
                .is_some_and(|s| s.contains_index(face.index)),
            _ => db
                .with_face_data(face.id, FontCatalog::can_measure)
                .unwrap_or(false),
        };
        if valid {
            faces.push(face.id);
        } else {
            invalid.push(face.id);
        }
    }

    // Keep a usable default resident even if another font is removed
    // before its first use. Remaining files are prepared on demand.
    let preferred = FAMILIES[0].iter().find_map(|name| {
        db.query(&Query {
            families: &[Family::Name(name)],
            ..Default::default()
        })
    });
    let usable = preferred
        .into_iter()
        .chain(faces.iter().copied())
        .any(|id| {
            db.face(id).is_some_and(|face| match &face.source {
                Source::File(path) => sources
                    .get(path.as_path())
                    .is_some_and(|source| source.prepare()),
                _ => true,
            })
        });
    // A requested family can overtake these small default-family warmups.
    for family in [fontdb::Family::Serif, fontdb::Family::Monospace] {
        let names = if family == Family::Serif {
            FAMILIES[1]
        } else {
            FAMILIES[2]
        };
        let id = names.iter().find_map(|name| {
            db.query(&Query {
                families: &[Family::Name(name)],
                ..Default::default()
            })
        });
        if let Some(face) = id.and_then(|id| db.face(id))
            && let Source::File(path) = &face.source
            && let Some(source) = sources.get(path.as_path())
        {
            source.request(false);
        }
    }
    // fontdb stores faces in a slot map. Replacing one file face at a
    // time reuses its own slot, preserving fallback order while avoiding
    // a second database of every installed family at startup. Discard
    // failed faces only afterwards, so they leave no holes to fill.
    for id in faces {
        let face = db.face(id).unwrap();
        if let Source::File(path) = &face.source {
            if !usable {
                invalid.push(id);
                continue;
            }
            let source = sources[path.as_path()].clone();
            // The deferred source owns the file path and is reused only
            // for the same path, revision and set of validated indices.
            // Keep a reference here, without another path for each face.
            let face = FaceInfo {
                source: Source::Binary(source),
                families: face.families.clone(),
                post_script_name: face.post_script_name.clone(),
                ..*face
            };
            db.remove_face(id);
            db.push_face_info(face);
        }
    }
    for id in invalid {
        db.remove_face(id);
    }
    sources
}

type FontBytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

#[derive(Clone, PartialEq, Eq)]
struct Revision {
    len: u64,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    inode: (u64, u64, i64, i64),
    #[cfg(not(unix))]
    created: Option<std::time::SystemTime>,
}

impl Revision {
    fn read(file: &File) -> Option<Self> {
        Self::from_metadata(file.metadata().ok()?)
    }

    fn from_metadata(meta: std::fs::Metadata) -> Option<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Some(Self {
            len: meta.len(),
            modified: meta.modified().ok()?,
            #[cfg(unix)]
            inode: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
            #[cfg(not(unix))]
            created: meta.created().ok(),
        })
    }
}

struct Mapping {
    revision: Option<Revision>,
    bytes: FontBytes,
    measurable: Vec<u32>,
}

fn map(path: &Path, indices: &[u32], snapshots: &mut Snapshots) -> Option<Mapping> {
    let mut file = File::open(path).ok()?;
    let revision = Revision::read(&file);
    let immutable = on_readonly_snapshot(&file);
    let snapshot = if !immutable && revision.as_ref().is_some_and(|rev| rev.len <= 512 * 1024) {
        None
    } else {
        snapshots.capture(&mut file, immutable).ok()
    };
    let (bytes, measurable) = if let Some(snapshot) = snapshot {
        let check = map_snapshot(&snapshot)?;
        let measurable = measurable_indices(&check, indices)?;
        // Keep validated pages out of the resident set until shaping uses them.
        drop(check);
        (Arc::new(map_snapshot(&snapshot)?) as FontBytes, measurable)
    } else {
        file.rewind().ok()?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).ok()?;
        let measurable = measurable_indices(&bytes, indices)?;
        (snapshots.store(bytes), measurable)
    };
    if revision.is_some() && Revision::read(&file) != revision {
        return None;
    }
    Some(Mapping {
        revision,
        bytes,
        measurable,
    })
}

fn measurable_indices(bytes: &[u8], indices: &[u32]) -> Option<Vec<u32>> {
    let indices: Vec<_> = indices
        .iter()
        .copied()
        .filter(|&index| FontCatalog::can_measure(bytes, index))
        .collect();
    (!indices.is_empty()).then_some(indices)
}

#[derive(Default)]
struct Snapshots {
    #[cfg(target_os = "macos")]
    directory: Option<(tempfile::TempDir, File)>,
    #[cfg(unix)]
    small: Option<SnapshotPack>,
}

impl Snapshots {
    fn capture(&mut self, file: &mut File, immutable: bool) -> io::Result<File> {
        if immutable {
            return file.try_clone();
        }
        #[cfg(target_os = "macos")]
        {
            if let Ok(snapshot) = self.clone_file(file) {
                return Ok(snapshot);
            }
        }
        let mut snapshot = tempfile::tempfile()?;
        io::copy(file, &mut snapshot)?;
        Ok(snapshot)
    }

    fn store(&mut self, bytes: Vec<u8>) -> FontBytes {
        #[cfg(unix)]
        if let Ok(mapping) = self.pack(&bytes) {
            return Arc::new(mapping);
        }
        Arc::new(bytes)
    }

    #[cfg(unix)]
    fn pack(&mut self, bytes: &[u8]) -> io::Result<memmap2::Mmap> {
        if self.small.is_none() {
            self.small = Some(SnapshotPack {
                file: tempfile::tempfile()?,
                len: 0,
            });
        }
        let pack = self.small.as_mut().unwrap();
        let mapped = pack.append(bytes);
        // The on-demand worker lives for the process. Release completed
        // packs so obsolete ranges can go away with their last mapping.
        if mapped.is_err() || pack.len >= 8 * 1024 * 1024 {
            self.small = None;
        }
        mapped
    }

    #[cfg(target_os = "macos")]
    fn clone_file(&mut self, file: &File) -> io::Result<File> {
        use std::os::fd::{AsRawFd, FromRawFd};
        if self.directory.is_none() {
            let dir = tempfile::tempdir()?;
            let fd = File::open(dir.path())?;
            self.directory = Some((dir, fd));
        }
        let dir = self.directory.as_ref().unwrap().1.as_raw_fd();
        let name = c"font".as_ptr();
        // SAFETY: The descriptors and destination name are valid. This
        // worker exclusively owns the directory and removes each clone.
        unsafe {
            if libc::fclonefileat(file.as_raw_fd(), dir, name, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            let fd = libc::openat(dir, name, libc::O_RDONLY | libc::O_CLOEXEC);
            let opened = if fd >= 0 {
                Ok(File::from_raw_fd(fd))
            } else {
                Err(io::Error::last_os_error())
            };
            if libc::unlinkat(dir, name, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            opened
        }
    }
}

/// Many small fonts can share a private file. Earlier byte ranges are
/// immutable even while the worker appends more fonts.
#[cfg(unix)]
struct SnapshotPack {
    file: File,
    len: u64,
}

#[cfg(unix)]
impl SnapshotPack {
    fn append(&mut self, bytes: &[u8]) -> io::Result<memmap2::Mmap> {
        use std::io::Write;
        self.file.write_all(bytes)?;
        // SAFETY: This file is unlinked and only this worker can write to
        // it. The writer only appends, so the published range stays fixed.
        let mapped = unsafe {
            memmap2::MmapOptions::new()
                .offset(self.len)
                .len(bytes.len())
                .map(&self.file)?
        };
        self.len += bytes.len() as u64;
        Ok(mapped)
    }
}

#[cfg(not(target_os = "macos"))]
fn on_readonly_snapshot(_file: &File) -> bool {
    false
}

#[cfg(target_os = "macos")]
fn on_readonly_snapshot(file: &File) -> bool {
    use std::os::fd::AsRawFd;
    let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: fstatfs initializes the output on success and the fd is live.
    if unsafe { libc::fstatfs(file.as_raw_fd(), fs.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: the successful call above initialized fs.
    let flags = unsafe { fs.assume_init() }.f_flags;
    let immutable = (libc::MNT_SNAPSHOT | libc::MNT_RDONLY) as u32;
    flags & immutable == immutable
}

fn map_snapshot(file: &File) -> Option<memmap2::Mmap> {
    // SAFETY: The backing is either a read-only filesystem snapshot or a
    // private, unlinked file we never write again after copying.
    let bytes = unsafe { memmap2::MmapOptions::new().map(file).ok()? };
    #[cfg(unix)]
    let _ = bytes.advise(memmap2::Advice::Random);
    Some(bytes)
}

struct FontFile<'a> {
    path: Arc<Path>,
    representative_face: fontdb::ID,
    // The database owns the common single-face index for the whole scan.
    // Only a collection needs its own work list.
    indices: Cow<'a, [u32]>,
}

// The scan order selects the default faces. Parallelize only the file
// work, then walk the original database to publish faces in order.
fn by_file<T: Send>(
    db: &Database,
    files_per_worker: usize,
    visit: impl Fn(&FontFile<'_>, &mut Snapshots) -> Option<T> + Sync,
) -> HashMap<Arc<Path>, T> {
    let mut groups = HashMap::new();
    for face in db.faces() {
        if let Source::File(path) = &face.source {
            let file = groups.entry(path).or_insert_with(|| FontFile {
                path: Arc::from(path.as_path()),
                representative_face: face.id,
                indices: Cow::Borrowed(std::slice::from_ref(&face.index)),
            });
            if !file.indices.contains(&face.index) {
                file.indices.to_mut().push(face.index);
            }
        }
    }
    if groups.len() <= files_per_worker {
        let mut snapshots = Snapshots::default();
        return groups
            .into_values()
            .filter_map(|file| Some((file.path.clone(), visit(&file, &mut snapshots)?)))
            .collect();
    }
    // Bound concurrent opens and snapshot writers, including the caller.
    let files: Vec<_> = groups.into_values().collect();
    let workers = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(files.len().div_ceil(files_per_worker))
        .clamp(1, 4);
    let load = |lane| {
        let mut snapshots = Snapshots::default();
        files
            .iter()
            .skip(lane)
            .step_by(workers)
            .filter_map(|file| Some((file.path.clone(), visit(file, &mut snapshots)?)))
            .collect::<Vec<_>>()
    };
    let mut results = HashMap::with_capacity(files.len());
    std::thread::scope(|scope| {
        let load = &load;
        let mut jobs = Vec::new();
        for lane in 1..workers {
            match std::thread::Builder::new().spawn_scoped(scope, move || load(lane)) {
                Ok(job) => jobs.push(job),
                Err(_) => results.extend(load(lane)),
            }
        }
        results.extend(load(0));
        for job in jobs {
            results.extend(job.join().unwrap());
        }
    });
    results
}

pub(super) struct Loader;

impl FontLoader for Loader {
    fn file(&self, path: &Path) -> Vec<FaceInfo> {
        let Ok(bytes) = std::fs::read(path) else {
            return Vec::new();
        };
        let mut db = Database::new();
        db.load_font_source(Source::SharedFile(PathBuf::from(path), Arc::new(bytes)));
        db.faces().cloned().collect()
    }

    fn directory(&self, path: &Path) -> Vec<FaceInfo> {
        let mut db = Database::new();
        db.load_fonts_dir(path);
        // Bundled files need private snapshots, much more work per file.
        let mappings = by_file(&db, BUNDLED_FILES_PER_WORKER, |file, snapshots| {
            map(&file.path, &file.indices, snapshots)
        });
        db.faces()
            .filter_map(|face| {
                let mut face = face.clone();
                if let Source::File(path) = &face.source {
                    let mapping = mappings.get(path.as_path())?;
                    if !mapping.measurable.contains(&face.index) {
                        return None;
                    }
                    face.source = Source::SharedFile(path.clone(), mapping.bytes.clone());
                }
                Some(face)
            })
            .collect()
    }

    fn reload(&self) -> Arc<FontCatalog> {
        let mut cached = CATALOG.lock().unwrap_or_else(|e| e.into_inner());
        let fresh = match cached.as_ref() {
            Some(previous) => scan(&previous.sources),
            None => scan(&[]),
        };
        let fonts = fresh.fonts.clone();
        *cached = Some(fresh);
        fonts
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    impl super::Scan {
        fn source(&self, path: &std::path::Path) -> &std::sync::Arc<super::source::Source> {
            self.sources.iter().find(|s| s.path() == path).unwrap()
        }
    }

    #[cfg(unix)]
    #[test]
    fn completed_snapshot_packs_keep_old_mappings_and_release_the_writer() {
        let mut snapshots = super::Snapshots::default();
        let bytes = vec![42; 512 * 1024];
        let first = snapshots.pack(&bytes).unwrap();
        for _ in 1..16 {
            assert_eq!(&*snapshots.pack(&bytes).unwrap(), &bytes);
        }
        assert!(snapshots.small.is_none());
        assert_eq!(&*first, &bytes);
        assert_eq!(&*snapshots.pack(b"next pack").unwrap(), b"next pack");
        assert!(snapshots.small.is_some());
    }

    #[test]
    fn startup_prepares_the_default_face_and_keeps_other_weights_deferred() {
        let dir = tempfile::tempdir().unwrap();
        let regular = dir.path().join("regular.ttf");
        let bold = dir.path().join("bold.ttf");
        std::fs::write(
            &regular,
            include_bytes!("../../../kui-cli/assets/fonts/NotoSans-Regular.ttf"),
        )
        .unwrap();
        std::fs::write(
            &bold,
            include_bytes!("../../../kui-cli/assets/fonts/NotoSans-Bold.ttf"),
        )
        .unwrap();
        let mut db = fontdb::Database::new();
        db.load_font_file(&regular).unwrap();
        db.load_font_file(&bold).unwrap();
        let scan = super::prepare_catalog("en-US".into(), db, &[]);
        let session = kui_core::Session::with_font_catalog(scan.fonts.clone());
        let mut core = kui_core::Core::new_in(&session);
        assert!(scan.source(&regular).prepared());
        assert!(
            !scan.source(&bold).prepared(),
            "startup copied an unrequested font file"
        );
        assert_eq!(core.system_font_families(), ["Noto Sans"]);

        let mut ui = core.frame(kui_core::Size::new(400.0, 200.0), 1.0);
        ui.text("The first regular label", kui_core::TextStyle::new(18.0));
        ui.finish();
        assert!(
            !scan.source(&bold).prepared(),
            "matching a regular label loaded an unrelated weight"
        );

        let font = core.add_system_font("Noto Sans").unwrap();
        assert!(
            !scan.source(&bold).prepared(),
            "registering a regular face loaded an unrequested weight"
        );
        let style = kui_core::TextStyle::new(18.0).font(font).bold();
        let measured = core.measure_text("Bold is ready on its first use", &style, None);
        assert!(scan.source(&bold).prepared());
        std::fs::OpenOptions::new()
            .write(true)
            .open(&bold)
            .unwrap()
            .set_len(0)
            .unwrap();
        assert_eq!(
            measured,
            core.measure_text("Bold is ready on its first use", &style, None)
        );
    }

    #[test]
    fn unchanged_rescans_reuse_prepared_and_pending_sources() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(include_bytes!(
            "../../../kui-cli/assets/fonts/NotoSans-Regular.ttf"
        ))
        .unwrap();
        let mut db = fontdb::Database::new();
        db.load_font_file(file.path()).unwrap();
        let first = super::prepare_catalog("en-US".into(), db.clone(), &[]);
        let next = super::prepare_catalog("en-US".into(), db, &first.sources);
        assert!(std::sync::Arc::ptr_eq(
            first.source(file.path()),
            next.source(file.path())
        ));
        let session = kui_core::Session::with_font_catalog(first.fonts);
        let mut core = kui_core::Core::new_in(&session);
        assert_eq!(core.apply_font_catalog(next.fonts), 0);
    }

    #[test]
    fn registered_file_survives_an_in_place_truncate() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(include_bytes!(
            "../../../kui-cli/assets/fonts/NotoSans-Regular.ttf"
        ))
        .unwrap();
        let mut core = kui_core::Core::new();
        let font = super::super::load_font_file(&mut core, file.path()).unwrap();
        file.as_file().set_len(0).unwrap();
        let style = kui_core::TextStyle::new(18.0).font(font);
        let measured = core.measure_text("Font still shapes", &style, None);
        let fallback =
            core.measure_text("Font still shapes", &kui_core::TextStyle::new(18.0), None);
        assert_ne!(measured, fallback);
    }
}
