//! The access tree below the node: an editor's laid-out lines as runs
//! with every character placed, its caret and selection as positions in
//! them, selection requests resolving in the core — and an app that owns
//! its text getting the same tree from `role="line"` nodes, with the
//! requests it alone can honour coming back as events.

use kui_core::{
    AccessAction, AccessRequest, Core, EditOptions, InputEvent, Key, NodeSpec, Role, Size, TextPos,
    TextStyle, TextWrap, Value,
};

fn editor_frame(core: &mut Core, initial: &str) -> Key {
    let mut ui = core.frame(Size::new(400.0, 300.0), 1.0);
    ui.configure_root(NodeSpec::column().fill().pad(10.0));
    let key = ui.text_edit(
        "doc",
        initial,
        &EditOptions {
            multiline: true,
            autofocus: true,
            ..Default::default()
        },
        NodeSpec::column()
            .width(300.0)
            .pad(4.0)
            .label("Doc")
            .on_change(Value::Null),
    );
    ui.finish();
    key
}

#[test]
fn a_built_in_editor_exposes_its_lines_as_runs() {
    let mut core = Core::new();
    let key = editor_frame(&mut core, "hello world\nsecond line");
    let tree = core.access_tree().clone();
    let node = tree.get(key).unwrap();
    assert_eq!(node.role, Role::MultilineTextInput);
    assert_eq!(node.value.as_deref(), Some("hello world\nsecond line"));
    assert!(node.focused);

    // Two lines, two runs; the first ends with its newline, a character
    // of its own with no width.
    assert_eq!(node.runs.len(), 2);
    let (a, b) = (&node.runs[0], &node.runs[1]);
    assert_eq!(a.text, "hello world\n");
    assert_eq!((a.line, a.start, a.end), (0, 0, 11));
    assert_eq!(a.char_lengths.len(), 12);
    assert!(a.char_lengths[..11].iter().all(|&l| l == 1));
    assert_eq!(a.word_starts, vec![0, 6]);
    assert_eq!(a.char_widths.len(), 12);
    assert!(a.char_widths[0] > 0.0);
    assert_eq!(a.char_widths[11], 0.0, "the newline has no width");
    assert!(
        a.char_positions.windows(2).all(|w| w[0] <= w[1]),
        "{:?}",
        a.char_positions
    );
    assert_eq!(
        a.char_positions[0], 0.0,
        "positions are relative to the run"
    );
    assert_eq!(b.text, "second line");
    assert_eq!((b.line, b.start, b.end), (1, 0, 11));
    assert_eq!(b.word_starts, vec![0, 7]);

    // Runs sit inside the node's content box, one under the other.
    assert!(a.rect.x >= node.rect.x + 4.0 - 0.01);
    assert!(a.rect.y >= node.rect.y + 4.0 - 0.01);
    assert!(b.rect.y > a.rect.y);
    assert!(a.rect.w > 0.0 && a.rect.h > 0.0);

    // A fresh caret: at the start, no selection.
    let start = TextPos {
        run: a.key,
        character: 0,
    };
    assert_eq!(node.focus, Some(start));
    assert_eq!(node.anchor, Some(start));
    assert_eq!(node.caret, Some(0));
    assert!(node.supports(AccessAction::SetTextSelection));
    assert!(node.supports(AccessAction::ReplaceSelectedText));

    // The same lines, the same runs: the hash is steady.
    let hash = tree.hash;
    editor_frame(&mut core, "ignored: the editor is retained");
    assert_eq!(core.access_tree().hash, hash);
}

#[test]
fn a_long_line_wraps_into_runs_and_splits_past_the_character_cap() {
    let mut core = Core::new();
    let long: String = (0..60).map(|i| format!("w{i} ")).collect();
    let key = editor_frame(&mut core, &long);
    let tree = core.access_tree().clone();
    let node = tree.get(key).unwrap();
    // Wrapped at 300px: several visual lines, all of buffer line 0, byte
    // ranges tiling the text in order without a newline anywhere.
    assert!(node.runs.len() > 1);
    let mut at = 0;
    for r in &node.runs {
        assert_eq!(r.line, 0);
        assert!(r.start >= at, "{} < {at}", r.start);
        assert!(r.char_lengths.len() <= kui_core::access::RUN_CHARS);
        assert!(!r.text.contains('\n'));
        assert_eq!(&long[r.start..r.end], r.text);
        at = r.end;
    }
    assert_eq!(at, long.trim_end().len().max(at.min(long.len())));
    // Later runs sit lower; positions inside each run start at zero.
    assert!(node.runs[1].rect.y > node.runs[0].rect.y);
    assert!(node.runs.iter().all(|r| r.char_positions[0] == 0.0));
}

/// A reader's `replaceSelectedText` goes in as typing does (backlog FZ11,
/// from the alpha.60 fuzz round): it went in raw, so it put in what no
/// keystroke, paste or declared value can - a line break in a field, a
/// bidi paragraph end (FZ6) - and the value an app declared back from
/// the `change` it reported was then not the text the editor held: `\u{1d}`
/// declared, `\u{1f}` held, as a declared value's paragraph ends are.
#[test]
fn a_readers_typing_goes_in_as_typing_does() {
    let mut core = Core::new();
    let field = |core: &mut Core, value: &str| {
        let mut ui = core.frame(Size::new(400.0, 300.0), 1.0);
        ui.configure_root(NodeSpec::column().fill().pad(10.0));
        let key = ui.text_edit_value(
            "field",
            value,
            &EditOptions {
                autofocus: true,
                ..Default::default()
            },
            NodeSpec::row()
                .width(300.0)
                .label("Field")
                .on_change(Value::Null),
        );
        ui.finish();
        key
    };
    let key = field(&mut core, "");
    let evs = core.handle_input(InputEvent::Access(
        AccessRequest::new(key, AccessAction::ReplaceSelectedText)
            .with_value("a\u{1d}b\nc\u{1e}\u{5d0}"),
    ));
    let changed = evs[0].data().and_then(|d| d.get_str("text")).unwrap();
    assert_eq!(changed, "abc\u{5d0}", "what typing drops is dropped");
    // The app declares back what it heard, and the editor holds it.
    field(&mut core, changed.to_string().as_str());
    assert_eq!(core.edit_text(key).as_deref(), Some("abc\u{5d0}"));
    // Nothing a field takes: no change.
    let evs = core.handle_input(InputEvent::Access(
        AccessRequest::new(key, AccessAction::ReplaceSelectedText).with_value("\u{1d}\n"),
    ));
    assert!(evs.is_empty());
}

#[test]
fn selection_requests_move_the_caret_and_type_over_it() {
    let mut core = Core::new();
    let key = editor_frame(&mut core, "hello world\nsecond line");
    let tree = core.access_tree().clone();
    let node = tree.get(key).unwrap();
    let (r0, r1) = (node.runs[0].key, node.runs[1].key);

    // "world\nsecond": from character 6 of line 0 to character 6 of line 1.
    let evs = core.handle_input(InputEvent::Access(
        AccessRequest::new(key, AccessAction::SetTextSelection).with_selection(
            TextPos {
                run: r0,
                character: 6,
            },
            TextPos {
                run: r1,
                character: 6,
            },
        ),
    ));
    assert!(evs.is_empty(), "a selection is not an edit");
    assert_eq!(core.copy_selection().as_deref(), Some("world\nsecond"));
    editor_frame(&mut core, "");
    let tree = core.access_tree().clone();
    let node = tree.get(key).unwrap();
    assert_eq!(
        node.anchor,
        Some(TextPos {
            run: node.runs[0].key,
            character: 6
        })
    );
    assert_eq!(
        node.focus,
        Some(TextPos {
            run: node.runs[1].key,
            character: 6
        })
    );
    assert_eq!(node.caret, Some(18));
    assert_eq!(node.selection, Some((6, 18)));

    // Typing over it: one change event, the text follows, the caret
    // lands after what was typed.
    let evs = core.handle_input(InputEvent::Access(
        AccessRequest::new(key, AccessAction::ReplaceSelectedText).with_value("there"),
    ));
    assert_eq!(evs.len(), 1);
    assert_eq!(evs[0].event.name(), "change");
    assert_eq!(
        evs[0].data().and_then(|d| d.get_str("text")),
        Some("hello there line"),
        "the whole text after the change"
    );
    assert_eq!(core.edit_text(key).as_deref(), Some("hello there line"));
    editor_frame(&mut core, "");
    let node = core.access_tree().get(key).unwrap().clone();
    assert_eq!(node.caret, Some(11));
    assert_eq!(node.selection, None);
    assert_eq!(node.runs.len(), 1);

    // A collapsed request at a line's end is the caret before its newline.
    let key2 = {
        let mut core2 = Core::new();
        let k = editor_frame(&mut core2, "ab\ncd");
        let r0 = core2.access_tree().get(k).unwrap().runs[0].key;
        let at_end = TextPos {
            run: r0,
            character: 2,
        };
        core2.handle_input(InputEvent::Access(
            AccessRequest::new(k, AccessAction::SetTextSelection).with_selection(at_end, at_end),
        ));
        editor_frame(&mut core2, "");
        let node = core2.access_tree().get(k).unwrap().clone();
        assert_eq!(node.caret, Some(2));
        assert_eq!(node.selection, None);
        assert_eq!(node.focus, Some(at_end));
        // Past the newline clamps to the same place.
        let past = TextPos {
            run: r0,
            character: 3,
        };
        core2.handle_input(InputEvent::Access(
            AccessRequest::new(k, AccessAction::SetTextSelection).with_selection(past, past),
        ));
        editor_frame(&mut core2, "");
        assert_eq!(core2.access_tree().get(k).unwrap().caret, Some(2));
        k
    };
    assert_ne!(key2, Key::ROOT);
}

/// An app that owns its text: an `on_key` sink declared a multiline
/// editor (with an `on_change` for a reader's setValue), a decorative
/// gutter, each drawn line a `role="line"` row made of two text nodes,
/// caret and anchor offsets on the lines holding them.
fn custom_frame(
    core: &mut Core,
    lines: &[&str],
    caret: (usize, u32),
    anchor: Option<(usize, u32)>,
) -> Key {
    custom_frame_in(core, lines, caret, anchor, TextStyle::new(14.0), 400.0)
}

/// [`custom_frame`] with the texts in `style`, `width` wide.
fn custom_frame_in(
    core: &mut Core,
    lines: &[&str],
    caret: (usize, u32),
    anchor: Option<(usize, u32)>,
    style: TextStyle,
    width: f32,
) -> Key {
    let mut ui = core.frame(Size::new(width, 300.0), 1.0);
    ui.configure_root(NodeSpec::column().fill());
    let sink = ui.with_keyed(
        "sink",
        NodeSpec::column()
            .fill()
            .on_key("ed")
            .on_change("ed")
            .role(Role::MultilineTextInput)
            .label("Doc"),
        |ui| {
            ui.with(NodeSpec::row(), |ui| {
                ui.with(NodeSpec::column().role(Role::None), |ui| {
                    for i in 0..lines.len() {
                        ui.text(&format!("{}", i + 1), style);
                    }
                });
                ui.with(NodeSpec::column(), |ui| {
                    for (i, l) in lines.iter().enumerate() {
                        let mut spec = NodeSpec::row().role(Role::Line);
                        if caret.0 == i {
                            spec = spec.caret(caret.1);
                        }
                        if let Some(a) = anchor
                            && a.0 == i
                        {
                            spec = spec.selection_anchor(a.1);
                        }
                        ui.with_keyed(&format!("l{i}"), spec, |ui| {
                            let (a, b) = l.split_at(l.len() / 2);
                            ui.text(a, style);
                            ui.text(b, style);
                        });
                    }
                });
            });
        },
    );
    ui.take_key_focus(sink);
    ui.finish();
    sink
}

/// A caret byte inside a character is that character's start, and the
/// tree is still there: slicing the run at it panicked, which the frame's
/// guard turned into an empty access tree every frame it stood.
#[test]
fn a_custom_caret_inside_a_character_lands_before_it() {
    let mut core = Core::new();
    // Two runs, "é" and "é": byte 1 is inside the first, 3 the second.
    for (caret, run, character) in [(1, 0, 0), (2, 1, 0), (3, 1, 0), (4, 1, 1)] {
        let sink = custom_frame(&mut core, &["éé"], (0, caret), None);
        let tree = core.access_tree().clone();
        let node = tree.get(sink).expect("the editor is in the tree");
        assert_eq!(node.runs.len(), 2);
        let focus = node.focus.expect("a caret");
        assert_eq!(
            (focus.run, focus.character),
            (node.runs[run].key, character),
            "caret at byte {caret}"
        );
        // The flat offsets are places in the value as well: a host slices
        // `value` at them (backlog RG145).
        let value = node.value.as_deref().unwrap();
        let flat = node.caret.expect("a flat caret");
        assert!(value.is_char_boundary(flat), "caret {caret} -> {flat}");
    }
    // And a selection's ends.
    let sink = custom_frame(&mut core, &["éé"], (0, 3), Some((0, 1)));
    let tree = core.access_tree().clone();
    let node = tree.get(sink).unwrap();
    let value = node.value.as_deref().unwrap();
    let (a, b) = node.selection.expect("a selection");
    assert!(
        value.is_char_boundary(a) && value.is_char_boundary(b),
        "{a}..{b} in {value:?}"
    );
}

#[test]
fn a_custom_editor_declares_its_lines_caret_and_selection() {
    let mut core = Core::new();
    let lines = ["fn main() {", "    hi", "}"];
    let sink = custom_frame(&mut core, &lines, (1, 6), Some((0, 3)));
    let tree = core.access_tree().clone();
    let node = tree.get(sink).unwrap();
    assert_eq!(node.role, Role::MultilineTextInput);
    assert_eq!(node.name.as_deref(), Some("Doc"));
    assert!(node.focused, "the key sink holds focus");
    assert_eq!(tree.focus, Some(sink));
    assert_eq!(node.value.as_deref(), Some("fn main() {\n    hi\n}"));
    // The gutter and the line rows are not nodes: the editor is the leaf.
    assert_eq!(tree.nodes.len(), 2);

    // Two text nodes per line, so two runs; the second carries the
    // newline, and byte ranges continue across them.
    assert_eq!(node.runs.len(), 6);
    assert_eq!(node.runs[0].text, "fn ma");
    assert_eq!(
        (node.runs[0].line, node.runs[0].start, node.runs[0].end),
        (0, 0, 5)
    );
    assert_eq!(node.runs[1].text, "in() {\n");
    assert_eq!(
        (node.runs[1].line, node.runs[1].start, node.runs[1].end),
        (0, 5, 11)
    );
    assert!(node.runs[1].rect.x > node.runs[0].rect.x);
    assert_eq!(node.runs[5].text, "}");
    assert_eq!(node.runs[4].text, "");
    assert_eq!(node.runs[4].line, 2);

    // Caret at the end of line 1 (offset 6): the line's last run, at its
    // end; the anchor three bytes into line 0's first run.
    assert_eq!(
        node.focus,
        Some(TextPos {
            run: node.runs[3].key,
            character: 3
        })
    );
    assert_eq!(
        node.anchor,
        Some(TextPos {
            run: node.runs[0].key,
            character: 3
        })
    );
    assert_eq!(node.caret, Some(18));
    assert_eq!(node.selection, Some((3, 18)));
    assert!(node.supports(AccessAction::SetTextSelection));
    assert!(node.supports(AccessAction::Focus));

    // Requests the core cannot honour come back as data, in the app's
    // own terms: line ordinals and byte offsets. A selection is a
    // `select` on the sink, typing over it a `text`, setting the whole
    // value a `change`.
    let evs = core.handle_input(InputEvent::Access(
        AccessRequest::new(sink, AccessAction::SetTextSelection).with_selection(
            TextPos {
                run: node.runs[0].key,
                character: 1,
            },
            TextPos {
                run: node.runs[3].key,
                character: 3,
            },
        ),
    ));
    assert_eq!(evs.len(), 1);
    assert_eq!(evs[0].key, sink);
    assert_eq!(evs[0].event.name(), "select");
    let pos = |line: i64, offset: i64| {
        Value::map([("line", Value::Int(line)), ("offset", Value::Int(offset))])
    };
    assert_eq!(
        evs[0].payload,
        Value::map([
            ("tag", Value::str("ed")),
            (
                "select",
                Value::map([("anchor", pos(0, 1)), ("focus", pos(1, 6))])
            ),
        ])
    );
    let evs = core.handle_input(InputEvent::Access(
        AccessRequest::new(sink, AccessAction::ReplaceSelectedText).with_value("x"),
    ));
    assert_eq!(evs[0].event.name(), "text");
    assert_eq!(
        evs[0].payload,
        Value::map([
            ("tag", Value::str("ed")),
            ("text", Value::map([("text", Value::str("x"))])),
        ])
    );
    let evs = core.handle_input(InputEvent::Access(
        AccessRequest::new(sink, AccessAction::SetValue).with_value("all new"),
    ));
    assert_eq!(evs[0].event.name(), "change");
    assert_eq!(
        evs[0].payload,
        Value::map([
            ("tag", Value::str("ed")),
            ("change", Value::map([("text", Value::str("all new"))])),
        ])
    );

    // No caret declared: no positions, value still there.
    let mut core = Core::new();
    let sink = custom_frame(&mut core, &lines, (99, 0), None);
    let node = core.access_tree().get(sink).unwrap().clone();
    assert_eq!(node.focus, None);
    assert_eq!(node.caret, None);
    assert_eq!(node.value.as_deref(), Some("fn main() {\n    hi\n}"));
}

#[test]
fn a_custom_editor_of_break_spaces_lines_declares_them_as_word_ones() {
    // Every `break-spaces` text is a long line, which has no buffer of its
    // own to walk: an editor of them had no runs and no caret (the alpha.22
    // regression pass).
    let lines = ["fn main() {", "    hi", "}"];
    let tree = |wrap: TextWrap| {
        let mut core = Core::new();
        let style = TextStyle::new(14.0).wrap(wrap);
        let sink = custom_frame_in(&mut core, &lines, (1, 6), Some((0, 3)), style, 400.0);
        core.access_tree().get(sink).unwrap().clone()
    };
    let word = tree(TextWrap::Word);
    let spaces = tree(TextWrap::BreakSpaces);
    assert_eq!(spaces.runs.len(), 6);
    assert!(spaces.focus.is_some());
    assert_eq!(spaces.runs, word.runs);
    assert_eq!(
        (spaces.focus, spaces.anchor, spaces.caret, spaces.selection),
        (word.focus, word.anchor, word.caret, word.selection)
    );

    // Wrapped: a run per row, every byte of the line in one of them.
    let mut core = Core::new();
    let long = "aaa bbb ccc ddd eee fff ggg hhh";
    let style = TextStyle::new(14.0).wrap(TextWrap::BreakSpaces);
    let mut ui = core.frame(Size::new(400.0, 300.0), 1.0);
    ui.configure_root(NodeSpec::column().fill());
    let sink = ui.with_keyed(
        "sink",
        NodeSpec::column()
            .fill()
            .on_key("ed")
            .role(Role::MultilineTextInput),
        |ui| {
            let line = NodeSpec::column().width(60.0).role(Role::Line);
            ui.with_keyed("l0", line.clone().caret(30), |ui| ui.text(long, style));
            ui.with_keyed("l1", line, |ui| ui.text("x", style));
        },
    );
    ui.take_key_focus(sink);
    ui.finish();
    let node = core.access_tree().get(sink).unwrap().clone();
    let first: Vec<_> = node.runs.iter().filter(|r| r.line == 0).collect();
    assert!(first.len() > 2, "{first:?}");
    let text: String = first.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(text, format!("{long}\n"));
    for pair in first.windows(2) {
        assert_eq!(pair[0].end, pair[1].start, "{first:?}");
    }
    let rows = first
        .iter()
        .map(|r| r.rect.y)
        .fold(Vec::<f32>::new(), |mut v, y| {
            if v.last() != Some(&y) {
                v.push(y);
            }
            v
        });
    assert!(rows.len() > 1, "{first:?}");
    assert!(node.focus.is_some());
}

#[test]
fn a_key_sink_is_a_focusable_group() {
    let mut core = Core::new();
    let mut ui = core.frame(Size::new(400.0, 300.0), 1.0);
    let sink = ui.leaf_keyed(
        "canvas",
        NodeSpec::column().fill().key_sink().label("Canvas"),
    );
    ui.finish();
    let tree = core.access_tree().clone();
    let node = tree.get(sink).expect("a key sink is in the tree");
    assert_eq!(node.role, Role::Group);
    assert!(node.supports(AccessAction::Focus));
    assert!(!node.focused);
    core.handle_input(InputEvent::Access(AccessRequest::new(
        sink,
        AccessAction::Focus,
    )));
    assert_eq!(core.key_focus(), Some(sink));
}

#[test]
fn virtual_lines_keep_utf8_ranges_word_boundaries_and_visible_line_ordinals() {
    use std::sync::Arc;
    let mut core = Core::new();
    let long = format!("{} слово", "猫".repeat(200));
    let lines: Arc<[Arc<str>]> = [
        Arc::from(long.as_str()),
        Arc::from("אבג"),
        Arc::from("a\nb"),
        Arc::from(""),
    ]
    .into();
    let frame = |core: &mut Core, prefix: Arc<[Arc<str>]>| {
        let mut ui = core.frame(Size::new(400.0, 200.0), 1.0);
        let editor = ui.with_keyed(
            "editor",
            NodeSpec::column()
                .on_key("edit")
                .role(Role::MultilineTextInput),
            |ui| {
                ui.virtual_editor_lines(prefix);
                ui.text_in(
                    NodeSpec::row().role(Role::Line).caret(2),
                    "ok",
                    TextStyle::new(14.0),
                );
            },
        );
        ui.finish();
        core.access_tree().get(editor).unwrap().clone()
    };
    let node = frame(&mut core, lines.clone());
    assert_eq!(
        node.value.as_deref(),
        Some(format!("{long}\nאבג\na\nb\n\nok").as_str())
    );
    assert_eq!(node.caret, Some(node.value.as_ref().unwrap().len()));
    assert_eq!(node.line_offset(node.focus.unwrap()), Some((4, 2)));
    assert_eq!(
        node.line_offset(node.text_pos(0, 601).unwrap()),
        Some((0, 601))
    );
    assert_eq!(node.line_offset(node.text_pos(2, 2).unwrap()), Some((2, 2)));
    assert!(node.runs.iter().find(|r| r.line == 1).unwrap().rtl);
    let word = node.runs.iter().find(|r| r.text.contains("слово")).unwrap();
    assert!(word.word_starts.contains(&1));
    for run in node.runs.iter().filter(|r| r.line < 4) {
        assert_eq!(run.rect, kui_core::Rect::default());
        assert_eq!(run.char_lengths.len(), run.char_widths.len());
        assert_eq!(run.char_lengths.len(), run.char_positions.len());
        assert_eq!(
            run.char_lengths.iter().map(|b| *b as usize).sum::<usize>(),
            run.text.len()
        );
    }
    assert_eq!(node, frame(&mut core, lines));
    let changed = frame(&mut core, [Arc::from("новый")].into());
    assert_eq!(changed.value.as_deref(), Some("новый\nok"));
    assert_eq!(changed.line_offset(changed.focus.unwrap()), Some((1, 2)));
}

#[test]
fn materializing_a_virtual_line_preserves_selection_offsets_after_hard_breaks() {
    use std::sync::Arc;
    let mut core = Core::new();
    let text = "a\nאב";
    for drawn in [false, true, false] {
        let mut ui = core.frame(Size::new(400.0, 200.0), 1.0);
        let editor = ui.with_keyed(
            "editor",
            NodeSpec::column()
                .on_key("ed")
                .role(Role::MultilineTextInput),
            |ui| {
                if drawn {
                    ui.text_in(NodeSpec::row().role(Role::Line), text, TextStyle::new(14.0));
                } else {
                    ui.virtual_editor_lines([Arc::from(text)].into());
                }
                ui.text_in(
                    NodeSpec::row().role(Role::Line).caret(1),
                    "z",
                    TextStyle::new(14.0),
                );
            },
        );
        ui.finish();
        let node = core.access_tree().get(editor).unwrap();
        for byte in [0, 1, 2, 4, 6] {
            assert_eq!(
                node.line_offset(node.text_pos(0, byte).unwrap()),
                Some((0, byte))
            );
        }
        assert_eq!(node.caret, Some(text.len() + 2));
        assert_eq!(node.line_offset(node.focus.unwrap()), Some((1, 1)));
        assert!(
            node.runs
                .iter()
                .find(|r| r.text.starts_with('א'))
                .unwrap()
                .rtl
        );
    }
}

#[test]
fn a_bidi_run_encloses_its_characters_after_an_edit() {
    let mut core = Core::new();
    let key = editor_frame(&mut core, "abc\nsecond");
    assert_eq!(core.access_tree().get(key).unwrap().runs[0].text, "abc\n");
    core.edit.set_selection(key, (0, 0), (0, 3));
    core.handle_input(InputEvent::Commit("אבגדה".into()));
    editor_frame(&mut core, "");
    let node = core.access_tree().get(key).unwrap();
    let run = &node.runs[0];
    assert_eq!(run.text, "אבגדה\n");
    assert!(run.rtl);
    assert!(run.rect.w > 0., "{run:?}");
    for (&x, &w) in run.char_positions.iter().zip(&run.char_widths) {
        assert!(x >= -0.001 && x + w <= run.rect.w + 0.001, "{run:?}");
    }
    assert_eq!(node.runs[1].text, "second");
}

#[test]
fn refilled_runs_match_a_fresh_editor_after_splitting_and_merging_lines() {
    let mut core = Core::new();
    let key = editor_frame(&mut core, "old words here");
    let mut last = (0, 14);
    for replacement in ["אבג\n\nxyz 🙂", "one", "a\nא b\nend"] {
        core.access_tree();
        core.edit.set_selection(key, (0, 0), last);
        core.handle_input(InputEvent::Commit(replacement.into()));
        editor_frame(&mut core, "");
        let mut fresh = Core::new();
        editor_frame(&mut fresh, replacement);
        let node = core.access_tree().get(key).unwrap();
        assert_eq!(node.runs, fresh.access_tree().get(key).unwrap().runs);
        let (line, text) = replacement.split('\n').enumerate().last().unwrap();
        last = (line, text.len());
        assert_eq!(node.line_offset(node.focus.unwrap()), Some(last));
    }
}
