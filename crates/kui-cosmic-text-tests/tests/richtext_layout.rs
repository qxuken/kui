use cosmic_text::{Attrs, Buffer, FontSystem, Metrics, Shaping};

// Test for https://github.com/pop-os/cosmic-text/issues/364
//
// Empty lines at the start/end of a span should use that span's line height,
// not the buffer's default line height.
#[test]
fn empty_lines_use_span_metrics() {
    let mut font_system = FontSystem::new();

    let metrics = Metrics::new(32.0, 44.0);
    let mut buffer = Buffer::new(&mut font_system, metrics);
    let mut buffer = buffer.borrow_with(&mut font_system);

    let attrs = Attrs::new();
    let small_attrs = attrs.clone().metrics(Metrics::relative(8.0, 1.2));

    // The empty lines from \n\n at start and end should use 8.0 * 1.2 = 9.6 line height.
    // All newlines are inside the small_attrs span so the empty lines are clearly within it.
    buffer.set_rich_text(
        [
            ("Before", attrs.clone()),
            ("\n\n\nSmall\n\n", small_attrs),
            ("After", attrs.clone()),
        ],
        &attrs,
        Shaping::Advanced,
        None,
    );
    buffer.set_size(Some(500.0), Some(500.0));

    let line_heights: Vec<f32> = buffer.layout_runs().map(|run| run.line_height).collect();

    // line_heights should be:
    // [0] "Before"   -> 44.0 (buffer default)
    // [1] "" (empty)  -> 9.6  (small span metrics: 8.0 * 1.2)
    // [2] "" (empty)  -> 9.6  (small span metrics: 8.0 * 1.2)
    // [3] "Small"     -> 9.6  (small span metrics from glyphs)
    // [4] "" (empty)  -> 9.6  (small span metrics: 8.0 * 1.2)
    // [5] "After"     -> 44.0 (buffer default)
    assert_eq!(
        line_heights.len(),
        6,
        "expected 6 layout runs, got {}",
        line_heights.len()
    );
    assert!(
        (line_heights[0] - 44.0).abs() < 0.1,
        "line 0 should use buffer default: {}",
        line_heights[0]
    );
    assert!(
        (line_heights[1] - 9.6).abs() < 0.1,
        "line 1 (empty) should use span metrics: {}",
        line_heights[1]
    );
    assert!(
        (line_heights[2] - 9.6).abs() < 0.1,
        "line 2 (empty) should use span metrics: {}",
        line_heights[2]
    );
    assert!(
        (line_heights[4] - 9.6).abs() < 0.1,
        "line 4 (empty) should use span metrics: {}",
        line_heights[4]
    );
    assert!(
        (line_heights[5] - 44.0).abs() < 0.1,
        "line 5 should use buffer default: {}",
        line_heights[5]
    );
}

/// Two caret measurements can share a long word even when its byte
/// offset changes. Editing the word should replace that cached run.
#[test]
fn adjacent_queries_share_only_the_latest_long_run() {
    use cosmic_text::{AttrsList, AttrsOwned, ShapeLine, ShapeRunKey};

    let mut db = fontdb::Database::new();
    db.load_font_data(include_bytes!("../fonts/FiraMono-Medium.ttf").to_vec());
    let mut fs = FontSystem::new_with_locale_and_db("en-US".into(), db);
    let attrs = Attrs::new().family(fontdb::Family::Name("Fira Mono"));
    let list = AttrsList::new(&attrs);
    let key = |text: String| ShapeRunKey {
        text,
        default_attrs: AttrsOwned::new(&attrs),
        attrs_spans: Vec::new(),
        rtl: false,
    };
    let first = key("a".repeat(132));
    let edited = key("a".repeat(133));
    ShapeLine::new(&mut fs, &first.text, &list, Shaping::Advanced, 8);
    assert!(fs.shape_run_cache.get(&first).is_some());

    let shifted = format!("let {}", first.text);
    let line = ShapeLine::new(&mut fs, &shifted, &list, Shaping::Advanced, 8);
    let word = line.spans[0].words.last().unwrap();
    assert_eq!(word.glyphs[0].start, 4);
    assert_eq!(word.glyphs.last().unwrap().end, shifted.len());
    assert_eq!(fs.shape_run_cache.get(&first).unwrap()[0].start, 0);

    ShapeLine::new(&mut fs, &edited.text, &list, Shaping::Advanced, 8);
    assert!(fs.shape_run_cache.get(&first).is_none());
    assert_eq!(fs.shape_run_cache.get(&edited).unwrap().len(), 133);
    assert!(fs.shape_run_cache.get(&key("let".into())).is_some());
    fs.shape_run_cache.trim(0);
    assert!(fs.shape_run_cache.get(&edited).is_none());
}
