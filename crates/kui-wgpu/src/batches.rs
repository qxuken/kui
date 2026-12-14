//! Draw ranges within a single pass, scissor and group. Never sort paint.
use kui_core::{Quad, QuadKind};
use std::ops::Range;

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
}
