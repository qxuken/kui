//! Props by condition at run time (ADR 0069): a node's `when` entries
//! resolved as it opens, what each node matched kept across frames, the
//! `query` events, and the lazy branches' decisions.
//!
//! The window, environment and state entries resolve in `prepare_spec`,
//! after the `hoverBg` / `pressedBg` / `focusBg` shorthands — which are
//! entries ahead of the list, in that order — and before the transition
//! eases the spec, so an entry's props tween as a state background does.
//! The entries over the node's own size are left for layout
//! (`rules::settle_axis`), which starts from what they matched last frame.

use super::*;
use crate::rules::{Base, Facts, Platform, RulesSpec, field, state};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct RetrySite {
    pub owner: Option<Placement>,
    pub(super) path: Key,
    pub memo: Option<Key>,
    enclosing: Option<Key>,
}

impl RetrySite {
    // A memo replay carries the original builder's commands. A fresh
    // builder on a different lazy path owns a different set of commands,
    // even when both alternatives chose the same memo key.
    pub(super) fn resumes(self, prior: Self) -> bool {
        self.owner == prior.owner
            && self.path == prior.path
            && (self.enclosing.is_none() || self.enclosing == prior.enclosing)
    }
}

/// What one node matched, kept by key across frames: each window and
/// own-size range's last answer (for the band), the entries it matched,
/// and the frame it was last seen.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RuleMemo {
    owner: Option<Placement>,
    win_w: u64,
    win_h: u64,
    held_w: u64,
    held_h: u64,
    static_ok: u64,
    /// The own-size and window entries matched, as `query` reported them.
    reported: Report<u64>,
    /// Every entry matched.
    matched: u64,
    seen: u64,
}

/// What a lazy branch decided, kept by key: the room the last layout
/// offered and the parent's size there, the query's range answers, and
/// whether it built `render`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LazyMemo {
    pub(super) owner: Option<Placement>,
    pub room: Size,
    pub parent: Size,
    pub held: u8,
    pub decided: bool,
    reported: Report<bool>,
    pub seen: u64,
}

impl Core {
    /// The facts a condition other than the node's own size reads, with
    /// `state` the node's state bits.
    pub(crate) fn rule_facts(&self, state: u16) -> Facts {
        Facts {
            viewport: Size::new(self.dt_area.w, self.dt_area.h),
            scale: self.scale,
            dark: self.rules_appearance() == crate::env::Appearance::Dark,
            reduced_motion: self.env.system.motion.is_reduced(),
            contrast: self.env.system.contrast,
            platform: self.platform,
            state,
        }
    }

    /// The appearance the running origin's `dark` / `light` conditions
    /// read (backlog C113): the one it set with
    /// [`Self::set_rules_appearance`], else the palette's — which counts a
    /// theme the app pinned, an unknown appearance reading as light.
    pub fn rules_appearance(&self) -> crate::env::Appearance {
        self.rules_appearance
            .iter()
            .find(|(o, _)| *o == self.origin)
            .map_or(self.theme.appearance, |(_, a)| *a)
    }

    /// Sets the appearance the running origin's `dark` / `light`
    /// conditions read, in place of the palette's (backlog C113): an
    /// add-on that holds its own look light or dark says so, and a `when =
    /// { dark = true }` entry on its nodes agrees with its colours.
    /// `Unknown` gives the palette's back. Per origin — a script's call
    /// from its view or a component's function is its own; a host's,
    /// between frames, the host's — and kept until set again.
    pub fn set_rules_appearance(&mut self, appearance: crate::env::Appearance) {
        let origin = self.origin;
        let was = self.rules_appearance();
        self.rules_appearance.retain(|(o, _)| *o != origin);
        if appearance != crate::env::Appearance::Unknown {
            self.rules_appearance.push((origin, appearance));
        }
        if self.rules_appearance() != was {
            self.owe_frame("set_rules_appearance");
        }
    }

    /// The platform this core says it runs on (backlog C116): what a
    /// `platform` condition holds on and what every binding's reading
    /// reports (`env.platform` in Lua and Node, `kui_platform` in C), so
    /// the two cannot disagree. Defaults to the session's platform,
    /// or [`Platform::Other`] for a portable session.
    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// Says this core runs on `platform`, in place of the build's (backlog
    /// C116): a test that checks a platform's convention — Windows
    /// stepping a select on a bare arrow, macOS opening it — on the one
    /// machine it runs on, or a picture of another platform's look (a
    /// headless run's `Launcher::platform`, backlog F220). The `platform`
    /// conditions and the env reading follow, and so does every choice
    /// the core makes by platform: the primary modifier a shortcut and an
    /// editing key mean (⌘ or Ctrl), the accelerators a drawn menu writes
    /// (`⌥⌘8` or `Ctrl+Alt+8`), glyph hinting (never on macOS, below 1.5×
    /// elsewhere), and the `titlebar_h` metric while it is the platform's
    /// caption height. A menu already declared keeps the
    /// spelling it was normalized into; a driver says this before the
    /// first frame. A change owes a frame.
    pub fn set_platform(&mut self, platform: Platform) {
        if self.platform != platform {
            let stock = self.metrics.titlebar_h == self.platform_titlebar_h();
            self.platform = platform;
            if stock {
                let h = self.platform_titlebar_h();
                if self.metrics.titlebar_h != h {
                    self.metrics.titlebar_h = h;
                    self.metrics_gen += 1;
                }
            }
            self.owe_frame("set_platform");
        }
    }

    /// Node `key`'s state bits, as `hoverBg` reads them: hovered is the
    /// pointer over it or anything inside it, or over its hover group, or
    /// a press it holds. And its hover group's, when it is in one and an
    /// entry reads them (backlog C106).
    fn state_bits(&self, key: Key, spec: &NodeSpec, mask: u16) -> u16 {
        let group = spec.interact().hover_group;
        let pressed = self.interaction.is_pressed(key)
            || group.is_some_and(|g| self.interaction.is_group_pressed(g));
        let hovered = pressed
            || self.interaction.is_hovered(key)
            || self.hover_chain.contains(&key)
            || group.is_some_and(|g| self.interaction.is_group_hovered(g));
        let focused = self.key_focus() == Some(key);
        let mut s = 0;
        if hovered {
            s |= state::HOVERED;
        }
        if pressed {
            s |= state::PRESSED;
        }
        if focused {
            s |= state::FOCUSED;
        }
        if focused && self.focus_visible {
            s |= state::FOCUS_VISIBLE;
        }
        if spec.disabled {
            s |= state::DISABLED;
        }
        if spec.access().selected {
            s |= state::SELECTED;
        }
        if mask & state::GROUP != 0
            && let Some(g) = group
        {
            if self.interaction.is_group_pressed(g) {
                s |= state::GROUP_PRESSED | state::GROUP_HOVERED;
            }
            if self.interaction.is_group_hovered(g) {
                s |= state::GROUP_HOVERED;
            }
            if self.focus_group == Some(g) {
                s |= state::GROUP_FOCUSED;
                if self.focus_visible {
                    s |= state::GROUP_FOCUS_VISIBLE;
                }
            }
        }
        s
    }

    /// The node's `when` entries, resolved for this frame. One null check
    /// for a node that declares none.
    #[inline]
    pub(super) fn resolve_rules(&mut self, key: Key, spec: &mut NodeSpec) {
        if spec.rules_ref().is_some() {
            self.resolve_declared_rules(key, spec);
        }
    }

    #[inline(never)]
    fn resolve_declared_rules(&mut self, key: Key, spec: &mut NodeSpec) {
        let Some(mut rules) = spec.take_rules() else {
            return;
        };
        let memo = self
            .rule_memo
            .get(&key)
            .copied()
            .filter(|m| self.report_is_recent(m.seen) && m.owner == self.current_placement())
            .unwrap_or_default();
        let reads = rules.entries().iter().fold(0, |m, r| m | r.cond.state_mask);
        let facts = self.rule_facts(if reads != 0 {
            self.state_bits(key, spec, reads)
        } else {
            0
        });
        for (k, rule) in rules.entries().iter().enumerate() {
            if !rule.refused.is_empty() {
                let refused = rule.refused.join(", ");
                self.diag
                    .raise_once(crate::diag::RULE_PROP_REFUSED, key, || {
                        format!(
                            "`when` entry {} ({}) names what it may not set, left out: {refused}",
                            k,
                            rule.cond.describe()
                        )
                    });
            }
        }
        // A node that reads its own size in an axis is a container there
        // (decision 8): its size there cannot come from its content.
        if rules.size_w != 0 && spec.layout.width == Sizing::Fit {
            spec.layout.width = Sizing::Grow(1.0);
            self.query_on_fit(key, "width");
        }
        if rules.size_h != 0 && spec.layout.height == Sizing::Fit {
            spec.layout.height = Sizing::Grow(1.0);
            self.query_on_fit(key, "height");
        }
        let base = Base::of_parts(spec, &rules);
        let sized = rules.sized();
        let (mut win_w, mut win_h, mut static_ok) = (memo.win_w, memo.win_h, 0u64);
        for (k, rule) in rules.entries().iter().enumerate() {
            let bit = 1u64 << k;
            let mut held = ((win_w >> k) & 1) as u8 | ((((win_h >> k) & 1) as u8) << 1);
            if rule.cond.holds_static(&facts, &mut held) {
                static_ok |= bit;
            }
            win_w = (win_w & !bit) | (u64::from(held & 1) << k);
            win_h = (win_h & !bit) | (u64::from((held >> 1) & 1) << k);
        }
        // Every entry that matches, in list order: the ones over the
        // node's own size are laid by layout, the rest here.
        for (k, rule) in rules.entries().iter().enumerate() {
            let bit = 1u64 << k;
            if static_ok & bit != 0 && sized & bit == 0 {
                rule.patch.apply(spec, !field::MIN_COLUMN);
            }
        }
        let mut min_column = base.min_column();
        for (k, rule) in rules.entries().iter().enumerate() {
            if static_ok & (1 << k) != 0
                && sized & (1 << k) == 0
                && let Some(n) = rule.patch.min_column()
            {
                min_column = n;
            }
        }
        rules.min_column = min_column;
        let mut hide = Vec::new();
        for (k, rule) in rules.entries().iter().enumerate() {
            for label in rule.patch.hides() {
                hide.push((k as u8, key.str(label)));
            }
        }
        let changed = memo.seen != 0 && memo.static_ok != static_ok;
        let live = &mut rules.live;
        live.static_ok = static_ok;
        live.win_w = win_w;
        live.win_h = win_h;
        live.held_w = memo.held_w;
        live.held_h = memo.held_h;
        live.base = base;
        live.hide = hide;
        live.height_moved = false;
        rules.live.matched = rules.matching();
        spec.put_rules(rules);
        if sized != 0 {
            RulesSpec::relay(spec);
        }
        // Under reduced motion a match change jumps (decision 10).
        if changed
            && facts.reduced_motion
            && let Some(t) = spec.transition.as_mut()
        {
            t.duration_ms = 0.0;
        }
    }

    fn query_on_fit(&mut self, key: Key, axis: &'static str) {
        self.diag.raise_once(crate::diag::QUERY_ON_FIT, key, || {
            format!(
                "this node reads its own {axis} but sizes its {axis} to its content (`fit`), \
                 which would loop; it takes the room its parent offers instead, as `grow` \
                 would — give it a {axis} that is not `fit`"
            )
        });
    }

    /// After layout: what each node with entries matched, kept for the
    /// next frame, and a `query` event where its own-size and window
    /// matches moved.
    pub(super) fn settle_rules(&mut self) {
        let before_queries = self.pending.len();
        let frame_no = self.frame_no;
        let ruled = std::mem::take(&mut self.tree.ruled);
        for &i in &ruled {
            let i = i as usize;
            let key = self.tree.keys[i];
            let Some(rules) = self.tree.specs[i].rules_ref() else {
                continue;
            };
            if rules.entries().is_empty() {
                continue;
            }
            let live = &rules.live;
            let reads = rules.sized() | rules.window;
            let tag = self.tree.specs[i].events().on_query();
            let owner = self.placement_at(i);
            let last = self
                .rule_memo
                .get(&key)
                .copied()
                .filter(|m| m.owner == owner && self.report_is_recent(m.seen));
            let reported = Report::new(last.map(|m| m.reported), tag.map(|_| live.matched & reads));
            self.rule_memo.insert(
                key,
                RuleMemo {
                    owner,
                    win_w: live.win_w,
                    win_h: live.win_h,
                    held_w: live.held_w,
                    held_h: live.held_h,
                    static_ok: live.static_ok,
                    reported,
                    matched: live.matched,
                    seen: frame_no,
                },
            );
            if reads == 0 || !reported.changed() {
                continue;
            }
            let Some(tag) = tag.cloned() else {
                continue;
            };
            let matched: Vec<Value> = (0..rules.entries().len())
                .filter(|k| live.matched & (1 << k) != 0)
                .map(|k| Value::Int(k as i64))
                .collect();
            let size = self.tree.size[i];
            let data = Value::map([
                ("matched", Value::List(matched)),
                ("width", Value::Float(size.w as f64)),
                ("height", Value::Float(size.h as f64)),
            ]);
            self.pending.push(UiEvent::declared(
                EventKind::Query,
                self.tree.origins[i],
                key,
                Some(&tag),
                data,
            ));
        }
        self.tree.ruled = ruled;
        self.settle_lazy();
        if self.provisional() {
            // Keep the geometry and branch decisions, but compare the
            // next reports to the last presented tree. Even a removed
            // listener changes the baseline without queuing an event.
            self.pending.truncate(before_queries);
            for &i in &self.tree.ruled {
                let key = &self.tree.keys[i as usize];
                if let Some(memo) = self.rule_memo.get_mut(key)
                    && memo.seen == frame_no
                {
                    memo.reported.retry();
                }
                if let Some(memo) = self.lazy_memo.get_mut(key)
                    && memo.seen == frame_no
                {
                    memo.reported.retry();
                }
            }
        }
        if let Some(cutoff) = crate::retain::sweep_cutoff(frame_no) {
            self.rule_memo.retain(|_, m| m.seen >= cutoff);
            self.lazy_memo.retain(|_, m| m.seen >= cutoff);
        }
    }

    // Each fill, memo or forwarded group starts a namespace. A namespace
    // can survive a switch in its enclosing lazy builder. Inside it, the
    // selected lazy alternatives are part of the command's identity.
    pub(super) fn retry_site(&self) -> RetrySite {
        let start = if self.ns_depth == usize::MAX {
            0
        } else {
            self.ns_depth
        };
        let mut path = self.ns_key;
        let memo = self.building_memo.filter(|key| *key == self.ns_key);
        let mut enclosing = memo.map(|_| Key::ROOT);
        // A shared child keeps its commands across changes to its
        // parent's layout. Only branches inside this fill distinguish sites.
        let fill_start = self.fill_frames.last().map_or(0, |f| f.depth);
        for (depth, &node) in self.stack.iter().enumerate().skip(fill_start) {
            let target = if depth >= start {
                &mut path
            } else if let Some(outer) = &mut enclosing {
                outer
            } else {
                continue;
            };
            let i = node as usize;
            if let Some(lazy) = self.tree.specs[i].rules_ref().and_then(|r| r.lazy()) {
                *target = target.index(self.tree.keys[i].0).index(match lazy.built {
                    None => 0,
                    Some(false) => 1,
                    Some(true) => 2,
                });
            }
        }
        RetrySite {
            owner: self.current_placement(),
            path,
            memo,
            enclosing,
        }
    }

    // Re-entering a scope can be a live build or a memo replay.
    pub(super) fn resume_commands(&mut self) {
        if self.retry_focus.is_empty()
            && self.retry_paste.is_none()
            && self.retry_picker.is_none()
            && self.timer_changes.is_empty()
        {
            return;
        }
        let site = self.retry_site();
        self.restore_requests(site);
        self.restore_focus_commands(site);
        self.restore_timer_changes(site);
    }

    /// After layout: each lazy branch's room, the decision it gives, and
    /// whether that is the branch the view built — a crossing asks the
    /// runner to build the frame again before it draws it (decision 15),
    /// once; a second in the same frame waits for the next and warns.
    fn settle_lazy(&mut self) {
        let frame_no = self.frame_no;
        let facts = self.rule_facts(0);
        let mut crossed = None;
        for k in 0..self.tree.ruled.len() {
            let i = self.tree.ruled[k] as usize;
            let Some(lazy) = self.tree.specs[i].rules_ref().and_then(|r| r.lazy()) else {
                continue;
            };
            let lazy = lazy.clone();
            let key = self.tree.keys[i];
            let p = self.tree.parent[i];
            let (room, parent) = if p == NIL {
                (self.viewport, self.viewport)
            } else {
                (self.lazy_room(i, p as usize), self.tree.size[p as usize])
            };
            let owner = self.placement_at(i);
            let last = self
                .lazy_memo
                .get(&key)
                .copied()
                .filter(|m| self.report_is_recent(m.seen) && m.owner == owner);
            let mut held = last.map_or(0, |m| m.held);
            let decided = lazy.decide(room, parent, &facts, &mut held);
            let tag = lazy
                .on_query
                .clone()
                .or_else(|| self.tree.specs[i].events().on_query().cloned());
            let reported = Report::new(last.map(|m| m.reported), tag.as_ref().map(|_| decided));
            self.lazy_memo.insert(
                key,
                LazyMemo {
                    owner,
                    room,
                    parent,
                    held,
                    decided,
                    reported,
                    seen: frame_no,
                },
            );
            if lazy.built != Some(decided) {
                // A manual frame may already have requested this build.
                // Its next crossing waits for a later frame, so there is
                // no second pass here to reclaim parked commands.
                if self.build_pass == BuildPass::First && !self.in_rerun {
                    self.retry_from = self.retry_from.min(i);
                    self.hold_branch_requests(i..self.tree.subtree_end(i));
                }
                if self.in_rerun && last.is_none() && lazy.built.is_none() {
                    // A new owner first appeared during another branch's
                    // retry. It has no earlier decision to disagree with.
                    self.owe_frame("lazy");
                } else {
                    crossed.get_or_insert(key);
                }
            }
            if let Some(tag) = tag
                && reported.changed()
            {
                let matched = if decided {
                    vec![Value::Int(0)]
                } else {
                    Vec::new()
                };
                let data = Value::map([
                    ("matched", Value::List(matched)),
                    ("width", Value::Float(room.w as f64)),
                    ("height", Value::Float(room.h as f64)),
                ]);
                self.pending.push(UiEvent::declared(
                    EventKind::Query,
                    self.tree.origins[i],
                    key,
                    Some(&tag),
                    data,
                ));
            }
        }
        // What the next build of a binding that decides for itself reads.
        let hosted: Vec<Option<bool>> = self
            .lazy_hosted
            .iter()
            .map(|k| self.lazy_memo.get(k).map(|m| m.decided))
            .collect();
        self.lazy_hosted_choices = hosted;
        let Some(key) = crossed else {
            return;
        };
        if self.in_rerun {
            self.diag.raise_once(crate::diag::QUERY_UNSETTLED, key, || {
                "this lazy branch's decision disagreed with the layout again after the \
                     frame was built a second time: its room depends on itself; the next frame \
                     decides again"
                    .into()
            });
        } else {
            self.rerun_owed = true;
        }
        self.owe_frame("lazy");
    }

    /// The room a lazy branch's parent `p` offers branch `i`: its content
    /// box less its other in-flow children and the gaps the branch would
    /// add, along its main axis — a child that grows counted at its floor,
    /// so the room never depends on what the branch itself took — and its
    /// content box across.
    fn lazy_room(&self, i: usize, p: usize) -> Size {
        let tree = &self.tree;
        let l = &tree.specs[p].layout;
        let row = l.dir == crate::spec::Dir::Row;
        let content = Size::new(
            (tree.size[p].w - l.padding.x()).max(0.0),
            (tree.size[p].h - l.padding.y()).max(0.0),
        );
        let (mut used, mut n) = (0.0f32, 0u32);
        let mut c = tree.first_child[p];
        while c != NIL {
            let ci = c as usize;
            let out = tree.is_hidden(ci) || tree.specs[ci].layout.float.is_some();
            if ci != i && !out {
                let cl = &tree.specs[ci].layout;
                let (sizing, min, laid) = if row {
                    (cl.width, cl.min_w, tree.size[ci].w)
                } else {
                    (cl.height, cl.min_h, tree.size[ci].h)
                };
                used += match sizing {
                    Sizing::Grow(_) => min.resolved(),
                    _ => laid,
                };
                n += 1;
            }
            c = tree.next_sibling[ci];
        }
        let main = ((if row { content.w } else { content.h }) - used - l.gap * n as f32).max(0.0);
        if row {
            Size::new(main, content.h)
        } else {
            Size::new(content.w, main)
        }
    }

    /// Whether a lazy branch's decision disagreed with this frame's
    /// layout (ADR 0069, decision 15): the runner builds the frame once
    /// more — `begin_frame`, the view, `finish` — before it draws it, and
    /// the branch is built from this layout's room. A runner that does
    /// not ask gets the corrected frame next, which the core asks for.
    pub fn rerun_owed(&self) -> bool {
        self.rerun_owed
    }

    /// The entries node `key` matched in the last finished frame, as a bit
    /// set over its `when` list; 0 for a node with none.
    pub fn matched_rules(&self, key: Key) -> u64 {
        self.rule_memo.get(&key).map_or(0, |m| m.matched)
    }
}
