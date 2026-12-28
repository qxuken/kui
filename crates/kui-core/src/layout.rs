//! The flex solver: clay-style layout over the flat tree, run by
//! [`compute`] once per frame.
//!
//! Each node declares a [`Sizing`] per axis (`Fit`,
//! `Grow`, `Fixed`, `Percent` or a size expression), optional clamps, a
//! direction, padding, gap and alignment; see
//! [`LayoutSpec`](crate::spec::LayoutSpec). The solver resolves them in
//! five passes over the preorder tree:
//!
//! 1. fit widths (reverse: children before parents)
//! 2. grow widths (forward: parents before children)
//! 3. fit heights (reverse; text wraps at its final width here)
//! 4. grow heights (forward)
//! 5. positions (forward)
//!
//! A wrapping row breaks its children into lines in pass 2 and every later
//! pass reads that grouping, which is why wrapping is rows-only: a row's
//! width is final before its height is measured, where a column would need
//! its height first. A sixth pass runs only on a frame with a float
//! anchored to a node by key (`FloatAnchor::Node`), since such a float's
//! anchor may come later in preorder; its subtree is laid out again from
//! the anchor's final rect.
//!
//! A table (`LayoutSpec::table`) is a column whose rows' cells line up:
//! pass 1 reaches the table after its rows and cells and sets every fit
//! cell to its column's widest and every row to the columns' width, so the
//! table's own fit width is the aligned columns; pass 2 reaches it before
//! its rows, resolves the columns against the widest row once and writes
//! each column's width into its cells, and a row of a table then leaves
//! its children alone. A column, a table or a leaf straight under the
//! table has no cells.
//!
//! Text measurement goes through [`TextMeasure`], so the solver is
//! testable with a deterministic stub and never depends on system fonts.

use crate::geom::{Rect, Size, Vec2};
use crate::scroll::ScrollStore;
use crate::spec::{Align, Dir, FloatAnchor, Min, Sizing};
use crate::tree::{NIL, NodeContent, Tree};

/// Whether node `i` is out of flow: a float, or hidden (ADR 0069), which
/// takes no room in its parent either. Gated on the tree-level flags
/// first: on a frame with neither this is two predicted branches rather
/// than a read through every child's spec.
#[inline]
fn is_float(tree: &Tree, i: u32) -> bool {
    (tree.any_float && tree.specs[i as usize].layout.float.is_some()) || tree.is_hidden(i as usize)
}

/// Where in the free space one thing sits: 0 at the start, 1 at the end.
/// The spreads and `Baseline` mean nothing for a single placement — a
/// cross axis, a float's attach point — and land where a spread puts a
/// lone child (`diag::ALIGN_IGNORED` says so where one is declared).
fn align_factor(a: Align) -> f32 {
    match a {
        Align::Start | Align::SpaceBetween | Align::Baseline => 0.0,
        Align::Center | Align::SpaceAround | Align::SpaceEvenly => 0.5,
        Align::End => 1.0,
    }
}

/// How the main axis's free space is dealt out to `n` in-flow children:
/// what goes before the first, and what goes between each two on top of
/// the gap. Nothing is dealt when nothing is free, so a
/// run that overflows or holds a grow child is laid out by its gaps
/// alone, whatever the alignment.
fn main_spread(a: Align, free: f32, n: u32) -> (f32, f32) {
    let n = n as f32;
    match a {
        Align::SpaceBetween if n > 1.0 => (0.0, free / (n - 1.0)),
        Align::SpaceAround if n > 0.0 => (free / (2.0 * n), free / n),
        Align::SpaceEvenly => (free / (n + 1.0), free / (n + 1.0)),
        _ => (align_factor(a) * free, 0.0),
    }
}

fn mirror(a: Align) -> Align {
    match a {
        Align::Start => Align::End,
        Align::End => Align::Start,
        other => other,
    }
}

/// Whether the in-flow children of `i` line up by their baselines: a row
/// that says so. A column's cross axis is horizontal, where a baseline is
/// not a line, so it lays out as `Start` there (as CSS does).
#[inline]
fn baseline_row(tree: &Tree, i: u32) -> bool {
    let l = &tree.specs[i as usize].layout;
    l.cross_align == Align::Baseline && l.dir == Dir::Row
}

/// Whether child `c` of a baseline row takes part in the alignment: a
/// child whose height is `Grow` or `Percent` is sized against the line
/// and fills it, so it sits at the line's top and its height does not
/// count toward the line's (as in `line_extents`).
#[inline]
fn aligns_by_baseline(tree: &Tree, c: u32) -> bool {
    !matches!(
        child_sizing(tree, c, AxisSel::Height),
        Sizing::Grow(_) | Sizing::Percent(_) | Sizing::Calc(_)
    )
}

/// The first baseline of node `i`, logical px below its top edge, or
/// `None` when nothing inside it is text. A text node's
/// and an editor's are measured (`TextMeasure::baseline`, stored by
/// `fit_heights` on a frame that has a baseline row); a container's is
/// its first in-flow child's, carried down through where that child
/// sits in it — which is why this reads sizes only, and can answer in
/// the fit pass as well as in `positions`. Scrolling is ignored: a
/// scrolled list's baseline is its unscrolled first row's.
fn first_baseline(tree: &Tree, i: u32) -> Option<f32> {
    match tree.content[i as usize] {
        NodeContent::Text(_) | NodeContent::Edit(_) => tree
            .baseline
            .get(i as usize)
            .copied()
            .filter(|b| b.is_finite()),
        NodeContent::Container => {
            let f = first_in_flow(tree, i);
            if f == NIL {
                return None;
            }
            let spec = &tree.specs[i as usize].layout;
            let size = tree.size[i as usize];
            let fs = tree.size[f as usize];
            match spec.dir {
                Dir::Column => {
                    let fb = first_baseline(tree, f)?;
                    let content = (size.h - spec.padding.y()).max(0.0);
                    let (mut used, mut n) = (0.0f32, 0u32);
                    for c in tree.children(i) {
                        if !is_float(tree, c) {
                            used += tree.size[c as usize].h;
                            n += 1;
                        }
                    }
                    if n > 1 {
                        used += spec.gap * (n - 1) as f32;
                    }
                    let (lead, _) = main_spread(spec.main_align, (content - used).max(0.0), n);
                    Some(spec.padding.t + lead + fb)
                }
                Dir::Row => {
                    let end = if wraps(tree, i) {
                        line_end(tree, f)
                    } else {
                        NIL
                    };
                    if spec.cross_align == Align::Baseline {
                        // The row's own shared baseline, when anything in
                        // its first line has one.
                        let (above, _, any) = line_baseline(tree, f, end);
                        return any.then_some(spec.padding.t + above);
                    }
                    let fb = first_baseline(tree, f)?;
                    let extent = if end == NIL {
                        (size.h - spec.padding.y()).max(0.0)
                    } else {
                        line_extents(tree, f, end, spec.gap).1
                    };
                    let off = align_factor(spec.cross_align) * (extent - fs.h).max(0.0);
                    Some(spec.padding.t + off + fb)
                }
            }
        }
        _ => None,
    }
}

/// A baseline line `[c, end)`'s shared baseline: the most any taking
/// part reaches above it, the most any hangs below it, and whether any
/// child had a baseline of its own. A child with none aligns its bottom
/// edge (CSS's synthesized baseline), so all of it is above.
fn line_baseline(tree: &Tree, c: u32, end: u32) -> (f32, f32, bool) {
    let (mut above, mut below, mut any) = (0.0f32, 0.0f32, false);
    let mut k = c;
    while k != end && k != NIL {
        if !is_float(tree, k) && aligns_by_baseline(tree, k) {
            let h = tree.size[k as usize].h;
            let b = match first_baseline(tree, k) {
                Some(b) => {
                    any = true;
                    b
                }
                None => h,
            };
            above = above.max(b);
            below = below.max(h - b);
        }
        k = tree.next_sibling[k as usize];
    }
    (above, below, any)
}

/// One axis of float attachment: anchor point minus self point, plus offset.
fn attach(
    anchor_pos: f32,
    anchor_len: f32,
    self_len: f32,
    anchor_pt: Align,
    self_pt: Align,
    off: f32,
) -> f32 {
    anchor_pos + align_factor(anchor_pt) * anchor_len - align_factor(self_pt) * self_len + off
}

/// How far `[pos, pos+len]` sticks out of `[0, limit]`.
fn overflow(pos: f32, len: f32, limit: f32) -> f32 {
    (-pos).max(0.0) + (pos + len - limit).max(0.0)
}

/// Whether `i` breaks its children into wrap lines.
///
/// Rows only, and never on a main axis that scrolls. Breaking needs a
/// definite main size to break against, and the pass order hands a row one
/// — its width is final in pass 2, before its height is measured in pass 3,
/// so a line's cross extent is known by the time anything needs it. A
/// column is the mirror image and does not work: its main size is not final
/// until pass 4, two passes after the cross-axis fit that would have to sum
/// the lines. `scroll_x` says the same thing a different way — an axis that
/// scrolls is unbounded, and an unbounded axis has nothing to break
/// against. `diag::WRAP_IGNORED` reports both. Always inlined: asked of
/// every node in three passes, as a call it cost the 10k grid 2% (C48).
#[inline(always)]
fn wraps(tree: &Tree, i: u32) -> bool {
    if !tree.any_wrap {
        return false;
    }
    let s = &tree.specs[i as usize].layout;
    s.wrap && s.dir == Dir::Row && !s.scroll_x && !is_table_row(tree, i)
}

/// Whether `i` is a row of a table: an in-flow `Row` container child of
/// a table. Anything else straight under the table — a heading text
/// beside the rows, a `column` section wrapping a heading over a row, a
/// nested table — has no cells and keeps its own width, and its children
/// are its own. Gated on the tree-level flag first, as
/// [`is_float`] is. The rules (`emit_rules`) ask it too, so a table's
/// grid is drawn over the rows its columns were laid across.
#[inline]
pub(crate) fn is_table_row(tree: &Tree, i: u32) -> bool {
    if !tree.any_table {
        return false;
    }
    let p = tree.parent[i as usize];
    p != NIL
        && tree.specs[p as usize].layout.is_table()
        && row_shaped(
            &tree.specs[i as usize].layout,
            matches!(tree.content[i as usize], NodeContent::Container),
        )
}

/// The half of [`is_table_row`] a node answers alone: an in-flow `Row`
/// container (`container` false for a text, an image, any leaf). A
/// departing table's ghost has no tree to ask, and asks this of the
/// children it copied.
#[inline]
pub(crate) fn row_shaped(spec: &crate::spec::LayoutSpec, container: bool) -> bool {
    spec.dir == Dir::Row && container && spec.float.is_none()
}

/// Whether `i` is a cell of a table: an in-flow child of a table row.
#[inline]
fn is_table_cell(tree: &Tree, i: u32) -> bool {
    if !tree.any_table {
        return false;
    }
    let p = tree.parent[i as usize];
    p != NIL && is_table_row(tree, p) && !is_float(tree, i)
}

/// One column of a table, as its cells declared it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Col {
    /// The widest cell's fitted width: a `Fixed` cell's px, a `Fit`
    /// cell's content, a `Grow` or `Percent` cell's floor.
    fit: f32,
    /// The largest `Grow` factor among the cells, 0 for none: the column
    /// grows with the table when any cell asked to.
    grow: f32,
    /// The largest `Percent` among the cells, 0 for none; read only when
    /// nothing grows.
    pct: f32,
    /// The largest size expression among the cells, in px
    /// of the room the columns are laid across: the column is the larger
    /// of it and `pct` of that room. Each cell's is resolved and the
    /// largest kept, as `pct` keeps the largest percentage — two
    /// expressions cannot be compared until they are numbers, and the
    /// first row's once stood for the column. In the fit pass, before
    /// there is a room, only whether there is one (`Some(0.0)`).
    calc: Option<f32>,
    /// Whether any cell is `Fixed`: a fixed column is never shrunk.
    fixed: bool,
    frozen: bool,
    /// The strictest clamps its cells declared: the largest floor and
    /// the smallest ceiling.
    min: f32,
    max: f32,
    /// The width resolved for it.
    w: f32,
}

impl Col {
    fn clamp(&self, w: f32) -> f32 {
        w.clamp(self.min, self.max.max(self.min))
    }
}

/// The columns of table `i`, read off its cells' current widths and
/// specs: the nth in-flow child of each in-flow row is a cell of column
/// n, and a row with fewer cells fills the first columns. A text cell
/// has no spec sizing and reads as `Fit`. `room` is what a calc cell
/// resolves against — `None` in the fit pass, which reads no calc.
fn table_columns(tree: &mut Tree, i: u32, room: Option<f32>) -> Vec<Col> {
    let mut cols = std::mem::take(&mut tree.table_scratch);
    cols.clear();
    for row in tree.children(i) {
        if !is_table_row(tree, row) {
            continue;
        }
        let mut j = 0usize;
        for cell in tree.children(row) {
            if is_float(tree, cell) {
                continue;
            }
            if j == cols.len() {
                cols.push(Col {
                    max: f32::INFINITY,
                    ..Col::default()
                });
            }
            let col = &mut cols[j];
            let spec = tree.specs[cell as usize].layout;
            col.fit = col.fit.max(tree.size[cell as usize].w);
            match child_sizing(tree, cell, AxisSel::Width) {
                Sizing::Grow(f) => col.grow = col.grow.max(f.max(0.0)),
                Sizing::Percent(p) => col.pct = col.pct.max(p),
                Sizing::Calc(c) => {
                    let px = room.map_or(0.0, |r| c.resolve(r));
                    col.calc = Some(col.calc.map_or(px, |w| w.max(px)));
                }
                Sizing::Fixed(_) => col.fixed = true,
                Sizing::Fit => {}
            }
            if !matches!(tree.content[cell as usize], NodeContent::Text(_)) {
                col.min = col.min.max(spec.min_w.resolved());
                col.max = col.max.min(spec.max_w_px());
            }
            j += 1;
        }
    }
    cols
}

/// The width row `row` needs for `cols` — its cells at the columns'
/// widths, the gaps between them and its padding — which is what a
/// `Fit` row of a table is.
fn table_row_fit(tree: &Tree, row: u32, cols: &[Col]) -> f32 {
    let spec = tree.specs[row as usize].layout;
    let mut w = 0.0f32;
    let mut n = 0u32;
    for cell in tree.children(row) {
        if is_float(tree, cell) {
            continue;
        }
        w += cols.get(n as usize).map_or(0.0, |c| c.w);
        n += 1;
    }
    if n > 1 {
        w += spec.gap * (n - 1) as f32;
    }
    w + spec.padding.x()
}

/// Writes each column's width into its cells and sizes the rows to them.
/// A text cell takes the width too — `fit_heights` keeps it.
///
/// Which rows: in pass 1 (`fitting`) every row but a `Fixed` one — the
/// `grow` and percent rows included, whose own pass-1 width is 0 — so
/// the table's fit width, read next, is its columns' and a `Fit` table
/// of `grow` rows is the aligned list and not nothing. Pass 2 sizes them
/// for good, and the fit is only the number the table reads.
/// In pass 2 the `Fit` rows, and — when the table scrolls x — every row
/// widened to its columns if they overflow it, since a `grow` row is the
/// table's own width and `positions` measures a scroll container's
/// content from its children's boxes: without this the overflow the
/// table kept was clipped and `scroll_max.x` was 0. A
/// table that does not scroll leaves its rows' boxes alone, as any row
/// is left when fixed children overflow it.
fn table_apply(tree: &mut Tree, i: u32, cols: &[Col], fitting: bool) {
    let scrolls = tree.specs[i as usize].layout.scroll_x;
    let mut row = tree.first_child[i as usize];
    while row != NIL {
        if is_table_row(tree, row) {
            let mut j = 0usize;
            let mut cell = tree.first_child[row as usize];
            while cell != NIL {
                if !is_float(tree, cell) {
                    tree.size[cell as usize].w = cols[j].w;
                    j += 1;
                }
                cell = tree.next_sibling[cell as usize];
            }
            let spec = tree.specs[row as usize].layout;
            match spec.width {
                Sizing::Fit => {
                    let fit = table_row_fit(tree, row, cols);
                    tree.size[row as usize].w = spec.clamp_w(fit);
                }
                Sizing::Fixed(_) => {}
                Sizing::Grow(_) | Sizing::Percent(_) | Sizing::Calc(_) if fitting => {
                    let fit = table_row_fit(tree, row, cols);
                    tree.size[row as usize].w = spec.clamp_w(fit);
                }
                Sizing::Grow(_) | Sizing::Percent(_) | Sizing::Calc(_) => {}
            }
            if scrolls && !fitting {
                let fit = table_row_fit(tree, row, cols);
                let w = &mut tree.size[row as usize].w;
                *w = w.max(fit);
            }
        }
        row = tree.next_sibling[row as usize];
    }
}

/// Pass 1's table step: every column at its fit — the widest cell — and
/// the rows fitted to that, so the table's own fit width (read next, by
/// the caller) is the aligned one. A growing column sits at its floor
/// here, as a grow child of any row does.
fn table_fit(tree: &mut Tree, i: u32) {
    let mut cols = table_columns(tree, i, None);
    for col in &mut cols {
        col.w = col.clamp(col.fit);
    }
    table_apply(tree, i, &cols, true);
    tree.table_scratch = cols;
}

/// Pass 2's table step, at the table node, before its rows: the columns
/// resolved once against the widest row's content — `Percent` columns
/// take their cut, `Fixed` and `Fit` ones sit at their fit, `Grow`
/// columns split what is left in the freeze loop `distribute_run` runs
/// (a clamped column is frozen and the rest re-share) — and, when the
/// fits alone overflow the row and the table does not scroll x, the
/// `Fit` columns compressed toward their floors largest first, as
/// `shrink_axis` compresses a row's children. Then written into every
/// cell, so the rows have nothing left to distribute.
fn table_resolve(tree: &mut Tree, i: u32) {
    // How many columns: the most cells any row has, as `table_columns`
    // counts them — known before the columns are read, since they read
    // the clamps resolved just below.
    let n = tree
        .children(i)
        .filter(|&row| is_table_row(tree, row))
        .map(|row| tree.children(row).filter(|&c| !is_float(tree, c)).count())
        .max()
        .unwrap_or(0);
    if n == 0 {
        return;
    }
    // The widest row's content: what the columns are laid across. Rows
    // are usually `grow`, and then this is the table's content box less
    // the row's own padding and gaps.
    let mut avail = 0.0f32;
    for row in tree.children(i) {
        if !is_table_row(tree, row) {
            continue;
        }
        let spec = tree.specs[row as usize].layout;
        let chrome = spec.padding.x() + spec.gap * (n as f32 - 1.0);
        avail = avail.max(tree.size[row as usize].w - chrome);
    }
    let avail = avail.max(0.0);
    // A cell's size-expression clamps, against the room its column's
    // width takes its cut of: a `Percent` or calc width resolves against
    // `avail` below, and in a plain row a child's width and its clamps
    // share one room, so a cell's do too — `maxWidth "50%"` and `width
    // "50%"` beside it are one number. They once took the row's content
    // with the gaps in, and the clamp came out wider than the width. The
    // rows are wide by now, and the columns read the clamps next. A float
    // in a row is no cell: its clamps are its anchor's, in `distribute_axis`.
    if tree.any_calc_bound {
        let mut row = tree.first_child[i as usize];
        while row != NIL {
            if is_table_row(tree, row) {
                let mut cell = tree.first_child[row as usize];
                while cell != NIL {
                    if !is_float(tree, cell) {
                        resolve_bounds(tree, cell, AxisSel::Width, avail);
                    }
                    cell = tree.next_sibling[cell as usize];
                }
            }
            row = tree.next_sibling[row as usize];
        }
    }
    let mut cols = table_columns(tree, i, Some(avail));
    debug_assert_eq!(cols.len(), n);
    let mut used = 0.0f32;
    let mut grow_total = 0.0f32;
    for col in &mut cols {
        if col.grow > 0.0 {
            grow_total += col.grow;
            col.w = col.clamp(0.0);
        } else if col.pct > 0.0 || col.calc.is_some() {
            let calc = col.calc.unwrap_or(0.0);
            col.w = col.clamp((avail * col.pct).max(calc));
            used += col.w;
        } else {
            col.w = col.clamp(col.fit);
            used += col.w;
        }
    }
    if grow_total > 0.0 {
        loop {
            let remain = (avail - used).max(0.0);
            let mut froze = false;
            for col in &mut cols {
                if col.grow <= 0.0 || col.frozen {
                    continue;
                }
                let share = remain * col.grow / grow_total;
                col.w = col.clamp(share);
                if (col.w - share).abs() > 0.01 {
                    col.frozen = true;
                    used += col.w;
                    grow_total -= col.grow;
                    froze = true;
                }
            }
            if !froze || grow_total <= 0.0 {
                break;
            }
        }
    }
    // The shrink: the fit columns pay the overflow, largest first, down
    // to their floors — never a fixed, a percent or a growing one.
    let total: f32 = cols.iter().map(|c| c.w).sum();
    let mut deficit = total - avail;
    if deficit > 0.5 && !tree.specs[i as usize].layout.scroll_x {
        let shrinkable = |c: &Col| !c.fixed && c.grow <= 0.0 && c.pct <= 0.0 && c.calc.is_none();
        let mut guard = 0;
        while deficit > 0.5 && guard < 128 {
            guard += 1;
            let mut largest = f32::NEG_INFINITY;
            let mut second = 0.0f32;
            let mut count = 0u32;
            for c in cols.iter().filter(|c| shrinkable(c) && c.w > c.min + 0.01) {
                if c.w > largest + 0.01 {
                    second = if largest.is_finite() {
                        largest.max(second)
                    } else {
                        second
                    };
                    largest = c.w;
                    count = 1;
                } else if c.w > largest - 0.01 {
                    count += 1;
                } else if c.w > second {
                    second = c.w;
                }
            }
            if count == 0 {
                break;
            }
            let target = (largest - deficit / count as f32).max(second).max(0.0);
            let mut shrunk_any = false;
            for c in cols.iter_mut().filter(|c| shrinkable(c)) {
                if c.w > largest - 0.01 {
                    let new = target.max(c.min);
                    if new < c.w {
                        deficit -= c.w - new;
                        c.w = new;
                        shrunk_any = true;
                    }
                }
            }
            if !shrunk_any {
                break;
            }
        }
    }
    table_apply(tree, i, &cols, false);
    tree.table_scratch = cols;
}

/// The first in-flow child of `i` (`NIL` when it has none).
fn first_in_flow(tree: &Tree, i: u32) -> u32 {
    let mut c = tree.first_child[i as usize];
    while c != NIL && is_float(tree, c) {
        c = tree.next_sibling[c as usize];
    }
    c
}

/// The first in-flow child after `c`'s wrap line (`NIL` at the end). Line
/// numbers only ever go up in child order, so one line's in-flow children
/// are a contiguous sibling run and `[c, line_end(c))` is the whole line.
fn line_end(tree: &Tree, c: u32) -> u32 {
    let l = tree.line[c as usize];
    let mut n = tree.next_sibling[c as usize];
    while n != NIL && (is_float(tree, n) || tree.line[n as usize] == l) {
        n = tree.next_sibling[n as usize];
    }
    n
}

/// Extents of the line `[c, end)`, in one walk: `(main, cross)`.
///
/// Main is its children plus the gaps between them. Cross is its tallest
/// child that has a cross size of its own — Grow and Percent children are
/// skipped by *sizing*, not by their current number, because they are
/// sized against the extent this returns and reading them back would make
/// a line's height depend on whether pass 4 had run yet. Skipping them
/// measures the same thing in every pass, and matches an unwrapped row,
/// where a grow child contributes nothing to a fit height either.
/// Wrapping is rows-only, so main is width and cross is height.
fn line_extents(tree: &Tree, c: u32, end: u32, gap: f32) -> (f32, f32) {
    let baseline = tree.any_baseline && c != NIL && baseline_row(tree, tree.parent[c as usize]);
    let mut main = 0.0f32;
    let mut cross = 0.0f32;
    let mut n = 0u32;
    let mut k = c;
    while k != end && k != NIL {
        if !is_float(tree, k) {
            let size = tree.size[k as usize];
            main += size.w;
            if !matches!(
                child_sizing(tree, k, AxisSel::Height),
                Sizing::Grow(_) | Sizing::Percent(_) | Sizing::Calc(_)
            ) {
                cross = cross.max(size.h);
            }
            n += 1;
        }
        k = tree.next_sibling[k as usize];
    }
    if n > 1 {
        main += gap * (n - 1) as f32;
    }
    if baseline {
        // Aligned on one line, the children reach from the highest top
        // to the lowest bottom, which is more than the tallest of them.
        let (above, below, _) = line_baseline(tree, c, end);
        cross = cross.max(above + below);
    }
    (main, cross)
}

/// A wrapping row's lines in one walk: how many, their stacked cross extent
/// with the cross gaps between them, and the widest line's main extent.
fn wrap_measure(tree: &Tree, i: u32) -> (u32, f32, f32) {
    let spec = tree.specs[i as usize].layout;
    let mut lines = 0u32;
    let mut stacked = 0.0f32;
    let mut widest = 0.0f32;
    let mut c = first_in_flow(tree, i);
    while c != NIL {
        let end = line_end(tree, c);
        let (main, cross) = line_extents(tree, c, end, spec.gap);
        stacked += cross;
        widest = widest.max(main);
        lines += 1;
        c = end;
    }
    if lines > 1 {
        stacked += spec.cross_gap * (lines - 1) as f32;
    }
    (lines, stacked, widest)
}

/// Cross space every line gains beyond its content extent: the container's
/// leftover, shared equally — CSS's `align-content: stretch`, and the
/// reason a wrapping row that happens to fit on one line lays out exactly
/// like an unwrapped one. Zero for a Fit height, whose lines already fill
/// it by construction, and zero when the lines overflow.
fn line_stretch(lines: u32, stacked: f32, cross_content: f32) -> f32 {
    if lines == 0 {
        0.0
    } else {
        (cross_content - stacked).max(0.0) / lines as f32
    }
}

/// Greedy main-axis line breaking, in child order: a child that no longer
/// fits the content box starts the next line, and a child too wide to fit
/// on its own gets a line to itself (and is then the shrink pass's
/// problem). Grow children break on whatever pass 1 left them — zero, or
/// their `min_w` — since a grow child has no size of its own until a line
/// is chosen for it; it then fills what is left of the line it landed on.
fn break_lines(tree: &mut Tree, i: u32, content: f32, gap: f32) {
    let mut line = 0u32;
    let mut used = 0.0f32;
    let mut n = 0u32;
    let mut c = tree.first_child[i as usize];
    while c != NIL {
        if !is_float(tree, c) {
            let base = tree.size[c as usize].w;
            let needed = if n > 0 { gap + base } else { base };
            if n > 0 && used + needed > content + 0.01 {
                line += 1;
                used = base;
                n = 1;
            } else {
                used += needed;
                n += 1;
            }
            tree.line[c as usize] = line;
        }
        c = tree.next_sibling[c as usize];
    }
}

/// What the solver asks about text, editors, images and cell grids: the
/// sizes it cannot compute from specs alone. The core implements it over
/// its text system; a test may implement it with fixed numbers.
pub trait TextMeasure {
    /// Unwrapped preferred size.
    fn intrinsic(&mut self, id: crate::tree::TextId) -> Size;
    /// Size when wrapped to `max_w` logical pixels.
    fn wrapped(&mut self, id: crate::tree::TextId, max_w: f32) -> Size;
    /// The widest stretch of the text no break falls inside, logical px
    /// — CSS's min-content: the longest word, a whole unwrapped line.
    /// Asked only on a frame with a share of the room; 0, the default, is
    /// a text that rewraps to any width.
    fn min_content(&mut self, _id: crate::tree::TextId) -> f32 {
        0.0
    }
    /// Unwrapped content size of an editable text node.
    fn edit_intrinsic(&mut self, _key: crate::key::Key) -> Size {
        Size::ZERO
    }
    /// Content size of an editable text node wrapped to `max_w`.
    fn edit_wrapped(&mut self, _key: crate::key::Key, _max_w: f32) -> Size {
        Size::ZERO
    }
    /// The first line's baseline of a text last wrapped by `wrapped`,
    /// logical px below its top: what `crossAlign: baseline` lines up.
    /// Asked only on a frame with a baseline row. `NaN` = not known, and
    /// the text aligns by its bottom edge.
    fn baseline(&mut self, _id: crate::tree::TextId) -> f32 {
        f32::NAN
    }
    /// An editor's first baseline, below the top of its text (its box's
    /// padding is added by the caller). `NaN` = not known.
    fn edit_baseline(&mut self, _key: crate::key::Key) -> f32 {
        f32::NAN
    }
    /// Pixel dimensions of a registered image (ZERO when unknown).
    fn image_size(&mut self, _id: crate::resources::ImageId) -> Size {
        Size::ZERO
    }
    /// The laid-out size of a cell grid (`rows × cols` cells).
    fn cells_size(&mut self, _id: crate::cells::CellsId) -> Size {
        Size::ZERO
    }
}

/// Lays `tree` out into `viewport` logical px: sizes and positions every
/// node, breaks wrapping rows into lines, resolves tables and floats, and
/// clamps the scroll offsets in `scroll`. `Core::finish_frame` calls it
/// once per frame; it is public for a custom runner or a test that drives
/// the solver directly.
pub fn compute(
    tree: &mut Tree,
    text: &mut dyn TextMeasure,
    scroll: &mut ScrollStore,
    viewport: Size,
    // Physical pixels per logical one: `positions` snaps a scroll offset to them.
    scale: f32,
) {
    if tree.is_empty() {
        return;
    }
    // A `Min::FIT` floor is written back into the spec as the number it
    // resolved to (`fit_widths`, `fit_heights`), and a size-expression
    // clamp as the px it came to against its room (`resolve_bounds`);
    // a node-anchored float is laid out again in the sixth pass, and
    // would read what the first run left as declared numbers. For a fit
    // floor that is one measured before the float had a width — a
    // paragraph folded into a column of one word. For a calc clamp it is
    // one resolved against a room of 0: the first run meets such a float
    // before its anchor is placed and gives it no room, so a `maxWidth
    // "50%"` on it — or a `maxWidth "100%"` on a child of it, resolved
    // against the float's own 0 — came out 0 and the sixth pass, finding
    // no expression left to resolve, kept it. Every clamp
    // in those subtrees that layout writes over is remembered here, as
    // declared, and put back before the re-run.
    let declared = if tree.any_node_float {
        declared_clamps(tree)
    } else {
        Vec::new()
    };
    // A height entry whose match moves lays the frame out once more
    // (ADR 0069, decision 12), from the clamps as declared.
    let declared_all = if tree.any_size_rule {
        all_declared_clamps(tree)
    } else {
        Vec::new()
    };
    fit_widths(tree, text, 0..tree.len());
    grow_widths(tree, text, viewport, 0..tree.len());
    fit_heights(tree, text, 0..tree.len());
    grow_heights(tree, text, viewport, 0..tree.len());
    if tree.any_size_rule && height_moved(tree) {
        for &(i, min_w, max_w, min_h, max_h) in &declared_all {
            let l = &mut tree.specs[i].layout;
            (l.min_w, l.max_w, l.min_h, l.max_h) = (min_w, max_w, min_h, max_h);
        }
        fit_widths(tree, text, 0..tree.len());
        grow_widths(tree, text, viewport, 0..tree.len());
        fit_heights(tree, text, 0..tree.len());
        grow_heights(tree, text, viewport, 0..tree.len());
    }
    positions(tree, scroll, viewport, scale, 0..tree.len());
    if tree.any_node_float {
        anchored(tree, text, scroll, viewport, scale, &declared);
    }
    if tree.any_hidden {
        collapse_hidden(tree);
    }
}

/// The retained subtree already has final sizes and resolved clamps.
/// Its root is fixed on both axes, so the parent can neither distribute
/// room to it nor shrink it. Run each pass in its usual order on the
/// two remaining ranges. Always position the full tree, even on a hit:
/// the panel can move and rounding must match a fresh frame exactly.
pub(crate) fn compute_around(
    tree: &mut Tree,
    text: &mut dyn TextMeasure,
    scroll: &mut ScrollStore,
    viewport: Size,
    scale: f32,
    panel: std::ops::Range<usize>,
) {
    let before = 0..panel.start;
    let after = panel.end..tree.len();
    fit_widths(tree, text, after.clone());
    fit_widths(tree, text, before.clone());
    grow_widths(tree, text, viewport, before.clone());
    grow_widths(tree, text, viewport, after.clone());
    fit_heights(tree, text, after.clone());
    fit_heights(tree, text, before.clone());
    grow_heights(tree, text, viewport, before);
    grow_heights(tree, text, viewport, after);
    positions(tree, scroll, viewport, scale, 0..tree.len());
}

/// The clamps layout writes over, for every node that declares one: what
/// a second run of the passes puts back first.
fn all_declared_clamps(tree: &Tree) -> Vec<Declared> {
    let mut out = Vec::new();
    for (i, spec) in tree.specs.iter().enumerate() {
        let l = &spec.layout;
        if l.min_w.deferred() || l.min_h.deferred() || l.max_w < 0.0 || l.max_h < 0.0 {
            out.push((i, l.min_w, l.max_w, l.min_h, l.max_h));
        }
    }
    out
}

/// Whether a height entry's match moved in this run of the passes, each
/// node's flag cleared, so the second run's moves wait for the next frame.
fn height_moved(tree: &mut Tree) -> bool {
    let mut moved = false;
    for k in 0..tree.ruled.len() {
        let i = tree.ruled[k] as usize;
        if let Some(r) = tree.specs[i].rules_ref_mut() {
            moved |= std::mem::take(&mut r.live.height_moved);
        }
    }
    moved
}

/// A hidden node and everything in it: no size, at its parent's corner,
/// so it paints nothing, is hit nowhere and is read as nothing.
fn collapse_hidden(tree: &mut Tree) {
    let mut i = 0;
    while i < tree.len() {
        if tree.is_hidden(i) {
            let end = tree.subtree_end(i);
            let p = tree.parent[i];
            let at = if p == NIL {
                Vec2::ZERO
            } else {
                tree.pos[p as usize]
            };
            for j in i..end {
                tree.size[j] = Size::ZERO;
                tree.pos[j] = at;
            }
            i = end;
        } else {
            i += 1;
        }
    }
}

/// The rule step at the top of node `i`'s distribution in `axis`, its
/// size there final (ADR 0069): its own-size entries over that axis, then
/// a `min_column` row's columns.
#[inline(never)]
fn rules_step(tree: &mut Tree, i: u32, axis: AxisSel) {
    let width = axis == AxisSel::Width;
    crate::rules::settle_axis(tree, i as usize, width);
    if width && tree.specs[i as usize].rules_spec().min_column > 0.0 {
        crate::rules::columns(tree, i as usize, is_float);
    }
}

/// The four clamps of a node as its spec declared them, for one layout
/// writes over (a fit floor, a size expression): `(node, min_w, max_w,
/// min_h, max_h)`.
type Declared = (usize, Min, f32, Min, f32);

/// The clamps of every node inside a node-anchored float's subtree that
/// layout resolves in place — the ones the sixth pass must see again as
/// declared. Read off the raw numbers, a negative
/// being what both forms are, so no node pays a table lookup.
fn declared_clamps(tree: &Tree) -> Vec<Declared> {
    let mut out = Vec::new();
    for (c, end, _) in node_floats(tree) {
        for (i, spec) in tree.specs.iter().enumerate().take(end).skip(c) {
            let l = &spec.layout;
            if l.min_w.deferred() || l.min_h.deferred() || l.max_w < 0.0 || l.max_h < 0.0 {
                out.push((i, l.min_w, l.max_w, l.min_h, l.max_h));
            }
        }
    }
    out
}

/// The sixth pass: every float anchored to a node by key, laid out again
/// against that node's final rect. A subtree is a contiguous index range
/// in preorder — every descendant's parent index is at or after the
/// root's — so the five passes run over the range alone: the float's own
/// size is resolved against the anchor the way a `Parent` float's is
/// against its parent, and the rest is what the passes always do. An
/// anchor the frame does not have leaves the float at zero size, which
/// paints nothing and takes no input; a caller that built the content
/// without its body has nothing to show it in.
fn anchored(
    tree: &mut Tree,
    text: &mut dyn TextMeasure,
    scroll: &mut ScrollStore,
    viewport: Size,
    scale: f32,
    declared: &[Declared],
) {
    for (c, end, key) in node_floats(tree) {
        let Some(a) = tree.index_of(key) else {
            tree.size[c] = Size::default();
            continue;
        };
        let anchor = Rect::from_pos_size(tree.pos[a], tree.size[a]);
        // The fit floors and size-expression clamps declared in this
        // subtree, as declared again.
        for &(i, min_w, max_w, min_h, max_h) in
            declared.iter().filter(|(i, ..)| (c..end).contains(i))
        {
            let l = &mut tree.specs[i].layout;
            (l.min_w, l.max_w, l.min_h, l.max_h) = (min_w, max_w, min_h, max_h);
        }
        // The root's spec is read *after* each fit pass, which is where
        // a `Min::FIT` floor of its own — just declared again above —
        // resolves to its number; a copy taken before it clamped with a
        // floor of 0 and the float lost its own floor.
        fit_widths(tree, text, c..end);
        if tree.any_calc_bound {
            resolve_bounds(tree, c as u32, AxisSel::Width, anchor.w);
        }
        let spec = tree.specs[c].layout;
        tree.size[c].w = spec.clamp_w(match spec.width {
            Sizing::Grow(_) => anchor.w,
            s => of_room(s, anchor.w).unwrap_or(tree.size[c].w),
        });
        for i in c..end {
            distribute_axis(tree, text, i as u32, AxisSel::Width, viewport);
        }
        fit_heights(tree, text, c..end);
        if tree.any_calc_bound {
            resolve_bounds(tree, c as u32, AxisSel::Height, anchor.h);
        }
        let spec = tree.specs[c].layout;
        tree.size[c].h = spec.clamp_h(match spec.height {
            Sizing::Grow(_) => anchor.h,
            s => of_room(s, anchor.h).unwrap_or(tree.size[c].h),
        });
        for i in c..end {
            distribute_axis(tree, text, i as u32, AxisSel::Height, viewport);
        }
        place_anchored(tree, c, anchor, viewport);
        positions(tree, scroll, viewport, scale, c..end);
    }
}

/// `(root, end, anchor key)` of every node-anchored float, in tree
/// order, each subtree the index range `root..end`.
fn node_floats(tree: &Tree) -> Vec<(usize, usize, crate::key::Key)> {
    let mut out = Vec::new();
    let mut c = 0usize;
    while c < tree.len() {
        if let Some(crate::spec::FloatConfig {
            anchor: FloatAnchor::Node(key),
            ..
        }) = tree.specs[c].layout.float
        {
            let mut end = c + 1;
            while end < tree.len() && (tree.parent[end] as usize) >= c {
                end += 1;
            }
            out.push((c, end, key));
            c = end;
        } else {
            c += 1;
        }
    }
    out
}

/// Attaches the sized float `c` to `anchor`, its config's points — kept
/// on screen as a parent-anchored float is when it declares `fit`, which
/// a leaf's tooltip anchored to the leaf does (backlog RG113).
fn place_anchored(tree: &mut Tree, c: usize, anchor: Rect, viewport: Size) {
    let Some(cfg) = tree.specs[c].layout.float else {
        return;
    };
    let vp = float_viewport(tree, c as u32, viewport);
    tree.pos[c] = attach_fitted(&cfg, anchor, tree.size[c], vp, true);
}

/// Pass 5 again, with the sizes kept: what a scroll that moved a node
/// re-runs. The node-anchored floats follow their anchors.
pub(crate) fn reposition(tree: &mut Tree, scroll: &mut ScrollStore, viewport: Size, scale: f32) {
    positions(tree, scroll, viewport, scale, 0..tree.len());
    if tree.any_node_float {
        for (c, end, key) in node_floats(tree) {
            if let Some(a) = tree.index_of(key) {
                let anchor = Rect::from_pos_size(tree.pos[a], tree.size[a]);
                place_anchored(tree, c, anchor, viewport);
                positions(tree, scroll, viewport, scale, c..end);
            }
        }
    }
}

/// The fit width of `i`, a non-text node: what its content wants on its
/// own. Read for a `Fit` width, and for a `Min::FIT` floor under any other
/// sizing — a `Grow` tab that must never be narrower than its label.
#[inline(always)]
fn fit_width(tree: &Tree, i: usize, text: &mut dyn TextMeasure) -> f32 {
    let spec = &tree.specs[i].layout;
    match tree.content[i] {
        NodeContent::Edit(key) => text.edit_intrinsic(key).w + spec.padding.x(),
        // Image pixels as logical px (1:1 at scale 1).
        NodeContent::Image(id, _) => text.image_size(id).w,
        NodeContent::Cells(id) => text.cells_size(id).w + spec.padding.x(),
        _ => {
            let mut w = 0.0f32;
            let mut n = 0u32;
            for c in tree.children(i as u32) {
                if is_float(tree, c) {
                    continue;
                }
                let cw = tree.size[c as usize].w;
                if spec.dir == Dir::Row {
                    w += cw;
                } else {
                    w = w.max(cw);
                }
                n += 1;
            }
            if spec.dir == Dir::Row && n > 1 {
                w += spec.gap * (n - 1) as f32;
            }
            w + spec.padding.x()
        }
    }
}

fn fit_widths(tree: &mut Tree, text: &mut dyn TextMeasure, range: std::ops::Range<usize>) {
    for i in range.rev() {
        if let NodeContent::Text(tid) = tree.content[i] {
            tree.size[i].w = text.intrinsic(tid).w;
            continue;
        }
        // A table's rows and cells are fitted by now (children first):
        // align them, so the fit read next is the aligned one.
        if tree.any_table && tree.specs[i].layout.is_table() {
            table_fit(tree, i as u32);
        }
        let width = tree.specs[i].layout.width;
        let min_fit = tree.specs[i].layout.min_w.is_fit();
        // Measured once for both uses: the Fit sizing, and the Fit floor.
        let fit = if min_fit || width == Sizing::Fit {
            fit_width(tree, i, text)
        } else {
            0.0
        };
        // A `Min::FIT` floor resolves here, once, to the number every later
        // clamp on this axis reads — written back into the spec so
        // `set_axis_clamped` in the grow pass and `break_lines` need no
        // second form.
        if min_fit {
            tree.specs[i].layout.min_w = Min::px(fit);
        }
        let spec = &tree.specs[i].layout;
        tree.size[i].w = spec.clamp_w(match width {
            Sizing::Fixed(px) => px,
            // Resolved against the parent later; contributes nothing to fit
            // beyond its own floor.
            Sizing::Grow(_) | Sizing::Percent(_) | Sizing::Calc(_) => 0.0,
            Sizing::Fit => spec.aspect_width().unwrap_or(fit),
        });
    }
}

/// Node `i`'s min-content on `axis` — CSS's: the widest (or tallest)
/// thing in it that cannot wrap, its padding on top — asked by a shrink
/// that gives CSS's way, for the children of a run that overflowed and
/// no other node, so a frame whose runs all fit measures nothing.
/// Across, a text is its longest word
/// (`TextMeasure::min_content`); down, it is its lines at the width it
/// has, which the fit pass of that axis measured, as an image's and a
/// grid's size is theirs. A box scrolling that axis, or clipping, needs
/// nothing of what it holds — CSS's automatic minimum of a box whose
/// overflow is not visible. Asked too by the shrink of a column of fit
/// children, down, for its children alone.
fn min_content(tree: &Tree, text: &mut dyn TextMeasure, i: usize, axis: AxisSel) -> f32 {
    let spec = &tree.specs[i].layout;
    let (pad, scrolls) = match axis {
        AxisSel::Width => (spec.padding.x(), spec.scroll_x),
        AxisSel::Height => (spec.padding.y(), spec.scroll_y),
    };
    let own = match (tree.content[i], axis) {
        (NodeContent::Text(tid), AxisSel::Width) => return text.min_content(tid),
        (
            NodeContent::Text(_) | NodeContent::Image(..) | NodeContent::Cells(_),
            AxisSel::Height,
        ) => {
            return tree.size[i].h;
        }
        (NodeContent::Edit(_), AxisSel::Width) => 0.0,
        (NodeContent::Edit(key), AxisSel::Height) => {
            text.edit_wrapped(key, (tree.size[i].w - spec.padding.x()).max(0.0))
                .h
        }
        (NodeContent::Image(id, _), AxisSel::Width) => text.image_size(id).w,
        (NodeContent::Cells(id), AxisSel::Width) => text.cells_size(id).w,
        _ if scrolls || spec.clip => 0.0,
        _ => children_min_content(tree, text, i, axis),
    };
    own + pad
}

/// What node `i`'s in-flow children need on `axis` at the least — CSS's
/// min-content of a box, less its padding: each child's
/// contribution is its fixed size or its own min-content, held to its
/// clamps, and the contributions add up with the gaps along a main axis
/// that does not wrap, where they cannot be put side by side any other
/// way, and are the widest across it or when each may take a line of its
/// own. Down a wrapping row, whose lines the width pass has broken, they
/// are each line's tallest stacked with the cross gaps, as the row's fit
/// height is.
fn children_min_content(tree: &Tree, text: &mut dyn TextMeasure, i: usize, axis: AxisSel) -> f32 {
    let spec = &tree.specs[i].layout;
    let main = (spec.dir == Dir::Row) == (axis == AxisSel::Width);
    let adds = main && !(spec.wrap && axis == AxisSel::Width);
    let lines = axis == AxisSel::Height && wraps(tree, i as u32);
    let (mut total, mut n) = (0.0f32, 0u32);
    // The line being read down a wrapping row, and its tallest so far.
    let (mut line, mut tallest, mut stacked) = (None, 0.0f32, 0u32);
    let mut c = tree.first_child[i];
    while c != NIL {
        if !is_float(tree, c) {
            let l = &tree.specs[c as usize].layout;
            let (sizing, min, max) = match axis {
                AxisSel::Width => (l.width, l.min_w, l.max_w_px()),
                AxisSel::Height => (l.height, l.min_h, l.max_h_px()),
            };
            let own = match sizing {
                Sizing::Fixed(px) => px,
                _ => min_content(tree, text, c as usize, axis),
            };
            let v = own.min(max).max(min.resolved());
            if lines {
                let l = tree.line[c as usize];
                if line != Some(l) {
                    total += tallest;
                    (line, tallest) = (Some(l), 0.0);
                    stacked += 1;
                }
                tallest = tallest.max(v);
            } else if adds {
                total += v;
            } else {
                total = total.max(v);
            }
            n += 1;
        }
        c = tree.next_sibling[c as usize];
    }
    if lines {
        total += tallest + spec.cross_gap * stacked.saturating_sub(1) as f32;
    } else if adds && n > 1 {
        total += spec.gap * (n - 1) as f32;
    }
    total
}

/// The fit height of `i`, a non-text node, against its final width:
/// `fit_width`'s mirror, read for a `Fit` height and for a `Min::FIT`
/// floor. An editor's is its wrapped extent, which the caller has already
/// measured (emission and input must share one line layout, whatever the
/// sizing) and passes in as `edit`.
#[inline(always)]
fn fit_height(tree: &Tree, i: usize, text: &mut dyn TextMeasure, edit: Size) -> f32 {
    let spec = &tree.specs[i].layout;
    match tree.content[i] {
        NodeContent::Edit(_) => edit.h + spec.padding.y(),
        NodeContent::Cells(id) => text.cells_size(id).h + spec.padding.y(),
        // Width is final by now: a Fit height preserves the aspect. A
        // cell's width is its column's, which the image did not ask for:
        // its height is its aspect at the width its own sizing gave it —
        // a 16 px icon in a 200 px column is a 200 x 16 box, not a 200 x
        // 200 one — and how the pixels meet the wider box
        // is the image's `fit` row.
        NodeContent::Image(id, _) => {
            let intrinsic = text.image_size(id);
            if intrinsic.w <= 0.0 {
                return 0.0;
            }
            let w = if is_table_cell(tree, i as u32) {
                match spec.width {
                    Sizing::Fixed(px) => spec.clamp_w(px),
                    Sizing::Fit => spec.clamp_w(intrinsic.w),
                    Sizing::Grow(_) | Sizing::Percent(_) | Sizing::Calc(_) => tree.size[i].w,
                }
            } else {
                tree.size[i].w
            };
            intrinsic.h * w / intrinsic.w
        }
        // A wrapping row is as tall as its lines stacked: the lines were
        // chosen in pass 2, against a width that is already final.
        _ if wraps(tree, i as u32) => wrap_measure(tree, i as u32).1 + spec.padding.y(),
        // One line, as tall as its children reach once their baselines
        // line up: `line_extents` measures exactly that.
        _ if tree.any_baseline && baseline_row(tree, i as u32) => {
            let f = first_in_flow(tree, i as u32);
            line_extents(tree, f, NIL, spec.gap).1 + spec.padding.y()
        }
        _ => {
            let mut h = 0.0f32;
            let mut n = 0u32;
            for c in tree.children(i as u32) {
                if is_float(tree, c) {
                    continue;
                }
                let ch = tree.size[c as usize].h;
                if spec.dir == Dir::Column {
                    h += ch;
                } else {
                    h = h.max(ch);
                }
                n += 1;
            }
            if spec.dir == Dir::Column && n > 1 {
                h += spec.gap * (n - 1) as f32;
            }
            h + spec.padding.y()
        }
    }
}

fn fit_heights(tree: &mut Tree, text: &mut dyn TextMeasure, range: std::ops::Range<usize>) {
    if tree.any_baseline {
        // One per node, `NaN` where no text measured one; kept only on a
        // frame that has a baseline row.
        let n = tree.len();
        tree.baseline.resize(n, f32::NAN);
    }
    for i in range.rev() {
        if let NodeContent::Text(tid) = tree.content[i] {
            // Width is final by now: wrap to it.
            let wrapped = text.wrapped(tid, tree.size[i].w.max(0.0));
            // The wrapped measurement is authoritative for both axes (a long
            // unbroken word may still exceed the clamp; report it truthfully)
            // — except that a text which is a table's cell keeps the column
            // width pass 2 gave it, or the cells after it would close up.
            if is_table_cell(tree, i as u32) {
                tree.size[i].h = wrapped.h;
                tree.size[i].w = tree.size[i].w.max(wrapped.w);
            } else {
                tree.size[i] = wrapped;
            }
            if tree.any_baseline {
                tree.baseline[i] = text.baseline(tid);
            }
            continue;
        }
        // Always wrap an editor to the final content width so emission and
        // input hit the same line layout, whatever the height sizing is.
        let edit = if let NodeContent::Edit(key) = tree.content[i] {
            let inner = (tree.size[i].w - tree.specs[i].layout.padding.x()).max(0.0);
            let wrapped = text.edit_wrapped(key, inner);
            if tree.any_baseline {
                tree.baseline[i] = tree.specs[i].layout.padding.t + text.edit_baseline(key);
            }
            wrapped
        } else {
            Size::default()
        };
        let height = tree.specs[i].layout.height;
        let min_fit = tree.specs[i].layout.min_h.is_fit();
        // Same resolution as `fit_widths`: measured once, the floor written
        // back as a number.
        let fit = if min_fit || height == Sizing::Fit {
            fit_height(tree, i, text, edit)
        } else {
            0.0
        };
        if min_fit {
            tree.specs[i].layout.min_h = Min::px(fit);
        }
        let spec = &tree.specs[i].layout;
        tree.size[i].h = spec.clamp_h(match height {
            Sizing::Fixed(px) => px,
            Sizing::Grow(_) | Sizing::Percent(_) | Sizing::Calc(_) => 0.0,
            // Width is final by now: a declared ratio reads it, as an
            // image's pixels do below it.
            Sizing::Fit if spec.aspect_height() => tree.size[i].w / spec.aspect,
            Sizing::Fit => fit,
        });
    }
}

fn grow_widths(
    tree: &mut Tree,
    text: &mut dyn TextMeasure,
    viewport: Size,
    range: std::ops::Range<usize>,
) {
    for i in range {
        if tree.parent[i] == NIL {
            if tree.any_calc_bound {
                resolve_bounds(tree, i as u32, AxisSel::Width, viewport.w);
            }
            let spec = tree.specs[i].layout;
            tree.size[i].w = spec.clamp_w(resolve_root(spec.width, tree.size[i].w, viewport.w));
        }
        distribute_axis(tree, text, i as u32, AxisSel::Width, viewport);
    }
}

fn grow_heights(
    tree: &mut Tree,
    text: &mut dyn TextMeasure,
    viewport: Size,
    range: std::ops::Range<usize>,
) {
    for i in range {
        if tree.parent[i] == NIL {
            if tree.any_calc_bound {
                resolve_bounds(tree, i as u32, AxisSel::Height, viewport.h);
            }
            let spec = tree.specs[i].layout;
            tree.size[i].h = spec.clamp_h(resolve_root(spec.height, tree.size[i].h, viewport.h));
        }
        distribute_axis(tree, text, i as u32, AxisSel::Height, viewport);
    }
}

fn resolve_root(sizing: Sizing, fitted: f32, viewport: f32) -> f32 {
    match sizing {
        Sizing::Grow(_) => viewport,
        Sizing::Percent(p) => viewport * p,
        Sizing::Calc(c) => c.resolve(viewport),
        Sizing::Fixed(px) => px,
        Sizing::Fit => fitted,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum AxisSel {
    Width,
    Height,
}

/// Resolves Grow/Percent children of `i` along the given axis, assuming `i`'s
/// own size on that axis is final.
fn distribute_axis(
    tree: &mut Tree,
    text: &mut dyn TextMeasure,
    i: u32,
    axis: AxisSel,
    viewport: Size,
) {
    if (tree.any_size_rule || tree.any_min_column) && tree.specs[i as usize].rules_ref().is_some() {
        rules_step(tree, i, axis);
    }
    // Rules above can change the leaf itself. The rest of this pass
    // only sizes children.
    if tree.first_child[i as usize] == NIL {
        return;
    }
    let spec = tree.specs[i as usize].layout;
    let (own, pad) = match axis {
        AxisSel::Width => (tree.size[i as usize].w, spec.padding.x()),
        AxisSel::Height => (tree.size[i as usize].h, spec.padding.y()),
    };
    let content = (own - pad).max(0.0);
    let is_main = (spec.dir == Dir::Row) == (axis == AxisSel::Width);

    // Size-expression clamps against the content box, the
    // room a percentage takes its cut of, before anything below is sized
    // by them; a child whose size is its own — fixed, fit — is clamped
    // again here, since its fit pass ran with no such clamp. A float's
    // room is its anchor, below.
    if tree.any_calc_bound {
        let mut c = tree.first_child[i as usize];
        while c != NIL {
            if !is_float(tree, c) && resolve_bounds(tree, c, axis, content) {
                let now = get_axis(tree, c, axis);
                set_axis_clamped(tree, c, axis, now);
            }
            c = tree.next_sibling[c as usize];
        }
    }

    if is_main && axis == AxisSel::Width && is_table_row(tree, i) {
        // The cells were sized by the table (`table_resolve`), the same
        // in every row: nothing to grow, cut or shrink here.
    } else if is_main {
        // Percent takes its cut of the content box first: a wrap line
        // breaks on sizes that are already resolved against the container,
        // not against the line it is about to land on.
        // Noting on the way whether any child is such a share, the one
        // thing the shrink below needs to know before it picks a rule
        // — here, where every child is read anyway: a scan
        // of its own cost a column of a thousand fixed rows 2%.
        let mut share = false;
        let mut c = tree.first_child[i as usize];
        while c != NIL {
            if !is_float(tree, c)
                && let Some(px) = of_room(child_sizing(tree, c, axis), content)
            {
                set_axis_clamped(tree, c, axis, px);
                share = true;
            }
            c = tree.next_sibling[c as usize];
        }
        let scrolls = match axis {
            AxisSel::Width => spec.scroll_x,
            AxisSel::Height => spec.scroll_y,
        };
        if wraps(tree, i) {
            break_lines(tree, i, content, spec.gap);
            let mut c = first_in_flow(tree, i);
            while c != NIL {
                let end = line_end(tree, c);
                let line = tree.line[c as usize];
                // Each line is its own main-axis box: Grow splits what is
                // left of *its* line.
                let total = distribute_run(tree, c, end, axis, content, spec.gap);
                // Wrapping and shrinking answer the same overflow, and
                // wrapping answers it first: greedy breaking never puts a
                // second child on a line that is already full, so the only
                // line that can still overflow is one holding a single
                // child too wide for the box. Nothing can be broken off
                // that, which is exactly when shrinking is the remaining
                // answer — applied to that line alone, so a wide chip
                // compresses without dragging its neighbours on other
                // lines down with it.
                let deficit = total - content;
                if deficit > 0.5 {
                    shrink_axis(tree, text, i, axis, deficit, Some(line), share);
                }
                c = end;
            }
        } else {
            // Fixed/Fit keep their size, Percent has taken its cut, Grow
            // splits the rest.
            let total = distribute_run(
                tree,
                tree.first_child[i as usize],
                NIL,
                axis,
                content,
                spec.gap,
            );
            let deficit = total - content;
            if deficit > 0.5 && !scrolls {
                shrink_axis(tree, text, i, axis, deficit, None, share);
            }
        }
    } else if wraps(tree, i) {
        // Cross axis of a wrapping row: a Grow child fills *its line*, not
        // the container. The lines share the container's leftover equally
        // (see `line_stretch`), so with one line this is the branch below
        // exactly, and a row that happens not to wrap keeps its old layout.
        let (lines, stacked, _) = wrap_measure(tree, i);
        let stretch = line_stretch(lines, stacked, content);
        let mut c = first_in_flow(tree, i);
        while c != NIL {
            let end = line_end(tree, c);
            let extent = line_extents(tree, c, end, spec.gap).1 + stretch;
            let mut k = c;
            while k != end && k != NIL {
                if !is_float(tree, k) {
                    match child_sizing(tree, k, axis) {
                        Sizing::Grow(_) => set_axis_clamped(tree, k, axis, extent),
                        s => {
                            if let Some(px) = of_room(s, extent) {
                                set_axis_clamped(tree, k, axis, px);
                            }
                        }
                    }
                }
                k = tree.next_sibling[k as usize];
            }
            c = end;
        }
    } else {
        // Cross axis: Grow/Percent resolve against the content box directly.
        // A Fit box across a column is its content's width but no wider
        // than the box — CSS's `fit-content` — down to its declared min,
        // none undeclared, as a row's fit children give.
        // Pass 1 summed it bottom-up with no room in sight; held here,
        // before its own children are distributed, its run gives and its
        // text wraps. Not across a column that scrolls x, whose overflow
        // is the point, nor a width a ratio derives from the height; a
        // text has its own clamp, below; and a grid or an image is its
        // content's size, CSS's replaced element: a held box would not
        // take a column off the grid the app laid out, and would stretch
        // an image under a fixed height.
        let fits = axis == AxisSel::Width && !spec.scroll_x;
        let mut c = tree.first_child[i as usize];
        while c != NIL {
            if !is_float(tree, c) {
                match child_sizing(tree, c, axis) {
                    Sizing::Grow(_) => set_axis_clamped(tree, c, axis, content),
                    Sizing::Fit
                        if fits
                            && tree.size[c as usize].w > content
                            && !matches!(
                                tree.content[c as usize],
                                NodeContent::Text(_)
                                    | NodeContent::Cells(_)
                                    | NodeContent::Image(..)
                            )
                            && tree.specs[c as usize].layout.aspect_width().is_none() =>
                    {
                        set_axis_clamped(tree, c, axis, content)
                    }
                    s => {
                        if let Some(px) = of_room(s, content) {
                            set_axis_clamped(tree, c, axis, px);
                        }
                    }
                }
            }
            c = tree.next_sibling[c as usize];
        }
        // A table's rows are wide by now: lay its columns across them.
        if axis == AxisSel::Width && tree.any_table && spec.is_table() {
            table_resolve(tree, i);
        }
    }

    // Floating children size Grow/Percent against their anchor. A frame
    // with no floats skips the walk: it would read every child's spec to
    // find none.
    let mut c = if tree.any_float {
        tree.first_child[i as usize]
    } else {
        NIL
    };
    while c != NIL {
        if let Some(cfg) = tree.specs[c as usize].layout.float {
            let vp = float_viewport(tree, c, viewport);
            let anchor_dim = match (cfg.anchor, axis) {
                (FloatAnchor::Parent, AxisSel::Width) => tree.size[i as usize].w,
                (FloatAnchor::Parent, AxisSel::Height) => tree.size[i as usize].h,
                (FloatAnchor::Viewport, AxisSel::Width) => vp.w,
                (FloatAnchor::Viewport, AxisSel::Height) => vp.h,
                // Sized in the sixth pass, once the anchor is placed.
                (FloatAnchor::Node(_), _) => 0.0,
            };
            if tree.any_calc_bound && resolve_bounds(tree, c, axis, anchor_dim) {
                let now = get_axis(tree, c, axis);
                set_axis_clamped(tree, c, axis, now);
            }
            match child_sizing(tree, c, axis) {
                Sizing::Grow(_) => set_axis_clamped(tree, c, axis, anchor_dim),
                s => {
                    if let Some(px) = of_room(s, anchor_dim) {
                        set_axis_clamped(tree, c, axis, px);
                    }
                }
            }
        }
        c = tree.next_sibling[c as usize];
    }

    // Text children have no spec sizing; clamp their width to the content box
    // so fit_heights wraps them. Same walk, same gate: no text, no clamp.
    // In a box that scrolls x a text is no narrower than its min-content —
    // its longest word, or the whole line of one that does not wrap — so
    // a `nowrap` line overflows into the scroll, as CSS counts unbreakable
    // overflow, where it was cut at the box with nothing to scroll to
    // (backlog F205); one that wraps still wraps at the box.
    if axis == AxisSel::Width && tree.any_text {
        let scrolls = spec.scroll_x;
        let mut c = tree.first_child[i as usize];
        while c != NIL {
            if let NodeContent::Text(tid) = tree.content[c as usize]
                && tree.size[c as usize].w > content
            {
                let floor = if scrolls { text.min_content(tid) } else { 0.0 };
                tree.size[c as usize].w = content.max(floor.min(tree.size[c as usize].w));
            }
            c = tree.next_sibling[c as usize];
        }
    }
}

/// Resolves the Grow children of one main-axis run — a whole child list
/// (`end == NIL`) or one wrap line — into `content`, and returns what the
/// run ends up occupying, gaps included.
fn distribute_run(
    tree: &mut Tree,
    start: u32,
    end: u32,
    axis: AxisSel,
    content: f32,
    gap: f32,
) -> f32 {
    let mut used = 0.0f32;
    let mut grow_total = 0.0f32;
    let mut n = 0u32;
    let mut c = start;
    while c != end && c != NIL {
        if !is_float(tree, c) {
            match child_sizing(tree, c, axis) {
                Sizing::Grow(f) => grow_total += f.max(0.0),
                _ => used += get_axis(tree, c, axis),
            }
            n += 1;
        }
        c = tree.next_sibling[c as usize];
    }
    if n > 1 {
        used += gap * (n - 1) as f32;
    }
    let mut total = used;
    if grow_total > 0.0 {
        // Flexbox's freeze loop (CSS Flexible Box §9.7, step 6). A grow
        // child's share is `remain` split by factor; one whose own min or
        // max holds it off that share is a violator, min or max by the
        // sign of the difference. A pass sums its violations and freezes
        // only the violators of the dominant sign — the min ones when the
        // sum is positive, the max ones when negative — each at its
        // clamp, its size moved into `used`; the rest, the other sign's
        // violators included, share what is left in the next pass, until
        // a pass's violations sum to nothing. A max on one child is room
        // for its siblings, not a hole at the end of the run (a devtools
        // inspector capped at 300 left the node list above it short of
        // the panel by the same 300); and a min on one is not the cue to
        // freeze a capped sibling at its cap while a plain one gets
        // nothing (RG5: 600 over A max 100, B min 500, C — 50 / 500 / 50,
        // not 100 / 500 / 0). At most one pass per grow child, since each
        // pass past the first froze one. The per-child state is a byte in
        // `grow_scratch`, indexed by the child's place in the run, so a
        // pass over n children costs n whichever way the earlier ones
        // went.
        const FROZEN: u8 = 1;
        const MIN_VIOLATOR: u8 = 2;
        const MAX_VIOLATOR: u8 = 4;
        let mut scratch = std::mem::take(&mut tree.grow_scratch);
        scratch.clear();
        scratch.resize(n as usize, 0);
        loop {
            let remain = (content - used).max(0.0);
            let mut violation = 0.0f32;
            let mut unfrozen = 0.0f32;
            let mut k = 0usize;
            let mut c = start;
            while c != end && c != NIL {
                if !is_float(tree, c) {
                    if scratch[k] & FROZEN == 0
                        && let Sizing::Grow(f) = child_sizing(tree, c, axis)
                    {
                        let share = remain * f.max(0.0) / grow_total;
                        set_axis_clamped(tree, c, axis, share);
                        let got = get_axis(tree, c, axis);
                        unfrozen += got;
                        let off = got - share;
                        scratch[k] = if off > 0.01 {
                            violation += off;
                            MIN_VIOLATOR
                        } else if off < -0.01 {
                            violation += off;
                            MAX_VIOLATOR
                        } else {
                            0
                        };
                    }
                    k += 1;
                }
                c = tree.next_sibling[c as usize];
            }
            if violation.abs() <= 0.01 {
                // Nothing to freeze: every unfrozen child is at its
                // share, or the clamps cancel and the run adds up.
                total = used + unfrozen;
                break;
            }
            let freeze = if violation > 0.0 {
                MIN_VIOLATOR
            } else {
                MAX_VIOLATOR
            };
            let mut k = 0usize;
            let mut c = start;
            while c != end && c != NIL {
                if !is_float(tree, c) {
                    if scratch[k] & freeze != 0
                        && let Sizing::Grow(f) = child_sizing(tree, c, axis)
                    {
                        scratch[k] = FROZEN;
                        used += get_axis(tree, c, axis);
                        grow_total -= f.max(0.0);
                    }
                    k += 1;
                }
                c = tree.next_sibling[c as usize];
            }
            if grow_total <= 0.0 {
                total = used;
                break;
            }
        }
        tree.grow_scratch = scratch;
    }
    total
}

/// The shrink pass: pays off `deficit` (how far in-flow children overflow
/// the parent's main-axis content box) by compressing Fit-sized children
/// and the shares of the room — `Percent` and a size expression. A share
/// was cut from the content box before the gaps between the
/// children took theirs, so two `"50%"` children and a gap overflow until
/// this gives. Two rules, by what the run holds:
///
/// - With a share in it, CSS's ([`shrink_as_css`]): every
///   shrinkable child gives in proportion to its size, down to its floor —
///   its declared min, or where none was declared ([`Min::AUTO`]) its
///   min-content ([`min_content`], measured here and only here), none for
///   a child that scrolls that axis — `min-width: auto`.
/// - Fit children alone, clay's: largest first, so equal children end up
///   equal, each toward its declared min — 0 across when none was
///   declared, and down its min-content, none for a child
///   that scrolls or clips that axis: `min-height: auto`, so a row is
///   never squeezed below the text in it.
///
/// Fixed keeps its declared size; Grow never overflows. Text shrinks in
/// width (it rewraps at the new width in fit_heights) but never in height.
/// Scroll axes skip this entirely — overflow is the point of a scroll
/// container.
///
/// `only_line` restricts it to one wrap line. A wrapping container reaches
/// here only for a line it could not break any further (a single child
/// wider than the box), so the compression stays on that line instead of
/// squeezing children that are already comfortable on other ones.
fn shrink_axis(
    tree: &mut Tree,
    text: &mut dyn TextMeasure,
    i: u32,
    axis: AxisSel,
    mut deficit: f32,
    only_line: Option<u32>,
    share: bool,
) {
    let shrinkable = |tree: &Tree, c: u32| -> Option<f32> {
        if is_float(tree, c)
            || !matches!(
                child_sizing(tree, c, axis),
                Sizing::Fit | Sizing::Percent(_) | Sizing::Calc(_)
            )
        {
            return None;
        }
        if only_line.is_some_and(|l| tree.line[c as usize] != l) {
            return None;
        }
        // Squashing text/editors vertically would clip lines, and images
        // would distort; width shrink rewraps (and re-aspects) instead.
        if axis == AxisSel::Height
            && matches!(
                tree.content[c as usize],
                NodeContent::Text(_) | NodeContent::Edit(_) | NodeContent::Image(..)
            )
        {
            return None;
        }
        // Resolved to a number by the fit pass of this axis, which ran.
        let spec = tree.specs[c as usize].layout;
        // An axis a declared ratio set would come out of shrinking at some
        // other ratio; like an image, it keeps its size.
        let derived = match axis {
            AxisSel::Width => spec.aspect_width().is_some(),
            AxisSel::Height => spec.aspect_height(),
        };
        if derived {
            return None;
        }
        Some(match axis {
            AxisSel::Width => spec.min_w.resolved(),
            AxisSel::Height => spec.min_h.resolved(),
        })
    };

    // A run holding a share of the room gives as CSS's flex items do,
    // every shrinkable child of it with the share; a run
    // of fit children alone keeps clay's rule below. `share` is what the
    // caller saw resolving the shares, so a run without one — a column
    // of a thousand fixed rows overflowing its box, the common one here —
    // walks its children once, not once more to look (6% of such a frame
    // when it did).
    if share {
        let mut c = tree.first_child[i as usize];
        let mut items = std::mem::take(&mut tree.shrink_scratch);
        items.clear();
        let mut share = false;
        while c != NIL {
            if let Some(declared) = shrinkable(tree, c) {
                share |= matches!(
                    child_sizing(tree, c, axis),
                    Sizing::Percent(_) | Sizing::Calc(_)
                );
                let l = &tree.specs[c as usize].layout;
                let (min, scrolls) = match axis {
                    AxisSel::Width => (l.min_w, l.scroll_x),
                    AxisSel::Height => (l.min_h, l.scroll_y),
                };
                let base = get_axis(tree, c, axis);
                // `min-width: auto`: the content's, where nothing was
                // declared — no more than the child's own size, and none
                // for a child that scrolls its overflow, as CSS has it.
                let floor = match () {
                    _ if !min.is_auto() => declared,
                    _ if scrolls => 0.0,
                    _ => min_content(tree, text, c as usize, axis),
                };
                items.push(Give {
                    c,
                    base,
                    floor: floor.min(base),
                    size: base,
                    held: false,
                });
            }
            c = tree.next_sibling[c as usize];
        }
        if share {
            shrink_as_css(tree, axis, deficit, &mut items);
        }
        tree.shrink_scratch = items;
        if share {
            return;
        }
    }

    // Largest-first, like grow in reverse: pull the biggest children down
    // to the second-biggest, repeat until the deficit is paid or every
    // shrinkable child sits at its floor. Across, the floor is the
    // declared min (0 undeclared), so a row of labels squeezes them into
    // their ellipses. Down, an undeclared one is the child's min-content
    // — CSS's `min-height: auto` — since nothing in a box
    // gives vertically but a scroller or a clip: a row squeezed below
    // its text painted the text over the rows under it. One that scrolls
    // or clips that axis goes to 0.
    let mut items = std::mem::take(&mut tree.shrink_scratch);
    items.clear();
    let mut c = tree.first_child[i as usize];
    while c != NIL {
        if let Some(declared) = shrinkable(tree, c) {
            let base = get_axis(tree, c, axis);
            let l = &tree.specs[c as usize].layout;
            let floor = match axis {
                AxisSel::Height if l.min_h.is_auto() => {
                    if l.scroll_y || l.clip {
                        0.0
                    } else {
                        min_content(tree, text, c as usize, axis)
                    }
                }
                _ => declared,
            };
            items.push(Give {
                c,
                base,
                floor: floor.min(base),
                size: base,
                held: false,
            });
        }
        c = tree.next_sibling[c as usize];
    }
    let mut guard = 0;
    while deficit > 0.5 && guard < 128 {
        guard += 1;
        let mut largest = f32::NEG_INFINITY;
        let mut second = 0.0f32;
        let mut count = 0u32;
        for g in items.iter().filter(|g| g.size > g.floor + 0.01) {
            let s = g.size;
            if s > largest + 0.01 {
                second = if largest.is_finite() {
                    largest.max(second)
                } else {
                    second
                };
                largest = s;
                count = 1;
            } else if s > largest - 0.01 {
                count += 1;
            } else if s > second {
                second = s;
            }
        }
        if count == 0 {
            break;
        }
        let target = (largest - deficit / count as f32).max(second).max(0.0);
        let mut shrunk_any = false;
        for g in items.iter_mut().filter(|g| g.size > largest - 0.01) {
            let new = target.max(g.floor);
            if new < g.size {
                deficit -= g.size - new;
                g.size = new;
                shrunk_any = true;
            }
        }
        if !shrunk_any {
            break;
        }
    }
    for g in items.iter() {
        if g.size < g.base {
            set_axis(tree, g.c, axis, g.size);
        }
    }
    tree.shrink_scratch = items;
}

/// CSS's shrink of flex items (css-flexbox §9.7, `flex-shrink: 1`),
/// over `items`: each gives in proportion to its
/// size — its scaled shrink factor is its base — and one that would go
/// under its floor is held there and the rest share what it could not
/// pay, until nothing is under its floor or every child is held. What is
/// left unpaid overflows, as it does in CSS.
#[inline(never)]
fn shrink_as_css(tree: &mut Tree, axis: AxisSel, deficit: f32, items: &mut [Give]) {
    // Each round holds at least one more child or ends, so `n + 1` rounds
    // settle it.
    for _ in 0..=items.len() {
        let (mut paid, mut weight) = (0.0f32, 0.0f32);
        for g in items.iter() {
            if g.held {
                paid += g.base - g.size;
            } else {
                weight += g.base;
            }
        }
        let left = deficit - paid;
        if left <= 0.0 || weight <= 0.0 {
            break;
        }
        let mut under = false;
        for g in items.iter_mut().filter(|g| !g.held) {
            let want = g.base - left * g.base / weight;
            if want < g.floor {
                (g.size, g.held, under) = (g.floor, true, true);
            } else {
                g.size = want;
            }
        }
        if !under {
            break;
        }
    }
    for g in items.iter() {
        if g.size < g.base {
            set_axis(tree, g.c, axis, g.size);
        }
    }
}

/// One child of a run giving CSS's way ([`shrink_as_css`]): its size
/// before, its floor, the size it is given, and whether it is held there.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Give {
    c: u32,
    base: f32,
    floor: f32,
    size: f32,
    held: bool,
}

/// A sizing that takes its size from the room once the parent's is
/// known — a `Percent`, or a size expression — in px of
/// `room`; `None` for the others.
#[inline]
fn of_room(sizing: Sizing, room: f32) -> Option<f32> {
    match sizing {
        Sizing::Percent(p) => Some(room * p),
        Sizing::Calc(c) => Some(c.resolve(room)),
        _ => None,
    }
}

/// Writes node `c`'s size-expression clamps on `axis` as px of `room`
/// into the spec's, so every later clamp — and every
/// reader of `min_w` / `max_w` — reads a number, as a `Min::FIT` floor
/// is written back once its fit pass ran. Before this a calc clamp is
/// none, as a percentage clamp is in CSS's intrinsic sizing. `true` when
/// the node had one to write.
fn resolve_bounds(tree: &mut Tree, c: u32, axis: AxisSel, room: f32) -> bool {
    let l = &mut tree.specs[c as usize].layout;
    let (min, max) = match axis {
        AxisSel::Width => (&mut l.min_w, &mut l.max_w),
        AxisSel::Height => (&mut l.min_h, &mut l.max_h),
    };
    let mut any = false;
    if let Some(k) = min.as_calc() {
        *min = Min::px(k.resolve(room));
        any = true;
    }
    if let Some(k) = crate::spec::max_calc(*max) {
        *max = k.resolve(room);
        any = true;
    }
    any
}

fn child_sizing(tree: &Tree, c: u32, axis: AxisSel) -> Sizing {
    if matches!(tree.content[c as usize], NodeContent::Text(_)) {
        return Sizing::Fit;
    }
    match axis {
        AxisSel::Width => tree.specs[c as usize].layout.width,
        AxisSel::Height => tree.specs[c as usize].layout.height,
    }
}

fn get_axis(tree: &Tree, c: u32, axis: AxisSel) -> f32 {
    match axis {
        AxisSel::Width => tree.size[c as usize].w,
        AxisSel::Height => tree.size[c as usize].h,
    }
}

fn set_axis(tree: &mut Tree, c: u32, axis: AxisSel, v: f32) {
    match axis {
        AxisSel::Width => tree.size[c as usize].w = v,
        AxisSel::Height => tree.size[c as usize].h = v,
    }
}

/// set_axis clamped by the child's own min/max on that axis. Inlined,
/// and borrowing the spec rather than copying it: a call per child that
/// copied the whole layout spec cost the 10k grid 2% (C48).
#[inline]
fn set_axis_clamped(tree: &mut Tree, c: u32, axis: AxisSel, v: f32) {
    let spec = &tree.specs[c as usize].layout;
    let v = match axis {
        AxisSel::Width => spec.clamp_w(v),
        AxisSel::Height => spec.clamp_h(v),
    };
    set_axis(tree, c, axis, v);
}

/// The "viewport" a float of `c` means: the window for the devtools' own
/// nodes and for the core's menu (a transient the platform's own would
/// not confine either — and one the panel's select opens *in* the dock,
/// where the host area would push it into the app), and for everyone
/// else the host area — the window less the devtools' dock — when one
/// is set (`Tree::host_area`).
fn float_viewport(tree: &Tree, c: u32, viewport: Size) -> Rect {
    use crate::tree::OriginId;
    let window = Rect::new(0.0, 0.0, viewport.w, viewport.h);
    let origin = tree.origins[c as usize];
    if tree.host_area.w <= 0.0 || origin == OriginId::DEVTOOLS || origin == OriginId::MENU {
        window
    } else {
        tree.host_area
    }
}

/// Places `c`, which is out of flow, against its anchor.
fn place_float(
    tree: &mut Tree,
    cfg: crate::spec::FloatConfig,
    c: u32,
    parent: Rect,
    viewport: Size,
) {
    let vp = float_viewport(tree, c, viewport);
    let anchor = match cfg.anchor {
        FloatAnchor::Parent => parent,
        FloatAnchor::Viewport => vp,
        // Placed in the sixth pass, once the anchor is.
        FloatAnchor::Node(_) => return,
    };
    let cs = tree.size[c as usize];
    // Mirroring across the viewport itself would teleport a
    // cursor-anchored float to the opposite side of the window,
    // so viewport floats only clamp.
    let mirrors = cfg.anchor == FloatAnchor::Parent;
    let mut at = attach_fitted(&cfg, anchor, cs, vp, mirrors);
    if cfg.fit && tree.specs[c as usize].layout.scroll_y && is_menu_panel(tree, c) {
        fit_menu_panel(tree, &cfg, c, anchor, vp, &mut at);
    }
    tree.pos[c as usize] = at;
}

/// Whether `c` is a panel of one of the core's own menus — the context
/// menu, a submenu, the drawn bar's dropped menu — by the origin its nodes
/// open under.
fn is_menu_panel(tree: &Tree, c: u32) -> bool {
    use crate::tree::OriginId;
    matches!(
        tree.origins[c as usize],
        OriginId::MENU | OriginId::MENU_BAR
    )
}

/// A menu panel `fit` cannot keep in the window, kept in it anyway: one
/// taller than the room is cut to the room and scrolls, rather than being
/// clamped against the window's top with its last rows past the bottom,
/// where nothing reaches them. The room is the viewport less
/// [`Tree::menu_edge`] above and below.
///
/// A panel that fits — shorter than the room, or hanging below its
/// anchor with its bottom inside the window — is placed exactly as `fit`
/// places it. One that does not goes where Windows puts a menu taller
/// than the screen, and where macOS's ends up once scrolled: as high as
/// it can go, filling the room from its top edge — which covers the point
/// a context menu opened at, and the row a submenu hangs off, wherever
/// they were. A panel dropped *below* its anchor (the menu bar's) never
/// covers it: it keeps its top and is cut at the room's bottom, or, where
/// there is more room above the anchor than below it, is placed above and
/// cut at the room's top.
///
/// Shortened here rather than by a ceiling the widget declares, because
/// whether it fits is a fact of where it lands, which is layout's. Its
/// rows keep their sizes; the panel scrolls them (`scroll_y`, which every
/// core menu panel declares). Run again by `reposition`, it lands where it
/// did: a panel already cut to the room reads as not fitting it.
fn fit_menu_panel(
    tree: &mut Tree,
    cfg: &crate::spec::FloatConfig,
    c: u32,
    anchor: Rect,
    vp: Rect,
    at: &mut Vec2,
) {
    let edge = tree.menu_edge;
    let (top, bottom) = (vp.y + edge, vp.y + vp.h - edge);
    let h = tree.size[c as usize].h;
    let below = cfg.anchor == FloatAnchor::Parent
        && cfg.anchor_point.1 == Align::End
        && cfg.self_point.1 == Align::Start;
    if below {
        let y = anchor.y + anchor.h + cfg.offset.y;
        if y + h <= vp.y + vp.h {
            return;
        }
        let over = anchor.y - cfg.offset.y;
        if bottom - y >= over - top {
            at.y = y;
            tree.size[c as usize].h = (bottom - y).max(0.0);
        } else {
            let fit = h.min((over - top).max(0.0));
            at.y = over - fit;
            tree.size[c as usize].h = fit;
        }
        return;
    }
    let room = (bottom - top).max(0.0);
    if h < room {
        return;
    }
    at.y = top;
    tree.size[c as usize].h = room;
}

/// Where a float of size `cs` sits against `anchor` by its config's
/// attach points and offset — and, when it declares `fit`, kept in `vp`:
/// mirrored across the anchor per axis where that side is less off-screen
/// (if `mirrors`), then clamped. A parent-anchored float and a
/// node-anchored one both mirror; a viewport one only clamps.
fn attach_fitted(
    cfg: &crate::spec::FloatConfig,
    anchor: Rect,
    cs: Size,
    vp: Rect,
    mirrors: bool,
) -> Vec2 {
    let mut x = attach(
        anchor.x,
        anchor.w,
        cs.w,
        cfg.anchor_point.0,
        cfg.self_point.0,
        cfg.offset.x,
    );
    let mut y = attach(
        anchor.y,
        anchor.h,
        cs.h,
        cfg.anchor_point.1,
        cfg.self_point.1,
        cfg.offset.y,
    );
    if cfg.fit && mirrors {
        // Mirror the attachment across the anchor per axis when
        // the mirrored side is less off-screen (ties keep the
        // declared side), then clamp the rest. Clamp order pins
        // the top/left edge on screen when nothing fits.
        let fx = attach(
            anchor.x,
            anchor.w,
            cs.w,
            mirror(cfg.anchor_point.0),
            mirror(cfg.self_point.0),
            -cfg.offset.x,
        );
        if overflow(x - vp.x, cs.w, vp.w) > overflow(fx - vp.x, cs.w, vp.w) {
            x = fx;
        }
        let fy = attach(
            anchor.y,
            anchor.h,
            cs.h,
            mirror(cfg.anchor_point.1),
            mirror(cfg.self_point.1),
            -cfg.offset.y,
        );
        if overflow(y - vp.y, cs.h, vp.h) > overflow(fy - vp.y, cs.h, vp.h) {
            y = fy;
        }
    }
    if cfg.fit {
        x = x.min(vp.x + vp.w - cs.w).max(vp.x);
        y = y.min(vp.y + vp.h - cs.h).max(vp.y);
    }
    Vec2::new(x, y)
}

fn positions(
    tree: &mut Tree,
    scroll: &mut ScrollStore,
    viewport: Size,
    scale: f32,
    range: std::ops::Range<usize>,
) {
    for i in range {
        if tree.parent[i] == NIL {
            tree.pos[i] = Vec2::ZERO;
        }
        // The parent has placed a leaf. An empty scroll container still
        // needs to resolve its offset and publish its content bounds.
        if tree.first_child[i] == NIL
            && !tree.specs[i].layout.scroll_x
            && !tree.specs[i].layout.scroll_y
        {
            continue;
        }
        let spec = tree.specs[i].layout;
        let origin = tree.pos[i];
        let size = tree.size[i];
        let wrap = wraps(tree, i as u32);

        let (main_content, cross_content, main_pad_start, cross_pad_start) = match spec.dir {
            Dir::Row => (
                size.w - spec.padding.x(),
                size.h - spec.padding.y(),
                spec.padding.l,
                spec.padding.t,
            ),
            Dir::Column => (
                size.h - spec.padding.y(),
                size.w - spec.padding.x(),
                spec.padding.t,
                spec.padding.l,
            ),
        };

        // The content box the children occupy, in main/cross terms. For a
        // wrapping row that is the widest line by the longest stack of
        // lines; for everything else the one run of children.
        let mut stretch = 0.0f32;
        let (total_main, max_cross) = if wrap {
            let (lines, stacked, widest) = wrap_measure(tree, i as u32);
            stretch = line_stretch(lines, stacked, cross_content);
            (widest, stacked + stretch * lines as f32)
        } else {
            let mut total_main = 0.0f32;
            let mut max_cross = 0.0f32;
            let mut n = 0u32;
            for c in tree.children(i as u32) {
                if is_float(tree, c) {
                    continue;
                }
                let (c_main, c_cross) = match spec.dir {
                    Dir::Row => (tree.size[c as usize].w, tree.size[c as usize].h),
                    Dir::Column => (tree.size[c as usize].h, tree.size[c as usize].w),
                };
                total_main += c_main;
                max_cross = max_cross.max(c_cross);
                n += 1;
            }
            if n > 1 {
                total_main += spec.gap * (n - 1) as f32;
            }
            (total_main, max_cross)
        };

        // Scroll containers: clamp the retained offset to this frame's
        // overflow and shift children by it.
        let mut offset = Vec2::ZERO;
        // Anchoring: the scroll axis is the main axis,
        // the container is not wrapping, and a previous layout recorded
        // which child was first in view and where its leading edge sat in
        // the content. Where that edge sits *now* is the same walk the
        // placement below makes, minus the offset; the difference is added
        // to the retained offset before it is clamped, so the child stays
        // where it was on screen whatever grew or shrank before it.
        let anchors = spec.anchor
            && !wrap
            && match spec.dir {
                Dir::Row => spec.scroll_x,
                Dir::Column => spec.scroll_y,
            };
        let free_main = (main_content - total_main).max(0.0);
        // The unwrapped run's spread; a wrapping row deals out each line's
        // own below. Counting the children is skipped for the three
        // alignments that need no count.
        let n_main = if matches!(spec.main_align, Align::Start | Align::Center | Align::End) {
            0
        } else {
            tree.children(i as u32)
                .filter(|&c| !is_float(tree, c))
                .count() as u32
        };
        let (lead_main, between_main) = main_spread(spec.main_align, free_main, n_main);
        let content_start = main_pad_start + lead_main;
        // Tailing: an anchored container the last layout left at its end,
        // and nobody has scrolled since, goes to its end again below.
        // Read before the anchor correction moves the offset.
        let tailing = anchors
            && scroll.tail(tree.keys[i]).is_some_and(|was| {
                let now = scroll.offset(tree.keys[i]);
                let now = match spec.dir {
                    Dir::Row => now.x,
                    Dir::Column => now.y,
                };
                (now - was).abs() < 0.5
            });
        if anchors && let Some((anchor, was_at)) = scroll.anchor(tree.keys[i]) {
            let mut at = content_start;
            let mut c = first_in_flow(tree, i as u32);
            while c != NIL {
                if !is_float(tree, c) {
                    if tree.keys[c as usize] == anchor {
                        let delta = at - was_at;
                        if delta != 0.0 {
                            scroll.scroll_by(
                                tree.keys[i],
                                match spec.dir {
                                    Dir::Row => Vec2::new(delta, 0.0),
                                    Dir::Column => Vec2::new(0.0, delta),
                                },
                            );
                        }
                        break;
                    }
                    let c_main = match spec.dir {
                        Dir::Row => tree.size[c as usize].w,
                        Dir::Column => tree.size[c as usize].h,
                    };
                    at += c_main + spec.gap + between_main;
                }
                c = tree.next_sibling[c as usize];
            }
        }
        if spec.scroll_x || spec.scroll_y {
            let (content_w, content_h) = match spec.dir {
                Dir::Row => (total_main + spec.padding.x(), max_cross + spec.padding.y()),
                Dir::Column => (max_cross + spec.padding.x(), total_main + spec.padding.y()),
            };
            let max = Vec2::new(
                if spec.scroll_x {
                    (content_w - size.w).max(0.0)
                } else {
                    0.0
                },
                if spec.scroll_y {
                    (content_h - size.h).max(0.0)
                } else {
                    0.0
                },
            );
            tree.scroll_max[i] = max;
            if tailing {
                let now = scroll.offset(tree.keys[i]);
                let delta = match spec.dir {
                    Dir::Row => Vec2::new(max.x - now.x, 0.0),
                    Dir::Column => Vec2::new(0.0, max.y - now.y),
                };
                if delta != Vec2::ZERO {
                    scroll.scroll_by(tree.keys[i], delta);
                }
            }
            // The one place the container's resolved box and its content
            // size exist together; the store keeps a copy, since the tree
            // holding them is cleared before the next view reads it.
            // The retained offset stays exact — a wheel notch of 0.3 px is
            // not lost, it accumulates — and what the children are *moved*
            // by is whole physical pixels, so a row's text does not wobble
            // inside the row while the list scrolls (`Vec2::snapped`).
            offset = scroll
                .resolve(
                    tree.keys[i],
                    Rect::from_pos_size(origin, size),
                    Size::new(content_w, content_h),
                    max,
                    tree.specs[i].transition,
                )
                .snapped(scale);
        }
        let (main_scroll, cross_scroll) = match spec.dir {
            Dir::Row => (offset.x, offset.y),
            Dir::Column => (offset.y, offset.x),
        };
        if anchors {
            // The anchor for the next layout: the first in-flow child whose
            // trailing edge is past the offset — the first one in view —
            // and where its leading edge sits in the content.
            let mut next = None;
            let mut at = content_start;
            let mut c = first_in_flow(tree, i as u32);
            while c != NIL {
                if !is_float(tree, c) {
                    let c_main = match spec.dir {
                        Dir::Row => tree.size[c as usize].w,
                        Dir::Column => tree.size[c as usize].h,
                    };
                    if at + c_main > main_scroll {
                        next = Some((tree.keys[c as usize], at));
                        break;
                    }
                    at += c_main + spec.gap + between_main;
                }
                c = tree.next_sibling[c as usize];
            }
            scroll.set_anchor(tree.keys[i], next);
            // At its end on the main axis (with somewhere to scroll): the
            // next layout keeps it there while nobody scrolls (`tailing`).
            let max_main = match spec.dir {
                Dir::Row => tree.scroll_max[i].x,
                Dir::Column => tree.scroll_max[i].y,
            };
            let kept = scroll.offset(tree.keys[i]);
            let kept_main = match spec.dir {
                Dir::Row => kept.x,
                Dir::Column => kept.y,
            };
            let at_end = max_main > 0.0 && main_scroll >= max_main - 0.5;
            scroll.set_tail(tree.keys[i], at_end.then_some(kept_main));
        }

        // Out of flow first, so the in-flow walk is one shape whether or
        // not it goes line by line. A frame with no floats skips the walk.
        let mut c = if tree.any_float || tree.any_hidden {
            tree.first_child[i]
        } else {
            NIL
        };
        while c != NIL {
            if tree.is_hidden(c as usize) {
                tree.pos[c as usize] = origin;
            } else if let Some(cfg) = tree.specs[c as usize].layout.float {
                place_float(tree, cfg, c, Rect::from_pos_size(origin, size), viewport);
            }
            c = tree.next_sibling[c as usize];
        }

        // One line for an unwrapped container, N for a wrapping row. Main
        // alignment places each line's children in the content box the way
        // it places the single run's, and cross alignment places a child in
        // its own line; with one line the two compose back into the
        // unwrapped placement exactly.
        let mut cross_cursor = cross_pad_start - cross_scroll;
        let mut line_start = first_in_flow(tree, i as u32);
        while line_start != NIL {
            let (end, extent, run_main) = if wrap {
                let end = line_end(tree, line_start);
                let (main, cross) = line_extents(tree, line_start, end, spec.gap);
                (end, cross + stretch, main)
            } else {
                (NIL, cross_content, total_main)
            };
            let free = (main_content - run_main).max(0.0);
            let (lead, between) = if wrap {
                let mut n = 0u32;
                let mut k = line_start;
                while k != end && k != NIL {
                    n += u32::from(!is_float(tree, k));
                    k = tree.next_sibling[k as usize];
                }
                main_spread(spec.main_align, free, n)
            } else {
                (lead_main, between_main)
            };
            // A baseline line's shared baseline, from the line's top.
            let base_above =
                if tree.any_baseline && spec.cross_align == Align::Baseline && spec.dir == Dir::Row
                {
                    Some(line_baseline(tree, line_start, end).0)
                } else {
                    None
                };
            let mut cursor = main_pad_start + lead - main_scroll;
            let mut c = line_start;
            while c != end && c != NIL {
                if is_float(tree, c) {
                    c = tree.next_sibling[c as usize];
                    continue;
                }
                let cs = tree.size[c as usize];
                let (c_main, c_cross) = match spec.dir {
                    Dir::Row => (cs.w, cs.h),
                    Dir::Column => (cs.h, cs.w),
                };
                let cross_off = match base_above {
                    Some(above) if aligns_by_baseline(tree, c) => {
                        let b = first_baseline(tree, c).unwrap_or(c_cross);
                        cross_cursor + above - b
                    }
                    Some(_) => cross_cursor,
                    None => {
                        cross_cursor + align_factor(spec.cross_align) * (extent - c_cross).max(0.0)
                    }
                };
                tree.pos[c as usize] = match spec.dir {
                    Dir::Row => Vec2::new(origin.x + cursor, origin.y + cross_off),
                    Dir::Column => Vec2::new(origin.x + cross_off, origin.y + cursor),
                };
                cursor += c_main + spec.gap + between;
                c = tree.next_sibling[c as usize];
            }
            cross_cursor += extent + spec.cross_gap;
            line_start = end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Edges;
    use crate::key::Key;
    use crate::spec::{FloatConfig, NodeSpec};
    use crate::tree::{NodeContent, OriginId, TextId};

    /// Deterministic measurer: every text is `10px * chars_hint` wide and wraps
    /// into 20px lines. The TextId encodes the char count for test purposes.
    struct StubText;

    impl TextMeasure for StubText {
        fn intrinsic(&mut self, id: TextId) -> Size {
            Size::new(10.0 * id.0 as f32, 20.0)
        }
        fn wrapped(&mut self, id: TextId, max_w: f32) -> Size {
            let full = 10.0 * id.0 as f32;
            if max_w <= 0.0 || full <= max_w {
                return Size::new(full, 20.0);
            }
            let lines = (full / max_w).ceil();
            Size::new(max_w, lines * 20.0)
        }
        /// A 20 px line with 5 px of it below the baseline.
        fn baseline(&mut self, _id: TextId) -> f32 {
            15.0
        }
    }

    struct T {
        tree: Tree,
    }

    impl T {
        fn new(root_spec: NodeSpec) -> Self {
            let mut tree = Tree::new();
            tree.push(
                NIL,
                Key::ROOT,
                OriginId::HOST,
                root_spec,
                NodeContent::Container,
            );
            T { tree }
        }

        fn node(&mut self, parent: u32, spec: NodeSpec) -> u32 {
            let key = Key::ROOT.index(self.tree.len() as u64);
            self.tree
                .push(parent, key, OriginId::HOST, spec, NodeContent::Container)
        }

        fn text(&mut self, parent: u32, chars: u32) -> u32 {
            let key = Key::ROOT.index(self.tree.len() as u64);
            self.tree.push(
                parent,
                key,
                OriginId::HOST,
                NodeSpec::default(),
                NodeContent::Text(TextId(chars)),
            )
        }

        fn run(&mut self, vw: f32, vh: f32) {
            let mut scroll = ScrollStore::default();
            compute(
                &mut self.tree,
                &mut StubText,
                &mut scroll,
                Size::new(vw, vh),
                1.0,
            );
        }

        fn size(&self, i: u32) -> Size {
            self.tree.size[i as usize]
        }

        fn pos(&self, i: u32) -> Vec2 {
            self.tree.pos[i as usize]
        }
    }

    fn px(v: f32) -> Sizing {
        Sizing::Fixed(v)
    }

    /// Two grow children in a 600 column, one capped at 100: the cap is
    /// the other's room, not a hole. A min that holds a child past its
    /// share takes from its siblings the same way, and a run of clamps
    /// resolves in one layout.
    #[test]
    fn a_grow_childs_clamp_is_its_siblings_room() {
        let mut t = T::new(NodeSpec::column().width(px(100.0)).height(px(600.0)));
        let a = t.node(0, NodeSpec::row().grow_height());
        let b = t.node(0, NodeSpec::row().grow_height().max_height(100.0));
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(b).h, 100.0);
        assert_eq!(t.size(a).h, 500.0);

        let mut t = T::new(NodeSpec::row().width(px(300.0)).height(px(50.0)));
        let a = t.node(0, NodeSpec::row().grow_width());
        let b = t.node(0, NodeSpec::row().grow_width().min_width(200.0));
        let c = t.node(0, NodeSpec::row().grow_width().max_width(20.0));
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(b).w, 200.0);
        assert_eq!(t.size(c).w, 20.0);
        assert_eq!(t.size(a).w, 80.0);
        assert_eq!(t.pos(c).x, 280.0);
    }

    /// Flexbox's sign rule (CSS Flexible Box §9.7, step 6): a pass sums
    /// its violations and freezes only the violators of the dominant
    /// sign, then re-shares. A 600 column of three grow rows, A capped
    /// at 100, B held to 500, C plain: the first pass shares 200, A's
    /// −100 and B's +300 sum positive, so only B is frozen and A shares
    /// the remaining 100 with C — 50 / 500 / 50, not A at its cap and C
    /// empty (RG5). Mirrored: A capped at 100, B held to 210, the sum
    /// −90 is negative, so only A is frozen, and B's re-share of 250
    /// clears its min on its own — 100 / 250 / 250, not 100 / 210 / 290.
    #[test]
    fn a_pass_freezes_only_the_violators_of_the_dominant_sign() {
        let mut t = T::new(NodeSpec::column().width(px(100.0)).height(px(600.0)));
        let a = t.node(0, NodeSpec::row().grow_height().max_height(100.0));
        let b = t.node(0, NodeSpec::row().grow_height().min_height(Min::px(500.0)));
        let c = t.node(0, NodeSpec::row().grow_height());
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(a).h, 50.0);
        assert_eq!(t.size(b).h, 500.0);
        assert_eq!(t.size(c).h, 50.0);
        assert_eq!(t.pos(c).y, 550.0);

        let mut t = T::new(NodeSpec::column().width(px(100.0)).height(px(600.0)));
        let a = t.node(0, NodeSpec::row().grow_height().max_height(100.0));
        let b = t.node(0, NodeSpec::row().grow_height().min_height(Min::px(210.0)));
        let c = t.node(0, NodeSpec::row().grow_height());
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(a).h, 100.0);
        assert_eq!(t.size(b).h, 250.0);
        assert_eq!(t.size(c).h, 250.0);
    }

    #[test]
    fn fit_row_sums_children_and_gaps() {
        let mut t = T::new(NodeSpec::row().pad(10.0).gap(5.0));
        let r = 0;
        t.node(r, NodeSpec::column().width(px(30.0)).height(px(40.0)));
        t.node(r, NodeSpec::column().width(px(20.0)).height(px(25.0)));
        t.run(1000.0, 1000.0);
        // 30 + 5 + 20 + 2*10 pad = 75; height = max(40,25) + 20 = 60
        assert_eq!(t.size(r), Size::new(75.0, 60.0));
    }

    #[test]
    fn fit_column_sums_heights() {
        let mut t = T::new(NodeSpec::column().gap(4.0));
        t.node(0, NodeSpec::row().width(px(10.0)).height(px(10.0)));
        t.node(0, NodeSpec::row().width(px(50.0)).height(px(10.0)));
        t.node(0, NodeSpec::row().width(px(30.0)).height(px(10.0)));
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(0), Size::new(50.0, 38.0));
    }

    #[test]
    fn grow_splits_remaining_space_by_factor() {
        let mut t = T::new(NodeSpec::row().width(px(300.0)).height(px(100.0)).gap(10.0));
        let a = t.node(0, NodeSpec::column().width(px(50.0)).height(px(10.0)));
        let b = t.node(0, NodeSpec::column().grow_width().height(px(10.0)));
        let c = t.node(
            0,
            NodeSpec::column().width(Sizing::Grow(2.0)).height(px(10.0)),
        );
        t.run(1000.0, 1000.0);
        // content 300, fixed 50, gaps 20 -> remain 230 split 1:2
        let bw = t.size(b).w;
        let cw = t.size(c).w;
        assert!((bw - 230.0 / 3.0).abs() < 0.01, "b={bw}");
        assert!((cw - 460.0 / 3.0).abs() < 0.01, "c={cw}");
        assert_eq!(t.size(a).w, 50.0);
    }

    #[test]
    fn percent_resolves_against_content_box() {
        let mut t = T::new(NodeSpec::row().width(px(200.0)).height(px(100.0)).pad(10.0));
        let a = t.node(
            0,
            NodeSpec::column()
                .width(Sizing::Percent(0.5))
                .height(Sizing::Percent(1.0)),
        );
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(a), Size::new(90.0, 80.0)); // (200-20)*0.5, (100-20)*1.0
    }

    #[test]
    fn cross_axis_grow_fills_content() {
        let mut t = T::new(
            NodeSpec::column()
                .width(px(120.0))
                .height(px(200.0))
                .pad(8.0),
        );
        let a = t.node(0, NodeSpec::row().grow_width().height(px(30.0)));
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(a).w, 104.0);
    }

    #[test]
    fn nested_fit_propagates_up() {
        let mut t = T::new(NodeSpec::column());
        let mid = t.node(0, NodeSpec::row().pad(5.0).gap(2.0));
        t.node(mid, NodeSpec::column().width(px(10.0)).height(px(10.0)));
        t.node(mid, NodeSpec::column().width(px(10.0)).height(px(10.0)));
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(mid), Size::new(32.0, 20.0));
        assert_eq!(t.size(0), Size::new(32.0, 20.0));
    }

    #[test]
    fn root_grow_takes_viewport() {
        let mut t = T::new(NodeSpec::column().fill());
        t.run(800.0, 600.0);
        assert_eq!(t.size(0), Size::new(800.0, 600.0));
    }

    #[test]
    fn positions_row_with_gap_and_padding() {
        let mut t = T::new(
            NodeSpec::row()
                .width(px(300.0))
                .height(px(100.0))
                .pad(10.0)
                .gap(5.0),
        );
        let a = t.node(0, NodeSpec::column().width(px(40.0)).height(px(20.0)));
        let b = t.node(0, NodeSpec::column().width(px(40.0)).height(px(20.0)));
        t.run(1000.0, 1000.0);
        assert_eq!(t.pos(a), Vec2::new(10.0, 10.0));
        assert_eq!(t.pos(b), Vec2::new(55.0, 10.0));
    }

    #[test]
    fn main_center_alignment_offsets_children() {
        let mut t = T::new(NodeSpec::row().width(px(200.0)).height(px(50.0)).center());
        let a = t.node(0, NodeSpec::column().width(px(60.0)).height(px(20.0)));
        t.run(1000.0, 1000.0);
        assert_eq!(t.pos(a), Vec2::new(70.0, 15.0));
    }

    #[test]
    fn main_end_alignment() {
        let mut t = T::new(
            NodeSpec::column()
                .width(px(100.0))
                .height(px(100.0))
                .main_align(Align::End)
                .gap(10.0),
        );
        let a = t.node(0, NodeSpec::row().width(px(10.0)).height(px(20.0)));
        let b = t.node(0, NodeSpec::row().width(px(10.0)).height(px(20.0)));
        t.run(1000.0, 1000.0);
        assert_eq!(t.pos(a).y, 50.0);
        assert_eq!(t.pos(b).y, 80.0);
    }

    /// Three 10 px children in a 100 px row: 70 px free, dealt out the
    /// way each spread says.
    fn spread(a: Align, gap: f32) -> Vec<f32> {
        let mut t = T::new(
            NodeSpec::row()
                .width(px(100.0))
                .height(px(10.0))
                .gap(gap)
                .main_align(a),
        );
        let kids: Vec<u32> = (0..3)
            .map(|_| t.node(0, NodeSpec::row().width(px(10.0)).height(px(10.0))))
            .collect();
        t.run(1000.0, 1000.0);
        kids.iter().map(|&k| t.pos(k).x).collect()
    }

    #[test]
    fn space_between_puts_the_free_space_between_the_children() {
        assert_eq!(spread(Align::SpaceBetween, 0.0), [0.0, 45.0, 90.0]);
        // The spread is on top of the gap: 50 free, 25 each.
        assert_eq!(spread(Align::SpaceBetween, 10.0), [0.0, 45.0, 90.0]);
    }

    #[test]
    fn space_around_gives_the_ends_half_a_share() {
        // 70 / 3 each, half of it on either side of a child.
        let x = spread(Align::SpaceAround, 0.0);
        let share = 70.0 / 3.0;
        for (i, want) in [share / 2.0, share * 1.5 + 10.0, share * 2.5 + 20.0]
            .into_iter()
            .enumerate()
        {
            assert!((x[i] - want).abs() < 1e-3, "{x:?}");
        }
    }

    #[test]
    fn space_evenly_makes_every_gap_and_both_ends_equal() {
        assert_eq!(spread(Align::SpaceEvenly, 0.0), [17.5, 45.0, 72.5]);
    }

    /// One child: `space-between` has nothing to go between and starts it,
    /// the other two centre it, as CSS does.
    #[test]
    fn a_lone_child_under_a_spread_starts_or_centres() {
        for (a, want) in [
            (Align::SpaceBetween, 0.0),
            (Align::SpaceAround, 45.0),
            (Align::SpaceEvenly, 45.0),
        ] {
            let mut t = T::new(NodeSpec::row().width(px(100.0)).main_align(a));
            let c = t.node(0, NodeSpec::row().width(px(10.0)).height(px(10.0)));
            t.run(1000.0, 1000.0);
            assert_eq!(t.pos(c).x, want, "{a:?}");
        }
    }

    /// Nothing free, nothing dealt: a grow child takes the space, and a run
    /// that overflows keeps its plain gaps.
    #[test]
    fn a_spread_with_nothing_free_is_the_gaps_alone() {
        let mut t = T::new(
            NodeSpec::row()
                .width(px(100.0))
                .gap(5.0)
                .main_align(Align::SpaceBetween),
        );
        let a = t.node(0, NodeSpec::row().width(px(10.0)).height(px(10.0)));
        let b = t.node(0, NodeSpec::row().grow_width().height(px(10.0)));
        let c = t.node(0, NodeSpec::row().width(px(10.0)).height(px(10.0)));
        t.run(1000.0, 1000.0);
        assert_eq!((t.pos(a).x, t.pos(b).x, t.pos(c).x), (0.0, 15.0, 90.0));

        let mut t = T::new(
            NodeSpec::row()
                .width(px(100.0))
                .gap(5.0)
                .scroll_x()
                .main_align(Align::SpaceEvenly),
        );
        let kids: Vec<u32> = (0..3)
            .map(|_| t.node(0, NodeSpec::row().width(px(50.0)).height(px(10.0))))
            .collect();
        t.run(1000.0, 1000.0);
        let x: Vec<f32> = kids.iter().map(|&k| t.pos(k).x).collect();
        assert_eq!(x, [0.0, 55.0, 110.0]);
    }

    /// A column spreads down, and floats take no share.
    #[test]
    fn a_column_spreads_its_height_and_floats_take_no_share() {
        let mut t = T::new(
            NodeSpec::column()
                .width(px(10.0))
                .height(px(100.0))
                .main_align(Align::SpaceBetween),
        );
        let a = t.node(0, NodeSpec::row().width(px(10.0)).height(px(20.0)));
        t.node(
            0,
            NodeSpec::row()
                .width(px(5.0))
                .height(px(5.0))
                .float(FloatConfig::below()),
        );
        let b = t.node(0, NodeSpec::row().width(px(10.0)).height(px(20.0)));
        t.run(1000.0, 1000.0);
        assert_eq!((t.pos(a).y, t.pos(b).y), (0.0, 80.0));
    }

    /// A wrapping row deals out each line's own free space.
    #[test]
    fn a_wrapping_row_spreads_each_line_by_itself() {
        let mut t = T::new(
            NodeSpec::row()
                .width(px(100.0))
                .wrap()
                .main_align(Align::SpaceBetween),
        );
        let kids: Vec<u32> = (0..3)
            .map(|_| t.node(0, NodeSpec::row().width(px(40.0)).height(px(10.0))))
            .collect();
        t.run(1000.0, 1000.0);
        let at: Vec<(f32, f32)> = kids.iter().map(|&k| (t.pos(k).x, t.pos(k).y)).collect();
        // Line one holds two with 20 between; line two one, at the start.
        assert_eq!(at, [(0.0, 0.0), (60.0, 0.0), (0.0, 10.0)]);
    }

    /// A 20 px text (baseline 15) and a 40 px box on one row: the box has
    /// no text, so its bottom edge is its baseline, and the text drops to
    /// meet it. The fit row holds both: 40 above, the text's 5 below.
    #[test]
    fn baseline_lines_up_text_with_a_box_s_bottom_edge() {
        let mut t = T::new(NodeSpec::row().cross_align(Align::Baseline));
        let txt = t.text(0, 3);
        let bx = t.node(0, NodeSpec::row().width(px(10.0)).height(px(40.0)));
        t.run(1000.0, 1000.0);
        assert_eq!(t.pos(bx).y, 0.0);
        assert_eq!(t.pos(txt).y, 25.0);
        assert_eq!(t.size(0).h, 45.0);
    }

    /// A container's baseline is its first child's, carried down through
    /// where that child sits in it: a column padded 10 on top holds its
    /// text 10 lower, so a bare text beside it drops 10 to meet it.
    #[test]
    fn a_container_s_baseline_is_its_first_text_s() {
        let mut t = T::new(NodeSpec::row().cross_align(Align::Baseline));
        let bare = t.text(0, 3);
        let col = t.node(
            0,
            NodeSpec::column().padding(Edges {
                l: 0.0,
                r: 0.0,
                t: 10.0,
                b: 0.0,
            }),
        );
        let inner = t.text(col, 3);
        t.node(col, NodeSpec::row().width(px(10.0)).height(px(30.0)));
        t.run(1000.0, 1000.0);
        assert_eq!(t.pos(col).y, 0.0);
        assert_eq!(t.pos(inner).y, 10.0);
        assert_eq!(t.pos(bare).y, 10.0);
        // The column (60 tall, baseline 25) sets the row's height.
        assert_eq!(t.size(0).h, 60.0);
    }

    /// A grow height fills the line from its top instead of aligning.
    #[test]
    fn a_grow_height_child_of_a_baseline_row_fills_from_the_top() {
        let mut t = T::new(
            NodeSpec::row()
                .height(px(50.0))
                .cross_align(Align::Baseline),
        );
        let txt = t.text(0, 3);
        let g = t.node(0, NodeSpec::row().width(px(10.0)).grow_height());
        t.run(1000.0, 1000.0);
        assert_eq!((t.pos(g).y, t.size(g).h), (0.0, 50.0));
        assert_eq!(t.pos(txt).y, 0.0);
    }

    /// A column's cross axis is horizontal: `baseline` there is `start`.
    #[test]
    fn baseline_on_a_column_is_start() {
        let mut t = T::new(
            NodeSpec::column()
                .width(px(100.0))
                .cross_align(Align::Baseline),
        );
        let c = t.node(0, NodeSpec::row().width(px(10.0)).height(px(10.0)));
        t.run(1000.0, 1000.0);
        assert_eq!(t.pos(c).x, 0.0);
    }

    /// `width: grow` and a ratio keeps its shape: the fit height is the
    /// final width over the ratio, and the children overflow it.
    #[test]
    fn a_ratio_sizes_a_fit_height_from_the_final_width() {
        let mut t = T::new(NodeSpec::column().width(px(320.0)));
        let v = t.node(0, NodeSpec::column().grow_width().aspect_ratio(16.0 / 9.0));
        t.node(v, NodeSpec::row().width(px(10.0)).height(px(500.0)));
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(v), Size::new(320.0, 180.0));
    }

    /// Under a fixed height, a fit width is the height times the ratio.
    #[test]
    fn a_ratio_sizes_a_fit_width_from_a_fixed_height() {
        let mut t = T::new(NodeSpec::row());
        let sq = t.node(0, NodeSpec::row().height(px(24.0)).aspect_ratio(1.0));
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(sq), Size::new(24.0, 24.0));
    }

    /// A derived height is not shrunk: a column too short for a ratio box
    /// shrinks its other fit children and leaves the box its shape.
    #[test]
    fn a_ratio_s_derived_height_is_not_shrunk() {
        let mut t = T::new(NodeSpec::column().width(px(100.0)).height(px(100.0)));
        let r = t.node(0, NodeSpec::column().grow_width().aspect_ratio(1.25));
        let other = t.node(0, NodeSpec::column().height(Sizing::Fit));
        t.node(other, NodeSpec::row().width(px(10.0)).height(px(60.0)));
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(r).h, 80.0);
        // Nor is its sibling below the 60 px it holds: the
        // column overflows, where the sibling was squeezed to 20.
        assert_eq!(t.size(other).h, 60.0);
    }

    /// `minHeight: fit` floors a derived height at the children.
    #[test]
    fn min_fit_floors_a_ratio_height_at_its_children() {
        let mut t = T::new(NodeSpec::column().width(px(100.0)));
        let r = t.node(
            0,
            NodeSpec::column()
                .grow_width()
                .aspect_ratio(4.0)
                .min_height(Min::FIT),
        );
        t.node(r, NodeSpec::row().width(px(10.0)).height(px(40.0)));
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(r).h, 40.0);
    }

    #[test]
    fn text_gets_intrinsic_size_when_it_fits() {
        let mut t = T::new(NodeSpec::column().width(px(500.0)).height(px(500.0)));
        let txt = t.text(0, 8); // 80px wide
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(txt), Size::new(80.0, 20.0));
    }

    #[test]
    fn text_wraps_when_clamped_by_parent() {
        let mut t = T::new(
            NodeSpec::column()
                .width(px(100.0))
                .height(px(500.0))
                .pad(10.0),
        );
        let txt = t.text(0, 20); // 200px intrinsic, clamped to 80 -> 3 lines
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(txt).w, 80.0);
        assert_eq!(t.size(txt).h, 60.0);
    }

    #[test]
    fn text_wrapping_grows_fit_parent_height() {
        let mut t = T::new(NodeSpec::column().width(px(100.0)));
        let txt = t.text(0, 30); // 300px intrinsic -> wraps to 100 -> 3 lines
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(txt).h, 60.0);
        assert_eq!(t.size(0).h, 60.0);
    }

    #[test]
    fn grow_with_no_space_left_gets_zero() {
        let mut t = T::new(NodeSpec::row().width(px(100.0)).height(px(50.0)));
        let a = t.node(0, NodeSpec::column().width(px(120.0)).height(px(10.0)));
        let b = t.node(0, NodeSpec::column().grow_width().height(px(10.0)));
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(a).w, 120.0); // no shrinking in v0
        assert_eq!(t.size(b).w, 0.0);
    }

    #[test]
    fn deep_nesting_positions_accumulate() {
        let mut t = T::new(NodeSpec::column().pad(10.0));
        let l1 = t.node(0, NodeSpec::column().pad(10.0));
        let l2 = t.node(l1, NodeSpec::column().pad(10.0));
        let leaf = t.node(l2, NodeSpec::row().width(px(10.0)).height(px(10.0)));
        t.run(1000.0, 1000.0);
        assert_eq!(t.pos(leaf), Vec2::new(30.0, 30.0));
        assert_eq!(t.size(0), Size::new(70.0, 70.0));
    }

    #[test]
    fn grow_respects_max_width() {
        let mut t = T::new(NodeSpec::row().width(px(800.0)).height(px(100.0)));
        let a = t.node(
            0,
            NodeSpec::column()
                .grow_width()
                .max_width(560.0)
                .height(px(10.0)),
        );
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(a).w, 560.0);
        // And tracks the parent when it's smaller than the cap.
        let mut t = T::new(NodeSpec::row().width(px(400.0)).height(px(100.0)));
        let a = t.node(
            0,
            NodeSpec::column()
                .grow_width()
                .max_width(560.0)
                .height(px(10.0)),
        );
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(a).w, 400.0);
    }

    #[test]
    fn min_width_forces_fit_up() {
        let mut t = T::new(NodeSpec::column());
        let a = t.node(0, NodeSpec::row().min_width(120.0).height(px(10.0)));
        t.node(a, NodeSpec::column().width(px(30.0)).height(px(10.0)));
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(a).w, 120.0);
        // Min propagates into the fit parent.
        assert_eq!(t.size(0).w, 120.0);
    }

    #[test]
    fn percent_respects_max() {
        let mut t = T::new(NodeSpec::column().width(px(1000.0)).height(px(1000.0)));
        let a = t.node(
            0,
            NodeSpec::row()
                .width(Sizing::Percent(0.9))
                .max_width(300.0)
                .height(px(10.0)),
        );
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(a).w, 300.0);
    }

    #[test]
    fn text_rewraps_when_capped_parent_shrinks() {
        // Same tree shape at two parent widths: the narrow one wraps taller.
        let build = |parent_w: f32| {
            let mut t = T::new(NodeSpec::column().width(px(parent_w)));
            let txt = t.text(0, 40); // 400px intrinsic
            t.run(1000.0, 1000.0);
            t.size(txt)
        };
        let wide = build(500.0);
        let narrow = build(100.0);
        assert_eq!(wide.h, 20.0);
        assert_eq!(narrow.h, 80.0); // 400 / 100 -> 4 lines
    }

    #[test]
    fn shrink_compresses_largest_fit_child_first() {
        let mut t = T::new(NodeSpec::row().width(px(100.0)).height(px(50.0)));
        let a = t.node(0, NodeSpec::column());
        t.node(a, NodeSpec::row().width(px(80.0)).height(px(10.0)));
        let b = t.node(0, NodeSpec::column());
        t.node(b, NodeSpec::row().width(px(40.0)).height(px(10.0)));
        t.run(1000.0, 1000.0);
        // 120 into 100: the 80 child pays the whole 20px deficit.
        assert_eq!(t.size(a).w, 60.0);
        assert_eq!(t.size(b).w, 40.0);
    }

    #[test]
    fn shrink_respects_min_and_spills_to_the_next() {
        let mut t = T::new(NodeSpec::row().width(px(100.0)).height(px(50.0)));
        let a = t.node(0, NodeSpec::column().min_width(70.0));
        t.node(a, NodeSpec::row().width(px(80.0)).height(px(10.0)));
        let b = t.node(0, NodeSpec::column());
        t.node(b, NodeSpec::row().width(px(40.0)).height(px(10.0)));
        t.run(1000.0, 1000.0);
        // a stops at its min; b pays the rest.
        assert_eq!(t.size(a).w, 70.0);
        assert_eq!(t.size(b).w, 30.0);
    }

    #[test]
    fn equal_children_shrink_equally() {
        let mut t = T::new(NodeSpec::row().width(px(100.0)).height(px(50.0)));
        let mut kids = Vec::new();
        for _ in 0..3 {
            let c = t.node(0, NodeSpec::column());
            t.node(c, NodeSpec::row().width(px(60.0)).height(px(10.0)));
            kids.push(c);
        }
        t.run(1000.0, 1000.0);
        for c in kids {
            assert!(
                (t.size(c).w - 100.0 / 3.0).abs() < 0.1,
                "got {}",
                t.size(c).w
            );
        }
    }

    #[test]
    fn shrunk_text_rewraps() {
        let mut t = T::new(NodeSpec::row().width(px(200.0)).height(px(500.0)));
        t.node(0, NodeSpec::column().width(px(80.0)).height(px(10.0)));
        let txt = t.text(0, 20); // 200px intrinsic
        t.run(1000.0, 1000.0);
        // 280 into 200: text pays the deficit, then wraps at 120 -> 2 lines.
        assert_eq!(t.size(txt).w, 120.0);
        assert_eq!(t.size(txt).h, 40.0);
    }

    #[test]
    fn text_never_shrinks_vertically() {
        let mut t = T::new(NodeSpec::column().width(px(200.0)).height(px(30.0)));
        let txt = t.text(0, 30); // wraps to 200 -> 2 lines = 40 > 30 parent
        t.run(1000.0, 1000.0);
        assert_eq!(
            t.size(txt).h,
            40.0,
            "text overflows rather than clipping lines"
        );
    }

    #[test]
    fn empty_scroll_containers_still_resolve_geometry_and_offset() {
        let viewport = Size::new(100.0, 80.0);
        for spec in [NodeSpec::row().scroll_x(), NodeSpec::column().scroll_y()] {
            let mut t = T::new(spec.fill());
            let mut scroll = ScrollStore::default();
            scroll.set(Key::ROOT, Vec2::new(200.0, 300.0));
            compute(&mut t.tree, &mut StubText, &mut scroll, viewport, 1.0);
            let geometry = scroll.geometry(Key::ROOT).unwrap();
            assert_eq!(geometry.rect, Rect::new(0.0, 0.0, 100.0, 80.0));
            assert_eq!(geometry.content, Size::default());
            assert_eq!(scroll.offset(Key::ROOT), Vec2::ZERO);
        }
    }

    #[test]
    fn scroll_axis_skips_shrink() {
        let mut t = T::new(
            NodeSpec::column()
                .width(px(100.0))
                .height(px(100.0))
                .scroll_y(),
        );
        for _ in 0..2 {
            let c = t.node(0, NodeSpec::column());
            t.node(c, NodeSpec::row().width(px(10.0)).height(px(80.0)));
        }
        t.run(1000.0, 1000.0);
        // 160 of content in a 100 box stays 160: it scrolls instead.
        for c in [1u32, 3u32] {
            assert_eq!(t.size(c).h, 80.0);
        }
    }

    /// An i3-style tab bar: every tab `grow` with a `min_width`, on a row
    /// that scrolls x. With room the tabs split the bar evenly; past it
    /// each sits at its min and the bar scrolls by the overflow — the
    /// clamp in `distribute_run` and the shrink pass a scroll axis skips
    /// are what make one declaration cover both regimes.
    #[test]
    fn grow_tabs_split_evenly_then_scroll_at_their_min() {
        let bar = || NodeSpec::row().width(px(600.0)).height(px(30.0)).scroll_x();
        let tab = || {
            NodeSpec::column()
                .grow_width()
                .min_width(80.0)
                .height(px(30.0))
        };
        // Three tabs: 200 each, nothing to scroll.
        let mut t = T::new(bar());
        let tabs: Vec<u32> = (0..3).map(|_| t.node(0, tab())).collect();
        t.run(1000.0, 1000.0);
        for (k, &c) in tabs.iter().enumerate() {
            assert_eq!(t.size(c).w, 200.0);
            assert_eq!(t.pos(c).x, 200.0 * k as f32);
        }
        assert_eq!(t.tree.scroll_max[0].x, 0.0);
        // Ten tabs: 800 of min in a 600 bar, every tab at 80, 200 to scroll.
        let mut t = T::new(bar());
        let tabs: Vec<u32> = (0..10).map(|_| t.node(0, tab())).collect();
        t.run(1000.0, 1000.0);
        for (k, &c) in tabs.iter().enumerate() {
            assert_eq!(t.size(c).w, 80.0);
            assert_eq!(t.pos(c).x, 80.0 * k as f32);
        }
        assert_eq!(t.tree.scroll_max[0].x, 200.0);
        // Same bar without scroll_x: the mins still hold (grow is not
        // shrinkable), so the row overflows and clips instead.
        let mut t = T::new(NodeSpec::row().width(px(600.0)).height(px(30.0)));
        let tabs: Vec<u32> = (0..10).map(|_| t.node(0, tab())).collect();
        t.run(1000.0, 1000.0);
        for &c in &tabs {
            assert_eq!(t.size(c).w, 80.0);
        }
        // The floor as the tab's own content: `Min::FIT` under `Grow`.
        // Ten tabs each around an 80 px label split a 600 bar as the
        // numeric min did — the label is the min — and the fit resolves
        // to a number the spec keeps.
        let mut t = T::new(bar());
        let tabs: Vec<u32> = (0..10)
            .map(|_| {
                let c = t.node(0, tab().min_width(Min::FIT));
                t.text(c, 8);
                c
            })
            .collect();
        t.run(1000.0, 1000.0);
        for (k, &c) in tabs.iter().enumerate() {
            assert_eq!(t.size(c).w, 80.0);
            assert_eq!(t.pos(c).x, 80.0 * k as f32);
            assert_eq!(t.tree.specs[c as usize].layout.min_w, Min::px(80.0));
        }
        assert_eq!(t.tree.scroll_max[0].x, 200.0);
        // And with room, the same tabs split it: 3 × 200, the floor idle.
        let mut t = T::new(bar());
        let tabs: Vec<u32> = (0..3)
            .map(|_| {
                let c = t.node(0, tab().min_width(Min::FIT));
                t.text(c, 8);
                c
            })
            .collect();
        t.run(1000.0, 1000.0);
        for &c in &tabs {
            assert_eq!(t.size(c).w, 200.0);
        }
    }

    /// `Min::FIT` on the cross axis and under a percent: a 50%-tall cell
    /// in a 20-tall row floors at its 16-tall child, and a fit floor with
    /// nothing inside is no floor.
    #[test]
    fn min_fit_floors_a_percent_height_at_its_content() {
        let mut t = T::new(NodeSpec::row().width(px(100.0)).height(px(20.0)));
        let a = t.node(
            0,
            NodeSpec::column()
                .width(px(10.0))
                .height(Sizing::Percent(0.5))
                .min_height(Min::FIT),
        );
        t.node(a, NodeSpec::column().width(px(10.0)).height(px(16.0)));
        let b = t.node(
            0,
            NodeSpec::column()
                .width(px(10.0))
                .height(Sizing::Percent(0.5))
                .min_height(Min::FIT),
        );
        t.run(1000.0, 1000.0);
        assert_eq!(t.size(a).h, 16.0);
        assert_eq!(t.size(b).h, 10.0);
    }

    #[test]
    fn padding_asymmetric() {
        let mut t = T::new(
            NodeSpec::column()
                .width(px(100.0))
                .height(px(100.0))
                .padding(Edges {
                    l: 1.0,
                    r: 2.0,
                    t: 3.0,
                    b: 4.0,
                }),
        );
        let a = t.node(0, NodeSpec::row().fill());
        t.run(1000.0, 1000.0);
        assert_eq!(t.pos(a), Vec2::new(1.0, 3.0));
        assert_eq!(t.size(a), Size::new(97.0, 93.0));
    }
}
