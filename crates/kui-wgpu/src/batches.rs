//! Draw ranges within a single pass, scissor and group. Never sort paint.
use kui_core::{DisplayList, Quad, QuadKind};
use std::ops::Range;

/// Only allocate a remap once a quad actually falls outside. Pass plans
/// keep display-list indices, while instance draws use the packed indices.
#[derive(Default)]
pub(super) struct Visibility {
    kept: Vec<u32>,
    filtered: bool,
}

impl Visibility {
    pub fn reset(&mut self) {
        self.kept.clear();
        self.filtered = false;
    }

    pub fn visit(&mut self, dl: &DisplayList, i: u32, q: &Quad) {
        let r = q.rect;
        // Projection uses the final list viewport, including output_for_surface.
        // Only a solid's untransformed vertex rectangle is used here. Other
        // kinds can bleed outside their boxes or represent pass boundaries.
        if q.kind == QuadKind::Solid
            && r.w >= 0.
            && r.h >= 0.
            && (r.x >= dl.viewport.w.max(1.)
                || r.y >= dl.viewport.h.max(1.)
                || r.x + r.w <= 0.
                || r.y + r.h <= 0.)
            && !dl.clip_of(q).turned()
        {
            if !self.filtered {
                self.kept.extend(0..i);
                self.filtered = true;
            }
        } else if self.filtered {
            self.kept.push(i);
        }
    }

    pub fn len(&self, dl: &DisplayList) -> usize {
        if self.filtered {
            self.kept.len()
        } else {
            dl.quads.len()
        }
    }

    pub fn range(&self, range: Range<u32>) -> Range<u32> {
        if !self.filtered {
            return range;
        }
        let at = |i| self.kept.partition_point(|&j| j < i) as u32;
        at(range.start)..at(range.end)
    }

    /// A mapped frame or queue staging buffer is write-only. Chunk it
    /// without assuming alignment or reading back uninitialized bytes.
    pub fn write(&self, dl: &DisplayList, dst: wgpu::WriteOnly<'_, [u8]>) {
        use kui_core::gpu::{INSTANCE_STRIDE, instance_of};
        let (instances, tail) = dst.into_chunks::<INSTANCE_STRIDE>();
        debug_assert!(tail.is_empty());
        instances.write_iter(
            self.quads(dl)
                .map(|q| bytemuck::cast(instance_of(q, &dl.clips, &dl.textures))),
        );
    }

    pub fn quads<'a>(&'a self, dl: &'a DisplayList) -> impl Iterator<Item = &'a Quad> {
        let whole = if self.filtered {
            &[][..]
        } else {
            &dl.quads[..]
        };
        whole
            .iter()
            .chain(self.kept.iter().map(|&i| &dl.quads[i as usize]))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Pipeline {
    Solid,
    Mask,
    General,
}

/// Each texture quad indexes its own crop, even when several share a binding.
pub(super) fn texture_end(
    quads: &[Quad],
    range: Range<u32>,
    binds: &[Option<usize>],
    index: usize,
) -> u32 {
    let mut end = range.start + 1;
    while end < range.end {
        let q = &quads[end as usize];
        if q.kind != QuadKind::Texture || binds.get(q.uv[0] as usize) != Some(&Some(index)) {
            break;
        }
        end += 1;
    }
    end
}

/// Metal benefits from specializing long runs. For rows of labels on
/// backgrounds the cost of changing pipelines twice per row dominates.
/// Combine adjacent short runs and leave an isolated run specialized.
pub(super) fn plain(quads: &[Quad], range: Range<u32>, mut draw: impl FnMut(Pipeline, Range<u32>)) {
    const LONG: u32 = 48;
    let class = |i: u32| match quads[i as usize].kind {
        QuadKind::Solid => Pipeline::Solid,
        QuadKind::GlyphMask => Pipeline::Mask,
        _ => Pipeline::General,
    };
    let mut start = range.start;
    let mut at = start;
    while at < range.end {
        let kind = class(at);
        let mut end = at + 1;
        while end < range.end && class(end) == kind {
            end += 1;
        }
        if kind != Pipeline::General && end - at >= LONG {
            if start < at {
                draw(Pipeline::General, start..at);
            }
            draw(kind, at..end);
            start = end;
        } else if end == range.end {
            draw(
                if start == at { kind } else { Pipeline::General },
                start..end,
            );
        }
        at = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kui_core::{Color, Rect};

    fn quad(kind: QuadKind) -> Quad {
        Quad {
            kind,
            rect: Rect::new(0., 0., 1., 1.),
            color: Color::WHITE,
            border_color: Color::TRANSPARENT,
            border_w: 0.,
            blur: 0.,
            radius: [0.; 4],
            clip: 0,
            uv: [0; 4],
        }
    }

    #[test]
    fn physical_culling_keeps_edges_turns_and_effects_and_remaps_ranges() {
        let mut dl = DisplayList {
            viewport: kui_core::Size::new(100., 100.),
            ..Default::default()
        };
        dl.clips.push(kui_core::Clip::NONE);
        let mut moved = kui_core::Clip::NONE;
        moved.transform.tx = 10.;
        dl.clips.push(moved);
        for x in [-1., -0.5, 99.5, 100., -8., -7.] {
            let mut q = quad(QuadKind::Solid);
            q.rect.x = x;
            dl.quads.push(q);
        }
        dl.quads[4].clip = 1;
        dl.quads[5].kind = QuadKind::Shadow;
        let mut v = Visibility::default();
        for (i, q) in dl.quads.iter().enumerate() {
            v.visit(&dl, i as u32, q);
        }
        assert_eq!(v.kept, [1, 2, 4, 5]);
        assert_eq!(v.range(0..1), 0..0);
        assert_eq!(v.range(1..4), 0..2);
        assert_eq!(v.range(4..6), 2..4);
        v.reset();
        assert_eq!(v.range(1..4), 1..4);
    }

    #[test]
    fn crops_share_an_image_until_a_boundary_or_missing_binding() {
        let mut q = [quad(QuadKind::Texture); 5];
        for (i, item) in q.iter_mut().enumerate() {
            item.uv[0] = i as u32;
        }
        let binds = [Some(4), Some(4), Some(4), Some(7), None];
        assert_eq!(texture_end(&q, 0..5, &binds, 4), 3);
        assert_eq!(texture_end(&q, 1..2, &binds, 4), 2);
        assert_eq!(texture_end(&q, 3..5, &binds, 7), 4);
        q[1].kind = QuadKind::Fragment;
        assert_eq!(texture_end(&q, 0..5, &binds, 4), 1);
    }

    #[test]
    fn long_general_runs_need_no_extra_pipeline_changes() {
        let mut q = vec![quad(QuadKind::GlyphSubpixel); 256];
        q[128].kind = QuadKind::Solid;
        let mut runs = Vec::new();
        plain(&q, 0..256, |k, r| runs.push((k, r)));
        assert_eq!(runs, [(Pipeline::General, 0..256)]);
    }

    #[test]
    fn text_rows_combine_between_long_specialized_spans() {
        use QuadKind::*;
        let mut q = vec![quad(Solid); 100];
        for _ in 0..60 {
            q.extend([quad(GlyphMask); 31]);
            q.push(quad(Solid));
        }
        q.extend([quad(GlyphMask); 100]);
        let mut runs = Vec::new();
        plain(&q, 1..2120, |k, r| runs.push((k, r)));
        assert_eq!(
            runs,
            [
                (Pipeline::Solid, 1..100),
                (Pipeline::General, 100..2020),
                (Pipeline::Mask, 2020..2120)
            ]
        );
    }
}
