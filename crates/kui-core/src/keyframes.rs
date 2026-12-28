//! Keyframes: CSS `@keyframes` for a node's animatable slots.
//!
//! A node with [`NodeSpec::keyframes`](crate::spec::NodeSpec::keyframes)
//! cycles those slots through the stops over its transition's duration, in
//! the transition's `repeat` direction, held back by its `delay_ms`: CSS's
//! `animation-*` family on a kui node.
//!
//! ```rust
//! use kui_core::{Color, Keyframe, NodeSpec};
//!
//! // A pulse: the background goes to red at the middle of each cycle and
//! // back to the node's own `bg` at the ends.
//! let pulse = NodeSpec::row()
//!     .size(40.0, 40.0)
//!     .bg(Color::hex(0x3b5bd4ff))
//!     .keyframes(vec![Keyframe::default().at(0.5).bg(Color::hex(0xd43b3bff))])
//!     .transition(800.0);
//! assert_eq!(pulse.anim().keyframes.len(), 1);
//! ```
//!
//! The rules are CSS's (and the Web Animations API's) where they had one:
//! a stop's `at` is optional and missing ones spread evenly between their
//! neighbours (the last defaults to 1, the first to 0; a lone stop is the
//! far end and animates from the node's own value); a slot a stop leaves
//! out is not part of that stop; and a slot whose stops do not reach 0 or
//! 1 gets the node's own declared value there.
//!
//! Stops arrive as plain data from the bindings ([`parse`]), and the
//! runtime flattens them per slot into the tracks the animation store
//! samples each frame.

use crate::slots::{Slots, slot_builders};
use crate::value::Value;

/// One stop. Every field is optional: `at` resolves by position, and a
/// slot a stop doesn't name is left to its neighbours. Derefs to its
/// [`Slots`], so `stop.bg` reads the slot.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Keyframe {
    /// Position in the cycle, 0..=1; None spreads evenly.
    pub at: Option<f32>,
    /// An offset from where layout put the node, logical px, as an
    /// entrance's `dx`/`dy` is (backlog F132): the node and its subtree
    /// are drawn and hit that far away at this stop. One left out is 0,
    /// the node's own place, so a stop naming only `dy` bobs it upright.
    pub dx: Option<f32>,
    pub dy: Option<f32>,
    /// Width, height, bg, radius, opacity, rotate and scale — the slots an
    /// entrance names too.
    pub slots: Slots,
}

slot_builders!(Keyframe);

impl Keyframe {
    pub fn at(mut self, at: f32) -> Self {
        self.at = Some(at);
        self
    }

    /// This stop `dx`, `dy` px from where layout put the node (F132).
    pub fn offset(mut self, dx: f32, dy: f32) -> Self {
        self.dx = Some(dx);
        self.dy = Some(dy);
        self
    }

    /// This stop `dx` px across from the node's place; `dy` stays 0.
    pub fn dx(mut self, dx: f32) -> Self {
        self.dx = Some(dx);
        self
    }

    /// This stop `dy` px down from the node's place; `dx` stays 0.
    pub fn dy(mut self, dy: f32) -> Self {
        self.dy = Some(dy);
        self
    }

    /// Whether the stop names a position.
    #[inline]
    pub fn offsets(&self) -> bool {
        self.dx.is_some() || self.dy.is_some()
    }

    /// The position lanes a stop names — `[dx, dy, 0, 0]`, a lane left out
    /// 0 — for the track `Core::ease_positions` samples.
    pub(crate) fn offset_lanes(&self) -> Option<[f32; 4]> {
        self.offsets()
            .then(|| [self.dx.unwrap_or(0.0), self.dy.unwrap_or(0.0), 0.0, 0.0])
    }
}

/// Stops from plain data: a list of maps with any of `at`, `dx`, `dy`,
/// `width`, `height`, `bg`, `radius`, `opacity`, `rotate`, `scale`, in the
/// forms the props themselves take
/// (sizings as a number, `"grow"`, `"50%"`, `{grow}` / `{percent}`;
/// colors as `0xRRGGBBAA` or `"#hex"`). Every binding funnels its
/// keyframes through here, so the shape is the same in JSX, Lua and C.
pub fn parse(v: &Value) -> Result<Vec<Keyframe>, String> {
    parse_with(v, None)
}

/// [`parse`] with a token lookup: a `$name` in a stop's `width`,
/// `height`, `bg` or `radius` resolves through `refs`, and one that
/// misses leaves that slot unnamed and is remembered on the refs for the
/// binding to raise. Without refs a `$name` is an error, since there is
/// nothing to resolve it against.
pub fn parse_with(
    v: &Value,
    mut refs: Option<&mut crate::tokens::NameRefs<'_>>,
) -> Result<Vec<Keyframe>, String> {
    let Value::List(stops) = v else {
        return Err("keyframes must be a list of stops".into());
    };
    let mut frames = Vec::with_capacity(stops.len());
    let mut last_at = 0.0f32;
    for (i, stop) in stops.iter().enumerate() {
        let Value::Map(fields) = stop else {
            return Err(format!("keyframe {i} must be an object"));
        };
        let mut kf = Keyframe::default();
        for (k, v) in fields {
            let bad = |what: &str| format!("keyframe {i}: {what}");
            if kf
                .slots
                .parse_field(k, v, refs.as_deref_mut())
                .map_err(|e| bad(&e))?
            {
                continue;
            }
            match k.as_str() {
                "at" => {
                    let at = v
                        .as_float()
                        .ok_or_else(|| bad("at must be a number 0..1"))?
                        as f32;
                    if !(0.0..=1.0).contains(&at) {
                        return Err(bad("at must be within 0..1"));
                    }
                    if at < last_at {
                        return Err(bad("at must not decrease"));
                    }
                    last_at = at;
                    kf.at = Some(at);
                }
                "dx" | "dy" => {
                    let n = v
                        .as_float()
                        .ok_or_else(|| bad(&format!("{k} must be a number of px")))?
                        as f32;
                    if k == "dx" {
                        kf.dx = Some(n);
                    } else {
                        kf.dy = Some(n);
                    }
                }
                other => return Err(bad(&format!("unknown field {other:?}"))),
            }
        }
        frames.push(kf);
    }
    Ok(frames)
}

/// Every stop's position: declared `at`s kept, the rest spread evenly
/// between the nearest declared neighbours (0 and 1 at the ends).
pub fn offsets(frames: &[Keyframe]) -> Vec<f32> {
    short_offsets(frames).into_vec()
}

// The common two-stop cycle fits with room for the two implicit endpoints.
// Long tracks spill only for the slots they actually animate.
pub(crate) type Stops = smallvec::SmallVec<[(f32, [f32; 4]); 4]>;

pub(crate) fn short_offsets(frames: &[Keyframe]) -> smallvec::SmallVec<[f32; 4]> {
    let n = frames.len();
    let mut out: smallvec::SmallVec<[f32; 4]> =
        frames.iter().map(|f| f.at.unwrap_or(f32::NAN)).collect();
    if n == 0 {
        return out;
    }
    // WAAPI's rule: the last stop defaults to 1 and, given company, the
    // first to 0 — so a lone stop sits at 1 and animates from the base.
    if n > 1 && out[0].is_nan() {
        out[0] = 0.0;
    }
    if out[n - 1].is_nan() {
        out[n - 1] = 1.0;
    }
    let mut i = 0;
    while i < n {
        if !out[i].is_nan() {
            i += 1;
            continue;
        }
        // A run of undeclared stops between two declared ones.
        let start = i - 1;
        let mut end = i;
        while out[end].is_nan() {
            end += 1;
        }
        let (a, b) = (out[start], out[end]);
        let span = (end - start) as f32;
        for (j, slot) in out[start + 1..end].iter_mut().enumerate() {
            *slot = a + (b - a) * (j + 1) as f32 / span;
        }
        i = end;
    }
    out
}

/// The stops that name one slot, flattened into a track with the node's
/// declared value (`base`) filling in the ends CSS would synthesize — a
/// [`crate::anim::Track`]. None when no stop names the slot: it isn't
/// keyframed and tweens as usual.
pub(crate) fn track(
    frames: &[Keyframe],
    offsets: &[f32],
    base: [f32; 4],
    pick: impl Fn(&Keyframe) -> Option<[f32; 4]>,
) -> Option<Stops> {
    let mut out = Stops::new();
    for (f, &at) in frames.iter().zip(offsets) {
        if let Some(v) = pick(f) {
            out.push((at, v));
        }
    }
    if out.is_empty() {
        return None;
    }
    if out[0].0 > 0.0 {
        out.insert(0, (0.0, base));
    }
    if out[out.len() - 1].0 < 1.0 {
        out.push((1.0, base));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Color;
    use crate::spec::Sizing;

    fn stop(fields: &[(&'static str, Value)]) -> Value {
        Value::map(fields.iter().cloned())
    }

    fn list(stops: Vec<Value>) -> Value {
        Value::List(stops)
    }

    #[test]
    fn offsets_spread_evenly_between_declared_stops() {
        let f = vec![Keyframe::default(); 3];
        assert_eq!(offsets(&f), vec![0.0, 0.5, 1.0]);
        let f = vec![
            Keyframe::default().at(0.2),
            Keyframe::default(),
            Keyframe::default(),
            Keyframe::default().at(0.8),
            Keyframe::default(),
        ];
        let o = offsets(&f);
        assert!(
            (o[1] - 0.4).abs() < 1e-6 && (o[2] - 0.6).abs() < 1e-6,
            "{o:?}"
        );
        assert_eq!(o[4], 1.0);
        assert_eq!(offsets(&[Keyframe::default().at(0.5)]), vec![0.5]);
        assert_eq!(
            offsets(&[Keyframe::default()]),
            vec![1.0],
            "a lone stop is the far end"
        );
        assert!(offsets(&[]).is_empty());
    }

    #[test]
    fn tracks_fill_the_ends_with_the_base_value() {
        let f = [Keyframe::default().at(0.5).radius(8.0)];
        let o = offsets(&f);
        let t = track(&f, &o, [2.0; 4], |k| k.radius.map(|r| [r; 4])).unwrap();
        assert_eq!(
            t.as_slice(),
            &[(0.0, [2.0; 4]), (0.5, [8.0; 4]), (1.0, [2.0; 4])]
        );
        assert!(track(&f, &o, [0.0; 4], |k| k.bg.map(|_| [0.0; 4])).is_none());
    }

    #[test]
    fn a_long_track_spills_without_losing_its_implicit_endpoints() {
        let frames: Vec<_> = (1..=8)
            .map(|i| Keyframe::default().at(i as f32 / 10.).radius(i as f32))
            .collect();
        let offsets = short_offsets(&frames);
        let stops = track(&frames, &offsets, [9.; 4], |k| k.radius.map(|r| [r; 4])).unwrap();
        assert_eq!(stops.len(), 10);
        assert_eq!(stops[0], (0., [9.; 4]));
        assert_eq!(stops[9], (1., [9.; 4]));
        for (i, stop) in stops.iter().enumerate().take(9).skip(1) {
            assert_eq!(*stop, (i as f32 / 10., [i as f32; 4]));
        }
    }

    #[test]
    fn parses_prop_shaped_values() {
        let f = parse(&list(vec![
            stop(&[("width", Value::map([("grow", Value::Int(0))]))]),
            stop(&[
                ("at", Value::Int(1)),
                ("width", Value::str("grow")),
                ("bg", Value::str("#ff0000")),
                ("radius", Value::Int(3)),
            ]),
        ]))
        .unwrap();
        assert_eq!(f[0], Keyframe::default().width(Sizing::Grow(0.0)));
        assert_eq!(
            f[1],
            Keyframe::default()
                .at(1.0)
                .grow_width()
                .bg(Color::hex(0xff0000ff))
                .radius(3.0)
        );
        let f = parse(&list(vec![stop(&[
            ("height", Value::str("50%")),
            ("bg", Value::Int(0xffffffff)),
        ])]))
        .unwrap();
        assert_eq!(f[0].height, Some(Sizing::Percent(0.5)));
        assert_eq!(f[0].bg, Some(Color::hex(0xffffffff)));
        // The Lua percent spelling.
        let f = parse(&list(vec![stop(&[(
            "width",
            Value::map([("pct", Value::Int(25))]),
        )])]))
        .unwrap();
        assert_eq!(f[0].width, Some(Sizing::Percent(0.25)));
    }

    #[test]
    fn rejects_what_css_would() {
        let bad = |v: Value| parse(&v).unwrap_err();
        assert!(bad(stop(&[("at", Value::Int(0))])).contains("list"));
        assert!(
            bad(list(vec![
                stop(&[("at", Value::Float(0.5))]),
                stop(&[("at", Value::Float(0.2))])
            ]))
            .contains("decrease")
        );
        assert!(bad(list(vec![stop(&[("at", Value::Int(2))])])).contains("within"));
        assert!(bad(list(vec![stop(&[("colour", Value::str("#fff"))])])).contains("unknown field"));
        assert!(bad(list(vec![stop(&[("width", Value::str("wide"))])])).contains("bad sizing"));
    }
}
