//! A warm paragraph after typing, deletion, undo, resize and restyling
//! must measure, place carets and paint as a new window would.
use crate::reuse::Kept;
use kui_core::{Core, Size, Span, TextStyle};

thread_local! {
    static KEPT: Kept<()> = const { Kept::new() };
}

pub fn run(data: &[u8]) {
    drive(data, None);
}

/// Record each frame for the fresh vs kept session test.
pub fn trace(data: &[u8]) -> Vec<String> {
    let mut lines = Vec::new();
    drive(data, Some(&mut lines));
    lines
}

fn drive(data: &[u8], mut trace: Option<&mut Vec<String>>) {
    // Commands precede a newline so a seed can carry arbitrary UTF-8 text.
    let (commands, initial) = match data.iter().take(17).position(|&b| b == b'\n') {
        Some(i) => (&data[..i], &data[i + 1..]),
        None => data.split_at(data.len().min(16)),
    };
    let mut text = String::from_utf8_lossy(&initial[..initial.len().min(256)]).into_owned();
    let mut undo = String::new();
    let mut style = TextStyle::new(14.);
    let mut width = None;
    let mut rich = false;
    KEPT.with(|kept| {
        let (mut warm, ()) = kept.core(|_| ());
        for cmd in std::iter::once(0).chain(commands.iter().copied()) {
            let n = text.chars().count();
            let point = (cmd as usize * 17) % (n + 1);
            let at = text
                .char_indices()
                .nth(point)
                .map_or(text.len(), |(i, _)| i);
            match cmd {
                0 => {}
                b'-' => {
                    undo.clone_from(&text);
                    if at < text.len() {
                        text.remove(at);
                    } else {
                        text.pop();
                    }
                }
                b'~' => std::mem::swap(&mut text, &mut undo),
                b'|' => rich = !rich,
                b'<' => width = Some(48.),
                b'>' => width = None,
                b'*' => style = TextStyle::new(16.).bold(),
                b'=' => style = TextStyle::new(14.),
                _ => {
                    undo.clone_from(&text);
                    text.insert(at, char::from(cmd));
                }
            }
            let cut = text.floor_char_boundary(at.min(text.len()));
            let spans = [Span::new(&text[..cut]), Span::new(&text[cut..]).bold()];
            let render = |core: &mut Core| {
                let mut ui = core.frame(Size::new(width.unwrap_or(1024.), 256.), 1.);
                let metrics = if rich {
                    ui.rich_text(&spans, style);
                    ui.measure_rich_text(&spans, &style, width)
                } else {
                    ui.text(&text, style);
                    ui.measure_text(&text, &style, width)
                };
                let carets = [0, cut, text.len()].map(|byte| {
                    if rich {
                        ui.caret_in_rich_text(&spans, &style, width, byte)
                    } else {
                        ui.caret_in_text(&text, &style, width, byte)
                    }
                });
                ui.finish();
                (metrics, carets, crate::reuse::paint(core))
            };
            let mut cold = Core::new_in(warm.session());
            let frame = render(&mut warm);
            assert_eq!(frame, render(&mut cold), "edit {cmd} at {cut}");
            if let Some(lines) = trace.as_deref_mut() {
                lines.push(format!("{frame:?}"));
            }
        }
        kept.done(warm, (), false);
    });
}
