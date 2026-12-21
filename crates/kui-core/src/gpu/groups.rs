//! A faded subtree drawn as one picture (backlog V11, ADR 0056).
//!
//! The core brackets a group's quads with `GroupBegin` / `GroupEnd`
//! (`kui_core::QuadKind`), the quads inside unfaded by the group, the end
//! carrying its bounds and its fade. Before the frame's own pass, each
//! group is drawn into a texture at a place of its own, deepest first, and
//! the end marker draws that picture into whatever holds it — the frame,
//! or the group around it — faded once (`shade`, kind 8).
//!
//! A group is drawn with the frame's own instances and pipeline, through
//! a viewport moved so its bounds land on its place in the texture: no
//! instance is rewritten and the shader does not know it is in a group,
//! except that the clip is tested against the fragment's place in the
//! frame (`VsOut::screen`) rather than in the target. Groups at even
//! depths go in one texture and odd in the other, so a pass never samples
//! the texture it draws into: a group's pass reads only the pictures of
//! the groups directly inside it, one depth deeper.

use crate::{Quad, QuadKind};

/// No group: the frame.
pub const FRAME: u32 = u32::MAX;

/// One group of the frame, where it is and where it is drawn.
#[derive(Clone, Copy, Debug)]
pub struct Plan {
    /// Its markers' indices.
    pub begin: u32,
    pub end: u32,
    /// How many groups it is inside: 0 for one drawn into the frame.
    pub depth: u32,
    /// The plan it is drawn into, or [`FRAME`].
    pub parent: u32,
    /// Its bounds in the frame, whole physical px.
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    /// Its place in its texture.
    pub at: (u32, u32),
}

impl Plan {
    /// Which of the two textures it is drawn into.
    pub fn tex(&self) -> usize {
        (self.depth % 2) as usize
    }

    /// What `shade` adds to a pixel's place in the frame to find it in the
    /// texture.
    pub fn offset(&self) -> [f32; 2] {
        [
            self.at.0 as f32 - self.x as f32,
            self.at.1 as f32 - self.y as f32,
        ]
    }
}

/// The frame's groups from its markers, inner before outer — the order
/// they close in — each with the group it is drawn into. A marker with no
/// partner, which a core never emits, is passed over.
pub fn plan(quads: &[Quad], out: &mut Vec<Plan>, open: &mut Vec<u32>) {
    out.clear();
    open.clear();
    for (i, q) in quads.iter().enumerate() {
        match q.kind {
            QuadKind::GroupBegin => open.push(i as u32),
            QuadKind::GroupEnd => {
                let Some(begin) = open.pop() else {
                    continue;
                };
                let r = q.rect;
                out.push(Plan {
                    begin,
                    end: i as u32,
                    depth: open.len() as u32,
                    parent: FRAME,
                    x: r.x.max(0.0) as u32,
                    y: r.y.max(0.0) as u32,
                    w: r.w.max(0.0) as u32,
                    h: r.h.max(0.0) as u32,
                    at: (0, 0),
                });
            }
            _ => {}
        }
    }
    // Closing order reversed visits parents before their children. Reuse
    // the stack as the most recent enclosing plan at each depth.
    open.clear();
    for (i, p) in out.iter_mut().enumerate().rev() {
        let depth = p.depth as usize;
        open.resize(depth + 1, FRAME);
        if depth > 0 {
            p.parent = open[depth - 1];
        }
        open[depth] = i as u32;
    }
}

/// Stable counting sort. Siblings close in paint order, so grouping by
/// parent or depth takes linear work and no per-frame allocation.
#[derive(Default)]
pub struct Order {
    offsets: Vec<usize>,
    indices: Vec<u32>,
}

impl Order {
    pub fn build(&mut self, plans: &[Plan], count: usize, key: impl Fn(&Plan) -> usize) {
        self.offsets.clear();
        self.offsets.resize(count + 1, 0);
        self.indices.resize(plans.len(), 0);
        for p in plans {
            self.offsets[key(p)] += 1;
        }
        for i in 1..=count {
            self.offsets[i] += self.offsets[i - 1];
        }
        for (i, p) in plans.iter().enumerate().rev() {
            let at = &mut self.offsets[key(p)];
            *at -= 1;
            self.indices[*at] = i as u32;
        }
    }

    pub fn get(&self, key: usize) -> &[u32] {
        &self.indices[self.offsets[key]..self.offsets[key + 1]]
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }
}

/// Gives each group its place in its texture, in rows no wider than the
/// frame (or the widest group), and returns each texture's size; `None`
/// when a texture would be larger than `max` on a side.
pub fn pack(plans: &mut [Plan], width: u32, max: u32) -> Option<[(u32, u32); 2]> {
    let mut sizes = [(0u32, 0u32); 2];
    for (t, size) in sizes.iter_mut().enumerate() {
        let widest = plans.iter().filter(|p| p.tex() == t).map(|p| p.w).max();
        let Some(widest) = widest else {
            continue;
        };
        let row = widest.max(width).min(max);
        let (mut x, mut y, mut tall) = (0u32, 0u32, 0u32);
        for p in plans.iter_mut().filter(|p| p.tex() == t) {
            if p.w > row {
                return None;
            }
            if x + p.w > row {
                (x, y, tall) = (0, y + tall, 0);
            }
            p.at = (x, y);
            x += p.w;
            tall = tall.max(p.h);
            size.0 = size.0.max(x);
        }
        size.1 = y + tall;
        if size.1 > max {
            return None;
        }
    }
    Some(sizes)
}
