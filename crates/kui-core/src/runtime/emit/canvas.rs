//! Emit canvas commands in painter order. One clip per canvas,
//! one sheet lookup per run, no resource borrows across application calls.
use super::*;
use crate::canvas::{BufferDraw, Command, Drawing};
use crate::resources::ImageBacking;

// Small runs can share adjacent image draws. For large runs, avoid
// expanding each placement to a quad and then a full GPU instance.
const COMPACT_MIN: usize = 1024;

impl Painter<'_> {
    pub(super) fn paint_canvas(
        &mut self,
        layers: &[Drawing],
        rect: Rect,
        style: &crate::spec::VisualStyle,
        paint: &Paint,
    ) {
        if paint.opacity <= 0. {
            return;
        }
        let scale = paint.scale;
        let clip = self.clip_px(paint.clip_id).intersect(
            rect_px(rect, scale, style.pixel_snap),
            style.radius.map(|r| r * scale),
        );
        // Keep the original rounded clip for the actual draw.
        let bounds = clip.visible_in(self.display.viewport);
        if bounds.w <= 0. || bounds.h <= 0. {
            return;
        }
        let id = self.display.intern_clip(clip);
        let canvas = Rect::new(0., 0., rect.w, rect.h);
        let origin = Vec2::new(rect.x, rect.y);
        let mut session = self.session.state();
        // A drawing can be replayed in a different session. Bind the stock
        // area shader here, once per canvas, just as we resolve image handles.
        let area = layers.iter().any(|l| l.has_area).then(|| {
            session
                .resources
                .add_builtin_fragment(crate::fragment::Builtin::Area)
        });
        let mut last_sheet = None;
        let mut sheet = None;
        let mut resolved_slot = None;
        let make_quad = |mut dest: Rect| {
            dest.x += origin.x;
            dest.y += origin.y;
            let dest = dest.scaled(scale);
            let visible = dest.intersect(&bounds);
            if visible.w <= 0. || visible.h <= 0. {
                return None;
            }
            Some(Quad {
                rect: dest,
                color: Color::WHITE,
                border_color: Color::TRANSPARENT,
                radius: [0.; 4],
                border_w: 0.,
                blur: 0.,
                kind: QuadKind::Solid,
                clip: id,
                uv: [0; 4],
            })
        };
        // One path for scalar and bulk sprites, including texture promotion,
        // clipping, and the lazily resolved sheet cache.
        let mut sprite = |display: &mut DisplayList,
                          atlas: &mut GlyphAtlas,
                          image,
                          [x, y, w, h]: [u32; 4],
                          dest,
                          buffer: Option<&BufferDraw>| {
            let Some(mut quad) = make_quad(dest) else {
                return;
            };
            if last_sheet != Some(image) {
                last_sheet = Some(image);
                sheet = session.resources.image(image);
                resolved_slot = None;
            }
            let Some(entry) = sheet else {
                return;
            };
            // The recorder checked the additions. A sheet can be
            // replaced at another size between recording and paint.
            let fits = |[x, y, w, h]: [u32; 4]| x + w <= entry.width && y + h <= entry.height;
            if let Some(draw) = buffer {
                // A marker counts as painted for host hit testing and groups.
                // Skip empty runs before allocating GPU resources. In the
                // usual case the very first placement proves visibility.
                if draw.shader.is_identity()
                    && !draw.buffer.instances.iter().any(|item| {
                        let frame = draw.buffer.frames[item.frame as usize];
                        fits(frame.src) && make_quad(item.destination(frame)).is_some()
                    })
                {
                    return;
                }
            } else if !fits([x, y, w, h]) {
                return;
            }
            // Defer copying even a new sheet until something can show.
            // Cache a failed atlas placement too, for standalone textures.
            let slot = *resolved_slot.get_or_insert_with(|| {
                if entry.backing == ImageBacking::Atlas {
                    atlas.get_or_insert_image(image, entry.width, entry.height, &entry.rgba)
                } else {
                    None
                }
            });
            if let Some(draw) = buffer {
                let image = sheet_image(display, image, entry, slot);
                quad.kind = QuadKind::Sprites;
                quad.uv = [
                    display.sprite_draws.len() as u32,
                    origin.x.to_bits(),
                    origin.y.to_bits(),
                    1,
                ];
                display.sprite_draws.push(crate::display::SpriteDraw {
                    draw: draw.clone(),
                    image,
                });
                display.quads.push(quad);
                return;
            }
            quad.border_w = 1.; // nearest, as for the image leaf
            if let Some(slot) = slot {
                quad.kind = QuadKind::Image;
                quad.uv = [slot.x + x, slot.y + y, w, h];
            } else {
                quad.kind = QuadKind::Texture;
                quad.uv = texture_uv(display, image, entry, [x, y, w, h]);
            }
            display.quads.push(quad);
        };
        for layer in layers {
            for op in layer.commands.iter() {
                match *op {
                    Command::Area(ref points, baseline, color) => {
                        if !color.is_visible() {
                            continue;
                        }
                        let fragment = area.expect("area registered its stock fragment");
                        let snap_origin = (!clip.turned()).then_some(origin.x);
                        area_polygons(points, baseline, scale, snap_origin, |points, joins| {
                            let (local, mut params) = crate::fragment::polygon_geometry(points);
                            // Both closing vertices have the same y. The area
                            // shader uses the spare value for shared edges.
                            params[15] = joins as f32;
                            let Some(quad) = make_quad(local) else { return };
                            push_fragment(
                                self.display,
                                self.atlas,
                                &session.resources,
                                crate::fragment::Draw {
                                    id: fragment,
                                    image: None,
                                    params,
                                },
                                quad.rect,
                                crate::display::SQUARE,
                                id,
                                color,
                            );
                        });
                    }
                    Command::Segment(a, b, width, color) => {
                        if width > 0. && color.is_visible() {
                            let pad = crate::line::pad(width);
                            let area = Rect::new(
                                origin.x + a.x.min(b.x) - pad,
                                origin.y + a.y.min(b.y) - pad,
                                (a.x - b.x).abs() + 2. * pad,
                                (a.y - b.y).abs() + 2. * pad,
                            )
                            .scaled(scale);
                            let visible = area.intersect(&bounds);
                            if visible.w > 0. && visible.h > 0. {
                                push_segments(
                                    &mut self.display.quads,
                                    origin,
                                    &[a, b],
                                    width,
                                    color,
                                    id,
                                    scale,
                                );
                            }
                        }
                    }
                    #[cfg(feature = "devtools")]
                    Command::Columns {
                        count,
                        inset,
                        ref rects,
                    } => {
                        // Match an end-aligned grow row's f32 accumulation.
                        // Multiplying slot by width shifts antialiased edges.
                        let content = rect.w - 2. * inset;
                        let width = (content / count as f32).max(1.);
                        let total = (0..count).fold(0., |sum, _| sum + width);
                        let mut x = inset + (content - total).max(0.);
                        let mut slot = 0;
                        for r in rects {
                            while slot < r.slot {
                                x += width;
                                slot += 1;
                            }
                            if r.color.is_visible()
                                && let Some(mut quad) =
                                    make_quad(Rect::new(x, r.y, width, r.height))
                            {
                                quad.color = r.color;
                                self.display.quads.push(quad);
                            }
                        }
                    }
                    Command::Rect(dest, color, radius) => {
                        if !color.is_visible() {
                            continue;
                        }
                        let Some(mut quad) = make_quad(dest) else {
                            continue;
                        };
                        quad.color = color;
                        quad.radius = [(radius * scale).min(quad.rect.w.min(quad.rect.h) * 0.5); 4];
                        self.display.quads.push(quad);
                    }
                    Command::Sprite(image, src, dest) => {
                        sprite(self.display, self.atlas, image, src, dest, None)
                    }
                    Command::Buffer(image, ref draw) => {
                        sprite(self.display, self.atlas, image, [0; 4], canvas, Some(draw));
                    }
                    Command::Sprites(image, ref batch)
                        if self.compact_sprites && batch.instances.len() >= COMPACT_MIN =>
                    {
                        let draw = BufferDraw {
                            buffer: batch.clone(),
                            shader: Default::default(),
                            params: Default::default(),
                        };
                        sprite(self.display, self.atlas, image, [0; 4], canvas, Some(&draw));
                    }
                    Command::Sprites(image, ref batch) => {
                        for item in &batch.instances {
                            let frame = batch.frames[item.frame as usize];
                            let dest = item.destination(frame);
                            sprite(self.display, self.atlas, image, frame.src, dest, None);
                        }
                    }
                }
            }
        }
    }
}

/// A span on the baseline has no area. Its coincident edges would still
/// get a coverage ramp from the polygon shader, so split the fill there.
fn area_polygons(
    points: &[Vec2],
    baseline: f32,
    scale: f32,
    snap_origin: Option<f32>,
    mut emit: impl FnMut(&[Vec2], u8),
) {
    for run in points.chunk_by(|a, b| a.y != baseline || b.y != baseline) {
        if run.len() > 1 {
            area_run(run, baseline, scale, snap_origin, &mut emit);
        }
    }
}

/// A vertical edge affects the half-pixel coverage ramp on both sides.
/// Cut on the step (both strips then retain both heights) or outside
/// its ramp. Look only at the two adjacent strips so dense runs stay
/// linear. Recording reduced each equal-x group to at most two points.
fn area_cut(points: &[Vec2], scale: f32) -> usize {
    if points.len() <= 6 {
        return points.len() - 1;
    }
    let mut fallback = 5;
    for i in (1..=5).rev() {
        let x = points[i].x;
        if x == points[0].x || x == points[i + 1].x {
            continue;
        }
        // Keep positive width even when every candidate is in a ramp.
        fallback = i;
        if (x - points[i - 1].x).min(points[i + 1].x - x) * scale >= 0.5 {
            return i;
        }
        let neighbours = &points[..points.len().min(i + 6)];
        if !neighbours.windows(2).any(|pair| {
            let step = pair[0].x;
            step == pair[1].x && x != step && (step - x).abs() * scale < 0.5
        }) {
            return i;
        }
    }
    fallback
}

/// Each strip has six top samples and two baseline vertices. Snap cuts
/// where spacing permits. The shader gives each shared edge a single
/// owner even at dense samples or under a subsequent transform.
fn area_run(
    mut points: &[Vec2],
    baseline: f32,
    scale: f32,
    snap_origin: Option<f32>,
    emit: &mut impl FnMut(&[Vec2], u8),
) {
    let mut poly = [Vec2::ZERO; crate::fragment::POLYGON_MAX_POINTS];
    let mut start = points[0];
    let mut continues_left = false;
    while points.len() > 1 {
        let n = area_cut(points, scale);
        poly[0] = start;
        poly[1..=n].copy_from_slice(&points[1..=n]);
        // A vertical step must stay vertical on either side of the cut.
        // A later transform would move a snapped cut off the pixel grid.
        if let Some(origin) = snap_origin
            && let Some(next) = points.get(n + 1)
            && poly[n - 1].x < poly[n].x
            && poly[n].x < next.x
        {
            let x = ((poly[n].x + origin) * scale).round() / scale - origin;
            if x > poly[n - 1].x && x < next.x {
                poly[n].x = x;
            }
        }
        let end = poly[n];
        if end.x > start.x {
            poly[n + 1..6].fill(end);
            poly[6] = Vec2::new(end.x, baseline);
            poly[7] = Vec2::new(start.x, baseline);
            let continues_right = end.x < points[points.len() - 1].x;
            emit(
                &poly,
                u8::from(continues_left) | (u8::from(continues_right) << 1),
            );
            continues_left = true;
        }
        if n + 1 == points.len() {
            break;
        }
        let advance = n - usize::from(poly[n - 1].x == end.x);
        start = poly[advance];
        points = &points[advance..];
    }
}
