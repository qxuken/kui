//! The frame's back half: layout, then emission into the display list.
//!
//! `finish_frame` runs the passes; the rest are the passes — one node's
//! quads, the departed subtrees replayed as ghosts, position easing, the
//! `layout` events, the default focus ring — and the quad helpers they
//! share. Everything here reads the tree `builder` built and writes
//! `display`; the input side of the same frame is `dispatch`.

mod canvas;

use crate::cosmic_text;

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FrameSource {
    Build,
    Replay,
}

const SCROLLBAR_W: f32 = 4.0;
/// Thumb width while hovered or dragged.
const SCROLLBAR_ACTIVE_W: f32 = 6.0;
/// Grabbable gutter width (wider than the drawn thumb).
const SCROLLBAR_HIT_W: f32 = 10.0;
const SCROLLBAR_INSET: f32 = 2.0;
const SCROLLBAR_MIN: f32 = 24.0;
/// An `auto` bar (`ScrollbarMode::Auto`): how long it stays after the
/// scroll state last changed, then how long it takes to fade. Seconds of
/// the driver's clock.
const SCROLLBAR_HOLD: f64 = 1.0;
const SCROLLBAR_FADE: f64 = 0.25;
/// The default focus ring:
/// drawn this far outside the focused node, this thick, when focus is
/// keyboard-visible and the node styles nothing itself — or just inside
/// its edge, where a clip would cut the outside one off and leaves the
/// node itself whole (`emit_focus_ring`).
///
/// The *colour* is `theme.focus_ring`: the geometry is
/// still not a prop and still not negotiable, but a ring that cannot be
/// seen is not a focus indicator, and the pale blue that reads on a dark
/// page is invisible on a light one.
const FOCUS_RING_GAP: f32 = 2.0;
const FOCUS_RING_W: f32 = 2.0;

/// The disjoint borrows one box's paint needs, split off the core field by
/// field — a macro rather than a method so the tree, the stroke list and a
/// ghost's points can stay borrowed beside them.
macro_rules! painter {
    ($core:expr) => {
        Painter {
            display: &mut $core.display,
            text: &mut $core.text,
            edit: &mut $core.edit,
            cells: &mut $core.cells,
            atlas: &mut $core.atlas,
            session: &$core.session,
            path_tex: &mut $core.path_textures,
            compact_sprites: $core.compact_sprites,
            frame_no: $core.frame_no,
        }
    };
}

/// Overwrite the previous frame in paint order. Only the prefix up to
/// `written` belongs to this frame (including for scrollbar and blocker
/// ordering). A slot can now describe an entirely different node. Its
/// old messages supply storage only, never the owner or message contents.
struct HitWriter {
    regions: Vec<HitRegion>,
    written: usize,
}

impl HitWriter {
    fn previous(&mut self) -> Option<&mut HitRegion> {
        self.regions.get_mut(self.written)
    }

    fn turn(&mut self, turn: Option<crate::input::HitTurn>) -> Option<Box<crate::input::HitTurn>> {
        let turn = turn?;
        if let Some(mut slot) = self.previous().and_then(|h| h.turn.take()) {
            *slot = turn;
            Some(slot)
        } else {
            Some(Box::new(turn))
        }
    }

    fn clone_message(
        &mut self,
        message: &Value,
        take: impl FnOnce(&mut HitRegion) -> Option<Value>,
    ) -> Value {
        if message.owns_buffers()
            && let Some(mut old) = self.previous().and_then(take)
        {
            old.clone_from(message);
            old
        } else {
            message.clone()
        }
    }

    fn push(&mut self, region: HitRegion) {
        if let Some(slot) = self.previous() {
            *slot = region;
        } else {
            self.regions.push(region);
        }
        self.written += 1;
    }

    fn finish(mut self) -> Vec<HitRegion> {
        self.regions.truncate(self.written);
        self.regions
    }
}

impl Core {
    // Only emitted regions need an inherited drop zone. Even a whole
    // window declaring one costs nothing on its non-interactive leaves.
    fn hit_drop(&self, i: usize, hits: &mut HitWriter) -> Option<crate::input::DropOwner> {
        if !self.tree.any_drop {
            return None;
        }
        let j = self.enclosing_drop(i)?;
        let tag = self.tree.specs[j].events().on_drop()?;
        Some(crate::input::DropOwner {
            key: self.tree.keys[j],
            origin: self.tree.origins[j],
            tag: hits.clone_message(tag, |h| h.drop.take().map(|d| d.tag)),
        })
    }

    /// The scrollbar thumb's colour at rest and while hovered or dragged:
    /// the node's own where it declared one, else the theme's. A wash over
    /// whatever it sits on rather than a fill, which is why the theme's
    /// are two translucent colours and not one with an alpha applied.
    fn thumb_color(&self, bar: &crate::spec::Scrollbar, active: bool) -> Color {
        let t = self.theme;
        if active {
            bar.active_color.unwrap_or(t.scrollbar_active)
        } else {
            bar.color.unwrap_or(t.scrollbar)
        }
    }

    /// Node `i`'s hit region, for a node that tracks the pointer. Out of
    /// line: a box that takes no input — most of a frame — does not carry
    /// the context-menu walk, the slider's track or the shape in
    /// `emit_node`'s saved registers and stack frame.
    #[inline(never)]
    fn push_hit(
        &mut self,
        i: usize,
        rect: Rect,
        clip: Rect,
        turn: Option<crate::input::HitTurn>,
        hits: &mut HitWriter,
    ) {
        let spec = &self.tree.specs[i];
        let parent = self.tree.parent[i];
        let parent_rect = if parent == NIL {
            Rect::new(0.0, 0.0, self.viewport.w, self.viewport.h)
        } else {
            let p = parent as usize;
            Rect::from_pos_size(self.tree.pos[p], self.tree.size[p])
        };
        // A disabled node keeps hover (a tooltip can say why) and loses
        // every interaction: it emits nothing and takes no focus.
        let live = !spec.disabled;
        // The menu this region opens is its own or an ancestor's; the
        // walk is skipped on a frame where no node offers one (T1).
        let context_menu = if self.tree.any_context_menu {
            self.enclosing_menu(i).map(|j| crate::input::MenuOwner {
                key: self.tree.keys[j],
                origin: self.tree.origins[j],
                tag: hits.clone_message(
                    self.tree.specs[j]
                        .events()
                        .on_context_menu()
                        .expect("enclosing_menu returns a node that offers one"),
                    |h| h.context_menu.take().map(|m| m.tag),
                ),
            })
        } else {
            None
        };
        // A slider that asked for its changes reads the pointer along
        // its content box (ADR 0034, decision 4); a disabled one, or a
        // range that is not one, reads nothing.
        let slider = match spec.events().on_change() {
            Some(tag) if live && spec.access().role == Some(crate::access::Role::Slider) => {
                crate::slider::SliderRange::of(spec.access()).map(|range| {
                    let mut old = hits.previous().and_then(|h| h.slider.take());
                    let mut message = old
                        .as_mut()
                        .map(|t| std::mem::take(&mut t.tag))
                        .unwrap_or_default();
                    message.clone_from(tag);
                    let track = crate::slider::SliderTrack::new(
                        rect,
                        spec.layout.padding,
                        spec.layout.dir == crate::spec::Dir::Column,
                        range,
                        message,
                    );
                    if let Some(mut slot) = old {
                        *slot = track;
                        slot
                    } else {
                        Box::new(track)
                    }
                })
            }
            _ => None,
        };
        // The shape past the rect (ADR 0026): a stroke's pieces, a
        // fill's outline, a rounded box's corners; a plain box none.
        let shape = match self.tree.content[i] {
            NodeContent::Line(id) => {
                let (run, points) = self.lines.run(id);
                self.hit_shapes.segments(points, run.width)
            }
            NodeContent::Polygon(id) => {
                let draw = self.fragments.get(id);
                let mut pts = [Vec2::ZERO; crate::fragment::POLYGON_MAX_POINTS];
                for (k, p) in pts.iter_mut().enumerate() {
                    *p = Vec2::new(draw.params[k * 2] * rect.w, draw.params[k * 2 + 1] * rect.h);
                }
                self.hit_shapes.polygon(&pts)
            }
            NodeContent::Path(id) => {
                let (run, ops) = self.paths.run(id);
                let mut outline = Vec::new();
                // Hit by its fill when it may paint one: a `bg`, or one a
                // hover, a press or the focus brings (the shape is
                // decided before the pointer is, so by what is declared).
                // With a stroke too, by the stroke's own pieces as well,
                // or the outer half of a thick one is painted and not
                // hit (RG112).
                let s = &spec.style;
                let fill = run.stroke_w <= 0.0
                    || s.bg.is_visible()
                    || spec.interact.as_deref().is_some_and(|i| {
                        [i.hover_bg, i.pressed_bg, i.focus_bg]
                            .iter()
                            .any(|c| c.is_some_and(|c| c.is_visible()))
                    });
                if fill && run.stroke_w <= 0.0 {
                    crate::path::flatten(ops, &mut outline);
                } else {
                    crate::path::flatten_stroke(ops, &mut outline);
                }
                // A turned path is hit where it is drawn: the outline
                // turned about the box's centre, which is its pivot (ADR
                // 0041). The contour breaks are not points and stay.
                if let Some(angle) = run.angle.filter(|a| *a != 0.0) {
                    let c = Vec2::new(rect.w * 0.5, rect.h * 0.5);
                    for p in outline.iter_mut().filter(|p| !p.x.is_nan()) {
                        *p = crate::path::turned(*p, c, angle);
                    }
                }
                if fill {
                    self.hit_shapes.path(&outline, run.rule, run.stroke_w)
                } else {
                    // A stroke with no fill is hit as a line is, by the
                    // pieces it paints: a contour its `Z` closed runs
                    // back to its start, an open one does not, and the
                    // breaks are kept so no piece runs from one contour
                    // to the next.
                    self.hit_shapes.segments(&outline, run.stroke_w)
                }
            }
            _ if spec.style.radius != crate::display::SQUARE => {
                crate::input::HitShape::Rounded(spec.style.radius)
            }
            _ => crate::input::HitShape::Rect,
        };
        let focusable = crate::access::focusable(&self.tree, i);
        // A live node that takes no press hands it to the nearest ancestor
        // that does (backlog C91). A disabled one keeps it, and does
        // nothing with it, as a disabled control always has.
        let press_to = (live && slider.is_none() && !focusable && !self.takes_press(i))
            .then(|| self.enclosing_press(i))
            .flatten()
            .map(|j| self.tree.keys[j]);
        let events = spec.events();
        let payload = events
            .on_click()
            .filter(|_| live)
            .map(|v| hits.clone_message(v, |h| h.payload.take()));
        let drag = events
            .on_drag()
            .filter(|_| live)
            .map(|v| hits.clone_message(v, |h| h.drag.take()));
        let key_sink = events
            .on_key()
            .filter(|_| live)
            .map(|v| hits.clone_message(v, |h| h.key_sink.take()));
        let hover = events
            .on_hover()
            .map(|v| hits.clone_message(v, |h| h.hover.take()));
        let drop = self.hit_drop(i, hits);
        let turn = hits.turn(turn);
        hits.push(HitRegion {
            press_to,
            key: self.tree.keys[i],
            origin: self.tree.origins[i],
            rect,
            clip,
            turn,
            shape,
            payload,
            drag,
            parent_rect,
            key_sink,
            key_up: spec.events().key_up,
            context_menu,
            drop,
            focusable,
            edit_origin: None,
            select_scope: self.scope_of(i).filter(|_| live),
            window: spec.window,
            hover,
            group: spec.interact().hover_group,
            click_sound: spec.interact().click_sound.filter(|_| live),
            hover_sound: spec.interact().hover_sound,
            cursor: spec.cursor,
            slider,
        });
    }

    /// An editor's own hit region, whose origin is where its glyphs sit
    /// (shifted by what a field is scrolled). Out of line for the reason
    /// `push_hit` is.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn push_edit_hit(
        &mut self,
        i: usize,
        key: Key,
        rect: Rect,
        clip: Rect,
        turn: Option<crate::input::HitTurn>,
        scale: f32,
        hits: &mut HitWriter,
    ) {
        let spec = &self.tree.specs[i];
        let pad = spec.layout.padding;
        let content_origin = Vec2::new(rect.x + pad.l, rect.y + pad.t);
        let inner_w = (rect.w - pad.x()).max(0.0);
        // A single-line field scrolls its own text (F41). Resolved
        // here, where the box is known, and read back by the hit
        // region and the access runs so all three agree on where the
        // glyphs are; the painter reads the same stored offset.
        let offset = {
            let sess = &mut *self.session.state();
            self.edit.line_offset(key, inner_w * scale, &mut sess.fonts)
        };
        let drop = self.hit_drop(i, hits);
        let turn = hits.turn(turn);
        hits.push(HitRegion {
            key,
            origin: self.tree.origins[i],
            rect,
            clip,
            turn,
            // A field's corners round its hit too (ADR 0026).
            shape: if spec.style.radius != crate::display::SQUARE {
                crate::input::HitShape::Rounded(spec.style.radius)
            } else {
                crate::input::HitShape::Rect
            },
            payload: None,
            drag: None,
            parent_rect: rect,
            // Shifted by what the field is scrolled: a click lands on
            // the character under the pointer.
            edit_origin: Some(Vec2::new(
                content_origin.x - offset / scale,
                content_origin.y,
            )),
            // An editor is its own selection scope: a press in it
            // places a caret and drags a selection through the
            // editor's own path, not the scope's.
            select_scope: None,
            key_sink: None,
            key_up: false,
            context_menu: None,
            // A field inside a zone is the zone's: files dropped on
            // it land there.
            drop,
            focusable: !spec.disabled,
            window: None,
            hover: None,
            group: None,
            click_sound: None,
            hover_sound: None,
            // The editor's own node carries any override.
            cursor: spec.cursor,
            slider: None,
            press_to: None,
        });
    }

    /// Node `i`'s blocker (backlog F233), painted after `above` hit
    /// regions. Out of line for the reason `push_hit` is.
    #[inline(never)]
    fn push_blocker(
        &mut self,
        i: usize,
        rect: Rect,
        clip: Rect,
        turn: Option<crate::input::HitTurn>,
        above: usize,
    ) {
        self.blockers.push(crate::input::Blocker {
            key: self.tree.keys[i],
            above: above as u32,
            rect,
            clip,
            turn: turn.map(Box::new),
            radius: self.tree.specs[i].style.radius,
        });
    }

    /// Whether node `i` paints by one of the cold rows: a gradient or a
    /// backdrop blur, a frosted panel with no background of its own.
    #[cold]
    #[inline(never)]
    fn paints_cold(&self, i: usize) -> bool {
        let interact = self.tree.specs[i].interact();
        interact.gradient.is_some() || interact.backdrop_blur > 0.0
    }

    /// The index in `regions` of the nearest scroll region around node
    /// `i` in the tree, [`NIL`] for none. Ancestors are emitted before
    /// their descendants — a float's layer comes after the one its
    /// declaring node is in — so the one around is already in the list.
    /// Off `emit_node`'s straight path: only a scroller pays for it.
    #[inline(never)]
    fn enclosing_scroll_region(&self, i: usize, regions: &[ScrollRegion]) -> u32 {
        let mut a = self.tree.parent[i];
        while a != NIL {
            if let Some(r) = regions.iter().rposition(|r| r.node == a) {
                return r as u32;
            }
            a = self.tree.parent[a as usize];
        }
        NIL
    }

    /// Emits one node's quads and registers its hit/scroll regions.
    fn emit_node(
        &mut self,
        i: usize,
        rect: Rect,
        paint: Paint,
        hits: &mut HitWriter,
        scroll_regions: &mut Vec<ScrollRegion>,
    ) {
        let Paint {
            clip_rect, scale, ..
        } = paint;
        self.audit_span(i as u32);
        // The turn the node is drawn through, for its regions (ADR 0043):
        // looked up by node, and only on a frame that turns something.
        let turn = if self.tree.any_transform {
            self.clips.get(i).and_then(crate::input::HitTurn::of)
        } else {
            None
        };
        // Behind a modal a node still draws, and stops taking input.
        let interactive = self.interactive(i);
        let spec = &self.tree.specs[i];
        let style = spec.style;
        // A stroke emits no hit region: it takes no input (ADR 0010,
        // decision 7).
        let tracked = spec.hover_tracked() && interactive;
        if tracked {
            self.push_hit(i, rect, clip_rect, turn, hits);
        }
        let spec = &self.tree.specs[i];
        // An `on_scroll` node takes the wheel the way a container does —
        // one list, one paint-order rule (ADR 0029, decision 4).
        let handler = self.tree.any_scroll_handler && spec.events().on_scroll().is_some();
        if spec.layout.scroll_x || spec.layout.scroll_y || handler {
            // A container behind a modal keeps its scrollbar drawn and
            // refuses the wheel and the thumb.
            let (takes_x, takes_y) = if handler {
                let axes = spec.events().scroll_axes;
                (axes.takes(true), axes.takes(false))
            } else {
                (spec.layout.scroll_x, spec.layout.scroll_y)
            };
            scroll_regions.push(ScrollRegion {
                key: self.tree.keys[i],
                node: i as u32,
                rect,
                clip: clip_rect,
                turn,
                inert: !interactive,
                handler,
                takes_x,
                takes_y,
                scrolls_x: spec.layout.scroll_x,
                scrolls_y: spec.layout.scroll_y,
                contain: spec.interact().overscroll == crate::spec::Overscroll::Contain,
                mods: if handler {
                    spec.events().scroll_mods.bits()
                } else {
                    0
                },
                parent: self.enclosing_scroll_region(i, scroll_regions),
            });
        }
        if let NodeContent::Edit(key) = self.tree.content[i]
            && interactive
        {
            self.push_edit_hit(i, key, rect, clip_rect, turn, scale, hits);
        }
        // The content, resolved to what the painter needs — a text node's
        // selection and its place, an editor's focus — then painted by the
        // one step a ghost also paints through.
        let leaf = match self.tree.content[i] {
            NodeContent::Text(tid) => {
                // The keys above it, nearest first, so a query by the
                // `line` row (or a wrapper) finds the runs inside it.
                let ancestry = self.text_ancestors(i);
                self.text.place(
                    self.tree.keys[i],
                    i,
                    &ancestry,
                    tid,
                    self.tree.pos[i],
                    self.scope_of(i),
                    true,
                );
                Leaf::Text {
                    tid,
                    sel: self.sel_range(i, tid),
                }
            }
            NodeContent::Cells(cid) => Leaf::Cells {
                cid,
                at: self.cells_origin(i),
                // The window's selection, when it is in this very grid.
                sel: self
                    .cell_selection
                    .as_ref()
                    .filter(|s| s.node == self.tree.keys[i] && !s.is_empty()),
                tint: self.theme.selection,
            },
            NodeContent::Edit(key) => Leaf::Edit {
                key,
                focused: self.edit.focused() == Some(key),
                // Its selection is shown while it has the keyboard, and
                // while a menu opened over it is up — the menu's rows
                // took focus, and the user is choosing Copy for what they
                // can still see (backlog F147).
                selected: self.edit.focused() == Some(key)
                    || ((self.menu.is_some() || self.menu_bar_open.is_some())
                        && self.menu_editor.is_some_and(|target| target.key == key)),
                faint: self.theme.faint,
                danger: self.theme.danger,
                pad: self.tree.specs[i].layout.padding,
            },
            NodeContent::Canvas(index) => Leaf::Canvas(&self.tree.canvases[index as usize]),
            NodeContent::Image(id, opts) => Leaf::Image(id, opts),
            NodeContent::Fragment(id) => Leaf::Fragment(self.fragments.get(id)),
            NodeContent::Polygon(id) => Leaf::Polygon(self.fragments.get(id)),
            NodeContent::Line(id) => {
                let (run, points) = self.lines.run(id);
                Leaf::Line {
                    points,
                    width: run.width,
                    dash: run.dash,
                }
            }
            NodeContent::Path(id) => {
                let (run, ops) = self.paths.run(id);
                Leaf::Path {
                    ops,
                    rule: run.rule,
                    stroke_w: run.stroke_w,
                    dash: run.dash,
                    hash: run.hash,
                    angle: run.angle,
                    animating: run.animating,
                }
            }
            NodeContent::Container => Leaf::Container,
        };
        // A backdrop blur before anything the node paints — its shadow,
        // its background — so all of it lies over the blurred picture
        // (backlog F129). Cold, and looked for only on a frame that has one.
        if self.tree.any_backdrop_blur {
            let r = self.tree.specs[i].interact().backdrop_blur;
            if r > 0.0 {
                backdrop_quad(&mut self.display.quads, rect, &style, &paint, r);
            }
        }
        let first_quad = self.display.quads.len();
        // The retained-paint bookkeeping (F284) is kept out of line, and
        // off the plain path entirely: `emit_node` is the frame's hottest
        // function, and C41 found register spills in it costing +10% from
        // changes that touched nothing it reads. A plain frame reads one
        // byte (`paint_cache_on`, set once at `emit_frame`) and takes the
        // branch it always took. `paint_reuse` takes the fields it needs
        // the way `painter!` splits them, not `&mut self`, so `leaf`'s
        // borrows of the stroke and path stores can stay live beside it.
        let slot = if self.paint_cache_on {
            self.layout_reuse.paint_slot(i)
        } else {
            None
        };
        let cached = slot.is_some_and(|slot| {
            let tid = match &leaf {
                Leaf::Text { tid, sel: None } => Some(*tid),
                _ => None,
            };
            paint_reuse(
                &mut self.layout_reuse.paint,
                &mut self.text,
                self.atlas.stamp,
                &mut self.display,
                self.tree.keys[i],
                slot,
                rect,
                style,
                paint,
                tid,
            )
        });
        if !cached {
            painter!(self).paint_box(rect, &style, &paint, leaf);
            if let Some(slot) = slot {
                self.layout_reuse
                    .paint
                    .save(slot, &self.display.quads[first_quad..]);
            }
        }
        if self.record_blockers
            && !tracked
            && !(interactive && matches!(self.tree.content[i], NodeContent::Edit(_)))
        {
            use crate::spec::HostHit;
            // What blocks a host's world without being a hit region
            // (backlog F233): a box that paints, or one that says so. An
            // editor already has its region. A canvas blocks only if it
            // actually emitted something, including any painted box.
            let blocks = match self.tree.specs[i].interact().host_hit {
                HostHit::Block => true,
                HostHit::Pass => false,
                HostHit::Auto => {
                    paint.opacity > 0.0
                        && (style.bg.is_visible()
                            || (style.border_w > 0.0 && style.border_color.is_visible())
                            || matches!(
                                self.tree.content[i],
                                NodeContent::Image(..) | NodeContent::Cells(_)
                            )
                            || (matches!(self.tree.content[i], NodeContent::Canvas(_))
                                && self.display.quads.len() > first_quad)
                            || ((self.tree.any_gradient || self.tree.any_backdrop_blur)
                                && self.paints_cold(i)))
                }
            };
            if blocks {
                self.push_blocker(i, rect, clip_rect, turn, hits.written);
            }
        }
        // A gradient over the background the box just painted. Out of
        // `emit_node` as the rules below are, and for the same reason.
        if self.tree.any_gradient
            && let Some(g) = &self.tree.specs[i].interact().gradient
            // A stroke and a fill paint no box for it to lie over.
            && !matches!(
                self.tree.content[i],
                NodeContent::Line(_) | NodeContent::Polygon(_) | NodeContent::Path(_)
            )
        {
            painter!(self).paint_gradient(g, rect, &style, &paint, first_quad);
        }
        // A table's grid rules, with its box and under its cells. Out of
        // `emit_node`: a rare path kept off its codegen (C48).
        if self.tree.any_table
            && let Some(c) = self.tree.specs[i].interact().rules
            && self.tree.specs[i].layout.is_table()
        {
            self.emit_rules(i, rect, c, &paint);
        }
    }

    /// The `rules` of table `i`, laid out by [`rule_lines`]
    /// from its in-flow children as layout reads them — a row is what
    /// `layout::is_table_row` says is one, so the grid is drawn over the
    /// rows its columns were laid across and not through a heading or a
    /// section beside them.
    #[cold]
    #[inline(never)]
    fn emit_rules(&mut self, i: usize, rect: Rect, color: Color, paint: &Paint) {
        let tree = &self.tree;
        let at = |j: u32| Rect::from_pos_size(tree.pos[j as usize], tree.size[j as usize]);
        let in_flow = |j: &u32| tree.specs[*j as usize].layout.float.is_none();
        let rules = &mut self.rule_scratch;
        rules.clear();
        for c in tree.children(i as u32).filter(in_flow) {
            let row = crate::layout::is_table_row(tree, c);
            rules.child(at(c), row);
            if row {
                rules.cells.extend(tree.children(c).filter(in_flow).map(at));
            }
        }
        let spec = &tree.specs[i];
        let lines = rule_lines(rect, spec.layout.padding, spec.interact().rule_w, rules);
        // The clip the table's children get: its own box when it clips or
        // scrolls, since the rows' places carry its scroll offset and the
        // rules drawn from them go wherever the rows do.
        let clip_id = if spec.layout.clips() {
            let radius = if tree.any_rounded_clip {
                spec.style.radius
            } else {
                crate::display::SQUARE
            };
            // The logical clip the table was emitted under, by node: the
            // painter carries only its rect (see `Paint`).
            let inherited = self.clips.get(i).copied().unwrap_or(Clip::NONE);
            let clip = inherited.intersect(rect, radius);
            self.display.intern_clip(clip.scaled(paint.scale))
        } else {
            paint.clip_id
        };
        push_rules(&mut self.display, lines, color, paint, clip_id);
    }

    /// [`Core::emit_rules`] for a departing table's ghost, node `i` of
    /// `g` drawn at `rect`, its children `offset` from where they were:
    /// the same rules from the children the ghost copied, under the same
    /// clip its children get, faded with it by `paint`.
    #[cold]
    #[inline(never)]
    fn emit_ghost_rules(
        &mut self,
        g: &Ghost,
        i: usize,
        rect: Rect,
        offset: Vec2,
        color: Color,
        paint: &Paint,
    ) {
        let at = |node: &crate::depart::GhostNode| {
            Rect::new(
                node.rect.x + offset.x,
                node.rect.y + offset.y,
                node.rect.w,
                node.rect.h,
            )
        };
        // The nodes are in preorder, so a grandchild's parent is the most
        // recent child. A departing `cells` grid, or a fragment whose draw
        // was gone, is a `Container` here — a `row` one straight under a
        // table would read as a row of no cells, where layout read it as
        // no row.
        let rules = &mut self.rule_scratch;
        rules.clear();
        let mut last = NIL;
        for (j, node) in g.nodes.iter().enumerate().skip(i + 1) {
            // Past the table's subtree: a node whose parent precedes it.
            if node.parent == NIL || (node.parent as usize) < i {
                break;
            }
            if node.spec.layout.float.is_some() {
                continue;
            }
            if node.parent as usize == i {
                let row = crate::layout::row_shaped(
                    &node.spec.layout,
                    matches!(node.content, GhostContent::Container),
                );
                rules.child(at(node), row);
                last = if row { j as u32 } else { NIL };
            } else if node.parent == last {
                rules.cells.push(at(node));
            }
        }
        let spec = &g.nodes[i].spec;
        let lines = rule_lines(rect, spec.layout.padding, spec.interact().rule_w, rules);
        let clip_id = if spec.layout.clips() {
            let inherited = self.ghost_clip.get(i).copied().unwrap_or(Clip::NONE);
            let clip = inherited.intersect(rect, spec.style.radius);
            self.display.intern_clip(clip.scaled(paint.scale))
        } else {
            paint.clip_id
        };
        push_rules(&mut self.display, lines, color, paint, clip_id);
    }

    /// Runs layout and emission into `output()`, and installs this frame's
    /// hit and scroll regions for input handling. The last step of
    /// `Ui::finish`, which runs the extension fills, the devtools panel
    /// and the open menu first — and crate-private for that reason:
    /// a host that called this directly got a frame where
    /// `open_menu` drew nothing and `KUI_DEVTOOLS` did nothing, with no
    /// warning. A driver with a bare `Core` finishes through
    /// `Ui::wrap(core).finish()`.
    pub(crate) fn finish_frame(&mut self) {
        self.finish_output(FrameSource::Build);
    }

    pub(super) fn finish_output(&mut self, source: FrameSource) {
        use kui_trace::{Origin, analysis};
        let span = self.span_begin_as(analysis::LAYOUT, Origin::Kui);
        self.layout_frame(source);
        self.commit_timer_changes();
        self.span_end(span);
        // A bounded retry needs only the layout decisions. Publish one
        // hit list and one set of focus, hover and capture changes.
        if self.provisional() {
            self.session
                .state()
                .audio
                .discard_declarations(self.env.window.id);
        } else {
            let span = self.span_begin_as(analysis::EMIT, Origin::Kui);
            self.emit_frame(source);
            self.span_end(span);
        }
        if self.edit.spelling.pending() {
            self.request_frame_at(self.now() + 0.04);
        }
        // A cycle whose node the frame culled owes no frame (backlog C137).
        self.settle_cycles();
        // Text in boxes says why, once (the diag dedups by code and key).
        if self.no_system_fonts {
            self.diag.raise(crate::diag::no_system_fonts());
        }
        crate::spec::storage::finish();
        self.building = false;
        // This frame's departures are ghosts now: the rooms the next build
        // keeps for them, and for whatever may depart next (backlog C110).
        self.settle_rooms();
        self.replay_finish_frame();
        if !self.provisional() {
            self.finish_timers();
            self.deliveries
                .reconcile(self.env.window.id, &self.placements);
        }
        if !self.provisional() {
            self.settle_requests();
            self.submenu_frame_end();
        }
        // An exit named for a removal is for this frame's departures,
        // which `emit_frame` has collected (backlog F136).
        if !self.exits_named.is_empty() {
            self.exits_named.clear();
        }
        // A focus the view moved, or a focused node the frame declared
        // `on_focus` on or dropped (backlog DX18).
        let mut out = std::mem::take(&mut self.pending);
        if !self.provisional() {
            self.report_focus("program", &mut out);
        }
        self.pending = out;
        self.snapshot_nodes();
        self.devtools_after_frame();
        self.trace_finish_frame();
        self.perf_frame_end();
        self.reframe_finish();
        // Between frames the host is who talks to the core: a driver that
        // tagged the last nodes with an extension's origin by hand (rather
        // than through `fill`, which restores it) must not leave its
        // `set_tokens` landing in that extension's table (ADR 0027).
        self.origin = crate::tree::OriginId::HOST;
    }

    /// A keyframe cycle owes the next frame only while the frame drew
    /// its node (backlog C137): the cycle is sampled as its node is built,
    /// wherever it lands, so a spinner scrolled out of its scroller or
    /// clipped away kept the window drawing at the display's rate. Read
    /// against what emission culled: a node counts as drawn when it, or
    /// anything under it — a child overflowing a culled box still shows
    /// the box's opacity — meets its clip and the window. A cycle that
    /// moves its node (`dx`, `dy`, a turn or a scale) is measured over the
    /// reach of its stops, and one that cycles a width or a height always
    /// counts: it moves what is laid out beside it, which may be on
    /// screen. A culled cycle is sampled again, at the clock, on the frame
    /// that brings it back.
    fn settle_cycles(&mut self) {
        if !self.anim.owes().1 {
            return;
        }
        let window = Rect::new(0.0, 0.0, self.viewport.w, self.viewport.h);
        let mut anim = std::mem::take(&mut self.anim);
        // Normally the first visible cycle ends the search. After a few
        // misses, index the final tree once (including replayed nodes).
        // Keep the first occurrence, just like Tree::index_of.
        let mut lookups = 0;
        let mut index = None;
        // When a whole subtree missed, its stationary children cannot
        // be visible either. Moving and layout cycles still check their
        // own reach. The range is only a hint, independent of visit order.
        let mut hidden = 0..0;
        anim.settle_cycles(|key| {
            lookups += 1;
            let pos = if lookups <= 8 {
                self.tree.index_of(key)
            } else {
                index
                    .get_or_insert_with(|| self.tree.key_index())
                    .get(&key)
                    .copied()
            };
            pos.is_some_and(|i| self.cycle_drawn(i, window, &mut hidden))
        });
        self.anim = anim;
    }

    /// Whether the cycling node at `i` is drawn, for [`Self::settle_cycles`].
    fn cycle_drawn(&self, i: usize, window: Rect, hidden: &mut std::ops::Range<usize>) -> bool {
        let frames = &self.tree.specs[i].anim().keyframes;
        if frames
            .iter()
            .any(|k| k.slots.width.is_some() || k.slots.height.is_some())
        {
            return true;
        }
        // How far the stops can carry the node from where it is drawn now.
        let size = self.tree.size[i];
        let reach = frames.iter().fold(0.0f32, |r, k| {
            let mut r = r
                .max(k.dx.unwrap_or(0.0).abs())
                .max(k.dy.unwrap_or(0.0).abs());
            if k.slots.turns() {
                let stretch = k
                    .slots
                    .scale_x
                    .unwrap_or(1.0)
                    .abs()
                    .max(k.slots.scale_y.unwrap_or(1.0).abs());
                let grow = (k.slots.scale.unwrap_or(1.0).abs() * stretch.max(1.0)).max(1.0);
                r = r.max(size.w.max(size.h) * grow);
            }
            r
        }) * 2.0;
        // A zero-size transform origin can still move overflowing children.
        // Its own dimensions provide no bound on their reach.
        if reach == 0. && self.tree.first_child[i] != NIL && frames.iter().any(|k| k.slots.turns())
        {
            return true;
        }
        if reach == 0. && hidden.contains(&i) {
            return false;
        }
        let end = self.tree.subtree_end(i);
        let drawn = (i..end).any(|j| {
            let rect = Rect::from_pos_size(self.tree.pos[j], self.tree.size[j]);
            let rect = Rect::new(
                rect.x - reach,
                rect.y - reach,
                rect.w + 2.0 * reach,
                rect.h + 2.0 * reach,
            );
            let clip = self.clips.get(j).unwrap_or(&Clip::NONE);
            // A moving transform can bring a currently hidden node in.
            if clip.turned() && reach > 0. {
                let possible = rect.intersect(&clip.visible());
                return possible.w > 0. && possible.h > 0.;
            }
            let local_clip = if clip.turned() { clip.inner } else { clip.rect };
            let meets_window = |local: Rect| {
                // A line can have a nonempty bounding box after rotation.
                if local.w <= 0. || local.h <= 0. {
                    return false;
                }
                let shown = if clip.turned() {
                    clip.transform.bounds(local).intersect(&clip.rect)
                } else {
                    local
                };
                let seen = shown.intersect(&window);
                seen.w > 0. && seen.h > 0.
            };
            // Emission culls the box against the local clip before painting
            // its shadow. Either may reach the window independently.
            let local = rect.intersect(&local_clip);
            if local.w <= 0. || local.h <= 0. {
                return false;
            }
            if meets_window(local) {
                return true;
            }
            let style = &self.tree.specs[j].style;
            if !style.shadow.is_visible() {
                return false;
            }
            let shadow = shadow_rect(style, rect, self.scale).scaled(self.scale.recip());
            meets_window(shadow.intersect(&local_clip))
        });
        if !drawn && reach == 0. {
            *hidden = i..end;
        }
        drawn
    }

    /// The frame's first half: layout, then everything that resolves
    /// against it before a quad is emitted — the caret and reveal nudges,
    /// the `layout` events and the diagnostics, the declared window set,
    /// the modal scope and the Tab step a view asked for.
    fn layout_frame(&mut self, source: FrameSource) {
        // Tolerate unclosed containers (an FFI caller may have bailed early).
        self.stack.truncate(1);
        self.counters.truncate(1);

        self.tree.host_area = self.dt_area;
        // A menu's popup window is the menu: its edges are the panel's
        // own, and the display's margin was kept when the window was
        // sized (`open_menu_popup`).
        self.tree.menu_edge = if self.menu_popup.is_some() {
            0.0
        } else {
            crate::widgets::MENU_EDGE
        };
        if !self.pending_scroll_labels.is_empty() {
            self.resolve_scroll_labels();
        }
        use super::layout_reuse::Reuse;
        let reuse = self.reuse_layout();
        if !matches!(reuse, Reuse::Whole) {
            {
                let sess = &mut *self.session.state();
                let mut measure = Measure {
                    text: &mut self.text,
                    cells: &mut self.cells,
                    fonts: &mut sess.fonts,
                    edit: &mut self.edit,
                    resources: &sess.resources,
                };
                if let Reuse::Panel(panel) = &reuse {
                    layout::compute_around(
                        &mut self.tree,
                        &mut measure,
                        &mut self.scroll,
                        self.viewport,
                        self.scale,
                        panel.clone(),
                    );
                } else {
                    layout::compute(
                        &mut self.tree,
                        &mut measure,
                        &mut self.scroll,
                        self.viewport,
                        self.scale,
                    );
                }
            }
            if matches!(reuse, Reuse::Miss) {
                self.save_layout();
            }
        }
        // What each node's `when` entries matched, kept for the next
        // frame, and its `query` where that moved (ADR 0069).
        if !self.tree.ruled.is_empty() {
            self.settle_rules();
        } else {
            self.lazy_hosted_choices.clear();
        }
        if let Some((key, input)) = self.edit.pending_key_focus.take()
            && !self.provisional()
        {
            self.with_focus_input(input, |core| core.move_focus(key));
        }
        self.scroll_caret_into_view();
        // An explicit `reveal` after the caret nudge: the app asked for
        // this one, so it wins the offset if both want to move it.
        self.apply_pending_reveal();
        // A container a view sliced its rows by (`scroll_geometry`) that
        // came out otherwise — taller, scrolled elsewhere — owes a frame
        // built against this layout, or the slice stays a frame behind
        // until the next event (`ScrollStore::resliced`).
        if self.scroll.take_resliced() {
            self.owe_frame("resliced");
        }
        if self.tree.any_slide {
            self.ease_positions();
        }
        // Positions are final: report the rects views asked about, and
        // look for the misconfigurations that would otherwise fail silently.
        if self.tree.any_layout {
            self.emit_layout_events();
        }
        if self.tree.any_range && !self.provisional() {
            self.emit_range_events();
        }
        // A label a view asked for before it declared it read "none", and
        // the view built by a guess — a log's rows the frame its tab is
        // picked. Laid out now, it owes the frame built against it: with
        // nothing else asking, the guess stayed on screen until the next
        // event (a second, in a dashboard whose timer ticks once a second).
        if !self.label_misses.is_empty() && self.unanswered_reads_answer() {
            self.owe_frame("read before layout");
        }
        self.settle_svg_sizes();
        self.diag
            .check(&self.tree, &self.text, &self.edit, self.frame_no);
        // A stop's position, once the layout events and the checks have
        // read the layout's (backlog F132).
        if self.tree.any_offset_stop {
            self.offset_stops();
        }
        // And a declared move, eased where the node transitions (backlog
        // C105), composing with both.
        if self.tree.any_moved {
            self.move_declared();
        }
        // Text set for a key nothing had declared yet was held for this
        // frame (backlog F25). What it declared has taken its seed; what
        // is left named an editor no view draws, so drop it and say so.
        // Drained whatever `diag.enabled` says, so the gate changes what
        // is reported and never what is retained.
        for seed in self.edit.take_unclaimed_seeds() {
            self.diag.raise(match seed {
                crate::edit::Unclaimed::Key(key) => crate::diag::edit_text_without_editor(key),
                crate::edit::Unclaimed::Label(label) => {
                    crate::diag::edit_text_without_editor_label(&label)
                }
            });
        }
        // A password field the frame did not declare is not kept for the
        // budget an ordinary draft is (backlog F177).
        self.edit.forget_undeclared_secrets();
        if source == FrameSource::Build {
            // The declared window set, diffed against the session's: a frame
            // that declared a new name queues its `Open` here.
            self.sync_windows();
            // What the window's own events are read against until the next
            // frame finishes (ADR 0048).
            self.window_events_seen = self.window_events.take();
            self.window_events_seen_origin = self.window_events_origin;
        }
        self.finished_any = true;
        if source == FrameSource::Build && !self.provisional() {
            self.settle_menu_owners();
        }
        // The frame's modal scope, and the focus it moves: emission reads
        // it (everything outside is inert) and so does the Tab ring.
        self.modal = if self.tree.any_modal {
            self.modal_scope()
        } else {
            None
        };
        // A missing control or modal can return in the settled tree.
        // Defer automatic moves (and their key releases) until we know
        // which controls the user will actually see.
        if self.provisional() {
            return;
        }
        // Focus left on a composite item this frame no longer has moves to
        // the item now at its place (backlog C125), and a `focus_item`
        // asked for lands — both before the modal's bookkeeping, so a modal
        // opening now displaces a live item, and an app's ask stands
        // against a closing one's restore.
        self.keep_focus_in_composite();
        self.resolve_item_focus();
        self.resolve_modal_focus();
        // Then the regions: a `focus_region` asked for during the build,
        // the region following a focus the build declared, and a region
        // that went away handing focus back (`docs/adr/0022`).
        self.resolve_regions();
        // The ring exists now: laid out, and scoped to the modal if there
        // is one, else to the region in effect. A step asked for during
        // the build lands here, so it wins over both the modal's own focus
        // move and a same-frame `set_focus`. Like a real Tab press, the
        // scroll it triggers shows on the next frame.
        if let Some((forward, input)) = self.pending_focus_step.take() {
            self.with_focus_input(input, |core| core.focus_next(forward));
        }
        // A type-ahead answer a view gave while building goes where it
        // says now that the tree is whole (backlog C104): onto the row, or
        // reaching for it, which the line below lands when it can.
        self.resolve_typeahead_answer();
        // And a composite step that reached for a row the last frame had
        // not built lands on it, now that this one may have (ADR 0070).
        self.resolve_composite_reach();
        // The rows remembered for composites this frame no longer has.
        if !self.composite_rows.is_empty() {
            let tree = &self.tree;
            self.composite_rows
                .retain(|k, _| tree.index_of(*k).is_some());
        }
        // A focus left on a node the frame no longer has, that nothing
        // above recovered, goes to the nearest sink it had (backlog C136).
        self.recover_vanished_focus();
        // Where the focused item sits, for the frame that may remove it.
        self.note_focus_place();
    }

    /// Numbers the text nodes of the selection's scope in tree order and
    /// resolves the two ends against those ordinals. Run once per frame,
    /// after the scope map and before emission, because a run's range has
    /// to be known when the run is drawn and its *offset* cannot be —
    /// the runs after it have not been placed yet, and an end may be one
    /// of them.
    fn resolve_selection(&mut self) {
        self.sel_ords.clear();
        self.sel_ends = None;
        let Some(sel) = self.selection else { return };
        self.sel_ords.resize(self.tree.len(), u32::MAX);
        let (mut anchor, mut focus) = (None, None);
        // The built runs, in order, with the virtualised row each is in:
        // what an end whose own node is *not* built is placed against.
        let mut built: Vec<(u32, Option<u64>, usize)> = Vec::new();
        let mut ord = 0u32;
        for i in 0..self.tree.len() {
            if self.scopes.get(i).copied().flatten() != Some(sel.scope)
                || !matches!(self.tree.content[i], NodeContent::Text(_))
            {
                continue;
            }
            self.sel_ords[i] = ord;
            let key = self.tree.keys[i];
            let len = match self.tree.content[i] {
                NodeContent::Text(tid) => self.text.content_len(tid),
                _ => 0,
            };
            built.push((ord, self.rows.get(i).copied().flatten(), len));
            if key == sel.anchor.node {
                anchor = Some((ord, sel.anchor.byte));
            }
            if key == sel.focus.node {
                focus = Some((ord, sel.focus.byte));
            }
            ord += 1;
        }
        // An end this frame did not build is placed by its row's index in
        // the data: before everything built, after it, or at the boundary
        // it falls on. That is what lets the built middle paint while a
        // virtual list scrolls under a selection (ADR 0017, tier 3).
        // The wire sentinel is also usize::MAX on 32-bit hosts.
        #[cfg_attr(target_pointer_width = "32", allow(clippy::absurd_extreme_comparisons))]
        let place = |end: &crate::select::Endpoint| -> Option<(u32, usize)> {
            let row = end.row?;
            let (start, last) = (built.first()?, built.last()?);
            // The row itself is built, on runs no end's key names: a Select
            // All's placeholder end (`select_all_in` puts it on the scope
            // with the row's index and `ROW_END`) after the list scrolled
            // that row into the built window. It lands in that row's own
            // runs — the end of its last one, or the byte into its first —
            // rather than at the boundary an unbuilt row would take.
            let mut in_row = built.iter().filter(|(_, r, _)| *r == Some(row));
            if let Some(first_run) = in_row.next() {
                return Some(if end.byte >= crate::select::ROW_END {
                    let last_run = in_row.next_back().unwrap_or(first_run);
                    (last_run.0, last_run.2)
                } else {
                    (first_run.0, end.byte.min(first_run.2))
                });
            }
            // Against the built runs that *carry* a row, not the first and
            // last of everything built: a scope can hold plain labels
            // beside virtual rows — a header, a footer — and a label says
            // nothing about where a row sits in the data. Comparing
            // against one puts an end below the list at the top of it.
            let hi = built.iter().rev().find_map(|(_, r, _)| *r)?;
            if crate::select::unbuilt_row_is_after(row, Some(hi)) {
                return Some((last.0, last.2));
            }
            // Below the first row, or inside the built range without being
            // built — a hole, which a contiguous virtual window does not
            // have. Either way the start is the nearest honest boundary.
            Some((start.0, 0))
        };
        let anchor = anchor.or_else(|| place(&sel.anchor));
        let focus = focus.or_else(|| place(&sel.focus));
        if let (Some(a), Some(f)) = (anchor, focus) {
            self.sel_ends = Some(crate::select::Ends::ordered(a, f));
        }
    }

    /// The bytes of node `i`'s text the selection covers, with the colour
    /// to paint under them. `None` on every node of every frame that has
    /// no selection.
    fn sel_range(&self, i: usize, tid: crate::tree::TextId) -> Option<((usize, usize), Color)> {
        let ends = self.sel_ends?;
        let ord = self.sel_ords.get(i).copied()?;
        if ord == u32::MAX {
            return None;
        }
        let range = ends.range_in(ord, self.text.content_len(tid))?;
        Some((range, self.theme.selection))
    }

    /// The leaf the hint at `i` floats beside, when it is a leaf's
    /// (`widgets::leaf_hint`): anchored to the leaf by key and pushed
    /// right after it, so the leaf is the node before it in preorder.
    /// `None` for a box's hint, the box's last child. Out of the walk:
    /// only a hint reaches it.
    #[cold]
    #[inline(never)]
    fn leaf_of_hint(&self, i: usize) -> Option<u32> {
        let crate::spec::FloatAnchor::Node(leaf) = self.tree.specs[i].layout.float?.anchor else {
            return None;
        };
        (i > 0 && self.tree.keys[i - 1] == leaf).then(|| i as u32 - 1)
    }

    /// The innermost selection scope node `i` is inside, if any. Empty on
    /// every frame that declares no `selectable` at all, where the map is
    /// not even sized.
    #[inline]
    fn scope_of(&self, i: usize) -> Option<Key> {
        self.scopes.get(i).copied().flatten()
    }

    /// The keys above node `i`, nearest first, as many as a `TextPlace`
    /// remembers — what lets a query by a `line` row or a wrapper find
    /// the runs inside it.
    /// The keys above text node `i`, nearest first, as many as a place
    /// remembers; how many there are; and the depth of the nearest
    /// `role="none"` ancestor among them, which a query from above it
    /// does not reach. A `line` row further up than the
    /// place can remember raises `text-beyond-line`, once per text.
    fn text_ancestors(&mut self, i: usize) -> crate::text::Ancestry {
        use crate::access::Role;
        let mut ancestors = [Key::ROOT; crate::text::PLACE_ANCESTORS];
        let mut depth = 0;
        let mut none_at = None;
        let mut p = self.tree.parent[i];
        while p != NIL && depth < ancestors.len() {
            let j = p as usize;
            ancestors[depth] = self.tree.keys[j];
            if none_at.is_none() && self.tree.specs[j].access().role == Some(Role::None) {
                none_at = Some(depth);
            }
            depth += 1;
            p = self.tree.parent[j];
        }
        // Past the reach: a `line` row still above is one the text cannot
        // be found from, and the app should hear it.
        if p != NIL && self.tree.any_line {
            let mut q = p;
            while q != NIL {
                let j = q as usize;
                if self.tree.specs[j].access().role == Some(Role::Line) {
                    self.diag.raise(crate::diag::text_beyond_line(
                        self.tree.keys[i],
                        self.tree.keys[j],
                        crate::text::PLACE_ANCESTORS,
                    ));
                    break;
                }
                q = self.tree.parent[j];
            }
        }
        crate::text::Ancestry {
            keys: ancestors,
            depth,
            none_at,
        }
    }

    /// The frame's second half: the laid-out tree into the display list,
    /// in paint order — the in-flow layer, then one layer per floating
    /// subtree in the order they opened, each with the departed subtrees
    /// that were painted among it and its own chrome (scrollbars, the
    /// ring) at its end — and the hit and scroll regions the
    /// next input is tested against, in the same order.
    fn emit_frame(&mut self, source: FrameSource) {
        self.paint_cache_on = self.layout_reuse.begin_paint(&self.tree.pos);
        let scale = self.scale;
        let mut hits = HitWriter {
            regions: std::mem::take(&mut self.interaction.hits),
            written: 0,
        };
        self.hit_shapes = self.interaction.take_shape_buffer();
        self.blockers = self.interaction.take_blocker_buffer();
        self.record_blockers = self.host_asked.load(std::sync::atomic::Ordering::Relaxed);
        let mut scroll_regions: Vec<ScrollRegion> = Vec::new();
        self.display.viewport = Size::new(self.viewport.w * scale, self.viewport.h * scale);
        self.display.scale = scale;
        self.display.time = self.anim.time().unwrap_or(0.0) as f32;
        if let Some(spans) = self.audit_spans.as_mut() {
            spans.clear();
        }

        // Read once each: what the frame declared, noted by `Tree::push`
        // (and by `configure_root`, whose spec replaces the root's). A
        // turn rides on the clip entry (ADR 0043), so a frame with one
        // tracks the per-node clip as a frame with a clipper does.
        let any_transform = self.tree.any_transform;
        let any_clip = self.tree.any_clip || any_transform;
        let any_rounded_clip = self.tree.any_rounded_clip;
        let any_opacity = self.tree.any_opacity;
        // A faded subtree drawn as one picture (ADR 0056): only where the
        // renderer asked for it and the frame fades something.
        let grouping = self.opacity_groups && any_opacity;
        self.groups.clear();
        self.group_spans.clear();
        let any_float = self.tree.any_float;
        // Read once: every per-node selection check below is behind it.
        let any_selectable = self.tree.any_selectable;

        // inherited clip per node (logical): ancestors only, not the node
        // itself. Only materialized when something actually clips.
        // Index 0 is the clip that clips nothing, so an unclipped frame
        // interns once and every quad on it names entry zero. Seeded
        // rather than found, so `clip_of` has something to answer with
        // even on a frame that emitted no quad at all.
        let no_clip = self.display.intern_clip(Clip::NONE.scaled(scale));
        // Filled in tree order by the walk below, one push per node: every
        // node writes its entry and a parent's is written before its
        // children read it, so a fill of "clips nothing" first would only
        // be overwritten — 92 bytes a node, which a
        // scrolling list's short frame measured.
        self.clips.clear();
        self.clip_ids.clear();
        if any_clip {
            self.clips.reserve(self.tree.len());
            self.clip_ids.reserve(self.tree.len());
        }
        self.opacity.clear();
        if any_opacity {
            self.opacity.resize(self.tree.len(), 1.0);
        }
        self.float_root.clear();
        if any_float {
            self.float_root.resize(self.tree.len(), NIL);
        }
        // The innermost `selectable` above each node (ADR 0017). Parents
        // precede their children in the tree array, so one forward pass
        // inherits it; a node declaring `selectable` inside another scope
        // takes the text under it and is warned about, because two scopes
        // over one run would each think they own it.
        self.scopes.clear();
        self.rows.clear();
        if any_selectable {
            self.scopes.resize(self.tree.len(), None);
            self.rows.resize(self.tree.len(), None);
            // The rows a virtual list built, by node, so the walk below
            // can carry each one down to the text inside it.
            for &(node, index) in &self.tree.indexed {
                if let Some(slot) = self.rows.get_mut(node as usize) {
                    *slot = Some(index);
                }
            }
            for i in 0..self.tree.len() {
                let parent = self.tree.parent[i];
                // A floating subtree escapes the scope it floats out of,
                // the way it escapes the clip: a popover over a card is
                // not part of the card's paragraph, and a float is
                // emitted in a later pass than its tree position, which
                // would put its runs out of reading order anyway.
                let outer = if parent == NIL || self.tree.specs[i].layout.float.is_some() {
                    None
                } else {
                    self.scopes[parent as usize]
                };
                // An inner scope takes the text under it; the nesting
                // itself is reported by `diag`, over the finished tree.
                //
                // A `cells` grid is its own scope and never joins the one
                // around it: it selects in cells, and a selection that ran
                // from a paragraph into a terminal screen would be two
                // kinds of selection at once (ADR 0017, decision 4).
                let grid = matches!(self.tree.content[i], NodeContent::Cells(_));
                self.scopes[i] = if self.tree.specs[i].interact().selectable {
                    Some(self.tree.keys[i])
                } else if grid {
                    None
                } else {
                    outer
                };
                // A row's index reaches the text inside it: the node that
                // declared it keeps its own, everything under it inherits.
                if self.rows[i].is_none() && parent != NIL {
                    self.rows[i] = self.rows[parent as usize];
                }
            }
        }
        self.resolve_selection();

        // Exits: what the previous frame declared and this one does not is
        // copied out of the tree the previous frame left behind, and every
        // departing subtree still in flight is taken out for the passes,
        // which paint each one where its node was (see `depart`).
        if !self.prev_tree.is_empty() || !self.depart.is_empty() {
            self.collect_departures();
        }
        let mut replay = Replay::default();
        let mut took_ghosts = false;
        if !self.depart.is_empty()
            && let Some(now) = self.anim.time()
        {
            replay = self.depart.begin_replay(now);
            took_ghosts = true;
        }
        let any_ghost = !replay.is_empty();

        // Pass 1: clip/float propagation + in-flow emission (preorder =
        // paint order; parents precede children). `float_root[i]` is the
        // nearest layer-opening ancestor-or-self, `NIL` in flow: the layer
        // a node paints in (ADR 0023, decision 1). Every layer root goes
        // into `roots`, in tree order, for the stack to sort. A `line`,
        // `polygon` or `path` in its parent's box space floats without
        // opening a layer (`Tree::opens_layer`, F123): it is the parent's
        // content, painted at its place in the tree and held by the
        // parent's clip, as a child is.
        let mut roots: Vec<u32> = Vec::new();
        // The last clipper whose children were cut, and the child whose
        // entry in `self.clips` is the clip it cuts them by: a one-entry
        // cache, since a clipper's children come one after another between
        // their own subtrees. Two indices and not the clip, which kept
        // ninety-six bytes live across every iteration of a walk that
        // never clips (`deep_nesting_64_levels` +3% when it did).
        let mut clipped_by: (u32, u32) = (NIL, NIL);
        // `over_siblings` subtrees, each painted where its parent's subtree ends
        // rather than at its place: over its siblings and under whatever
        // follows the parent. The walk skips one (`over_until`) and its
        // entry waits here; everything else of the walk — clips, opacity,
        // layers — still runs for its nodes in order, so the late paint
        // reads what pass 2 reads. Behind the frame's own flag.
        let any_over_siblings = self.tree.any_over_siblings;
        let mut waiting: Vec<Deferred> = Vec::new();
        let mut over_until = 0usize;
        let places_from = self.text.places_len();
        for i in 0..self.tree.len() {
            if any_over_siblings && waiting.last().is_some_and(|r| r.end as usize == i) {
                let mut w = Walk {
                    hits: &mut hits,
                    scroll_regions: &mut scroll_regions,
                    replay: &mut replay,
                    any_ghost,
                    no_clip,
                    scale,
                };
                self.flush_over_siblings(i, &mut waiting, NIL, &mut w);
            }
            let parent = self.tree.parent[i];
            let floats_here = any_float && self.tree.opens_layer(i);
            if any_float {
                self.float_root[i] = if floats_here {
                    roots.push(i as u32);
                    i as u32
                } else if parent != NIL {
                    self.float_root[parent as usize]
                } else {
                    NIL
                };
            }
            let rect = Rect::from_pos_size(self.tree.pos[i], self.tree.size[i]);
            // Opacity multiplies down the tree, floats included: a tooltip
            // inside a fading panel fades with it. The hint the core
            // floats under a hovered box skips the box itself and takes
            // what the box inherited, as a leaf's hint, floated beside
            // the leaf, does: a dimmed box keeps a readable hint (F178).
            // A box at 0 is not there to explain, and its hint is not
            // drawn either (backlog RG160); nor is a leaf's (RG162).
            let opacity = if !any_opacity {
                1.0
            } else {
                let hint = self.tree.any_hint && parent != NIL && self.tree.specs[i].access().hint;
                // The node the hint explains: a box's hint is its last
                // child, a leaf's the node pushed right after it.
                let (from, explained) = if !hint {
                    (parent, parent)
                } else if let Some(leaf) = self.leaf_of_hint(i) {
                    (parent, leaf)
                } else {
                    (self.tree.parent[parent as usize], parent)
                };
                let inherited = if hint && self.tree.specs[explained as usize].style.opacity <= 0.0
                {
                    0.0
                } else if from == NIL {
                    1.0
                } else {
                    self.opacity[from as usize]
                };
                let o = inherited * self.tree.specs[i].style.opacity;
                self.opacity[i] = o;
                o
            };
            // A parent-anchored float belongs to the parent's content as a
            // child does, so the parent's clip holds it (ADR 0074): a node
            // on a `clip` canvas panned past the canvas's edge is cut there
            // (F90), a chart's sliding layer by its plot. One that declares
            // `escape` (a tooltip, a menu) and any float anchored elsewhere
            // (the viewport, a node) leaves. Only the clip is the parent's:
            // a float still paints in its own layer. A stroke or polygon in
            // its parent's box, which never escapes (F78, ADR 0010 decision
            // 5), is not a layer root at all (above), so it takes the
            // parent's clip here by the in-flow arm, as its graph's rows do.
            let drawn_in_parent = floats_here
                && parent != NIL
                && self.tree.specs[i]
                    .layout
                    .float
                    .is_some_and(|f| f.clipped_by_parent());
            // What the walk carries on: the clip's rect in framebuffer space
            // (what the node's regions are cut by), the rect it is culled
            // against in its own space, and the interned id. The whole clip
            // — 92 bytes — stays in `self.clips`: a value
            // that size built per node cost a frame of 10,000 boxes 2% when
            // this walk carried it, on frames that clip and turn nothing.
            let (clip_rect, cull_rect, clip_id) = if !any_clip {
                (crate::display::NO_CLIP, crate::display::NO_CLIP, no_clip)
            } else {
                // Floating nodes escape ancestor clips. One anchored to
                // its parent keeps the parent's turn, as the parent's
                // content does (ADR 0043, decision 3); a viewport float
                // and a node-anchored one do not.
                let (mut clip, mut id) = if parent == NIL {
                    (Clip::NONE, no_clip)
                } else if floats_here && !drawn_in_parent {
                    let p = parent as usize;
                    let turned = any_transform
                        && self.clips[p].turned()
                        && self.tree.specs[i]
                            .layout
                            .float
                            .is_some_and(|f| f.anchor == crate::spec::FloatAnchor::Parent);
                    if turned {
                        let c = Clip {
                            transform: self.clips[p].transform,
                            ..Clip::NONE
                        };
                        (c, self.display.intern_clip(c.scaled(scale)))
                    } else {
                        (Clip::NONE, no_clip)
                    }
                } else {
                    let p = parent as usize;
                    if self.tree.specs[p].layout.clips() {
                        match clipped_by {
                            // A sibling already asked: every child of one
                            // clipper is cut by the same clip, so the rows
                            // of a list intersect and intern it once
                            // rather than once each.
                            (q, j) if q == p as u32 => {
                                (self.clips[j as usize], self.clip_ids[j as usize])
                            }
                            _ => {
                                // A clipper with a radius rounds what it
                                // clips, so the children of a rounded card
                                // stay inside its corners (see
                                // `display::Clip`).
                                let box_rect =
                                    Rect::from_pos_size(self.tree.pos[p], self.tree.size[p]);
                                let box_radius = if any_rounded_clip {
                                    self.tree.specs[p].style.radius
                                } else {
                                    crate::display::SQUARE
                                };
                                let clip = self.clips[p].intersect(box_rect, box_radius);
                                let id = self.display.intern_clip(clip.scaled(scale));
                                clipped_by = (p as u32, i as u32);
                                (clip, id)
                            }
                        }
                    } else {
                        // The overwhelming case: the clip is the parent's,
                        // so the entry is too, and nothing is compared.
                        (self.clips[p], self.clip_ids[p])
                    }
                };
                // The node's own turn enters a new space for everything
                // it draws and holds (ADR 0043, decision 4).
                if any_transform
                    && let Some(tr) = self.tree.specs[i].transform_spec()
                    && tr.active()
                {
                    clip = clip.turned_by(tr.at(rect));
                    id = self.display.intern_clip(clip.scaled(scale));
                    // Its entry is its own turned space now, not its
                    // clipper's clip: the next sibling asks again.
                    if clipped_by.1 == i as u32 {
                        clipped_by = (NIL, NIL);
                    }
                }
                debug_assert_eq!(self.clips.len(), i, "one entry per node, in order");
                self.clips.push(clip);
                self.clip_ids.push(id);
                // Under a turn the cull is in the node's own space.
                let cull = if any_transform {
                    clip.visible()
                } else {
                    clip.rect
                };
                (clip.rect, cull, id)
            };
            if any_float && self.float_root[i] != NIL {
                continue; // deferred to its layer, in the float pass
            }
            if any_over_siblings && i < over_until {
                continue; // inside a deferred subtree: painted with it
            }
            // The groups this node is outside of end before anything is
            // painted for it.
            if grouping {
                self.groups_settle(i);
            }
            // A departing subtree painted just under this node last time
            // goes first, so it stays under it.
            if any_ghost && replay.may_precede(self.tree.keys[i]) {
                let key = self.tree.keys[i];
                let from = self.display.quads.len();
                replay.paint(At::UnderInFlow(key), |g, play| {
                    self.emit_ghost(g, play, scale)
                });
                if grouping {
                    self.groups_ghost(from);
                }
            }
            if any_over_siblings && parent != NIL && self.tree.specs[i].over_siblings {
                waiting.push(Deferred {
                    end: self.tree.subtree_end(parent as usize) as u32,
                    parent,
                    node: i as u32,
                });
                over_until = self.tree.subtree_end(i);
                continue;
            }
            // Entirely clipped away: skip drawing and hit-testing.
            // Rect, not rounded: a node that survives only in a corner's
            // arc is drawn and clipped rather than culled. Under a turn,
            // by the clip pulled back into the node's space (`cull_rect`).
            let visible = rect.intersect(&cull_rect);
            if visible.w <= 0.0 || visible.h <= 0.0 {
                // Culled — but a text run inside a selection scope keeps
                // its place in the order and its content reachable, so a
                // selection can run past the edge of a scroller (ADR
                // 0017, tier 2). Marked undrawn: no hit region, no
                // `text_hit`, nothing a pointer can find.
                //
                // Behind the frame's own flag, hoisted out of the loop:
                // a frame that declares no scope does not pay a lookup
                // per culled node to find that out (C15).
                if any_selectable
                    && let Some(scope) = self.scope_of(i)
                    && let NodeContent::Text(tid) = self.tree.content[i]
                {
                    let ancestry = self.text_ancestors(i);
                    self.text.place(
                        self.tree.keys[i],
                        i,
                        &ancestry,
                        tid,
                        self.tree.pos[i],
                        Some(scope),
                        false,
                    );
                }
                continue;
            }
            let opacity = if grouping {
                self.groups_enter(i, opacity)
            } else {
                opacity
            };
            let paint = Paint {
                clip_rect,
                clip_id,
                scale,
                opacity,
            };
            self.emit_node(i, rect, paint, &mut hits, &mut scroll_regions);
        }
        if any_over_siblings {
            // What is still waiting ends with the tree: its parent's
            // subtree is the root's, or runs to the end.
            let mut w = Walk {
                hits: &mut hits,
                scroll_regions: &mut scroll_regions,
                replay: &mut replay,
                any_ghost,
                no_clip,
                scale,
            };
            self.flush_over_siblings(self.tree.len(), &mut waiting, NIL, &mut w);
            self.text.order_places(places_from);
        }
        if grouping {
            self.groups_close_all();
        }

        if any_ghost {
            // The in-flow ghosts whose place is gone: the end of their
            // layer, still under its chrome and under every float.
            replay.paint(At::InFlowEnd, |g, play| self.emit_ghost(g, play, scale));
        }

        // The in-flow layer's chrome — its scrollers' bars and, if the
        // focused node is in flow, the ring — above its content and under
        // every float (ADR 0023, decision 2).
        let mut scrollbars: Vec<ScrollbarRegion> = Vec::new();
        let mut chrome_from = 0usize;
        self.emit_layer_chrome(
            NIL,
            &scroll_regions[chrome_from..],
            &mut scrollbars,
            hits.written,
            scale,
        );
        chrome_from = scroll_regions.len();

        // Pass 2: the float layers, bottom to top in the order they opened
        // (ADR 0023, decision 3); each one's chrome at its end. Their hit
        // regions land in the same order, so `hit_at` reads the stack.
        if any_float {
            let order = self.stack_floats(&roots);
            for &r in &order {
                let root = r as usize;
                let root_key = self.tree.keys[root];
                if any_ghost && replay.may_precede(root_key) {
                    // A departed float that was under this one stays under
                    // it: a whole layer, painted before this layer starts.
                    replay.paint(At::UnderLayer(root_key), |g, play| {
                        self.emit_ghost(g, play, scale)
                    });
                }
                if any_over_siblings {
                    // The same walk with the `over_siblings` rule, kept out of
                    // the float pass a frame of a thousand floats runs.
                    let from = self.text.places_len();
                    let mut w = Walk {
                        hits: &mut hits,
                        scroll_regions: &mut scroll_regions,
                        replay: &mut replay,
                        any_ghost,
                        no_clip,
                        scale,
                    };
                    self.emit_subtree(root, r, true, &mut w);
                    self.text.order_places(from);
                }
                let end = if any_over_siblings {
                    root // painted above
                } else {
                    self.tree.subtree_end(root)
                };
                for i in root..end {
                    if self.float_root[i] != r {
                        continue; // a nested float: its own layer, later
                    }
                    if grouping {
                        self.groups_settle(i);
                    }
                    if any_ghost && replay.may_precede(self.tree.keys[i]) {
                        let key = self.tree.keys[i];
                        let from = self.display.quads.len();
                        replay.paint(At::UnderInLayer(key), |g, play| {
                            self.emit_ghost(g, play, scale)
                        });
                        if grouping {
                            self.groups_ghost(from);
                        }
                    }
                    let rect = Rect::from_pos_size(self.tree.pos[i], self.tree.size[i]);
                    let (clip_rect, cull_rect) = match self.clips.get(i) {
                        Some(c) if any_clip => {
                            (c.rect, if any_transform { c.visible() } else { c.rect })
                        }
                        _ => (crate::display::NO_CLIP, crate::display::NO_CLIP),
                    };
                    let clip_id = if any_clip { self.clip_ids[i] } else { no_clip };
                    let opacity = if any_opacity { self.opacity[i] } else { 1.0 };
                    let visible = rect.intersect(&cull_rect);
                    if visible.w <= 0.0 || visible.h <= 0.0 {
                        continue;
                    }
                    let opacity = if grouping {
                        self.groups_enter(i, opacity)
                    } else {
                        opacity
                    };
                    let paint = Paint {
                        clip_rect,
                        clip_id,
                        scale,
                        opacity,
                    };
                    self.emit_node(i, rect, paint, &mut hits, &mut scroll_regions);
                }
                if grouping {
                    self.groups_close_all();
                }
                if any_ghost {
                    replay.paint(At::LayerEnd(root_key), |g, play| {
                        self.emit_ghost(g, play, scale)
                    });
                }
                // A layer with no scroller and no ring to draw has no
                // chrome: the common float is a leaf, and ten thousand of
                // them (a `line` each) pay a call apiece otherwise (C29).
                if scroll_regions.len() > chrome_from || self.focus_visible {
                    self.emit_layer_chrome(
                        r,
                        &scroll_regions[chrome_from..],
                        &mut scrollbars,
                        hits.written,
                        scale,
                    );
                    chrome_from = scroll_regions.len();
                }
            }
            self.check_layers_over_modal(&order);
        } else if !self.float_stack.is_empty() {
            // No floats this frame: every layer closed.
            self.float_stack.clear();
        }

        if any_ghost {
            // A ghost whose whole layer is gone: on top, the only place
            // left that is under nothing it was under.
            replay.paint(At::Top, |g, play| self.emit_ghost(g, play, scale));
        }
        if took_ghosts {
            self.depart.end_replay(replay);
        }

        // Rounded span backgrounds, joined into one shape with the ones
        // they meet now that every text is painted (backlog F101).
        self.audit_span(NIL);
        let joins = self.text.take_joins();
        if !joins.is_empty() {
            let sess = &mut *self.session.state();
            let id = sess
                .resources
                .add_builtin_fragment(crate::fragment::Builtin::Join);
            if let Some(source) = sess.resources.fragment(id).cloned() {
                crate::join::shape(&mut self.display, &joins, id, &source, scale);
            }
        }
        // Each group's bounds, from what it drew in its final shape.
        if grouping {
            self.finish_groups();
        }
        // The paint audit (ADR 0074), when a test asked for it.
        if self.audit_spans.is_some() {
            self.audit_frame();
        }

        let shapes = std::mem::take(&mut self.hit_shapes);
        self.hit_viewport = self.viewport;
        let scroll_input = self.scroll_hover_input(&scroll_regions);
        // Retire a press even if the old placement returns before key-up.
        self.keys_held.retain(|held| {
            self.tree.index_of(held.sink).is_some_and(|i| {
                self.tree.slot_of(i) == held.owner.map(|p| p.key)
                    && held.owner.is_none_or(|p| self.placements.contains(&p))
            })
        });
        // Reframes keep the same placements. Compare only at the build
        // boundary, before another press can begin on the new tree.
        if source == FrameSource::Build {
            // A live component that stopped drawing one row still
            // receives that row's final hover leave and focus out.
            let lost_owner = |key, cancel_if_missing| {
                let Some(previous) = self.previous_placements.owner(key) else {
                    return false;
                };
                !self.placements.contains(&previous)
                    || self.tree.index_of(key).map_or(cancel_if_missing, |i| {
                        self.tree.slot_of(i) != Some(previous.key)
                    })
            };
            let retired = |key| lost_owner(key, false);
            let replaced = |key| lost_owner(key, true);
            // A force click can still focus a new control in the same
            // component. A replacement component never owned this press.
            if let Some(key) = self.interaction.pressed_key()
                && let Some(owner) = self.previous_placements.owner(key)
                && !self.placements.contains(&owner)
            {
                self.interaction.primary_retired = true;
            }
            self.focus_reported.retain(|(key, _, _)| !retired(*key));
            self.interaction.drop_replaced_captures(replaced, retired);
            // Drag-to-select belongs to the opener. If it disappears while
            // held, releasing cannot pick or dismiss an unrelated new menu.
            if self
                .press_opened
                .is_some_and(|(key, _)| self.tree.index_of(key).is_none() || replaced(key))
            {
                self.press_opened = None;
            }
        }
        self.interaction.scroll_regions = scroll_regions;
        self.interaction.scrollbars = scrollbars;
        self.interaction
            .set_scrolled_hits(hits.finish(), shapes, scroll_input);
        self.interaction
            .set_blockers(std::mem::take(&mut self.blockers));
        self.blockers_live |= self.record_blockers;
        // A button held on a node this frame no longer declares has no one
        // to hear its release (backlog F105).
        let tree = &self.tree;
        self.interaction
            .drop_gone_buttons(|key| tree.index_of(key).is_some());
        // A new frame can move a hover-sound node under a still cursor.
        self.flush_sound_requests();
        if source == FrameSource::Build {
            // Against this window's mounts only (AR7): a popup or a second
            // window finishing a frame with no `<audio>` in it says nothing
            // about the main window's loop.
            let window = self.env.window.id;
            self.session
                .state()
                .audio
                .reconcile(window, &self.placements);
        }
        self.ime_rect = self.focused_caret_rect();
        self.note_sink_caret();
        self.atlas.end_frame();
        // The atlas refused a glyph for room this frame rather than drop
        // a slot the frame had already used (F99): the next frame starts
        // on an empty page and draws it, and has to come — an
        // input-driven app would keep the short frame until the next
        // event. A page that only grew is right as it is presented.
        if self.atlas.short() {
            self.owe_frame("atlas full");
        }
        // A long line's rows came out other than layout's once emission
        // shaped what shows (backlog RG70): the frame laid out on them is
        // owed, or an idle view keeps the estimate's box.
        if self.text.take_owed() {
            self.owe_frame("long line rows");
        }
    }

    /// Paints the `over_siblings` subtrees whose parent's subtree ends at `at`,
    /// taking them off the top of `stack`. An entry waits until the walk
    /// leaves its parent, so the entries ending at one index are the
    /// stack's top — their parents one chain of last children — and the
    /// deepest parent's go first: one inside a sibling is under one
    /// beside that sibling. Siblings keep tree order.
    #[inline(never)]
    fn flush_over_siblings(
        &mut self,
        at: usize,
        stack: &mut Vec<Deferred>,
        layer: u32,
        w: &mut Walk<'_>,
    ) {
        let from = stack
            .iter()
            .rposition(|r| r.end as usize != at)
            .map_or(0, |p| p + 1);
        if from == stack.len() {
            return;
        }
        let mut due: Vec<Deferred> = stack.drain(from..).collect();
        due.sort_by_key(|r| std::cmp::Reverse(r.parent));
        for r in due {
            self.emit_subtree(r.node as usize, layer, false, w);
        }
    }

    /// Paints the subtree rooted at `root` in `layer` (`NIL` in flow) from
    /// what the walk stored for its nodes, an `over_siblings` child after the rest
    /// of its parent's subtree, as pass 1 does. A departing subtree that was
    /// under the root paints first only with `ghost_root`: a deferred root's
    /// was painted at its place, under its later siblings.
    fn emit_subtree(&mut self, root: usize, layer: u32, ghost_root: bool, w: &mut Walk<'_>) {
        let end = self.tree.subtree_end(root);
        let any_float = self.tree.any_float;
        let mut inner: Vec<Deferred> = Vec::new();
        let mut skip = 0usize;
        for j in root..end {
            if inner.last().is_some_and(|r| r.end as usize == j) {
                self.flush_over_siblings(j, &mut inner, layer, w);
            }
            if j < skip {
                continue;
            }
            if any_float && self.float_root[j] != layer {
                continue; // a nested float: its own layer
            }
            let key = self.tree.keys[j];
            let grouping = self.opacity_groups && self.tree.any_opacity;
            if grouping {
                self.groups_settle(j);
            }
            if w.any_ghost && (j != root || ghost_root) && w.replay.may_precede(key) {
                let at = if layer == NIL {
                    At::UnderInFlow(key)
                } else {
                    At::UnderInLayer(key)
                };
                let scale = w.scale;
                let from = self.display.quads.len();
                w.replay
                    .paint(at, |g, play| self.emit_ghost(g, play, scale));
                if grouping {
                    self.groups_ghost(from);
                }
            }
            if j != root && self.tree.specs[j].over_siblings {
                let parent = self.tree.parent[j];
                inner.push(Deferred {
                    end: self.tree.subtree_end(parent as usize) as u32,
                    parent,
                    node: j as u32,
                });
                skip = self.tree.subtree_end(j);
                continue;
            }
            self.emit_stored(j, layer, w);
        }
        self.flush_over_siblings(end, &mut inner, layer, w);
    }

    /// One node of [`Self::emit_subtree`]: its clip, cull and opacity from
    /// what the walk stored (pass 2's reading), a scoped run culled in flow
    /// keeping its place as pass 1's does.
    fn emit_stored(&mut self, i: usize, layer: u32, w: &mut Walk<'_>) {
        let any_transform = self.tree.any_transform;
        let any_clip = self.tree.any_clip || any_transform;
        let rect = Rect::from_pos_size(self.tree.pos[i], self.tree.size[i]);
        let (clip_rect, cull_rect) = match self.clips.get(i) {
            Some(c) if any_clip => (c.rect, if any_transform { c.visible() } else { c.rect }),
            _ => (crate::display::NO_CLIP, crate::display::NO_CLIP),
        };
        let clip_id = if any_clip {
            self.clip_ids[i]
        } else {
            w.no_clip
        };
        let opacity = if self.tree.any_opacity {
            self.opacity[i]
        } else {
            1.0
        };
        let visible = rect.intersect(&cull_rect);
        if visible.w <= 0.0 || visible.h <= 0.0 {
            if layer == NIL
                && self.tree.any_selectable
                && let Some(scope) = self.scope_of(i)
                && let NodeContent::Text(tid) = self.tree.content[i]
            {
                let ancestry = self.text_ancestors(i);
                self.text.place(
                    self.tree.keys[i],
                    i,
                    &ancestry,
                    tid,
                    self.tree.pos[i],
                    Some(scope),
                    false,
                );
            }
            return;
        }
        let opacity = if self.opacity_groups && self.tree.any_opacity {
            self.groups_enter(i, opacity)
        } else {
            opacity
        };
        let paint = Paint {
            clip_rect,
            clip_id,
            scale: w.scale,
            opacity,
        };
        self.emit_node(i, rect, paint, w.hits, w.scroll_regions);
    }

    /// The exit diff: every key the previous frame declared an `exit` on
    /// and this frame does not becomes a departing subtree, copied out of
    /// `prev_tree` — the frame that still had it — and handed to the store
    /// with the place it painted in, so its ghost keeps it.
    /// A ghost whose key came back is retired here too: the live node wins.
    ///
    /// Only two kinds of key are interesting (the previous frame's
    /// exit-declaring roots, and the roots already departing), and both are
    /// few, so the walk over *this* frame's keys — the part that scales
    /// with the frame — is one AND against a 64-bit membership mask per
    /// node, and a hash lookup only for the handful that collide with it.
    fn collect_departures(&mut self) {
        let Some(now) = self.anim.time() else {
            // No clock: every transition snaps, and an exit that snaps is
            // the plain disappearance it has always been.
            self.depart.clear();
            return;
        };
        // The steady state: the view declared the same nodes in the same
        // order, so nothing left and nothing came back. Two flat arrays of
        // u64 compared is cheaper than anything that looks at the keys one
        // at a time, and it is the case almost every frame is.
        if self.prev_tree.keys == self.tree.keys {
            return;
        }
        // The departing roots are watched through the store's own set
        // (`DepartStore::holds`), not copied into this one: a full store is
        // 4096 keys, hashed again into a fresh table on every frame whose
        // tree moved — most of what replaying one cost.
        let mut watch: FxHashSet<Key> = FxHashSet::default();
        let mut mask = 0u64;
        for k in self.depart.keys() {
            mask |= 1u64 << (k.0 & 63);
        }
        let mut candidates: Vec<usize> = Vec::new();
        for i in 0..self.prev_tree.len() {
            if crate::depart::can_depart(&self.prev_tree.specs[i]) {
                candidates.push(i);
                // The node, and its parent: an exit plays only where the
                // parent is still declared (backlog DX19), so the diff has
                // to know about that key too.
                let p = self.prev_tree.parent[i];
                let keys = [
                    Some(self.prev_tree.keys[i]),
                    (p != NIL).then(|| self.prev_tree.keys[p as usize]),
                ];
                for k in keys.into_iter().flatten() {
                    watch.insert(k);
                    mask |= 1u64 << (k.0 & 63);
                }
            }
        }
        if watch.is_empty() && self.depart.is_empty() {
            return;
        }
        let mut live: FxHashSet<Key> = FxHashSet::default();
        for &k in &self.tree.keys {
            if mask & (1u64 << (k.0 & 63)) != 0 && (watch.contains(&k) || self.depart.holds(k)) {
                live.insert(k);
            }
        }
        self.depart.retire_returned(&live);
        // The frame's removal, whole, before any of it is copied: the roots
        // that actually left, in tree order so a departing subtree swallows
        // the exits nested inside it rather than drawing them a second time
        // on top, and how many nodes they come to together.
        let mut roots: Vec<usize> = Vec::new();
        let mut wanted = 0usize;
        let mut swallowed_until = 0usize;
        for i in candidates {
            if i < swallowed_until || live.contains(&self.prev_tree.keys[i]) {
                continue;
            }
            // Its parent went too, and the parent declared no exit that
            // would have carried it (it would have swallowed it above): the
            // node went with its ancestor, not on its own, and plays nothing
            // — a tab switched away does not fade out every column that
            // fades when it closes (backlog DX19). CSS removes the subtree;
            // React's `AnimatePresence` plays the exits of its direct
            // children only. This is that rule.
            let p = self.prev_tree.parent[i];
            if p != NIL && !live.contains(&self.prev_tree.keys[p as usize]) {
                continue;
            }
            swallowed_until = self.prev_tree.subtree_end(i);
            wanted += swallowed_until - i;
            roots.push(i);
        }
        if roots.is_empty() {
            return;
        }
        // ADR 0012, decisions 2 and 3: the removal animates whole or not at
        // all, and takes the room it needs from the oldest ghosts in flight
        // before it is refused. Refused means every node of it vanishes at
        // once — what a node with no `exit` does — and one warning for the
        // frame, keyed by its first departing root, says how much did.
        if !self.depart.admit(wanted) {
            self.diag.raise(Warning {
                code: crate::diag::EXIT_BUDGET,
                key: self.prev_tree.keys[roots[0]],
                message: format!(
                    "this frame removed {wanted} nodes declaring `exit` and the exit store \
                     holds {}, so none of that removal animated: every departing node \
                     vanished at once, as a node with no `exit` does; `exit` is per node, \
                     and a list that drops many rows at once wants it on the list, not on \
                     every row",
                    crate::depart::MAX_NODES
                ),
            });
            return;
        }
        // The previous frame's paint order, built on the first departure:
        // a frame with one is a frame that changed shape and paid for a
        // layout, and the frames that did not never get here.
        let mut order: Option<PaintOrder> = None;
        for &i in &roots {
            let place = order
                .get_or_insert_with(|| PaintOrder::of(&self.prev_tree, &self.tree))
                .place(&self.prev_tree, i, &self.float_stack);
            // The group opacity the root inherited from ancestors that are
            // now gone: a subtree already half-faded departs from there.
            let mut base = 1.0;
            let mut a = self.prev_tree.parent[i];
            while a != NIL {
                base *= self.prev_tree.specs[a as usize].style.opacity;
                a = self.prev_tree.parent[a as usize];
            }
            let exit_with = self.exits_named.get(&self.prev_tree.keys[i]).copied();
            self.depart.depart(
                &self.prev_tree,
                i,
                now,
                base,
                place,
                &self.text,
                &self.lines,
                &self.fragments,
                &self.paths,
                exit_with,
            );
        }
        // Named now, while a tree still has them (backlog F111).
        self.trace_departures(&roots);
    }

    /// One departing subtree's quads: frozen rects moved by however far
    /// its `exit` has got, cut by the clip its root was held by on the
    /// frame it left (ADR 0074; its ancestors may be gone since).
    /// A smaller `emit_node`: the parts a picture has (shadow, background,
    /// border, its content) and none of the parts a node has — no hit
    /// region, no scroll region, no access row.
    fn emit_ghost(&mut self, g: &Ghost, play: &Playback, scale: f32) {
        self.audit_span(NIL);
        // Whole physical pixels, for the reason a slide's is: a ghost is
        // mostly text, and it moves for its whole life.
        let offset = play.offset.snapped(scale);
        self.ghost_opacity.clear();
        self.ghost_opacity.resize(g.nodes.len(), 1.0);
        self.ghost_clip.clear();
        self.ghost_clip.resize(g.nodes.len(), Clip::NONE);
        self.ghost_clip_ids.clear();
        self.ghost_clip_ids.resize(g.nodes.len(), NO_CLIP_ID);
        self.ghost_rect.clear();
        self.ghost_rect
            .resize(g.nodes.len(), Rect::new(0.0, 0.0, 0.0, 0.0));
        for (i, node) in g.nodes.iter().enumerate() {
            let mut rect = Rect::new(
                node.rect.x + offset.x,
                node.rect.y + offset.y,
                node.rect.w,
                node.rect.h,
            );
            let mut style = node.spec.style;
            let inherited = if node.parent == NIL {
                // The root carries the eased slots; an `exit` says nothing
                // about the subtree under it, which fades and moves with
                // its root and no more.
                if let Some(bg) = play.bg {
                    style.bg = bg;
                }
                if let Some(radius) = play.radius {
                    style.radius = radius;
                }
                if let Some((w, h)) = play.size {
                    // The root's own box only: the subtree inside it is a
                    // picture, and re-laying it out is the one thing a
                    // frozen ghost must not do.
                    rect.w = w.unwrap_or(rect.w);
                    rect.h = h.unwrap_or(rect.h);
                }
                style.opacity = play.opacity;
                play.base_opacity
            } else {
                self.ghost_opacity[node.parent as usize]
            };
            // The hint the core floated under a hovered box, or beside a
            // hovered leaf, leaves with the hover: a departing node is
            // under no pointer, and its hint, faded from full or from the
            // node's own opacity, would be a hint for something already
            // going (backlog RG160, RG162).
            let opacity = if node.parent != NIL && node.spec.access().hint {
                0.0
            } else {
                (inherited * style.opacity).clamp(0.0, 1.0)
            };
            self.ghost_opacity[i] = opacity;
            // The clip is the subtree's own: a scroll box or `clip` node
            // inside the picture still bounds what it held (the rows a
            // virtual list built past its edge stay past it). The
            // ancestors outside the picture, which may be gone, hold the
            // root by the clip they held it by on the frame it left
            // (`Ghost::clip`, ADR 0074): a row leaving a scroller slides
            // out under the scroller's edge, not over the bar beside it.
            // Same rule as the live pass, from the root down — a
            // parent-anchored float, a stroke or polygon included, is held
            // by the parent's clip as a child is unless it says `escape`
            // (F78, F90, RG26).
            let escapes = node
                .spec
                .layout
                .float
                .is_some_and(|f| !f.clipped_by_parent());
            let (mut clip, mut clip_id) = if node.parent == NIL {
                if g.clip == Clip::NONE {
                    (Clip::NONE, NO_CLIP_ID)
                } else {
                    (g.clip, self.display.intern_clip(g.clip.scaled(scale)))
                }
            } else if escapes {
                (Clip::NONE, NO_CLIP_ID)
            } else {
                let p = node.parent as usize;
                let inherited = self.ghost_clip[p];
                if g.nodes[p].spec.layout.clips() {
                    let clip =
                        inherited.intersect(self.ghost_rect[p], g.nodes[p].spec.style.radius);
                    (clip, self.display.intern_clip(clip.scaled(scale)))
                } else {
                    (inherited, self.ghost_clip_ids[p])
                }
            };
            // A ghost keeps its turn (ADR 0043, decision 9): each node's
            // own, and the root's eased toward the exit's.
            let own = if node.parent == NIL {
                play.transform
                    .map(|[rotate, scale, sx, sy]| crate::spec::TransformSpec {
                        rotate,
                        scale,
                        stretch: crate::geom::Vec2::new(sx, sy),
                        pivot: node
                            .spec
                            .transform_spec()
                            .map_or(crate::spec::TransformSpec::NONE.pivot, |t| t.pivot),
                        // A ghost's rects already carry its move (C105).
                        ..crate::spec::TransformSpec::NONE
                    })
            } else {
                node.spec.transform_spec()
            };
            if let Some(tr) = own
                && tr.active()
            {
                clip = clip.turned_by(tr.at(rect));
                clip_id = self.display.intern_clip(clip.scaled(scale));
            }
            self.ghost_clip[i] = clip;
            self.ghost_clip_ids[i] = clip_id;
            self.ghost_rect[i] = rect;
            let visible = rect.intersect(&clip.visible());
            if visible.w <= 0.0 || visible.h <= 0.0 {
                continue;
            }
            let leaf = match node.content {
                GhostContent::Container => Leaf::Container,
                // None once the shaped buffer has been evicted: a ghost
                // older than the text cache draws no text rather than
                // somebody else's. A departing subtree takes no input and
                // holds no selection; it records no place either.
                GhostContent::Text { cache_key, color } => {
                    match self.text.readd(cache_key, color) {
                        Some(tid) => Leaf::Text { tid, sel: None },
                        None => Leaf::Container,
                    }
                }
                // Never focused: the departing subtree gave the keyboard
                // up the frame it stopped being declared.
                GhostContent::Edit(key) => Leaf::Edit {
                    key,
                    focused: false,
                    selected: false,
                    faint: self.theme.faint,
                    danger: self.theme.danger,
                    pad: node.spec.layout.padding,
                },
                GhostContent::Canvas(index) => Leaf::Canvas(&g.canvases[index as usize]),
                GhostContent::Image(id, opts) => Leaf::Image(id, opts),
                // The picture is frozen at departure — the parameters are
                // the ones the node last declared — while the box eases
                // and the group opacity fades it.
                GhostContent::Fragment(draw) => Leaf::Fragment(draw),
                GhostContent::Polygon(draw) => Leaf::Polygon(draw),
                // The points are the ghost's own copy; the colour is the
                // `bg` slot, which `play.bg` eases on the root.
                GhostContent::Line {
                    first,
                    len,
                    width,
                    dash,
                } => Leaf::Line {
                    points: &g.points[first as usize..(first + len) as usize],
                    width,
                    dash,
                },
                // The ops are the ghost's own copy, the hash the live
                // node's, so the masks are the slots it already had.
                GhostContent::Path {
                    first,
                    len,
                    rule,
                    stroke_w,
                    dash,
                    hash,
                    angle,
                } => Leaf::Path {
                    ops: &g.ops[first as usize..(first + len) as usize],
                    rule,
                    stroke_w,
                    dash,
                    hash,
                    angle,
                    animating: false,
                },
            };
            let paint = Paint {
                clip_rect: clip.rect,
                clip_id,
                scale,
                opacity,
            };
            // A departing box blurs what is under it for as long as it
            // fades, as it did while it was declared.
            let blur = node.spec.interact().backdrop_blur;
            if blur > 0.0 {
                backdrop_quad(&mut self.display.quads, rect, &style, &paint, blur);
            }
            let first_quad = self.display.quads.len();
            painter!(self).paint_box(rect, &style, &paint, leaf);
            // A departing box keeps its gradient, from the slot it had.
            if let Some(grad) = &node.spec.interact().gradient
                && !matches!(
                    node.content,
                    GhostContent::Line { .. }
                        | GhostContent::Polygon(_)
                        | GhostContent::Path { .. }
                )
            {
                painter!(self).paint_gradient(grad, rect, &style, &paint, first_quad);
            }
            // A departing table keeps its grid for as long as it fades.
            if let Some(c) = node.spec.interact().rules
                && node.spec.layout.is_table()
            {
                self.emit_ghost_rules(g, i, rect, offset, c, &paint);
            }
        }
    }

    /// After layout: nodes that `slide` ease from last frame's position
    /// toward where layout put them, carrying their subtree along (hit
    /// regions come from the same positions, so input follows the motion).
    /// Nodes whose `enter` has an offset start that far away on first
    /// sight and ease in the same way; without `slide` that entrance is
    /// all their position ever eases.
    ///
    /// The position eased is the node's place within its parent (backlog
    /// C97), not its place in the window: what moves the parent — a window
    /// resize that moves a switch's track, a scroll, the parent's own
    /// slide — is followed on the frame it happens, and only the node's own
    /// move within the parent animates. Eased in the window's terms, a
    /// switch's knob trailed its track through every resize by its own
    /// transition. Preorder means a parent has moved, eased and all, before
    /// its children are visited, so a nested slider is placed against
    /// where its parent is drawn and adds only its own lag.
    ///
    /// "Parent" is what the node is laid against: the parent node for one
    /// in flow or a parent float, the anchor for a node-anchored float,
    /// nothing (the window's origin) for a viewport float. In flow inside a
    /// scroll container the place is the one in the content, the offset
    /// added back, since a scroll moves the content under the node and is
    /// not the node moving.
    fn ease_positions(&mut self) {
        // The subtree shifts made so far this pass, so a node-anchored
        // float can read its anchor's laid place (`laid`); empty, and
        // unallocated, on a frame where nothing is mid-slide.
        let mut moved: Vec<(usize, usize, Vec2)> = Vec::new();
        for i in 0..self.tree.len() {
            let spec = &self.tree.specs[i];
            let Some(t) = spec.transition else {
                continue;
            };
            let enter = spec.anim().enter.filter(|e| e.offsets());
            if !spec.slide && enter.is_none() {
                continue;
            }
            let slide = spec.slide;
            let key = self.tree.keys[i];
            let (by, origin, rel) = self.slide_frame(i, &moved);
            let from = enter.map(|e| [rel.x + e.dx, rel.y + e.dy, 0.0, 0.0]);
            let v = self.anim.drive_pos(
                key,
                by.map(|r| self.tree.keys[r]),
                [origin.x, origin.y],
                from,
                [rel.x, rel.y, 0.0, 0.0],
                t,
                slide,
            );
            // Where the node is drawn: its eased place from where its
            // parent is drawn. Whole physical pixels, so the text inside
            // moves with its box rather than wobbling in it
            // (`Vec2::snapped`); rounding the difference and not the end
            // means the last frame lands exactly on the layout position.
            let at = Vec2::new(origin.x + v[0], origin.y + v[1]);
            let p = self.tree.pos[i];
            let d = Vec2::new(at.x - p.x, at.y - p.y).snapped(self.scale);
            if d.x == 0.0 && d.y == 0.0 {
                continue;
            }
            let end = self.tree.subtree_end(i);
            for p in &mut self.tree.pos[i..end] {
                p.x += d.x;
                p.y += d.y;
            }
            moved.push((i, end, d));
        }
    }

    /// What node `i`'s slide is measured from (`ease_positions`): the
    /// index of the node it is laid against, if any; that node's origin as
    /// drawn now (its eased position, less its scroll offset when `i` is
    /// in its content; for a viewport float, what its ancestors' slides
    /// carried it by); and `i`'s laid place relative to it, which is what
    /// the slide eases.
    fn slide_frame(&self, i: usize, moved: &[(usize, usize, Vec2)]) -> (Option<usize>, Vec2, Vec2) {
        use crate::spec::FloatAnchor;
        let tree = &self.tree;
        let float = tree.specs[i].layout.float;
        let anchored = matches!(float.map(|f| f.anchor), Some(FloatAnchor::Node(_)));
        let by = match float.map(|f| f.anchor) {
            Some(FloatAnchor::Viewport) => None,
            Some(FloatAnchor::Node(k)) => tree.index_of(k),
            _ => (tree.parent[i] != NIL).then_some(tree.parent[i] as usize),
        };
        // A viewport float's place is the window's. Its ancestors' slides
        // carry it as they carry any node of their subtree, so what they
        // shifted it by is its origin, followed at once like a parent's.
        let Some(r) = by else {
            let at = laid(tree.pos[i], i, moved);
            let carried = Vec2::new(tree.pos[i].x - at.x, tree.pos[i].y - at.y);
            return (None, carried, at);
        };
        let mut origin = tree.pos[r];
        if float.is_none() {
            let l = &tree.specs[r].layout;
            if (l.scroll_x || l.scroll_y)
                && let Some(off) = self.scroll.laid_offset(tree.keys[r])
            {
                let off = off.snapped(self.scale);
                origin.x -= off.x;
                origin.y -= off.y;
            }
        }
        // A parent has shifted its subtree, `i` with it, so the two
        // positions as they stand are as far apart as layout put them. An
        // anchor need not hold `i` in its subtree, so each is read back to
        // its laid place first.
        let rel = if !anchored {
            Vec2::new(tree.pos[i].x - origin.x, tree.pos[i].y - origin.y)
        } else {
            let a = laid(tree.pos[i], i, moved);
            let b = laid(origin, r, moved);
            Vec2::new(a.x - b.x, a.y - b.y)
        };
        (Some(r), origin, rel)
    }

    /// After the layout events: every node whose keyframe stops name a
    /// position (backlog F132) is moved, with its subtree, by the offset
    /// the cycle is at — after `ease_positions`, so a slide and a bob
    /// compose, and after `emit_layout_events`, so an `onLayout` node
    /// reports its layout rect and not a cycle that would post an event
    /// every frame for as long as it runs. Drawn, hit and read by
    /// assistive technology where it is moved to; the room it takes is
    /// its place's.
    #[inline(never)]
    fn offset_stops(&mut self) {
        for i in 0..self.tree.len() {
            let spec = &self.tree.specs[i];
            let Some(t) = spec.transition else {
                continue;
            };
            let frames = &spec.anim().keyframes;
            if frames.is_empty() || !frames.iter().any(|k| k.offsets()) {
                continue;
            }
            // A stop that names no position is the node's own place, 0.
            let offsets = crate::keyframes::short_offsets(frames);
            let Some(track) =
                crate::keyframes::track(frames, &offsets, [0.0; 4], |k| k.offset_lanes())
            else {
                continue;
            };
            let key = self.tree.keys[i];
            let iterations = spec.anim().iterations;
            // Under reduced motion a bob holds still, or rests where it
            // ends, unless it is essential (backlog C107).
            let o = if self.holds_cycles(spec) {
                crate::anim::held_still(&track, t, iterations)
            } else {
                self.anim.sample_cycle(key, &track, t, iterations)
            };
            let Some(o) = o else {
                continue;
            };
            // Whole physical pixels, as a slide's are.
            let d = Vec2::new(o[0], o[1]).snapped(self.scale);
            if d.x == 0.0 && d.y == 0.0 {
                continue;
            }
            let end = self.tree.subtree_end(i);
            for p in &mut self.tree.pos[i..end] {
                p.x += d.x;
                p.y += d.y;
            }
        }
    }

    /// After the keyframe positions: every node that declares `dx` / `dy`
    /// (backlog C105) is moved, with its subtree, by what its transform
    /// holds this frame — the declared move, or where its `transition` has
    /// eased it to, a `when` entry's included. On whole physical pixels,
    /// as a slide and a bob are; drawn, hit and read where it is moved to,
    /// the room it takes its place's, and `onLayout` reporting the place.
    #[inline(never)]
    fn move_declared(&mut self) {
        for i in 0..self.tree.len() {
            let Some(d) = self.tree.specs[i].transform_spec().and_then(|t| t.offset()) else {
                continue;
            };
            let d = d.snapped(self.scale);
            if d.x == 0.0 && d.y == 0.0 {
                continue;
            }
            let end = self.tree.subtree_end(i);
            for p in &mut self.tree.pos[i..end] {
                p.x += d.x;
                p.y += d.y;
            }
        }
    }

    /// After layout: every `on_range` node whose least and greatest data
    /// index among its descendants inside its box differ from the ones
    /// last reported — or that was not seen last frame — posts its message
    /// with `range: {first, last}` in it (ADR 0065). A node with no
    /// indexed child in view reports nothing.
    fn emit_range_events(&mut self) {
        let frame_no = self.frame_no;
        for i in 0..self.tree.len() {
            let Some(tag) = self.tree.specs[i].events().on_range() else {
                continue;
            };
            let end = self.tree.subtree_end(i) as u32;
            let view = Rect::from_pos_size(self.tree.pos[i], self.tree.size[i]);
            let mut range: Option<(u64, u64)> = None;
            for &(at, index) in &self.tree.indexed {
                if at <= i as u32 || at >= end {
                    continue;
                }
                let a = at as usize;
                let r = Rect::from_pos_size(self.tree.pos[a], self.tree.size[a]);
                let inside = r.x < view.x + view.w
                    && r.x + r.w > view.x
                    && r.y < view.y + view.h
                    && r.y + r.h > view.y;
                if inside {
                    range = Some(match range {
                        Some((lo, hi)) => (lo.min(index), hi.max(index)),
                        None => (index, index),
                    });
                }
            }
            let Some(range) = range else {
                continue;
            };
            let key = self.tree.keys[i];
            // Seen last frame, or this one: a frame built again
            // (`Core::reframe`) lays out under the number of the build
            // it repeats, and reported every range again as new (F259).
            let owner = self.placement_at(i);
            let previous = self
                .ranges
                .get(&key)
                .filter(|last| self.report_is_recent(last.seen) && last.owner == owner);
            let reported = super::Report::new(previous.map(|p| p.reported), Some(range));
            self.ranges.insert(
                key,
                super::RangeRecord {
                    owner,
                    reported,
                    seen: frame_no,
                },
            );
            if !reported.changed() {
                continue;
            }
            let data = Value::map([
                ("first", Value::Int(range.0 as i64)),
                ("last", Value::Int(range.1 as i64)),
            ]);
            let tag = tag.clone();
            self.pending.push(UiEvent::declared(
                EventKind::Range,
                self.tree.origins[i],
                key,
                Some(&tag),
                data,
            ));
        }
    }

    /// Save final rects for layout queries. A change to a query-only node
    /// wakes the next build once for the whole frame.
    /// Every `on_layout` node whose rect differs from the one
    /// last reported for its key — or that was not seen last frame — posts
    /// its message with `layout: {x, y, w, h, parent, scale}` in it,
    /// pending like a `resize`.
    /// A frame that leaves a node where it was posts nothing, so a view
    /// that stores the rect in its model and redraws does not loop.
    fn emit_layout_events(&mut self) {
        let frame_no = self.frame_no;
        let mut tracked_change = false;
        for i in 0..self.tree.len() {
            let spec = &self.tree.specs[i];
            let tag = spec.events().on_layout();
            if tag.is_none() && !spec.track_layout {
                continue;
            }
            let key = self.tree.keys[i];
            let rect = Rect::from_pos_size(self.tree.pos[i], self.tree.size[i]);
            let owner = self.placement_at(i);
            let previous = self
                .layouts
                .get(&key)
                .filter(|last| self.report_is_recent(last.seen) && last.owner == owner);
            let mut reported = super::Report::new(previous.map(|p| p.reported), tag.map(|_| rect));
            if self.provisional() {
                reported.retry();
            }
            let moved = previous.is_none_or(|last| last.rect != rect);
            self.layouts.insert(
                key,
                super::LayoutRecord {
                    owner,
                    rect,
                    seen: frame_no,
                    reported,
                },
            );
            let Some(tag) = tag else {
                tracked_change |= moved;
                continue;
            };
            if !reported.changed() {
                continue;
            }
            let parent = self.tree.parent[i];
            let parent_rect = if parent == NIL {
                Rect::new(0.0, 0.0, self.viewport.w, self.viewport.h)
            } else {
                let p = parent as usize;
                Rect::from_pos_size(self.tree.pos[p], self.tree.size[p])
            };
            let rect_value = |r: Rect| {
                Value::map([
                    ("x", Value::Float(r.x as f64)),
                    ("y", Value::Float(r.y as f64)),
                    ("w", Value::Float(r.w as f64)),
                    ("h", Value::Float(r.h as f64)),
                ])
            };
            let data = Value::map([
                ("x", Value::Float(rect.x as f64)),
                ("y", Value::Float(rect.y as f64)),
                ("w", Value::Float(rect.w as f64)),
                ("h", Value::Float(rect.h as f64)),
                ("parent", rect_value(parent_rect)),
                // Physical px per logical px at this node — the number a
                // view multiplies `w`/`h` by to know how many pixels to
                // render before `update_image` (ADR 0025, decision 5).
                // The frame's today; where a zoom would compose in.
                ("scale", Value::Float(self.scale as f64)),
            ]);
            self.pending.push(UiEvent::declared(
                EventKind::Layout,
                self.tree.origins[i],
                key,
                Some(tag),
                data,
            ));
        }
        if tracked_change {
            self.owe_frame("tracked layout changed");
        }
    }

    /// The chrome of one layer, after its content: the bars of every
    /// scroller the layer emitted (`regions`), then the ring if the focused
    /// node is in this layer. `layer` is the float
    /// root's index, or `NIL` for the in-flow layer; `above` is the hit
    /// list's length now, which is what a bar records so a press can tell
    /// a region under it from one in a layer over it.
    fn emit_layer_chrome(
        &mut self,
        layer: u32,
        regions: &[ScrollRegion],
        scrollbars: &mut Vec<ScrollbarRegion>,
        above: usize,
        scale: f32,
    ) {
        let cursor = self.interaction.cursor();
        let above = above as u32;
        for r in regions {
            let i = r.node as usize;
            // The node's own bar style, if it declared one: hidden means
            // no thumb and no track, and the wheel still works because the
            // scroll region is already pushed. A handler has no offset to
            // draw a bar for.
            let style = self.tree.specs[i].interact().scrollbar;
            if r.handler || style.mode == crate::spec::ScrollbarMode::Hidden {
                continue;
            }
            let rest_w = style.width.unwrap_or(SCROLLBAR_W);
            let active_w = rest_w + (SCROLLBAR_ACTIVE_W - SCROLLBAR_W);
            // The grabbable gutter: the stock one, or enough for a wide
            // thumb and its inset.
            let hit_w = SCROLLBAR_HIT_W.max(active_w + 2.0 * SCROLLBAR_INSET);
            let max = self.tree.scroll_max[i];
            let offset = self.scroll.drawn(r.key);
            let clip_id = self.clip_ids.get(i).copied().unwrap_or(NO_CLIP_ID);
            let mut opacity = self.opacity.get(i).copied().unwrap_or(1.0);
            // The tracks, before either bar: an `auto` bar is held while
            // the pointer is on either track, and the two tracks share the
            // one quiet clock.
            let track_y = Rect::new(
                r.rect.x + r.rect.w - hit_w,
                r.rect.y + SCROLLBAR_INSET,
                hit_w,
                r.rect.h - 2.0 * SCROLLBAR_INSET,
            );
            let track_x = Rect::new(
                r.rect.x + SCROLLBAR_INSET,
                r.rect.y + r.rect.h - hit_w,
                r.rect.w - 2.0 * SCROLLBAR_INSET,
                hit_w,
            );
            if style.mode == crate::spec::ScrollbarMode::Auto
                && let Some(now) = self.anim.time()
            {
                let held = self.interaction.is_scrollbar_dragging(r.key, ScrollAxis::Y)
                    || self.interaction.is_scrollbar_dragging(r.key, ScrollAxis::X)
                    || cursor.is_some_and(|p| {
                        (max.y > 0.0 && track_y.contains(p)) || (max.x > 0.0 && track_x.contains(p))
                    });
                let idle = self.scroll.bar_idle(r.key, now, held);
                let shown = if idle < SCROLLBAR_HOLD {
                    1.0
                } else {
                    (1.0 - (idle - SCROLLBAR_HOLD) / SCROLLBAR_FADE).max(0.0)
                };
                if shown <= 0.0 {
                    continue; // faded out: no thumb, and no track to press
                }
                // Something to settle: the hold running out, or the fade.
                // Not while held — that is input's to end, and a frame a
                // hover would ask for every 8 ms is the idle CPU C27 fought.
                if !held {
                    self.owe_frame("scrollbar fade");
                }
                opacity *= shown as f32;
            }
            for (axis, track) in [(ScrollAxis::Y, track_y), (ScrollAxis::X, track_x)] {
                let (max_a, offset_a) = match axis {
                    ScrollAxis::Y => (max.y, offset.y),
                    ScrollAxis::X => (max.x, offset.x),
                };
                if max_a <= 0.0 {
                    continue;
                }
                let active = self.interaction.is_scrollbar_dragging(r.key, axis)
                    || cursor.is_some_and(|p| track.contains(p));
                let w = if active { active_w } else { rest_w };
                let (thumb, bar_len) = thumb_along(axis, r.rect, track, max_a, offset_a, w);
                let mut bar =
                    scrollbar_quad(thumb, scale, clip_id, self.thumb_color(&style, active));
                bar.color.a *= opacity;
                self.audit_span(i as u32);
                self.display.quads.push(bar);
                scrollbars.push(ScrollbarRegion {
                    key: r.key,
                    axis,
                    thumb,
                    track,
                    bar_len,
                    max: max_a,
                    inert: r.inert,
                    above,
                });
            }
        }
        self.emit_focus_ring(layer, scale);
    }

    /// The layer node `i` paints in: its float root's index, `NIL` in flow
    /// — and `NIL` for every node of a frame that floats nothing, where the
    /// map is not even sized.
    #[inline]
    fn layer_of(&self, i: usize) -> u32 {
        self.float_root.get(i).copied().unwrap_or(NIL)
    }

    /// This frame's float layers in paint order, from `roots` (the float
    /// roots in tree order) and the stack the last frame left: a root the
    /// stack knows keeps its place, one it does not is appended, in tree
    /// order — or, held by its parent's box, put just above the floats its
    /// layer holds (backlog F257) — and a root the frame no longer declares
    /// is dropped. Writes the stack back for the next frame.
    ///
    /// The steady state — the same roots as last frame — is one pass over
    /// the stack and no allocation beyond the order itself: each entry
    /// remembers its root's rank in tree order, so the check and the
    /// answer are the same read.
    fn stack_floats(&mut self, roots: &[u32]) -> Vec<u32> {
        let keys = &self.tree.keys;
        let specs = &self.tree.specs;
        let parent = &self.tree.parent;
        let float_root = &self.float_root;
        // The float a root is in, or NIL for one in the flow.
        let outer_of = |root: u32| {
            let p = parent[root as usize];
            if p == NIL {
                NIL
            } else {
                float_root[p as usize]
            }
        };
        // Every nested float above the float it is in.
        let nested_above = |order: &[u32]| {
            order.iter().enumerate().all(|(pos, &r)| {
                let outer = outer_of(r);
                outer == NIL || order[..pos].contains(&outer)
            })
        };
        let stack = &mut self.float_stack;
        let steady = stack.len() == roots.len()
            && stack
                .iter()
                .all(|&(k, rank)| keys[roots[rank as usize] as usize] == k);
        // The steady order holds unless a root moved into a float under a
        // key the app keeps (`open_key`), which changes no rank: then the
        // rebuild below sorts it, as it does a root the stack is new to
        // (backlog RG151).
        let order: Vec<u32> = if steady {
            stack
                .iter()
                .map(|&(_, rank)| roots[rank as usize])
                .collect()
        } else {
            Vec::new()
        };
        let order = if steady && nested_above(&order) {
            order
        } else {
            // A float opened or closed: the ranks are found again, by key.
            let rank_of: FxHashMap<Key, u32> = roots
                .iter()
                .enumerate()
                .map(|(rank, &r)| (keys[r as usize], rank as u32))
                .collect();
            let mut placed = vec![false; roots.len()];
            let mut next: Vec<(Key, u32)> = Vec::with_capacity(roots.len());
            for &(k, _) in stack.iter() {
                if let Some(&rank) = rank_of.get(&k) {
                    placed[rank as usize] = true;
                    next.push((k, rank));
                }
            }
            // A float anchored to its parent that does not escape is its
            // box's content (ADR 0074): it opens just above the last float
            // held by the same layer — the in-flow tree, or the float it is
            // in — not over every float that opened before it. Kit's line
            // chart lays out more x tick labels once its plot is measured
            // and slides each sample in under a fresh key, and each one
            // went over a dialog opened before it (backlog F257). One that
            // escapes, or is placed against the viewport or a node, opens
            // on top.
            let held = |r: u32| {
                specs[r as usize]
                    .layout
                    .float
                    .is_some_and(|f| f.clipped_by_parent())
            };
            // Whether root `e` is held, through floats that are held in
            // turn, by `host` (a float root, or NIL for the in-flow tree).
            let held_by = |mut e: u32, host: u32| loop {
                if e == host {
                    return true;
                }
                if e == NIL || !held(e) {
                    return false;
                }
                e = outer_of(e);
            };
            for (rank, &r) in roots.iter().enumerate() {
                if placed[rank] {
                    continue;
                }
                let entry = (keys[r as usize], rank as u32);
                if held(r) {
                    let host = outer_of(r);
                    let at = next
                        .iter()
                        .rposition(|&(_, m)| held_by(roots[m as usize], host))
                        .map_or(0, |i| i + 1);
                    next.insert(at, entry);
                } else {
                    next.push(entry);
                }
            }
            // A box that kept its key while it became a float is new here,
            // and a float it already held is not: the held one waits for
            // it and goes just above it, and what it holds in turn after
            // that — each in the order it had — so a nested float stays
            // over the float it is in and two held side by side keep
            // their order (backlog RG151).
            let rank_of_outer = |root: u32| {
                let outer = outer_of(root);
                if outer == NIL {
                    None
                } else {
                    rank_of.get(&keys[outer as usize]).copied()
                }
            };
            let mut out: Vec<(Key, u32)> = Vec::with_capacity(next.len());
            let mut out_has = vec![false; roots.len()];
            let mut waiting: Vec<(Key, u32)> = Vec::new();
            for e in next {
                match rank_of_outer(roots[e.1 as usize]) {
                    Some(outer) if !out_has[outer as usize] => waiting.push(e),
                    _ => {
                        out_has[e.1 as usize] = true;
                        out.push(e);
                        // What waited on it, and on those, in turn.
                        while let Some(i) = waiting.iter().position(|w| {
                            rank_of_outer(roots[w.1 as usize])
                                .is_none_or(|outer| out_has[outer as usize])
                        }) {
                            let w = waiting.remove(i);
                            out_has[w.1 as usize] = true;
                            out.push(w);
                        }
                    }
                }
            }
            debug_assert!(
                waiting.is_empty(),
                "a float inside a float this frame has no root"
            );
            *stack = out;
            stack
                .iter()
                .map(|&(_, rank)| roots[rank as usize])
                .collect()
        };
        let mut order = order;
        if self.tree.any_floats_in_order {
            group_in_tree_order(&self.tree, roots, &mut order, stack, &mut self.float_groups);
        }
        // Said here so the placement above cannot drift.
        debug_assert!(nested_above(&order));
        order
    }

    /// The `modal-behind-content` check, for the stack: a float layer
    /// above the modal's whose root is outside the modal's scope is inert
    /// and drawn over the one surface that takes input, which is the same
    /// defect the in-flow check names. Only a layer
    /// with something in it that *would* take input is the defect — a
    /// control the user sees and cannot press. A picture over the dialog
    /// (a HUD, the devtools' inspector outline) is not, and is not named.
    fn check_layers_over_modal(&mut self, order: &[u32]) {
        let Some((start, end, modal_key)) = self.modal else {
            return;
        };
        let modal_layer = self.layer_of(start);
        if modal_layer == NIL {
            return; // `diag::check_modal` has this case
        }
        let Some(at) = order.iter().position(|&r| r == modal_layer) else {
            return;
        };
        let over = order[at + 1..].iter().any(|&r| {
            let root = r as usize;
            !(start..end).contains(&root)
                && (root..self.tree.subtree_end(root)).any(|i| {
                    self.float_root[i] == r
                        && (self.tree.specs[i].hover_tracked()
                            || crate::access::focusable(&self.tree, i))
                })
        });
        if over {
            self.diag.raise(crate::diag::modal_under_layer(modal_key));
        }
    }

    /// The default focus ring around the keyboard-visibly focused node, at
    /// the end of the layer the node is in — above every sibling that could
    /// touch it, under every layer over it — in the same display list
    /// every binding draws. Not for editors (the caret shows focus), the
    /// root (the whole window is not a thing focus is on) or nodes
    /// declaring `focus_bg`. A key sink gets it too (backlog C93): a list
    /// or a table that takes its keys as a sink drew no ring, so every
    /// one drew its own edge. Its colour is the nearest `focus_ring` on
    /// the node or above it, else the theme's; one with no alpha is none.
    fn emit_focus_ring(&mut self, layer: u32, scale: f32) {
        if !self.focus_visible {
            return;
        }
        let Some(i) = self.focus_index() else {
            return;
        };
        if self.layer_of(i) != layer {
            return;
        }
        let spec = &self.tree.specs[i];
        let editor = matches!(self.tree.content[i], NodeContent::Edit(_))
            || spec
                .access()
                .role
                .is_some_and(crate::access::Role::is_editor);
        if editor || i == 0 || spec.interact().focus_bg.is_some() || spec.disabled {
            return;
        }
        let radius = spec.style.radius;
        let mut ring = self.focus_ring_color(i);
        if ring.a <= 0.0 {
            return;
        }
        let node = Rect::from_pos_size(self.tree.pos[i], self.tree.size[i]);
        let outside = Rect::new(
            node.x - FOCUS_RING_GAP,
            node.y - FOCUS_RING_GAP,
            node.w + 2.0 * FOCUS_RING_GAP,
            node.h + 2.0 * FOCUS_RING_GAP,
        );
        let clip = self.clips.get(i).copied().unwrap_or(Clip::NONE);
        // The ring goes outside the node, where an ancestor that clips at
        // the node's own edge — a card of full-height rows, a scroll box a
        // row fills — cut it off on that side. A node shown whole there
        // gets its ring just inside its edge instead; one the clip cuts
        // too keeps the outside ring, cut as the node is (backlog F191).
        let shown = clip.visible();
        let covers = |outer: &Rect, inner: &Rect| {
            inner.x >= outer.x - 0.01
                && inner.y >= outer.y - 0.01
                && inner.x + inner.w <= outer.x + outer.w + 0.01
                && inner.y + inner.h <= outer.y + outer.h + 0.01
        };
        let (rect, gap) = if covers(&shown, &node) && !covers(&shown, &outside) {
            (node, 0.0)
        } else {
            (outside, FOCUS_RING_GAP)
        };
        // No entry means nothing clipped this frame, which is entry zero.
        let clip_id = self.clip_ids.get(i).copied().unwrap_or(NO_CLIP_ID);
        let visible = rect.intersect(&clip.visible());
        if visible.w <= 0.0 || visible.h <= 0.0 {
            return;
        }
        ring.a *= self.opacity.get(i).copied().unwrap_or(1.0);
        self.audit_span(i as u32);
        self.display.quads.push(Quad {
            rect: rect.scaled(scale),
            color: Color::TRANSPARENT,
            border_color: ring,
            radius: radius.map(|r| (r + gap) * scale),
            border_w: FOCUS_RING_W * scale,
            blur: 0.0,
            kind: QuadKind::Solid,
            clip: clip_id,
            uv: [0; 4],
        });
    }

    /// The ring colour for focused node `i`: the nearest `focus_ring`
    /// declared on it or an ancestor, else the theme's. One walk up, once a
    /// frame, for the one focused node.
    fn focus_ring_color(&self, i: usize) -> Color {
        let mut n = i as u32;
        while n != NIL {
            if let Some(c) = self.tree.specs[n as usize].interact().focus_ring {
                return c;
            }
            n = self.tree.parent[n as usize];
        }
        self.theme.focus_ring
    }

    /// See the `ime_rect` field. None when nothing with a caret is
    /// focused: neither a stock editor nor a sink holding a `line` caret
    /// or a cell grid's cursor.
    pub fn ime_rect(&self) -> Option<Rect> {
        self.ime_rect
    }

    /// The stock editor `key`'s node and its caret rect in viewport
    /// coordinates, from the frame laid out: the editor's own caret
    /// (physical px inside its text box) placed at the node's content
    /// origin. The one place this arithmetic lives — the
    /// IME anchor and the scroll-into-view both read it. None when no
    /// node of this frame is that editor, or it has no caret.
    pub(crate) fn stock_caret_viewport_rect(&mut self, key: Key) -> Option<(usize, Rect)> {
        let i = (0..self.tree.len()).find(|&i| self.tree.content[i] == NodeContent::Edit(key))?;
        let caret = self.edit_with_fonts(|edit, fs| edit.caret_rect(key, fs))?;
        let pad = self.tree.specs[i].layout.padding;
        Some((
            i,
            Rect::new(
                self.tree.pos[i].x + pad.l + caret.x / self.scale,
                self.tree.pos[i].y + pad.t + caret.y / self.scale,
                caret.w / self.scale,
                caret.h / self.scale,
            ),
        ))
    }

    /// The IME's anchor: the focused caret where it is drawn, the box it
    /// covers through any turn its editor is under (ADR 0043), so the
    /// candidate window opens beside a tilted field's caret.
    fn focused_caret_rect(&mut self) -> Option<Rect> {
        let drawn = |clips: &[crate::display::Clip], i: usize, r: Rect| match clips.get(i) {
            Some(c) if c.turned() => c.transform.bounds(r),
            _ => r,
        };
        if let Some(key) = self.edit.focused() {
            return self
                .stock_caret_viewport_rect(key)
                .map(|(i, r)| drawn(&self.clips, i, r));
        }
        // A custom editor (backlog C17): the focused node's subtree holds
        // the `line` rows it draws, and the one carrying `caret` says
        // where the caret is — a byte offset into that line's runs, which
        // is the question `caret_rect` answers. This runs after the text
        // pass, so the places it reads are this frame's.
        if let Some((l, caret, _)) = self.sink_caret_line() {
            return self
                .text
                .caret_at(self.tree.keys[l], caret as usize, false)
                .or_else(|| self.empty_line_caret_rect(l))
                .map(|r| drawn(&self.clips, l, r));
        }
        // A terminal draws cells rather than text lines. Its cursor is
        // still a place to compose: without it the native runner leaves
        // the last editor's coordinates in place and macOS turns IME off.
        let (i, rect) = self.sink_cell_cursor_rect()?;
        Some(drawn(&self.clips, i, rect))
    }

    /// A blank custom-editor line may draw only a block or bar cursor,
    /// with no text run to measure. Its insertion point is still the
    /// start of its content box, as the access tree's empty run reads it.
    /// Do not use this fallback for nonempty text that was clipped away.
    fn empty_line_caret_rect(&self, line: usize) -> Option<Rect> {
        let end = self.tree.subtree_end(line);
        let mut i = line;
        let mut empty_text = None;
        while i < end {
            if self.tree.specs[i].access().role == Some(crate::access::Role::None) {
                i = self.tree.subtree_end(i);
                continue;
            }
            if let NodeContent::Text(id) = self.tree.content[i] {
                if self.text.content_len(id) > 0 {
                    return None;
                }
                empty_text = Some(i);
            }
            i += 1;
        }
        // An explicit empty run marks the text column when the row also
        // holds a gutter. It has zero width and is culled from painting,
        // but its layout still gives the insertion point and font height.
        let at = empty_text.unwrap_or(line);
        let pos = self.tree.pos[at];
        let size = self.tree.size[at];
        let pad = self.tree.specs[at].layout.padding;
        let rect = Rect::new(
            pos.x + pad.l,
            pos.y + pad.t,
            0.0,
            (size.h - pad.t - pad.b).max(0.0),
        );
        let visible = self
            .clips
            .get(line)
            .map_or(crate::display::NO_CLIP, |c| c.visible());
        let probe = Rect::new(rect.x, rect.y, 1.0 / self.scale, rect.h).intersect(&visible);
        (probe.w > 0.0 && probe.h > 0.0).then_some(rect)
    }

    /// The first grid cursor owned by the focused key sink. A terminal
    /// may put `on_key` on the grid itself or on a wrapper around it.
    /// Nested sinks own their own grids, so a shell cannot borrow an
    /// unfocused terminal's cursor as its input-method anchor.
    fn sink_cell_cursor_rect(&mut self) -> Option<(usize, Rect)> {
        let i = self.focus_index()?;
        let sink = if self.tree.specs[i].events().on_key().is_some() {
            i
        } else {
            self.enclosing_sink(i)?
        };
        if !self.interactive(sink) {
            return None;
        }
        let end = self.tree.subtree_end(sink);
        let mut i = sink;
        while i < end {
            let spec = &self.tree.specs[i];
            if spec.disabled || (i != sink && spec.events().on_key().is_some()) {
                i = self.tree.subtree_end(i);
                continue;
            }
            if let NodeContent::Cells(id) = self.tree.content[i] {
                let origin = self.cells_origin(i);
                let sess = &mut *self.session.state();
                if let Some(rect) =
                    self.cells
                        .cursor_rect(id, origin, &sess.resources, &mut sess.fonts)
                {
                    return Some((i, rect));
                }
            }
            i += 1;
        }
        None
    }

    /// The `line` under the focused node that declares `caret`, the
    /// offset it declares, and whether it declares the caret
    /// `caret_solid` — a custom editor's caret, in the frame just built.
    /// None with a stock editor focused, or nothing declaring one.
    fn sink_caret_line(&self) -> Option<(usize, u32, bool)> {
        if !self.tree.any_line {
            return None;
        }
        // The editor whose caret this is: the focused sink, or the sink
        // enclosing a focused control inside it — the node keys and
        // commits already go to (`key_target`, `sink_event`). Read from
        // the focused node alone, focus on a pane button inside a custom
        // editor un-armed the blink clock and lost the IME its anchor
        // while the keys kept arriving (backlog AR29).
        let i = self.focus_index()?;
        let i = if self.tree.specs[i].events().on_key().is_some() {
            i
        } else {
            self.enclosing_sink(i)?
        };
        // The candidates are the editor's lines as the access tree reads
        // them — `role="none"` subtrees (a gutter) skipped, a line's own
        // subtree not descended into — and the *last* one declaring a
        // caret is the caret, as `custom_editor` reads it.
        let l = crate::access::lines_under(&self.tree, i)
            .filter(|&l| self.tree.specs[l].access().caret.is_some())
            .last()?;
        let access = self.tree.specs[l].access();
        Some((l, access.caret?, access.caret_solid))
    }

    /// Remembers this frame's custom-editor caret and bumps the stamp when
    /// it is not last frame's: the blink clock reads both.
    /// Whether it is solid is kept beside it, not in it: a caret going
    /// from bar to block has not moved, and the clock re-arms on the
    /// way back from `has_caret` alone.
    fn note_sink_caret(&mut self) {
        let (now, solid) = if self.edit.focused().is_some() {
            (None, false)
        } else {
            match self.sink_caret_line() {
                Some((l, offset, solid)) => (Some((self.tree.keys[l], offset)), solid),
                None => (None, false),
            }
        };
        if now != self.sink_caret {
            self.sink_caret = now;
            self.sink_caret_stamp += 1;
        }
        self.sink_caret_solid = solid;
    }

    // -- The caret's blink --------------------------------------------
    // The clock is the driver's (a frame twice a second is a decision
    // about the window, not the tree); what the core keeps is whether
    // there is a caret to blink, when it moved, and the phase the driver
    // last set — for the stock editor, which paints its own caret on the
    // phase, and for a custom one, which reads it (backlog C35).

    /// Whether there is a caret to blink: a focused stock editor's, or the
    /// visible `caret` a `line` under the focused custom editor declares — unless
    /// that line declares it `caret_solid`, which is a caret to anchor
    /// the IME and read to assistive technology but not one to blink. A
    /// driver arms its blink clock while this is true and leaves the
    /// caret solid otherwise.
    pub fn has_caret(&self) -> bool {
        if self.edit.focused().is_some() {
            return true;
        }
        if self.sink_caret_solid {
            return false;
        }
        let Some((key, _)) = self.sink_caret else {
            return false;
        };
        let Some(rect) = self.ime_rect else {
            return false;
        };
        let Some(i) = self.tree.index_of(key) else {
            return false;
        };
        // A caret can stay declared for editing/accessibility while its
        // line is clipped. Only visible pixels need a blink clock.
        let window = Rect::new(0.0, 0.0, self.viewport.w, self.viewport.h);
        let clip = self
            .clips
            .get(i)
            .map_or(window, |clip| clip.visible().intersect(&window));
        // Insertion anchors are zero wide; test a one-pixel bar instead.
        let seen = Rect::new(rect.x, rect.y, rect.w.max(1.0), rect.h).intersect(&clip);
        seen.w > 0.0 && seen.h > 0.0
    }

    /// Changes whenever the caret moved or focus changed — the stock
    /// editor's caret through typing or a click, a custom editor's
    /// through the `caret` row it declares — so a driver comparing it
    /// across frames re-arms the blink with the caret solid, the way a
    /// caret that just moved is never mid-blink.
    pub fn caret_stamp(&self) -> u64 {
        self.edit.caret_stamp().wrapping_add(self.sink_caret_stamp)
    }

    /// The blink phase, as the driver last set it: `true` draws the
    /// caret. The stock editor reads it itself; a custom editor reads it
    /// in `view` (`Ui::caret_visible`) and skips its caret node on the
    /// off phase, so the two blink in step — and a window without the
    /// keyboard, where the driver parks it hidden, shows neither.
    /// Headless it stays `true`.
    pub fn caret_visible(&self) -> bool {
        let v = self.edit.blink_visible();
        self.note_read(|| replay::Read::Caret(v));
        v
    }

    /// Sets the blink phase; the driver's, on its clock. A frame is the
    /// caller's to ask for.
    pub fn set_caret_visible(&mut self, visible: bool) {
        self.edit.set_blink_visible(visible);
    }
}

/// Combined measurer handed to the layout pass: static text through the
/// shape cache, editors through the edit store (sharing one FontSystem),
/// images through the resource registry.
struct Measure<'a> {
    text: &'a mut TextSystem,
    cells: &'a mut crate::cells::CellStore,
    fonts: &'a mut cosmic_text::FontSystem,
    edit: &'a mut EditStore,
    resources: &'a Resources,
}

impl TextMeasure for Measure<'_> {
    fn intrinsic(&mut self, id: crate::tree::TextId) -> Size {
        self.text.intrinsic(id)
    }

    fn wrapped(&mut self, id: crate::tree::TextId, max_w: f32) -> Size {
        self.text.wrapped(id, max_w, self.fonts)
    }

    fn min_content(&mut self, id: crate::tree::TextId) -> f32 {
        self.text.min_content(id)
    }

    fn edit_intrinsic(&mut self, key: Key) -> Size {
        self.edit.intrinsic(key, self.fonts)
    }

    fn edit_wrapped(&mut self, key: Key, max_w: f32) -> Size {
        self.edit.wrapped(key, max_w, self.fonts)
    }

    fn baseline(&mut self, id: crate::tree::TextId) -> f32 {
        self.text.baseline(id)
    }

    fn edit_baseline(&mut self, key: Key) -> f32 {
        self.edit.baseline(key)
    }

    fn cells_size(&mut self, id: crate::cells::CellsId) -> Size {
        self.cells.size(id, self.resources, self.fonts)
    }

    fn image_size(&mut self, id: crate::resources::ImageId) -> Size {
        self.resources
            .image(id)
            .map_or(Size::ZERO, |e| Size::new(e.width as f32, e.height as f32))
    }
}

/// What a node inherits at emission time: the frame's scale, the clip its
/// ancestors imposed (logical px), and the group opacity its own `opacity`
/// and every ancestor's multiply out to.
#[derive(Clone, Copy)]
/// What a box holds, resolved to what painting it needs: the live pass
/// resolves a text node's selection and an editor's focus from the frame,
/// a ghost resolves nothing (no selection, never focused, its text re-added
/// from the cache) — and both hand the result here.
enum Leaf<'a> {
    Container,
    Text {
        tid: crate::tree::TextId,
        sel: Option<((usize, usize), Color)>,
    },
    Cells {
        cid: crate::cells::CellsId,
        at: Vec2,
        sel: Option<&'a crate::select::CellSelection>,
        tint: Color,
    },
    Edit {
        key: Key,
        focused: bool,
        /// Whether its selection is drawn: an editor that lost the
        /// keyboard keeps its range and stops showing it.
        selected: bool,
        /// The theme's `faint`, which a placeholder is drawn in.
        faint: Color,
        danger: Color,
        /// The box's padding: the text starts inside it.
        pad: crate::geom::Edges,
    },
    Image(crate::resources::ImageId, crate::resources::ImageOpts),
    Canvas(&'a [crate::Drawing]),
    Fragment(crate::fragment::Draw),
    /// A polygon's draw; the fill is the node's `bg`, put through the
    /// fragment quad's colour rather than a box under it.
    Polygon(crate::fragment::Draw),
    Line {
        points: &'a [Vec2],
        width: f32,
        /// What cuts the stroke into marks (backlog V2); None for solid.
        dash: Option<crate::line::Cut>,
    },
    /// A path's run; the fill is the node's `bg`, the stroke its border
    /// colour and width, each a mask quad from the atlas (ADR 0040).
    Path {
        ops: &'a [crate::path::PathOp],
        rule: crate::path::FillRule,
        stroke_w: f32,
        /// What cuts the stroke into marks, as a line's (backlog V2).
        dash: Option<crate::line::Cut>,
        hash: u64,
        /// The turn in radians of a path that declared one (ADR 0041).
        angle: Option<f32>,
        animating: bool,
    },
}

/// One box's paint: its shadow, its fill and border, its content, faded by
/// the group opacity — written once for the live node and the ghost, which
/// differ in what they *record* (hit regions, scroll regions, a text's
/// place) and not in what they draw. The two were the same hundred and
/// twenty lines until F41 had to be fixed in both.
struct Painter<'a> {
    compact_sprites: bool,
    display: &'a mut DisplayList,
    text: &'a mut TextSystem,
    edit: &'a mut EditStore,
    cells: &'a mut crate::cells::CellStore,
    atlas: &'a mut GlyphAtlas,
    session: &'a Session,
    /// The masks drawn from textures of their own (ADR 0040).
    path_tex: &'a mut crate::path::PathTextures,
    frame_no: u64,
}

impl Painter<'_> {
    /// Inlined into its two callers: a call per node with the borrows
    /// packed into a struct measured +2.5% on `frame_10k_rects`.
    /// What a leaf draws, and a shadow, are calls (`paint_leaf`,
    /// `shadow_quad`): inlined as well, they made every box pay for them.
    #[inline(always)]
    fn paint_box(
        &mut self,
        rect: Rect,
        style: &crate::spec::VisualStyle,
        paint: &Paint,
        leaf: Leaf<'_>,
    ) {
        let Paint {
            clip_id,
            scale,
            opacity,
            ..
        } = *paint;
        let first_quad = self.display.quads.len();
        if style.shadow.is_visible() {
            self.display
                .quads
                .push(shadow_quad(style, rect, clip_id, scale));
        }
        // A stroke's `bg` is its colour, not a box to fill (ADR 0010,
        // decision 7), and a polygon's is its fill (ADR 0025, decision 6)
        // — for the ghost of one as much as for the live one.
        let is_line = matches!(
            leaf,
            Leaf::Line { .. } | Leaf::Polygon(_) | Leaf::Path { .. }
        );
        if !is_line
            && (style.bg.is_visible() || (style.border_w > 0.0 && style.border_color.is_visible()))
        {
            // Where layout put it, or on whole pixels when it asked
            // (`pixelSnap`), from the same numbers a text's backgrounds are.
            self.display.quads.push(Quad {
                rect: rect_px(rect, scale, style.pixel_snap),
                color: style.bg,
                border_color: style.border_color,
                radius: style.radius.map(|r| r * scale),
                border_w: style.border_w * scale,
                blur: 0.0,
                kind: QuadKind::Solid,
                clip: clip_id,
                uv: [0; 4],
            });
        }
        if !matches!(leaf, Leaf::Container) {
            // A picture or a fragment fills its box, so a border painted
            // under it with the background is covered: it moves to a ring
            // over the content, as it does over a gradient (backlog RG152).
            let covers = matches!(
                leaf,
                Leaf::Image(..) | Leaf::Fragment(..) | Leaf::Canvas(..)
            );
            let solid = self.display.quads.len().checked_sub(1);
            self.paint_leaf(rect, style, paint, leaf);
            if covers && style.border_w > 0.0 && style.border_color.is_visible() {
                ring_over_content(&mut self.display.quads, solid);
            }
        }
        if opacity < 1.0 {
            fade(&mut self.display.quads[first_quad..], opacity);
        }
    }

    /// A box's `gradient` (ADR 0042): one `Image` quad over the box's
    /// rect from the gradient's slot in the atlas, put where it paints
    /// over the background and under everything else the box drew — its
    /// content, and its border, which moves to a ring of its own on top
    /// so the gradient does not cover the inside of it. `first_quad` is
    /// where the box's quads start. A gradient no page can hold draws
    /// nothing.
    #[cold]
    #[inline(never)]
    fn paint_gradient(
        &mut self,
        g: &crate::gradient::Gradient,
        rect: Rect,
        style: &crate::spec::VisualStyle,
        paint: &Paint,
        first_quad: usize,
    ) {
        if !g.is_drawable() {
            return;
        }
        let (w, h) = g.slot_size();
        let Some(slot) = self
            .atlas
            .get_or_insert_gradient(g.key(), w, h, || g.rasterize())
        else {
            return;
        };
        let quads = &mut self.display.quads;
        let px = rect.scaled(paint.scale);
        let image = Quad {
            rect: if style.pixel_snap { px.on_pixels() } else { px },
            // White is untinted; the group opacity rides its alpha.
            color: Color {
                a: paint.opacity.min(1.0),
                ..Color::WHITE
            },
            border_color: Color::TRANSPARENT,
            radius: style.radius.map(|r| r * paint.scale),
            border_w: 0.0,
            blur: 0.0,
            kind: QuadKind::Image,
            clip: paint.clip_id,
            // The raster inside its gutter (`Gradient::rasterize`).
            uv: [slot.x + 1, slot.y + 1, slot.w - 2, slot.h - 2],
        };
        // Where `paint_box` put the box's own solid, when it painted
        // one: after the shadow, before the content.
        let at = first_quad + usize::from(style.shadow.is_visible());
        let bordered = style.border_w > 0.0 && style.border_color.is_visible();
        if !style.bg.is_visible() && !bordered {
            // No background and no border: the gradient is the box.
            quads.insert(at, image);
            return;
        }
        // The border as a ring of its own, above the gradient; what is
        // left under it is the background alone. A picture's or a
        // fragment's border is a ring over the content already
        // (`ring_over_content`), and its solid has none left to give.
        let ring = (bordered && quads[at].border_w > 0.0).then(|| Quad {
            color: Color::TRANSPARENT,
            ..quads[at]
        });
        if style.bg.is_visible() {
            quads[at].border_w = 0.0;
            quads[at].border_color = Color::TRANSPARENT;
            quads.insert(at + 1, image);
        } else {
            quads[at] = image;
        }
        let over = at + 1 + usize::from(style.bg.is_visible());
        if let Some(ring) = ring {
            quads.insert(over, ring);
        }
    }

    /// The clip a node's quads name, in physical px: the entry `clip_id`
    /// interned, already scaled. Read by the leaves that cull by it — a
    /// text, a cell grid, an editor — and by nothing else: eighty bytes
    /// copied per leaf cost a frame of 10,000 strokes 2% when every leaf
    /// took it (ADR 0043's amendment).
    #[inline]
    fn clip_px(&self, clip_id: ClipId) -> Clip {
        self.display
            .clips
            .get(clip_id as usize)
            .copied()
            .unwrap_or(Clip::NONE)
    }

    /// The level an `image` node draws (ADR 0044): `None` for level 0 —
    /// sampled `nearest`, an image ever updated, a draw at no more than
    /// two texels a pixel — else the level and its pixels, made now if
    /// no draw has asked for it before. The ratio is the texel rect `fit`
    /// picks over the drawn rect in physical px, times the scale the clip
    /// entry draws the quad through. A level past a page is not drawn
    /// from (it would want a texture of its own); level 0 is.
    fn image_level(
        &self,
        rect: Rect,
        scale: f32,
        clip_id: ClipId,
        entry: &crate::resources::ImageEntry,
        opts: crate::resources::ImageOpts,
    ) -> Option<(u8, std::sync::Arc<crate::resources::Level>)> {
        if opts.sampling != crate::resources::Sampling::Linear || !entry.levels_allowed() {
            return None;
        }
        let (drawn, texels) = fit_image(
            opts.fit,
            rect,
            Size::new(entry.width as f32, entry.height as f32),
            [0, 0, entry.width, entry.height],
        );
        let k = scale * self.clip_px(clip_id).transform.max_factor();
        let n = crate::mip::level_for(
            (texels[2] as f32, texels[3] as f32),
            (drawn.w * k, drawn.h * k),
            entry.depth(),
        );
        let level = entry.level(n)?;
        (level.width <= crate::atlas::MAX_ATLAS_SIZE
            && level.height <= crate::atlas::MAX_ATLAS_SIZE)
            .then_some((n, level))
    }

    /// What a leaf draws inside its box: text, cells, an editor, an
    /// image, a fragment, a polygon's fill or a stroke. Out of line, so the
    /// kinds a plain box never takes do not weigh on every node's
    /// `emit_node` — its saved registers and its stack frame.
    #[inline(never)]
    fn paint_leaf(
        &mut self,
        rect: Rect,
        style: &crate::spec::VisualStyle,
        paint: &Paint,
        leaf: Leaf<'_>,
    ) {
        let Paint { clip_id, scale, .. } = *paint;
        match leaf {
            Leaf::Container => {}
            Leaf::Text { tid, sel } => {
                let clip_px = self.clip_px(clip_id);
                let sess = &mut *self.session.state();
                self.text.emit(
                    tid,
                    Vec2::new(rect.x, rect.y),
                    Size::new(rect.w, rect.h),
                    clip_px,
                    clip_id,
                    &mut self.display.clips,
                    &sess.resources,
                    &mut sess.fonts,
                    self.atlas,
                    &mut self.display.quads,
                    sel,
                );
            }
            Leaf::Cells { cid, at, sel, tint } => {
                let clip_px = self.clip_px(clip_id);
                let sess = &mut *self.session.state();
                self.cells.emit(
                    cid,
                    at,
                    clip_px,
                    clip_id,
                    &sess.resources,
                    &mut sess.fonts,
                    self.text.raster_mut(),
                    self.atlas,
                    &mut self.display.quads,
                    sel.map(|s| (s, tint)),
                );
            }
            Leaf::Edit {
                key,
                focused,
                selected,
                faint,
                danger,
                pad,
            } => {
                let origin = Vec2::new(
                    crate::geom::snap_px((rect.x + pad.l) * scale),
                    crate::geom::snap_px((rect.y + pad.t) * scale),
                );
                // A field bounds its own text horizontally — it is what
                // makes scrolling one legible rather than a line running
                // out over its neighbours (F41). Horizontally only: the
                // ancestors own the vertical clip, and a descender or a
                // caret is not what a field is trying to cut off.
                // Narrowing the clip makes a new one, so it needs an entry
                // of its own; an editor that folds to its width — a
                // document, or a field with `wrap` (F44) — keeps the node's.
                let clip_px = self.clip_px(clip_id);
                let (edit_clip, edit_clip_id) = if self.edit.folds(key) {
                    (clip_px, clip_id)
                } else {
                    let narrowed = clip_px.intersect(
                        Rect::new(
                            origin.x,
                            clip_px.rect.y,
                            (rect.w - pad.x()).max(0.0) * scale,
                            clip_px.rect.h,
                        ),
                        crate::display::SQUARE,
                    );
                    (narrowed, self.display.intern_clip(narrowed))
                };
                let sess = &mut *self.session.state();
                self.edit.emit(
                    key,
                    origin,
                    focused,
                    selected,
                    faint,
                    danger,
                    edit_clip,
                    edit_clip_id,
                    &mut sess.fonts,
                    self.text,
                    self.atlas,
                    &mut self.display.quads,
                );
            }
            Leaf::Canvas(layers) => self.paint_canvas(layers, rect, style, paint),
            Leaf::Image(id, opts) => {
                let sess = self.session.state();
                if let Some(entry) = sess.resources.image(id) {
                    // Drawn smaller than it is, from a level of the image
                    // halved (ADR 0044) when the page can take it; else
                    // level 0, atlas-backed unless the entry says otherwise
                    // — or unless the atlas cannot take it after all, which
                    // used to draw nothing (ADR 0025, decision 2).
                    let level = self.image_level(rect, scale, clip_id, entry, opts);
                    let mut size = (entry.width, entry.height);
                    let mut slot = level.and_then(|(n, level)| {
                        let slot = self.atlas.get_or_insert_image_level(
                            id,
                            n,
                            level.width,
                            level.height,
                            || &level.rgba,
                        )?;
                        size = (level.width, level.height);
                        Some(slot)
                    });
                    if slot.is_none() && entry.backing == crate::resources::ImageBacking::Atlas {
                        slot = self.atlas.get_or_insert_image(
                            id,
                            entry.width,
                            entry.height,
                            &entry.rgba,
                        );
                    }
                    let (kind, uv) = match slot {
                        Some(slot) => (QuadKind::Image, [slot.x, slot.y, slot.w, slot.h]),
                        None => (QuadKind::Texture, [0; 4]),
                    };
                    let mut uv = uv;
                    let (rect, tex_uv) = fit_image(
                        opts.fit,
                        rect,
                        Size::new(size.0 as f32, size.1 as f32),
                        [0, 0, size.0, size.1],
                    );
                    if kind == QuadKind::Image {
                        // The crop, if any, applied inside the atlas slot.
                        uv = [uv[0] + tex_uv[0], uv[1] + tex_uv[1], tex_uv[2], tex_uv[3]];
                    } else {
                        uv = texture_uv(self.display, id, entry, tex_uv);
                    }
                    self.display.quads.push(Quad {
                        rect: rect.scaled(scale),
                        // White = untinted; radius rounds like a solid.
                        color: Color::WHITE,
                        border_color: Color::TRANSPARENT,
                        radius: style.radius.map(|r| r * scale),
                        // The sampling flag rides the slot an image never
                        // had a border in (decision 4).
                        border_w: match opts.sampling {
                            crate::resources::Sampling::Linear => 0.0,
                            crate::resources::Sampling::Nearest => 1.0,
                        },
                        blur: 0.0,
                        kind,
                        clip: clip_id,
                        uv,
                    });
                }
            }
            Leaf::Fragment(draw) => {
                // On whole pixels when the node asked (`pixelSnap`), as its
                // background is, so a stack of fragments meets seamlessly.
                let px = rect.scaled(scale);
                push_fragment(
                    self.display,
                    self.atlas,
                    &self.session.state().resources,
                    draw,
                    if style.pixel_snap { px.on_pixels() } else { px },
                    style.radius.map(|r| r * scale),
                    clip_id,
                    Color::WHITE,
                );
            }
            Leaf::Polygon(draw) => {
                if style.bg.is_visible() {
                    push_fragment(
                        self.display,
                        self.atlas,
                        &self.session.state().resources,
                        draw,
                        rect.scaled(scale),
                        crate::display::SQUARE,
                        clip_id,
                        style.bg,
                    );
                }
            }
            Leaf::Line {
                points,
                width,
                dash,
            } => {
                let origin = Vec2::new(rect.x, rect.y);
                let quads = &mut self.display.quads;
                // A pattern too fine to be one draws solid.
                let cut = dash.is_some_and(|d| {
                    push_marks(quads, origin, points, width, d, style.bg, clip_id, scale)
                });
                if !cut {
                    push_segments(quads, origin, points, width, style.bg, clip_id, scale);
                }
            }
            Leaf::Path {
                ops,
                rule,
                stroke_w,
                dash,
                hash,
                angle,
                animating,
            } => {
                let px = rect.scaled(scale);
                let mask = match angle {
                    // The mask covers the node's box at physical scale, a
                    // pixel over for the ramp, and is drawn on whole
                    // pixels with the box's fractional offset baked in at
                    // the nearest quarter — the bins a glyph is keyed on
                    // — so the quad never resamples it.
                    None => {
                        let bin_of = |f: f32| -> (f32, u8) {
                            let b = (f * 4.0).round() as u8;
                            if b >= 4 { (1.0, 0) } else { (0.0, b) }
                        };
                        let (fx, fy) = (px.x.floor(), px.y.floor());
                        let (cx, bx) = bin_of(px.x - fx);
                        let (cy, by) = bin_of(px.y - fy);
                        MaskAt {
                            at: Rect::new(
                                fx + cx,
                                fy + cy,
                                (px.w.ceil() + 1.0).max(1.0),
                                (px.h.ceil() + 1.0).max(1.0),
                            ),
                            bin: (bx, by),
                            off: Vec2::new(f32::from(bx) * 0.25, f32::from(by) * 0.25),
                            angle: 0.0,
                        }
                    }
                    // A turning path's box is the square about its pivot
                    // (ADR 0041): the mask is that square on an even
                    // number of pixels with the pivot at its centre, the
                    // centre on a whole pixel, so the quad turns about
                    // its own middle and, at no angle, is texel for texel.
                    Some(angle) => {
                        let side = 2.0 * (px.w * 0.5).ceil() + 2.0;
                        let (cx, cy) = ((px.x + px.w * 0.5).round(), (px.y + px.h * 0.5).round());
                        MaskAt {
                            at: Rect::new(cx - side * 0.5, cy - side * 0.5, side, side),
                            bin: crate::path::TURNED_BIN,
                            off: Vec2::new((side - px.w) * 0.5, (side - px.h) * 0.5),
                            angle,
                        }
                    }
                };
                if style.bg.is_visible() {
                    self.paint_mask(
                        ops,
                        hash,
                        scale,
                        mask,
                        crate::path::MaskPaint::Fill(rule),
                        style.bg,
                        clip_id,
                        animating,
                    );
                }
                if stroke_w > 0.0 && style.border_color.is_visible() {
                    self.paint_mask(
                        ops,
                        hash,
                        scale,
                        mask,
                        match dash {
                            Some(cut) => crate::path::MaskPaint::Dashed(
                                stroke_w * scale,
                                crate::line::Cut {
                                    lens: cut.lens.map(|l| l * scale),
                                    offset: cut.offset * scale,
                                    width: cut.width * scale,
                                },
                            ),
                            None => crate::path::MaskPaint::Stroke(stroke_w * scale),
                        },
                        style.border_color,
                        clip_id,
                        animating,
                    );
                }
            }
        }
    }

    /// One mask quad of a path: from the atlas when the mask fits it and
    /// the path is still, from a texture of its own otherwise (ADR 0040,
    /// decisions 6–8), turned by the quad when the path turns (ADR 0041).
    #[allow(clippy::too_many_arguments)]
    fn paint_mask(
        &mut self,
        ops: &[crate::path::PathOp],
        hash: u64,
        scale: f32,
        mask: MaskAt,
        paint: crate::path::MaskPaint,
        color: Color,
        clip_id: ClipId,
        animating: bool,
    ) {
        let MaskAt {
            mut at,
            bin,
            off,
            angle,
        } = mask;
        let (w, h) = (at.w as u32, at.h as u32);
        // A departing path was sized at its last live scale. A change
        // of display can put the ghost over the texture limit.
        if w.max(h) > crate::path::MAX_MASK_SIDE {
            return;
        }
        let key = crate::path::mask_key(hash, scale, bin, paint);
        let texels = u64::from(w) * u64::from(h);
        let slot = if animating || texels >= crate::path::MAX_ATLAS_MASK_TEXELS {
            None
        } else {
            self.atlas.get_or_insert_path(key, w, h, || {
                crate::path::rasterize_at(ops, scale, off, w, h, paint)
            })
        };
        let (kind, uv) = match slot {
            Some(slot) => (QuadKind::GlyphMask, [slot.x, slot.y, slot.w, slot.h]),
            None => {
                let tex = self.path_tex.get_or_make(
                    key,
                    (w, h),
                    bin == crate::path::TURNED_BIN,
                    self.frame_no,
                    self.session.id(),
                    || crate::path::rasterize_at(ops, scale, off, w, h, paint),
                );
                let (w, h) = (tex.w, tex.h);
                at.x += tex.inset.0 as f32;
                at.y += tex.inset.1 as f32;
                at.w = w as f32;
                at.h = h as f32;
                let index = self.display.textures.len() as u32;
                self.display.textures.push(crate::display::TextureDraw {
                    id: tex.id,
                    uv: [0, 0, w, h],
                });
                self.display
                    .texture_pixels
                    .push(crate::display::TexturePixels {
                        width: w,
                        height: h,
                        rev: 0,
                        rgba: tex.rgba.clone(),
                    });
                (QuadKind::Texture, [index, 0, 0, 0])
            }
        };
        self.display.quads.push(Quad {
            rect: at,
            color,
            border_color: Color::TRANSPARENT,
            radius: crate::display::SQUARE,
            border_w: 0.0,
            // A mask has no blur; the slot carries its turn, in radians
            // about the quad's centre, 0 for none (ADR 0041, decision 4).
            blur: angle,
            kind,
            clip: clip_id,
            uv,
        });
    }
}

/// Where one path's masks go: the quad in physical px, on whole pixels;
/// the bin its masks are keyed under; where the node's box begins inside
/// the mask; and the quad's turn in radians.
#[derive(Clone, Copy)]
struct MaskAt {
    at: Rect,
    bin: (u8, u8),
    off: Vec2,
    angle: f32,
}

/// An `over_siblings` subtree waiting for the walk to leave its parent
/// (`Core::flush_over_siblings`).
struct Deferred {
    /// Where the parent's subtree ends: the index the subtree paints at.
    end: u32,
    parent: u32,
    node: u32,
}

/// What a late paint writes into, borrowed from `emit_frame`'s locals.
struct Walk<'a> {
    hits: &'a mut HitWriter,
    scroll_regions: &'a mut Vec<ScrollRegion>,
    replay: &'a mut Replay,
    any_ghost: bool,
    no_clip: ClipId,
    scale: f32,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Paint {
    /// The rect of the clip the node was emitted under, logical px, in
    /// framebuffer space: what its hit and scroll regions are cut by. The
    /// whole clip — its radii, its turn, its inner clip (ADR 0043) — is
    /// 92 bytes and almost nothing reads it, so it is not carried:
    /// the painter reads the scaled entry `clip_id` names out of the
    /// display list, and the rare paths that want the logical clip look
    /// it up by node. Carrying it cost every node of every frame a copy
    /// and a rescale (`frame_10k_rects` +6% when it was).
    clip_rect: Rect,
    /// The clip, scaled and interned: what the node's quads name.
    clip_id: ClipId,
    scale: f32,
    /// Multiplied into the alpha of every quad the node emits.
    opacity: f32,
}

/// As much of the previous frame's paint order as a departure needs to
/// keep its place (see `depart::Place`): the layer each node painted in,
/// and for the in-flow layer the next node at or after each index that
/// this frame still declares. Built once per frame that has a departure,
/// from the previous tree and the stack as that frame left it.
struct PaintOrder {
    /// The previous tree's float roots, by node: `NIL` in flow.
    float_root: Vec<u32>,
    /// By previous-tree index: the next live in-flow node at or after it;
    /// one past the end reads `NIL`.
    next_live: Vec<u32>,
    /// This frame's keys.
    live: FxHashSet<Key>,
    /// This frame's float roots, by key.
    roots: FxHashSet<Key>,
}

impl PaintOrder {
    fn of(prev: &Tree, tree: &Tree) -> Self {
        let n = prev.len();
        let live: FxHashSet<Key> = tree.keys.iter().copied().collect();
        let roots: FxHashSet<Key> = (0..tree.len())
            .filter(|&i| tree.opens_layer(i))
            .map(|i| tree.keys[i])
            .collect();
        let mut float_root = vec![NIL; n];
        for i in 0..n {
            let parent = prev.parent[i];
            // The live pass's rule (`Tree::opens_layer`): a stroke in its
            // parent's box painted in the parent's layer, so a departing
            // one keeps its place there.
            float_root[i] = if prev.opens_layer(i) {
                i as u32
            } else if parent != NIL {
                float_root[parent as usize]
            } else {
                NIL
            };
        }
        let mut next_live = vec![NIL; n + 1];
        for j in (0..n).rev() {
            next_live[j] = next_live[j + 1];
            if float_root[j] == NIL && live.contains(&prev.keys[j]) {
                next_live[j] = j as u32;
            }
        }
        Self {
            float_root,
            next_live,
            live,
            roots,
        }
    }

    /// The place the subtree rooted at `root` of the previous frame painted
    /// in: its layer, and what was painted right after it there that is
    /// still here. `stack` is the previous frame's float stack, bottom to
    /// top — where a departing float finds the layer that was over it.
    fn place(&self, prev: &Tree, root: usize, stack: &[(Key, u32)]) -> Place {
        let end = prev.subtree_end(root);
        let layer = self.float_root[root];
        if layer == NIL {
            let after = self.next_live[end];
            return Place::InFlow {
                before: (after != NIL).then(|| prev.keys[after as usize]),
            };
        }
        if layer as usize != root {
            // Inside a float: the next live node of the same layer, found
            // by a scan bounded by that layer's subtree — a departure is
            // rare and a float is small.
            let layer_end = prev.subtree_end(layer as usize);
            let before = (end..layer_end)
                .find(|&j| self.float_root[j] == layer && self.live.contains(&prev.keys[j]))
                .map(|j| prev.keys[j]);
            return Place::InLayer {
                layer: prev.keys[layer as usize],
                before,
            };
        }
        // A float root: under the first layer above it in the stack that
        // is still a float this frame.
        let key = prev.keys[root];
        let at = stack.iter().position(|&(k, _)| k == key);
        let before = at.and_then(|at| {
            stack[at + 1..]
                .iter()
                .map(|&(k, _)| k)
                .find(|k| self.roots.contains(k))
        });
        Place::Layer { before }
    }
}

/// One [`QuadKind::Segment`] per straight piece of a stroke: `points` are
/// relative to `origin` (the node's box, logical px) and `width` is
/// logical; everything on the quad is physical. The rect is the piece's
/// bounding box padded by half the width plus two logical px, so the
/// backend's edge ramp is never cut by the quad's own edge, and the
/// endpoints ride in `uv` (see [`Quad::segment_ends`]).
///
/// Kept out of line on purpose: inlined into `emit_node`,
/// whose size moves with every prop a hit region grows, the loop's carried
/// point lost its register to the stack once the drop-zone commit tipped
/// the allocator — a store and a reload on every segment, +10% on
/// `frame_1k_curves`. On its own the loop keeps every value in a register.
#[inline(never)]
fn push_segments(
    quads: &mut Vec<Quad>,
    origin: Vec2,
    points: &[Vec2],
    width: f32,
    color: Color,
    clip_id: ClipId,
    scale: f32,
) {
    let pad = crate::line::pad(width) * scale;
    let w = width.max(0.0) * scale;
    for pair in points.windows(2) {
        let a = Vec2::new(
            (origin.x + pair[0].x) * scale,
            (origin.y + pair[0].y) * scale,
        );
        let b = Vec2::new(
            (origin.x + pair[1].x) * scale,
            (origin.y + pair[1].y) * scale,
        );
        let (x0, x1) = (a.x.min(b.x) - pad, a.x.max(b.x) + pad);
        let (y0, y1) = (a.y.min(b.y) - pad, a.y.max(b.y) + pad);
        quads.push(Quad {
            rect: Rect::new(x0, y0, x1 - x0, y1 - y0),
            color,
            border_color: Color::TRANSPARENT,
            radius: crate::display::SQUARE,
            border_w: w,
            blur: 0.0,
            kind: QuadKind::Segment,
            clip: clip_id,
            uv: Quad::segment_uv([a.x, a.y, b.x, b.y]),
        });
    }
}

/// A dashed stroke's quads: one [`QuadKind::Segment`] per mark per
/// piece it lies on, as [`push_segments`] makes one per piece — a mark is
/// a short stroke, round caps and all, so a backend that draws a line
/// draws a dashed one (backlog V2). False, with nothing pushed, for a
/// pattern the caller draws solid: a mark and its gap under a physical
/// pixel together, or
/// more marks than [`crate::line::MAX_MARKS`].
///
/// Its own function, and never inlined, for the reason `push_segments`
/// is: nothing of the rare path belongs in `emit_node`.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn push_marks(
    quads: &mut Vec<Quad>,
    origin: Vec2,
    points: &[Vec2],
    width: f32,
    cut: crate::line::Cut,
    color: Color,
    clip_id: ClipId,
    scale: f32,
) -> bool {
    let pad = crate::line::pad(width) * scale;
    let w = width.max(0.0) * scale;
    cut.marks(points, 1.0 / scale, |from, to| {
        let a = Vec2::new((origin.x + from.x) * scale, (origin.y + from.y) * scale);
        let b = Vec2::new((origin.x + to.x) * scale, (origin.y + to.y) * scale);
        let (x0, x1) = (a.x.min(b.x) - pad, a.x.max(b.x) + pad);
        let (y0, y1) = (a.y.min(b.y) - pad, a.y.max(b.y) + pad);
        quads.push(Quad {
            rect: Rect::new(x0, y0, x1 - x0, y1 - y0),
            color,
            border_color: Color::TRANSPARENT,
            radius: crate::display::SQUARE,
            border_w: w,
            blur: 0.0,
            kind: QuadKind::Segment,
            clip: clip_id,
            uv: Quad::segment_uv([a.x, a.y, b.x, b.y]),
        });
    })
}

/// The drop shadow behind one node, in physical pixels. The quad is the
/// shadow's own shape — the node's rect moved by `dx`/`dy` and grown by
/// `spread` — inflated by `blur` on every side, because that is how far
/// the blurred edge reaches; the backend insets by `blur` again to find
/// the shape. Radii grow with the spread so a rounded box keeps its
/// silhouette instead of sprouting corners. Never inlined: in
/// `emit_node` its arithmetic took two more saved float registers for
/// every node, shadow or not.
#[inline(never)]
fn shadow_quad(style: &crate::spec::VisualStyle, rect: Rect, clip_id: ClipId, scale: f32) -> Quad {
    let sh = style.shadow;
    let blur = sh.blur.max(0.0);
    let shadow = shadow_rect(style, rect, scale);
    // The node's own box, where its background is drawn (`paint_box`),
    // knocked out of the shadow so a translucent or faded node shows what
    // is under it rather than its shadow, as CSS's `box-shadow` does.
    // Its rect as insets in `uv`, its radii in the two colour and width
    // fields a shadow does not otherwise use (`Quad::shadow_knockout`).
    let node = rect_px(rect, scale, style.pixel_snap);
    let uv = Quad::shadow_knockout_uv(shadow, node);
    let [tl, tr, br, bl] = style.radius.map(|r| r.max(0.0) * scale);
    Quad {
        rect: shadow,
        color: sh.color,
        border_color: Color {
            r: tl,
            g: tr,
            b: br,
            a: 0.0,
        },
        radius: style.radius.map(|r| (r + sh.spread).max(0.0) * scale),
        border_w: bl,
        blur: blur * scale,
        kind: QuadKind::Shadow,
        clip: clip_id,
        uv,
    }
}

/// Physical extent shared by shadow emission and cycle visibility.
fn shadow_rect(style: &crate::spec::VisualStyle, rect: Rect, scale: f32) -> Rect {
    let sh = style.shadow;
    let blur = sh.blur.max(0.0);
    let shape = Rect::new(
        rect.x + sh.dx - sh.spread,
        rect.y + sh.dy - sh.spread,
        (rect.w + 2.0 * sh.spread).max(0.0),
        (rect.h + 2.0 * sh.spread).max(0.0),
    );
    if style.pixel_snap {
        // Snapped with its box, so it stays under it; the blur around it.
        let s = shape.scaled(scale).on_pixels();
        let b = blur * scale;
        Rect::new(s.x - b, s.y - b, s.w + 2.0 * b, s.h + 2.0 * b)
    } else {
        Rect::new(
            (shape.x - blur) * scale,
            (shape.y - blur) * scale,
            (shape.w + 2.0 * blur) * scale,
            (shape.h + 2.0 * blur) * scale,
        )
    }
}

/// A box's rect in physical px as its background is drawn: scaled, and
/// on whole pixels when it asked (`pixelSnap`).
fn rect_px(rect: Rect, scale: f32, snap: bool) -> Rect {
    let px = rect.scaled(scale);
    if snap { px.on_pixels() } else { px }
}

/// A node's `backdrop_blur` (backlog F129): one [`QuadKind::Backdrop`]
/// over the box, rounded and clipped as its background is, `blur` the
/// radius in physical px and the group opacity in `color.a` — how much of
/// the blurred picture replaces the sharp one. Pushed before the node's
/// own quads, so it is not in the run their fade multiplies; it carries
/// the opacity itself.
#[cold]
#[inline(never)]
fn backdrop_quad(
    quads: &mut Vec<Quad>,
    rect: Rect,
    style: &crate::spec::VisualStyle,
    paint: &Paint,
    radius: f32,
) {
    let px = rect.scaled(paint.scale);
    if px.w <= 0.0 || px.h <= 0.0 || paint.opacity <= 0.0 {
        return;
    }
    quads.push(Quad {
        rect: if style.pixel_snap { px.on_pixels() } else { px },
        color: Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: paint.opacity.min(1.0),
        },
        border_color: Color::TRANSPARENT,
        radius: style.radius.map(|r| r * paint.scale),
        border_w: 0.0,
        blur: radius * paint.scale,
        kind: QuadKind::Backdrop,
        clip: paint.clip_id,
        uv: [0; 4],
    });
}

/// Multiplies a group opacity into a run of quads. Alpha only: every quad
/// kind reads `color.a` as its coverage, so one multiply fades a
/// background, a border, a glyph and an image alike.
fn fade(quads: &mut [Quad], opacity: f32) {
    for q in quads {
        q.color.a *= opacity;
        q.border_color.a *= opacity;
    }
}

/// Whether node `i`'s quads were pushed from the retained-paint cache
/// (F284), and so [`Core`]'s `emit_node` skips `paint_box` for it. A free
/// function taking the fields it needs, as `painter!` splits them, rather
/// than a method on `Core`: the node's `leaf` holds borrows of the stroke
/// and path stores that must stay live beside it, and `&mut self` would
/// end them. Only a node the frame recorded as a profitable candidate is
/// asked for its text stamp.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn paint_reuse(
    cache: &mut super::paint_reuse::PaintReuse,
    text: &mut crate::text::TextSystem,
    atlas_stamp: u64,
    display: &mut crate::display::DisplayList,
    tree_key: Key,
    i: usize,
    rect: Rect,
    style: crate::spec::VisualStyle,
    paint: Paint,
    tid: Option<crate::tree::TextId>,
) -> bool {
    let content = tid
        .and_then(|t| text.paint_stamp(t, rect.w, atlas_stamp))
        .map(super::paint_reuse::Content::Text);
    let clip = display.clips[paint.clip_id as usize];
    cache.reuse(
        i,
        tree_key,
        rect,
        &style,
        paint,
        clip,
        content,
        &mut display.quads,
    )
}

/// The thumb of a scrollbar along `axis`, inset from the far edge of the
/// scroller's `rect`, `w` thick, and its length along the track: the
/// track's share of the content that is visible, never shorter than
/// `SCROLLBAR_MIN`, placed by how far the content has scrolled. One
/// geometry for both bars — the Y bar and the X bar were the same thirty
/// lines with the axes swapped.
fn thumb_along(
    axis: ScrollAxis,
    rect: Rect,
    track: Rect,
    max: f32,
    offset: f32,
    w: f32,
) -> (Rect, f32) {
    let t = (offset / max).clamp(0.0, 1.0);
    match axis {
        ScrollAxis::Y => {
            let bar = (track.h * rect.h / (rect.h + max)).max(SCROLLBAR_MIN);
            let thumb = Rect::new(
                rect.x + rect.w - w - SCROLLBAR_INSET,
                track.y + t * (track.h - bar),
                w,
                bar,
            );
            (thumb, bar)
        }
        ScrollAxis::X => {
            let bar = (track.w * rect.w / (rect.w + max)).max(SCROLLBAR_MIN);
            let thumb = Rect::new(
                track.x + t * (track.w - bar),
                rect.y + rect.h - w - SCROLLBAR_INSET,
                bar,
                w,
            );
            (thumb, bar)
        }
    }
}

/// One in-flow child of a table as its rules read it: its box, and for a
/// row (`layout::is_table_row`) its in-flow cells' boxes.
struct RuledChild {
    rect: Rect,
    // Offset in the common cell buffer, absent on a spanning heading.
    start: Option<usize>,
}

#[derive(Default)]
pub(super) struct RuleScratch {
    children: Vec<RuledChild>,
    cells: Vec<Rect>,
    lines: Vec<Rect>,
}

impl RuleScratch {
    fn clear(&mut self) {
        self.children.clear();
        self.cells.clear();
        self.lines.clear();
    }

    fn child(&mut self, rect: Rect, row: bool) {
        self.children.push(RuledChild {
            rect,
            start: row.then_some(self.cells.len()),
        });
    }
}

/// The rules of a table at `rect` over its in-flow `children`, `rule_w` thick
/// (1 when not positive):
///
/// - across, one down the middle of each gap between two in-flow
///   children, the content box wide;
/// - down, one down the middle of each gap between the columns of the
///   row with the most cells, over each run of consecutive rows — from
///   the run's first row's top to its last row's bottom.
///
/// A child that is no row — a heading text beside the rows, a `column`
/// section wrapping a heading over a row — is laid out across the
/// table and has no cells, and is ruled as a row spanning every column,
/// the way a `colspan` cell of a ruled HTML table is: a rule above and
/// below it as between rows, and the column rules stop at its edges
/// instead of crossing it. A table with no row has no grid to rule.
fn rule_lines(
    rect: Rect,
    pad: crate::geom::Edges,
    rule_w: f32,
    rules: &mut RuleScratch,
) -> &[Rect] {
    let w = if rule_w > 0.0 { rule_w } else { 1.0 };
    let RuleScratch {
        children,
        cells,
        lines,
    } = rules;
    // Each row ends at the next row's start. Walking backwards keeps
    // the last widest row on ties, including across spanning headings.
    let mut end = cells.len();
    let mut widest: Option<&[Rect]> = None;
    for start in children.iter().rev().filter_map(|child| child.start) {
        let row = &cells[start..end];
        if widest.is_none_or(|old| row.len() > old.len()) {
            widest = Some(row);
        }
        end = start;
    }
    let Some(widest) = widest else { return lines };
    for pair in children.windows(2) {
        let (a, b) = (pair[0].rect, pair[1].rect);
        let y = (a.y + a.h + b.y) / 2.0;
        let x = rect.x + pad.l;
        lines.push(Rect::new(x, y - w / 2.0, rect.w - pad.l - pad.r, w));
    }
    let mut run = 0usize;
    while run < children.len() {
        if children[run].start.is_none() {
            run += 1;
            continue;
        }
        let mut end = run;
        while end + 1 < children.len() && children[end + 1].start.is_some() {
            end += 1;
        }
        let (top, last) = (children[run].rect.y, children[end].rect);
        let bottom = last.y + last.h;
        for pair in widest.windows(2) {
            let x = (pair[0].x + pair[0].w + pair[1].x) / 2.0;
            lines.push(Rect::new(x - w / 2.0, top, w, bottom - top));
        }
        run = end + 1;
    }
    lines
}

/// Pushes a table's `lines` in `color`, faded by `paint`'s opacity, under
/// `clip_id`. On whole pixels, so a 1 px rule is one crisp pixel line at
/// any scale.
fn push_rules(
    display: &mut DisplayList,
    lines: &[Rect],
    color: Color,
    paint: &Paint,
    clip_id: ClipId,
) {
    let color = Color {
        a: color.a * paint.opacity,
        ..color
    };
    for line in lines {
        display.quads.push(Quad {
            rect: line.scaled(paint.scale).on_pixels(),
            color,
            border_color: Color::TRANSPARENT,
            radius: [0.0; 4],
            border_w: 0.0,
            blur: 0.0,
            kind: QuadKind::Solid,
            clip: clip_id,
            uv: [0; 4],
        });
    }
}

fn scrollbar_quad(bar: Rect, scale: f32, clip_id: ClipId, color: Color) -> Quad {
    Quad {
        rect: bar.scaled(scale),
        color,
        border_color: Color::TRANSPARENT,
        radius: [bar.w.min(bar.h) / 2.0 * scale; 4],
        border_w: 0.0,
        blur: 0.0,
        kind: QuadKind::Solid,
        clip: clip_id,
        uv: [0; 4],
    }
}

/// Bind the whole resolved sheet for a fragment or a sprite buffer.
fn sheet_image(
    display: &mut DisplayList,
    id: crate::ImageId,
    entry: &crate::resources::ImageEntry,
    slot: Option<crate::atlas::GlyphSlot>,
) -> crate::FragmentImage {
    match slot {
        Some(slot) => crate::FragmentImage::Atlas([slot.x, slot.y, slot.w, slot.h]),
        None => {
            let uv = [0, 0, entry.width, entry.height];
            crate::FragmentImage::Texture {
                index: texture_uv(display, id, entry, uv)[0],
                uv,
            }
        }
    }
}

/// Register a standalone texture crop and pin the pixels for this frame.
fn texture_uv(
    display: &mut DisplayList,
    id: crate::ImageId,
    entry: &crate::resources::ImageEntry,
    uv: [u32; 4],
) -> [u32; 4] {
    let index = display.textures.len() as u32;
    display
        .textures
        .push(crate::display::TextureDraw { id, uv });
    display.texture_pixels.push(crate::display::TexturePixels {
        width: entry.width,
        height: entry.height,
        rev: entry.rev,
        rgba: entry.rgba.clone(),
    });
    [index, 0, 0, 0]
}

/// One `fragment` node's quad, live or ghost.
///
/// The handle is resolved first: a removed or foreign one draws nothing,
/// which is the documented fallback for every resource kind, and the
/// lookup is what records the `foreign-resource` warning. The quad carries
/// the node's own rect, radii and clip — a fragment rounds and clips like
/// a solid — and an opaque white `color`, whose alpha the group-opacity
/// pass then multiplies into; the shader reads that alpha and nothing else
/// of the colour, because a fragment returns its own.
#[allow(clippy::too_many_arguments)]
/// Resolves the `fit` row: the rect the pixels paint into (logical px)
/// and the texel rect of the image they come from. `fill` stretches the
/// whole image to the box; `contain` shrinks the painted rect to the
/// image's aspect, centred; `cover` keeps the box and crops the texels,
/// centred. A zero-sized image or box falls back to
/// `fill`, which paints nothing visible either way.
pub(crate) fn fit_image(
    fit: crate::resources::ImageFit,
    rect: Rect,
    image: Size,
    texels: [u32; 4],
) -> (Rect, [u32; 4]) {
    use crate::resources::ImageFit;
    if image.w <= 0.0 || image.h <= 0.0 || rect.w <= 0.0 || rect.h <= 0.0 {
        return (rect, texels);
    }
    let box_aspect = rect.w / rect.h;
    let image_aspect = image.w / image.h;
    match fit {
        ImageFit::Fill => (rect, texels),
        ImageFit::Contain => {
            let (w, h) = if image_aspect > box_aspect {
                (rect.w, rect.w / image_aspect)
            } else {
                (rect.h * image_aspect, rect.h)
            };
            (
                Rect::new(
                    rect.x + (rect.w - w) * 0.5,
                    rect.y + (rect.h - h) * 0.5,
                    w,
                    h,
                ),
                texels,
            )
        }
        ImageFit::Cover => {
            // Whole texels: a crop is a rect on the texture, and a
            // half-texel edge would sample the neighbour.
            let (w, h) = if image_aspect > box_aspect {
                ((image.h * box_aspect).round().max(1.0), image.h)
            } else {
                (image.w, (image.w / box_aspect).round().max(1.0))
            };
            let x = ((image.w - w) * 0.5).floor();
            let y = ((image.h - h) * 0.5).floor();
            (
                rect,
                [
                    texels[0] + x as u32,
                    texels[1] + y as u32,
                    w as u32,
                    h as u32,
                ],
            )
        }
    }
}

/// One fragment quad and its side entry: the draw, the source a backend
/// compiles, and the colour the function reads as `in.color` — white for
/// a `fragment`, the fill for a `polygon`.
///
/// A draw naming an `image` resolves it here, where the window's atlas
/// is: an atlas-backed image goes into the atlas as an `image` node's
/// would and the draw carries its slot; a texture-backed one takes an
/// entry of the texture side list — the same entry an `image` node of it
/// would — and the draw carries the index, so the backend binds that
/// texture for this one quad as it does for a texture quad. An image
/// handle that is not live draws nothing, the fallback every resource
/// kind has, and the lookup is what records a foreign one.
#[allow(clippy::too_many_arguments)]
fn push_fragment(
    display: &mut DisplayList,
    atlas: &mut GlyphAtlas,
    resources: &crate::resources::Resources,
    draw: crate::fragment::Draw,
    rect: Rect,
    radius: [f32; 4],
    clip_id: ClipId,
    color: Color,
) {
    let Some(source) = resources.fragment(draw.id) else {
        return;
    };
    let image = match draw.image {
        None => crate::display::FragmentImage::None,
        Some(id) => {
            let Some(entry) = resources.image(id) else {
                return;
            };
            let slot = match entry.backing {
                crate::resources::ImageBacking::Atlas => {
                    atlas.get_or_insert_image(id, entry.width, entry.height, &entry.rgba)
                }
                crate::resources::ImageBacking::Texture => None,
            };
            sheet_image(display, id, entry, slot)
        }
    };
    let index = display.fragments.len() as u32;
    display.fragments.push(crate::display::FragmentDraw {
        id: draw.id,
        params: draw.params,
        image,
    });
    display.fragment_sources.push(source.clone());
    display.quads.push(Quad {
        rect,
        // White on a `fragment` — the function returns its own colour and
        // reads this as `in.color` if it wants one — and the fill on a
        // `polygon`; `a` is the fill's alpha times the group opacity, which
        // the fade pass multiplies in after the node's quads are pushed.
        color,
        border_color: Color::TRANSPARENT,
        radius,
        border_w: 0.0,
        blur: 0.0,
        kind: QuadKind::Fragment,
        clip: clip_id,
        uv: [index, 0, 0, 0],
    });
}

/// The box's own solid, at `solid`, gives its border to a ring pushed
/// after what the box drew over it, and keeps the background (backlog
/// RG152). Out of `paint_box`: a bordered picture is rare.
#[cold]
#[inline(never)]
fn ring_over_content(quads: &mut Vec<Quad>, solid: Option<usize>) {
    let Some(at) =
        solid.filter(|&at| quads[at].kind == QuadKind::Solid && quads[at].border_w > 0.0)
    else {
        return;
    };
    let ring = Quad {
        color: Color::TRANSPARENT,
        ..quads[at]
    };
    quads[at].border_w = 0.0;
    quads[at].border_color = Color::TRANSPARENT;
    quads.push(ring);
}

/// The floats under a `floats_in_order` node, put in tree order where the
/// stack has them (ADR 0053): each group — the float roots whose
/// outermost such ancestor is one node — goes where its lowest member
/// was, in tree order, and whatever else lay between its members moves up
/// over it, in the order it had. A float under such a node is in its
/// group however deep; the hover hint the core floats for a `tooltip`,
/// and anything inside one, is not, and keeps the stack's rule.
///
/// What it moves only ever goes down, to the group's lowest place: a
/// nested float the stack put over the float it is in stays over it,
/// and so does a float the group is in stay under it. The stack is
/// written back, so the next frame's steady check reads this order; a
/// frame whose order already is this one — the steady case — refills
/// `groups` and checks, with no allocation.
fn group_in_tree_order(
    tree: &Tree,
    roots: &[u32],
    order: &mut Vec<u32>,
    stack: &mut Vec<(Key, u32)>,
    groups: &mut Vec<u32>,
) {
    let is_hint = |i: u32| tree.specs[i as usize].access().hint;
    groups.clear();
    groups.extend(roots.iter().map(|&r| {
        let mut group = NIL;
        if !is_hint(r) {
            let mut a = tree.parent[r as usize];
            while a != NIL && !is_hint(a) {
                if tree.specs[a as usize].floats_in_order {
                    group = a;
                }
                a = tree.parent[a as usize];
            }
            if a != NIL {
                group = NIL; // inside a hint
            }
        }
        group
    }));
    // Roots are in tree order, so a rank is a search away.
    let rank_of = |r: u32| roots.binary_search(&r).expect("a root this frame") as u32;
    // A group's members are one run of its subtree's range in tree order:
    // count the groups there, then the runs in the order the stack left.
    let mut distinct = 0usize;
    let mut last = NIL;
    for &g in groups.iter() {
        if g != NIL && g != last {
            distinct += 1;
            last = g;
        }
    }
    if distinct == 0 {
        return;
    }
    let mut runs = 0usize;
    let mut sorted = true;
    let (mut prev_group, mut prev_rank) = (NIL, 0u32);
    for &r in order.iter() {
        let rank = rank_of(r);
        let g = groups[rank as usize];
        if g != NIL {
            if g != prev_group {
                runs += 1;
            } else if rank < prev_rank {
                sorted = false;
                break;
            }
        }
        (prev_group, prev_rank) = (g, rank);
    }
    if sorted && runs == distinct {
        return;
    }
    let mut out: Vec<u32> = Vec::with_capacity(order.len());
    let mut placed: Vec<u32> = Vec::new();
    for &r in order.iter() {
        let g = groups[rank_of(r) as usize];
        if g == NIL {
            out.push(r);
        } else if !placed.contains(&g) {
            placed.push(g);
            out.extend(
                roots
                    .iter()
                    .zip(groups.iter())
                    .filter(|&(_, &m)| m == g)
                    .map(|(&m, _)| m),
            );
        }
    }
    stack.clear();
    stack.extend(out.iter().map(|&r| (tree.keys[r as usize], rank_of(r))));
    *order = out;
}

/// Node `k`'s position as layout put it, before the slides
/// `ease_positions` has applied so far this frame: `p` less every subtree
/// shift that held it.
fn laid(p: Vec2, k: usize, moved: &[(usize, usize, Vec2)]) -> Vec2 {
    moved
        .iter()
        .filter(|(s, e, _)| (*s..*e).contains(&k))
        .fold(p, |p, (_, _, d)| Vec2::new(p.x - d.x, p.y - d.y))
}
