//! Conservative layout retention for frames containing replayed content
//! (F284). Reuse a whole supported layout or one independently sized
//! panel in a mixed frame. Both paths validate the layout declarations
//! and text inputs. Frame-dependent state still updates normally.

use super::*;
use crate::spec::{LayoutSpec, Sizing};
use crate::text::LayoutTextCache;
use std::ops::Range;

// Bound retained memory independently of an app's largest fresh tree.
const MAX_NODES: usize = 4096;
const NO_PAINT: u16 = u16::MAX;
const _: () = assert!(MAX_NODES < NO_PAINT as usize);

#[derive(Clone, Copy, PartialEq)]
struct Context {
    viewport: Size,
    scale: f32,
    host_area: Rect,
    menu_edge: f32,
    fonts: u64,
    weights: u64,
}

#[derive(Clone, Copy, PartialEq)]
struct Input {
    key: Key,
    parent: u32,
    content: NodeContent,
    layout: LayoutSpec,
}

pub(super) enum Reuse {
    Miss,
    Whole,
    Panel(Range<usize>),
}

#[derive(Default)]
pub(super) struct LayoutReuse {
    pub(super) replayed: bool,
    pub(super) refilled: bool,
    pub(super) used: bool,
    /// Largest standalone fixed panel replayed in this build.
    pub(super) candidate: Option<Range<usize>>,
    /// Cached node range. None denotes the existing whole-frame path.
    panel: Option<Range<usize>>,
    last_origin: Option<Vec2>,
    pub(super) paint: super::paint_reuse::PaintReuse,
    paint_slots: Vec<u16>,
    paint_count: usize,
    context: Option<Context>,
    valid: bool,
    inputs: Vec<Input>,
    layouts: Vec<LayoutSpec>,
    size: Vec<Size>,
    pos: Vec<Vec2>,
    scroll_max: Vec<Vec2>,
    line: Vec<u32>,
    baseline: Vec<f32>,
    text: LayoutTextCache,
}

impl LayoutReuse {
    pub(super) fn paint_slot(&self, i: usize) -> Option<usize> {
        let slot = if let Some(panel) = &self.panel {
            if !panel.contains(&i) {
                return None;
            }
            self.paint_slots[i - panel.start]
        } else {
            self.paint_slots[i]
        };
        (slot != NO_PAINT).then_some(slot as usize)
    }

    /// Answers whether this frame's nodes go through the retained-paint
    /// cache, and readies the cache for them (F284).
    pub(super) fn begin_paint(&mut self, positions: &[Vec2]) -> bool {
        // Quads include their absolute position and clip. Copying new runs
        // into the cache at every step of a moving panel costs more than
        // painting directly. Wait for a stationary frame before capturing.
        let origin = self.panel.as_ref().map(|p| positions[p.start]);
        let stationary = origin.is_none() || self.last_origin == origin;
        self.last_origin = origin;
        let enabled = self.valid && self.replayed && stationary && self.paint_count > 0;
        self.paint.begin(self.paint_count, enabled);
        enabled
    }

    fn clear(&mut self) {
        self.valid = false;
        self.context = None;
        self.panel = None;
        self.inputs.clear();
        self.layouts.clear();
        self.size.clear();
        self.pos.clear();
        self.scroll_max.clear();
        self.line.clear();
        self.baseline.clear();
        self.text.clear();
        self.paint_slots.clear();
        self.paint_count = 0;
    }
}

impl Core {
    pub(crate) fn note_layout_replay(&mut self, start: usize) {
        let cache = &mut self.layout_reuse;
        cache.replayed = true;
        let t = &self.tree;
        let end = t.len();
        // A small panel cannot pay for input checks. Do not turn every
        // list row into a candidate, or retain more than one panel.
        if end.saturating_sub(start) < 16
            || end > MAX_NODES
            || t.parent[start] != 0
            || t.next_sibling[start] != crate::tree::NIL
            || cache
                .candidate
                .as_ref()
                .is_some_and(|r| r.len() >= end - start)
        {
            return;
        }
        let l = &t.specs[start].layout;
        if matches!(t.content[start], NodeContent::Container)
            && matches!(l.width, Sizing::Fixed(_))
            && matches!(l.height, Sizing::Fixed(_))
        {
            cache.candidate = Some(start..end);
        }
    }

    // A memo can include host children and nested components. Verify the
    // final subtree boundary and contiguous text slots before slicing.
    fn panel_text(&self, nodes: &Range<usize>) -> Option<Range<usize>> {
        let t = &self.tree;
        if nodes.end > t.len()
            || t.subtree_end(nodes.start) != nodes.end
            || t.any_calc_bound
            || t.any_baseline
            || t.any_wrap
        {
            return None;
        }
        let mut texts = None;
        for node in &t.content[nodes.clone()] {
            if let NodeContent::Text(id) = node {
                let i = id.0 as usize;
                let r = texts.get_or_insert(i..i);
                if r.end != i {
                    return None;
                }
                r.end += 1;
            }
        }
        Some(texts.unwrap_or_default())
    }

    fn layout_cache_supported(&self) -> bool {
        let t = &self.tree;
        !t.is_empty()
            && t.len() <= MAX_NODES
            && self.dt_app.is_none()
            && !t.any_float
            && !t.any_table
            && !t.any_hidden
            && !t.any_slide
            && !t.any_moved
            && !t.any_offset_stop
            && !t.any_exit
            && !t.any_keep_room
            && t.ruled.is_empty()
            && t.content
                .iter()
                .all(|c| matches!(c, NodeContent::Container | NodeContent::Text(_)))
            && t.specs
                .iter()
                .all(|s| !s.layout.scroll_x && !s.layout.scroll_y && s.rules_ref().is_none())
            && self.text.layout_cacheable()
    }

    /// Called at exactly the old `layout::compute` boundary, after root
    /// and menu geometry are set, before any layout-dependent side effects.
    pub(super) fn reuse_layout(&mut self) -> Reuse {
        self.layout_reuse.used = false;
        let panel = if self.layout_reuse.refilled {
            self.layout_reuse.candidate.clone()
        } else {
            None
        };
        if !self.layout_reuse.replayed
            || (self.layout_reuse.refilled && panel.is_none())
            || !self.layout_cache_supported()
        {
            self.layout_reuse.clear();
            return Reuse::Miss;
        }
        let texts = panel.as_ref().and_then(|r| self.panel_text(r));
        if panel.is_some() && texts.is_none() {
            self.layout_reuse.clear();
            return Reuse::Miss;
        }
        let nodes = panel.clone().unwrap_or(0..self.tree.len());
        let context = Context {
            viewport: self.viewport,
            scale: self.scale,
            host_area: self.tree.host_area,
            menu_edge: self.tree.menu_edge,
            fonts: self.fonts_rev,
            weights: self.weights_rev,
        };
        let inputs = || {
            nodes.clone().map(|i| Input {
                key: self.tree.keys[i],
                parent: self.tree.parent[i],
                content: self.tree.content[i],
                layout: self.tree.specs[i].layout,
            })
        };
        let cache = &mut self.layout_reuse;
        if cache.context != Some(context) {
            cache.paint.invalidate();
        }
        if cache.valid
            && cache.context == Some(context)
            && cache.panel == panel
            && cache.inputs.len() == nodes.len()
            && inputs().eq(cache.inputs.iter().copied())
            && self.text.layout_cache_matches(&cache.text)
        {
            for (s, layout) in self.tree.specs[nodes.clone()]
                .iter_mut()
                .zip(&cache.layouts)
            {
                s.layout = *layout;
            }
            self.tree.size[nodes.clone()].copy_from_slice(&cache.size);
            if panel.is_none() {
                self.tree.pos.clone_from(&cache.pos);
                self.tree.scroll_max.clone_from(&cache.scroll_max);
                self.tree.line.clone_from(&cache.line);
                self.tree.baseline.clone_from(&cache.baseline);
            }
            self.text.layout_cache_restore(&cache.text);
            cache.used = true;
            return panel.map_or(Reuse::Whole, Reuse::Panel);
        }
        cache.valid = false;
        cache.context = Some(context);
        cache.panel = panel;
        cache.inputs.clear();
        cache.inputs.extend(inputs());
        self.text.layout_cache_inputs(&mut cache.text, texts);
        Reuse::Miss
    }

    /// Save compute's output, before reveal, easing, events or other
    /// frame-dependent work can change positions. Those still run on hits.
    pub(super) fn save_layout(&mut self) {
        let cache = &mut self.layout_reuse;
        if cache.context.is_none() {
            return;
        }
        let nodes = cache.panel.clone().unwrap_or(0..self.tree.len());
        cache.layouts.clear();
        cache
            .layouts
            .extend(self.tree.specs[nodes.clone()].iter().map(|s| s.layout));
        cache.size.clear();
        cache.size.extend_from_slice(&self.tree.size[nodes.clone()]);
        if cache.panel.is_none() {
            cache.pos.clone_from(&self.tree.pos);
            cache.scroll_max.clone_from(&self.tree.scroll_max);
            cache.line.clone_from(&self.tree.line);
            cache.baseline.clone_from(&self.tree.baseline);
        }
        self.text.layout_cache_save(&mut cache.text);
        // Paint entries include styles, clips and a retained run. Only
        // long text needs one. Every lookup still validates key and input.
        cache.paint_slots.clear();
        cache.paint_count = 0;
        for content in &self.tree.content[nodes] {
            let slot = if let NodeContent::Text(tid) = content
                && self.text.paint_cache_candidate(*tid)
            {
                cache.paint_count += 1;
                (cache.paint_count - 1) as u16
            } else {
                NO_PAINT
            };
            cache.paint_slots.push(slot);
        }
        cache.valid = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Color, FillAnswer, NodeSpec, TextStyle, Value};

    fn frame(
        core: &mut Core,
        width: f32,
        scale: f32,
        outside: &str,
        reference: bool,
    ) -> FillAnswer {
        let mut ui = core.frame(Size::new(width, 500.0), scale);
        ui.configure_root(NodeSpec::column().fill().gap(3.0));
        ui.text(outside, TextStyle::new(13.0));
        let answer = ui.memo("screen", &Value::Null, |ui| {
            ui.with(NodeSpec::column().grow_width().gap(2.0), |ui| {
                for i in 0..12 {
                    ui.with(
                        NodeSpec::row()
                            .grow_width()
                            .gap(8.0)
                            .pad(3.0)
                            .on_click(Value::Int(i))
                            .hover_bg(Color::hex(0x334455ff)),
                        |ui| {
                            ui.text(&format!("unit {i}"), TextStyle::new(13.0));
                            ui.text(
                                "the same shared text at several widths, with enough characters to reuse its emitted quad run",
                                TextStyle::new(12.0),
                            );
                        },
                    );
                }
                for width in [80.0, 160.0, 80.0] {
                    ui.with(NodeSpec::column().width(width), |ui| {
                        ui.text(
                            "the same shared text at several widths, with enough characters to reuse its emitted quad run",
                            TextStyle::new(12.0),
                        );
                    });
                }
            });
        });
        if reference {
            ui.core().layout_reuse.replayed = false;
        }
        ui.finish();
        answer
    }

    fn equal(a: &Core, b: &Core) {
        assert_eq!(a.tree.keys, b.tree.keys);
        assert_eq!(a.tree.size, b.tree.size);
        assert_eq!(a.tree.pos, b.tree.pos);
        assert_eq!(a.tree.line, b.tree.line);
        assert_eq!(a.tree.scroll_max, b.tree.scroll_max);
        assert_eq!(
            a.tree
                .baseline
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>(),
            b.tree
                .baseline
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            a.tree.specs.iter().map(|s| s.layout).collect::<Vec<_>>(),
            b.tree.specs.iter().map(|s| s.layout).collect::<Vec<_>>()
        );
        assert_eq!(
            format!("{:?}", a.drawn().0.quads),
            format!("{:?}", b.drawn().0.quads)
        );
        assert_eq!(a.drawn().0.clips, b.drawn().0.clips);
    }

    #[test]
    fn unchanged_layout_reuses_sizes_and_per_width_text_state() {
        let (mut cached, mut reference) = (Core::new(), Core::new());
        for _ in 0..6 {
            frame(&mut cached, 400.0, 1.0, "outside", false);
            frame(&mut reference, 400.0, 1.0, "outside", true);
            equal(&cached, &reference);
        }
        assert!(
            cached.layout_reuse.used,
            "this test must actually hit the cache"
        );
    }

    #[test]
    fn viewport_scale_and_fresh_text_outside_the_memo_invalidate_layout() {
        let (mut cached, mut reference) = (Core::new(), Core::new());
        for _ in 0..4 {
            frame(&mut cached, 400.0, 1.0, "outside", false);
            frame(&mut reference, 400.0, 1.0, "outside", true);
        }
        for (width, scale, text) in [
            (240.0, 1.0, "outside"),
            (240.0, 2.0, "outside"),
            (240.0, 2.0, "fresh model data outside the memo"),
        ] {
            frame(&mut cached, width, scale, text, false);
            frame(&mut reference, width, scale, text, true);
            assert!(!cached.layout_reuse.used);
            equal(&cached, &reference);
            frame(&mut cached, width, scale, text, false);
            frame(&mut reference, width, scale, text, true);
            equal(&cached, &reference);
        }
    }

    fn styled(core: &mut Core, color: Color, opacity: f32, radius: f32, reference: bool) {
        // Long unbroken lines at their natural width are profitable quad
        // candidates. Tightly wrapped runs may need ensure_wrap's fork
        // side effects and conservatively stay on the normal paint path.
        let mut ui = core.frame(Size::new(1600.0, 180.0), 1.0);
        ui.configure_root(
            NodeSpec::column()
                .fill()
                .clip()
                .radius(radius)
                .opacity(opacity)
                .text_color(color)
                .selectable(),
        );
        ui.memo("text", &Value::Null, |ui| {
            for _ in 0..4 {
                ui.text("A long plain text run that is worth retaining as quads, rather than regenerating each glyph every frame.",
                    TextStyle::new(14.0));
            }
        });
        if reference {
            ui.core().layout_reuse.replayed = false;
        }
        ui.finish();
    }

    #[test]
    fn only_candidates_get_paint_storage_even_when_the_candidate_moves() {
        let mut core = Core::new();
        for pos in [0, 255, 12] {
            for _ in 0..5 {
                let mut ui = core.frame(Size::new(1600., 600.), 1.);
                ui.memo("mixed", &Value::Int(pos), |ui| {
                    for i in 0..256 {
                        if i == pos {
                            ui.text("A long plain text run that is worth retaining as quads, rather than regenerating each glyph every frame.",TextStyle::new(14.));
                        } else {
                            ui.leaf(NodeSpec::column().size(1.,1.));
                        }
                    }
                });
                ui.finish();
            }
            let cache = &core.layout_reuse;
            assert_eq!(cache.paint_count, 1);
            assert_eq!(cache.paint.entry_count(), 1);
            assert_eq!(cache.paint.reused, 1);
        }
    }

    #[test]
    fn color_opacity_and_rounded_clips_repaint_without_stale_quads() {
        let (mut cached, mut reference) = (Core::new(), Core::new());
        for _ in 0..5 {
            styled(&mut cached, Color::WHITE, 1.0, 0.0, false);
            styled(&mut reference, Color::WHITE, 1.0, 0.0, true);
        }
        assert!(cached.layout_reuse.paint.reused > 0);
        for (color, opacity, radius) in [
            (Color::hex(0xff0044ff), 1.0, 0.0),
            (Color::WHITE, 0.5, 0.0),
            (Color::WHITE, 1.0, 18.0),
            (Color::WHITE, 1.0, 0.0),
        ] {
            styled(&mut cached, color, opacity, radius, false);
            styled(&mut reference, color, opacity, radius, true);
            assert!(
                cached.layout_reuse.used,
                "paint changes need not invalidate geometry"
            );
            equal(&cached, &reference);
        }
    }

    #[test]
    fn an_atlas_reset_rebuilds_glyphs_before_any_quad_run_is_reused() {
        let (mut cached, mut reference) = (Core::new(), Core::new());
        for _ in 0..5 {
            styled(&mut cached, Color::WHITE, 1.0, 0.0, false);
            styled(&mut reference, Color::WHITE, 1.0, 0.0, true);
        }
        assert!(cached.layout_reuse.paint.reused > 0);
        cached.atlas.clear();
        reference.atlas.clear();
        styled(&mut cached, Color::WHITE, 1.0, 0.0, false);
        styled(&mut reference, Color::WHITE, 1.0, 0.0, true);
        assert!(cached.layout_reuse.used);
        assert_eq!(cached.layout_reuse.paint.reused, 0);
        equal(&cached, &reference);
    }

    #[test]
    fn shaping_generation_changes_invalidate_geometry() {
        let (mut cached, mut reference) = (Core::new(), Core::new());
        for _ in 0..5 {
            frame(&mut cached, 400.0, 1.0, "outside", false);
            frame(&mut reference, 400.0, 1.0, "outside", true);
        }
        // Exercise the revision gate independently of which platform
        // fonts happen to be installed on the test machine.
        cached.session.state().fonts_rev += 1;
        reference.session.state().fonts_rev += 1;
        frame(&mut cached, 400.0, 1.0, "outside", false);
        frame(&mut reference, 400.0, 1.0, "outside", true);
        assert!(!cached.layout_reuse.used);
        equal(&cached, &reference);
    }

    #[test]
    fn shaping_generation_invalidates_quads_even_when_atlas_and_text_keys_stay_the_same() {
        let (mut cached, mut reference) = (Core::new(), Core::new());
        for _ in 0..5 {
            styled(&mut cached, Color::WHITE, 1.0, 0.0, false);
            styled(&mut reference, Color::WHITE, 1.0, 0.0, true);
        }
        assert!(cached.layout_reuse.paint.reused > 0);
        let stamp = cached.atlas.stamp;
        cached.session.state().fonts_rev += 1;
        reference.session.state().fonts_rev += 1;
        styled(&mut cached, Color::WHITE, 1.0, 0.0, false);
        styled(&mut reference, Color::WHITE, 1.0, 0.0, true);
        assert_eq!(cached.atlas.stamp, stamp);
        assert!(!cached.layout_reuse.used);
        assert_eq!(cached.layout_reuse.paint.reused, 0);
        equal(&cached, &reference);
    }

    #[test]
    fn unsupported_layout_features_use_the_ordinary_engine() {
        let mut cases = Vec::new();
        cases.push(NodeSpec::column().fill().scroll_y());
        cases.push(NodeSpec::table().fill());
        cases.push(NodeSpec::column().fill().exit(crate::Enter::default()));
        let mut float = NodeSpec::column().fill();
        float.layout.float = Some(crate::spec::FloatConfig::default());
        cases.push(float);
        let mut hidden = NodeSpec::column().fill();
        hidden.hidden = true;
        cases.push(hidden);
        let mut rules = NodeSpec::column().fill();
        rules.rules_mut();
        cases.push(rules);
        for root in cases {
            let mut core = Core::new();
            for _ in 0..4 {
                let mut ui = core.frame(Size::new(200.0, 100.0), 1.0);
                ui.configure_root(root.clone());
                ui.memo("m", &Value::Null, |ui| {
                    ui.text("text", TextStyle::new(12.0))
                });
                ui.finish();
                assert!(!core.layout_reuse.used);
                assert!(!core.layout_reuse.paint.enabled);
            }
        }
    }

    fn mixed(core: &mut Core, revision: i64, top: f32, width: f32, reference: bool) {
        let mut ui = core.frame(Size::new(width, 560.0), 1.25);
        ui.configure_root(NodeSpec::column().fill());
        ui.memo("ticker", &Value::Int(revision), |ui| {
            ui.with(NodeSpec::row().height(top).width(144.), |ui| {
                ui.text(&format!("change {revision}"), TextStyle::new(12.0));
            });
        });
        ui.memo("panel", &Value::Null, |ui| {
            ui.with(NodeSpec::column().width(520.).height(320.).clip().radius(10.), |ui| {
                for i in 0..13 {
                    ui.with(NodeSpec::row().height(32.).grow_width().label(format!("item {i}"))
                        .on_click(Value::Int(i)).hover_bg(Color::hex(0x334455ff)), |ui| {
                        ui.text("A long line that is repeated in this panel for retained text test coverage", TextStyle::new(12.));
                    });
                }
            });
        });
        // A sibling after the panel exercises the other range of the
        // layout passes and a separate wrap of the panel's text.
        ui.with(NodeSpec::column().width(135.), |ui| {
            ui.text(
                "A long line that is repeated in this panel for retained text test coverage",
                TextStyle::new(12.),
            );
        });
        if reference {
            ui.core().layout_reuse.replayed = false;
        }
        ui.finish();
    }

    #[test]
    fn panel_moves_with_sibling_and_keeps_live_clips_access_and_hits() {
        let (mut a, mut b) = (Core::new(), Core::new());
        for (revision, top) in [20., 20., 20., 20., 20., 84.5, 84.5, 20.]
            .into_iter()
            .enumerate()
        {
            for (core, reference) in [(&mut a, false), (&mut b, true)] {
                mixed(core, revision as i64, top, 600., reference);
            }
            equal(&a, &b);
            assert_eq!(a.access_tree(), b.access_tree());
            if revision < 4 {
                continue;
            }
            assert!(a.layout_reuse.used && a.layout_reuse.panel.is_some());
            if revision == 4 {
                assert!(a.layout_reuse.paint.reused > 0);
            } else if revision == 5 || revision == 7 {
                assert!(!a.layout_reuse.paint.enabled);
            }
            let at = top + 8.;
            let click = |core: &mut Core, y| {
                crate::testing::click_at(core, 24., y)
                    .into_iter()
                    .filter_map(|e| e.payload.get("tag").cloned())
                    .collect::<Vec<_>>()
            };
            assert_eq!(click(&mut a, at), vec![Value::Int(0)]);
            assert_eq!(click(&mut b, at), vec![Value::Int(0)]);
            // Row 11 exists, but its clip excludes it.
            for core in [&mut a, &mut b] {
                assert!(click(core, at + 352.).is_empty());
            }
        }
    }

    #[test]
    fn panel_respects_fonts_viewport_and_atlas_generations() {
        let (mut a, mut b) = (Core::new(), Core::new());
        for revision in 0..10 {
            for (core, reference) in [(&mut a, false), (&mut b, true)] {
                match revision {
                    4 => core.atlas.clear(),
                    6 => core.session.state().fonts_rev += 1,
                    _ => {}
                }
                mixed(
                    core,
                    revision,
                    20.,
                    if revision >= 8 { 460. } else { 600. },
                    reference,
                );
            }
            equal(&a, &b);
            match revision {
                3 | 5 | 7 | 9 => assert!(a.layout_reuse.used),
                4 => {
                    assert!(a.layout_reuse.used);
                    assert_eq!(a.layout_reuse.paint.reused, 0);
                }
                6 | 8 => {
                    assert!(!a.layout_reuse.used);
                    assert_eq!(a.layout_reuse.paint.reused, 0);
                }
                _ => {}
            }
        }
    }

    #[test]
    fn a_refilled_panel_does_not_pay_to_capture_a_never_reused_layout() {
        let mut core = Core::new();
        for revision in 0..5 {
            let mut ui = core.frame(Size::new(200.0, 100.0), 1.0);
            ui.memo("static", &Value::Null, |ui| {
                ui.text("static", TextStyle::new(12.0))
            });
            ui.memo("changing", &Value::Int(revision), |ui| {
                ui.text("changing", TextStyle::new(12.0))
            });
            ui.finish();
            assert!(!core.layout_reuse.used);
            assert!(!core.layout_reuse.valid);
            assert!(!core.layout_reuse.paint.enabled);
        }
    }

    #[test]
    fn cached_geometry_still_rebuilds_hover_hits_and_delivers_clicks() {
        let (mut cached, mut reference) = (Core::new(), Core::new());
        for _ in 0..5 {
            frame(&mut cached, 400.0, 1.0, "outside", false);
            frame(&mut reference, 400.0, 1.0, "outside", true);
        }
        let i = cached
            .tree
            .specs
            .iter()
            .position(|s| s.events().on_click() == Some(&Value::Int(3)))
            .unwrap();
        let at = cached.tree.pos[i];
        for core in [&mut cached, &mut reference] {
            core.handle_input(crate::InputEvent::CursorMoved(Vec2::new(
                at.x + 4.0,
                at.y + 4.0,
            )));
        }
        frame(&mut cached, 400.0, 1.0, "outside", false);
        frame(&mut reference, 400.0, 1.0, "outside", true);
        assert!(cached.layout_reuse.used);
        equal(&cached, &reference);
        let click = |core: &mut Core| {
            crate::testing::click_at(core, at.x + 4.0, at.y + 4.0)
                .into_iter()
                .map(|e| (e.key, e.origin, e.instance, e.event, e.payload))
                .collect::<Vec<_>>()
        };
        let events = click(&mut cached);
        assert_eq!(events, click(&mut reference));
        assert!(
            events
                .iter()
                .any(|(_, _, _, _, payload)| payload.get("tag") == Some(&Value::Int(3)))
        );
    }

    #[test]
    fn selection_is_painted_live_instead_of_replaying_an_unselected_run() {
        let (mut cached, mut reference) = (Core::new(), Core::new());
        for _ in 0..5 {
            styled(&mut cached, Color::WHITE, 1.0, 0.0, false);
            styled(&mut reference, Color::WHITE, 1.0, 0.0, true);
        }
        assert!(cached.layout_reuse.paint.reused > 0);
        let before = cached.drawn().0.quads.len();
        for core in [&mut cached, &mut reference] {
            crate::testing::press(core, Vec2::new(4.0, 8.0));
            core.handle_input(crate::InputEvent::CursorMoved(Vec2::new(180.0, 8.0)));
            crate::testing::release(core);
        }
        styled(&mut cached, Color::WHITE, 1.0, 0.0, false);
        styled(&mut reference, Color::WHITE, 1.0, 0.0, true);
        assert!(cached.layout_reuse.used);
        assert!(
            cached.drawn().0.quads.len() > before,
            "the selection must actually draw highlights"
        );
        equal(&cached, &reference);
    }

    #[test]
    fn baseline_wrap_lines_and_resolved_fit_clamps_are_restored() {
        let mut wrapped = NodeSpec::row().fill().gap(4.0);
        wrapped.layout.wrap = true;
        let mut clamped = NodeSpec::column().fill();
        clamped.layout.min_w = crate::spec::Min::FIT;
        for root in [
            NodeSpec::row().fill().cross_align(crate::Align::Baseline),
            wrapped,
            clamped,
        ] {
            let (mut cached, mut reference) = (Core::new(), Core::new());
            for _ in 0..5 {
                for (core, normal) in [(&mut cached, false), (&mut reference, true)] {
                    let mut ui = core.frame(Size::new(250.0, 160.0), 1.0);
                    ui.configure_root(root.clone());
                    ui.memo("rows", &Value::Null, |ui| {
                        for size in [12.0, 20.0, 30.0, 12.0, 20.0, 30.0] {
                            ui.text("baseline", TextStyle::new(size));
                        }
                    });
                    if normal {
                        ui.core().layout_reuse.replayed = false;
                    }
                    ui.finish();
                }
                equal(&cached, &reference);
            }
            assert!(cached.layout_reuse.used);
        }
    }

    #[test]
    fn retained_geometry_and_quad_storage_are_bounded() {
        let mut core = Core::new();
        let line = "x".repeat(1000);
        for _ in 0..4 {
            let mut ui = core.frame(Size::new(20000.0, 5000.0), 1.0);
            ui.memo("prose", &Value::Null, |ui| {
                for _ in 0..80 {
                    ui.text(&line, TextStyle::new(13.0));
                }
            });
            ui.finish();
            assert!(core.layout_reuse.paint.retained_capacity() <= 32768);
        }
        assert!(core.layout_reuse.used);
        assert!(core.layout_reuse.paint.reused > 0);
        assert!(core.drawn().0.quads.len() > 32768);
        // A larger tree takes no layout snapshot, even though the memo
        // itself replays. Existing cache capacity cannot grow with it.
        for _ in 0..4 {
            let mut ui = core.frame(Size::new(200.0, 100.0), 1.0);
            ui.memo("large", &Value::Null, |ui| {
                for _ in 0..MAX_NODES {
                    ui.leaf(NodeSpec::row().size(1.0, 1.0));
                }
            });
            ui.finish();
            assert!(!core.layout_reuse.used);
            assert!(!core.layout_reuse.paint.enabled);
            assert!(core.layout_reuse.inputs.is_empty());
        }
    }
}
