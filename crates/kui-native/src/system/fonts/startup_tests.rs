use kui_core::testing::{font_face, unmeasurable_face};
use kui_core::{Core, Session, TextStyle};

// A TrueType collection's table offsets are relative to the whole file.
fn collection(faces: [Vec<u8>; 2]) -> Vec<u8> {
    let mut bytes = b"ttcf\0\x01\0\0\0\0\0\x02".to_vec();
    bytes.resize(20, 0);
    for (i, mut face) in faces.into_iter().enumerate() {
        let base = bytes.len() as u32;
        bytes[12 + i * 4..16 + i * 4].copy_from_slice(&base.to_be_bytes());
        let count = u16::from_be_bytes([face[4], face[5]]);
        let (records, _) = face[12..].as_chunks_mut::<16>();
        for record in &mut records[..usize::from(count)] {
            let offset = u32::from_be_bytes(record[8..12].try_into().unwrap());
            record[8..12].copy_from_slice(&(base + offset).to_be_bytes());
        }
        bytes.extend(face);
    }
    bytes
}

#[test]
fn a_bundled_collection_reports_primary_names_and_keeps_aliases_for_lookup() {
    let dir = tempfile::tempdir().unwrap();
    // Repurpose the fixture's Windows en-US full name as a second family
    // name in another language. The primary family remains "Kui First".
    let mut first = font_face("Kui First", 400, true, false);
    let full_name = first
        .windows(8)
        .position(|record| record == [0, 3, 0, 1, 4, 9, 0, 4])
        .unwrap();
    first[full_name + 4..full_name + 8].copy_from_slice(&[4, 12, 0, 1]);
    let bytes = collection([font_face("Kui Second", 400, false, false), first]);
    std::fs::write(dir.path().join("families.ttc"), bytes).unwrap();

    // The separate metadata scan used by Kawoosh's shipped-font picker.
    let mut metadata = fontdb::Database::new();
    metadata.load_fonts_dir(dir.path());
    let old: std::collections::BTreeSet<_> = metadata
        .faces()
        .filter_map(|face| face.families.first().map(|(name, _)| name.clone()))
        .collect();
    let mut core = Core::new();
    core.session()
        .set_font_loader(std::rc::Rc::new(super::Loader));
    let (count, families) = core.load_fonts_dir_with_families(dir.path());
    assert_eq!(count, 2);
    assert_eq!(families, ["Kui First", "Kui Second"]);
    assert!(families.into_iter().eq(old));
    let primary = core.add_system_font("Kui First").unwrap();
    assert_eq!(core.add_system_font("Kui First Italic"), Some(primary));
}

#[test]
fn bundled_faces_outlive_the_directory() {
    let dir = tempfile::tempdir().unwrap();
    // More than one batch, with an unusable first face in a collection.
    let ttc = collection([
        unmeasurable_face("Kui Missing Metrics"),
        font_face("Kui Bundled", 400, false, false),
    ]);
    std::fs::write(dir.path().join("collection.ttc"), ttc).unwrap();
    for weight in (100..=900).step_by(100).filter(|&w| w != 400) {
        std::fs::write(
            dir.path().join(format!("{weight}.ttf")),
            font_face("Kui Bundled", weight, false, false),
        )
        .unwrap();
    }
    let mut core = Core::new();
    core.session()
        .set_font_loader(std::rc::Rc::new(super::Loader));
    assert_eq!(core.load_fonts_dir(dir.path()), 9);
    dir.close().unwrap();

    let id = core.add_system_font("Kui Bundled").unwrap();
    assert_eq!(core.font_family(id), Some("Kui Bundled"));
    assert!(core.add_system_font("Kui Missing Metrics").is_none());
    let fonts = core.system_fonts();
    let family = fonts.iter().find(|f| f.family == "Kui Bundled").unwrap();
    assert_eq!(
        family.weights,
        [100, 200, 300, 400, 500, 600, 700, 800, 900]
    );
    assert_eq!(
        core.measure_text("fi", &TextStyle::new(20.).font(id), None)
            .width,
        14.
    );
}

#[test]
fn a_rescan_can_find_another_face_in_the_same_collection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("collection.ttc");
    std::fs::write(
        &path,
        collection([
            font_face("Kui First", 400, false, false),
            font_face("Kui Second", 400, false, false),
        ]),
    )
    .unwrap();
    let mut db = fontdb::Database::new();
    db.load_font_file(&path).unwrap();

    // Simulate a previous scan that only saw the first index. The file
    // revision alone cannot say which faces were validated for that scan.
    let mut partial = db.clone();
    let second = partial.faces().find(|f| f.index == 1).unwrap().id;
    partial.remove_face(second);
    let first = super::prepare_catalog("en-US".into(), partial, &[]);
    let next = super::prepare_catalog("en-US".into(), db, &first.sources);
    let session = Session::with_font_catalog(first.fonts);
    let mut core = Core::new_in(&session);
    assert_eq!(core.system_font_families(), ["Kui First"]);
    assert!(core.apply_font_catalog(next.fonts) > 0);
    assert_eq!(core.system_font_families(), ["Kui First", "Kui Second"]);
    assert!(core.add_system_font("Kui Second").is_some());
}

#[test]
fn preparing_file_faces_preserves_order_around_invalid_and_in_memory_faces() {
    use fontdb::{Database, Source};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("collection.ttc");
    std::fs::write(
        &path,
        collection([
            unmeasurable_face("Kui Missing Metrics"),
            font_face("Kui First", 400, false, false),
        ]),
    )
    .unwrap();
    let last = dir.path().join("last.ttf");
    std::fs::write(&last, font_face("Kui Last", 400, false, false)).unwrap();

    let mut db = Database::new();
    db.load_font_file(&path).unwrap();
    db.load_font_data(font_face("Kui Middle", 400, false, false));
    db.load_font_file(&last).unwrap();
    assert_eq!(db.len(), 4);

    let groups = super::by_file(&db, usize::MAX, |file, _| {
        Some((
            matches!(file.indices, std::borrow::Cow::Borrowed(_)),
            file.indices.to_vec(),
        ))
    });
    assert_eq!(groups[path.as_path()], (false, vec![0, 1]));
    assert_eq!(groups[last.as_path()], (true, vec![0]));

    let sources = super::install_sources(&mut db, &[]);
    let faces: Vec<_> = db.faces().collect();
    let names: Vec<_> = faces.iter().map(|f| f.families[0].0.as_str()).collect();
    assert_eq!(names, ["Kui First", "Kui Middle", "Kui Last"]);
    assert_eq!(faces[0].index, 1);
    let first: super::FontBytes = sources[path.as_path()].clone();
    let end: super::FontBytes = sources[last.as_path()].clone();
    assert!(
        matches!(&faces[0].source, Source::Binary(bytes) if std::sync::Arc::ptr_eq(bytes, &first))
    );
    assert!(matches!(faces[1].source, Source::Binary(_)));
    assert!(
        matches!(&faces[2].source, Source::Binary(bytes) if std::sync::Arc::ptr_eq(bytes, &end))
    );
}

#[test]
fn a_changed_collection_replaces_its_faces_and_keeps_app_fonts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("collection.ttc");
    let read = |names: [&str; 2], previous: &[std::sync::Arc<super::source::Source>]| {
        let bytes = collection(names.map(|name| font_face(name, 400, false, false)));
        std::fs::write(&path, bytes).unwrap();
        let mut db = fontdb::Database::new();
        db.load_font_file(&path).unwrap();
        super::prepare_catalog("en-US".into(), db, previous)
    };
    let old = read(["Kui Former", "Kui Other"], &[]);
    let mut core = Core::new_in(&Session::with_font_catalog(old.fonts));
    let bundled = core
        .add_font_data(font_face("Kui App", 400, false, false))
        .unwrap();
    let new = read(["Kui Replacement", "Kui Alternate"], &old.sources);
    assert_eq!(core.apply_font_catalog(new.fonts.clone()), 4);
    assert_eq!(core.apply_font_catalog(new.fonts), 0);
    assert!(core.add_system_font("Kui Former").is_none());
    assert!(core.add_system_font("Kui Other").is_none());
    assert!(core.add_system_font("Kui Replacement").is_some());
    assert!(core.add_system_font("Kui Alternate").is_some());
    assert_eq!(core.font_family(bundled), Some("Kui App"));
    assert!(core.add_system_font("Kui App").is_some());
}

#[test]
fn a_late_fallback_or_a_later_registration_can_supply_a_missing_character() {
    use kui_core::testing::mono_han_face;
    let dir = tempfile::tempdir().unwrap();
    let mut db = fontdb::Database::new();
    for i in 0..48 {
        let path = dir.path().join(format!("{i}.ttf"));
        std::fs::write(&path, font_face(&format!("Latin {i}"), 400, false, false)).unwrap();
        db.load_font_file(path).unwrap();
    }
    let initial = super::prepare_catalog("en-US".into(), db.clone(), &[]);
    let mut core = Core::new_in(&Session::with_font_catalog(initial.fonts));
    let latin = core.add_system_font("Latin 0").unwrap();
    let style = TextStyle::new(20.).font(latin);
    let measure = |core: &mut Core, style: &TextStyle| {
        // As with every catalog change, each window invalidates its old
        // shaped runs at the start of its next frame.
        core.frame(kui_core::Size::new(200., 100.), 1.).finish();
        core.measure_text("字", style, None).width
    };
    assert_eq!(measure(&mut core, &style), 10.);
    assert_eq!(initial.sources.iter().filter(|s| s.prepared()).count(), 1);
    core.add_font_data(mono_han_face("Added")).unwrap();
    assert_eq!(core.measure_text("字", &style, None).width, 14.);
    let large = TextStyle::new(40.).font(latin);
    assert_eq!(core.measure_text("字", &large, None).width, 28.);
    assert_eq!(measure(&mut core, &style), 14.);

    let path = dir.path().join("last.ttc");
    std::fs::write(
        &path,
        collection([
            font_face("Latin 48", 400, false, false),
            mono_han_face("Last"),
        ]),
    )
    .unwrap();
    db.load_font_file(path).unwrap();
    let late = super::prepare_catalog("en-US".into(), db, &initial.sources);
    let mut core = Core::new_in(&Session::with_font_catalog(late.fonts));
    let style = TextStyle::new(20.).font(core.add_system_font("Latin 0").unwrap());
    assert_eq!(measure(&mut core, &style), 14.);
    assert_eq!(late.sources.iter().filter(|s| s.prepared()).count(), 2);
}
