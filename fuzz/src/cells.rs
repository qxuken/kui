//! Compare terminal copy to a character-by-character selection, including
//! reversed drags, rectangular selections and partially scrolled-off lines.
use crate::reuse::Kept;
use kui_core::{Cell, CellEnd, CellGrid, CellSelection, FontFamily, NodeSpec, Size, TextStyle};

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
    let &[w, h, a, b, c, d, flags, ref text @ ..] = data else {
        return;
    };
    let cols = usize::from(w % 12 + 1);
    let rows = usize::from(h % 6 + 1);
    let point = |line: u8, col: u8| (u64::from(line) % rows as u64, usize::from(col) % (cols + 1));
    let (a, b) = (point(a, b), point(c, d));
    let (lo, hi) = (a.min(b), a.max(b));
    let block = flags & 1 != 0;
    let glyphs = [' ', 'a', 'b', 'Ж', 'é', ' ', 'Ω', '0'];
    let at = |i: usize| glyphs[usize::from(text.get(i).copied().unwrap_or(0) % 8)];
    KEPT.with(|kept| {
        let (mut core, ()) = kept.core(|_| ());
        for origin in [0, u64::from(flags >> 1) % (rows as u64 + 1)] {
            let start = origin as usize * cols;
            let cells = (start..start + rows * cols)
                .map(|i| Cell::new(at(i), 0xffffffff, 0))
                .collect::<Vec<_>>();
            let mut ui = core.frame(Size::new(320., 160.), 1.);
            let key = ui.child_key("term");
            let grid = CellGrid {
                rows,
                cols,
                cells: &cells,
                style: TextStyle::new(14.).family(FontFamily::Mono),
                cursor: None,
                origin_line: origin,
            };
            ui.cells_keyed("term", &grid, NodeSpec::column().fill().selectable());
            ui.finish();
            if let Some(lines) = trace.as_deref_mut() {
                lines.push(crate::reuse::paint(&mut core).to_string());
            }
            let mut lines = Vec::new();
            for line in origin..origin + rows as u64 {
                let selected = (0..cols)
                    .filter(|&col| {
                        if block {
                            (lo.0..=hi.0).contains(&line)
                                && (lo.1.min(hi.1)..lo.1.max(hi.1)).contains(&col)
                        } else {
                            (lo..hi).contains(&(line, col))
                        }
                    })
                    .map(|col| at(line as usize * cols + col))
                    .collect::<String>();
                if !selected.is_empty() {
                    lines.push(selected.trim_end().to_owned());
                }
            }
            let expected = (!lines.is_empty()).then(|| lines.join("\n"));
            let ends = [CellEnd::new(a.0, a.1), CellEnd::new(b.0, b.1)];
            for [anchor, focus] in [ends, [ends[1], ends[0]]] {
                core.set_cell_selection(CellSelection::new(key, anchor, focus).block(block));
                assert_eq!(core.cell_selection_text(), expected);
            }
        }
        kept.done(core, (), false);
    });
}
