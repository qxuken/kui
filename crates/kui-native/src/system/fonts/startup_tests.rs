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
    let first = super::prepare_catalog("en-US".into(), &partial, &Default::default());
    let next = super::prepare_catalog("en-US".into(), &db, &first.sources);
    let session = Session::with_font_catalog(first.fonts);
    let mut core = Core::new_in(&session);
    assert_eq!(core.system_font_families(), ["Kui First"]);
    assert!(core.apply_font_catalog(next.fonts) > 0);
    assert_eq!(core.system_font_families(), ["Kui First", "Kui Second"]);
    assert!(core.add_system_font("Kui Second").is_some());
}
