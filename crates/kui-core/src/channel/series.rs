//! Project numeric channel columns directly into line and area geometry.

use super::{Bucket, Channel, ChannelError};
use crate::{Size, Vec2};
use std::cmp::Ordering;
use std::ops::Range;

/// A horizontal axis boundary. Keep integer timestamps exact until
/// their distance from the plot's origin can be converted to a double.
#[derive(Clone, Copy, Debug)]
pub enum SeriesX {
    Integer(i64),
    Float(f64),
}

impl From<f64> for SeriesX {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl From<i64> for SeriesX {
    fn from(value: i64) -> Self {
        Self::Integer(value)
    }
}

impl SeriesX {
    fn compare(self, other: Self) -> Option<Ordering> {
        fn integer_float(i: i64, f: f64) -> Option<Ordering> {
            // At and beyond 2^53 every finite double is integral. Widen
            // so even a float outside i64 cannot round onto an endpoint.
            if f.abs() >= (1u64 << 53) as f64 {
                Some(i128::from(i).cmp(&(f as i128)))
            } else {
                (i as f64).partial_cmp(&f)
            }
        }
        match (self, other) {
            (Self::Integer(a), Self::Integer(b)) => Some(a.cmp(&b)),
            (Self::Float(a), Self::Float(b)) => a.partial_cmp(&b),
            (Self::Integer(i), Self::Float(f)) => integer_float(i, f),
            (Self::Float(f), Self::Integer(i)) => integer_float(i, f).map(Ordering::reverse),
        }
    }

    fn offset(self, origin: i64) -> f64 {
        match self {
            Self::Integer(v) => (i128::from(v) - i128::from(origin)) as f64,
            Self::Float(v) => v - origin as f64,
        }
    }
}

// Keep each extremum at its real timestamp, including across gaps in
// irregular feeds. Direct reads avoid flattening an appended channel.
type Times = [SeriesX; 4];

fn sample_x(channel: &Channel, x: usize, row: usize) -> SeriesX {
    match channel.get(row, x) {
        super::Cell::I64(v) => SeriesX::Integer(v),
        super::Cell::F64(v) => SeriesX::Float(v),
        _ => SeriesX::Float(f64::NAN),
    }
}

fn times(channel: &Channel, x: usize, b: &Bucket) -> Times {
    [b.first_row, b.min_row, b.max_row, b.last_row].map(|row| sample_x(channel, x, row))
}

// Channel reductions keep infinities. In a plot they are missing samples,
// just like NaNs. A hidden finite peak may be none of the four retained
// rows, so revisit only affected buckets before caching their geometry.
fn finite_bucket(channel: &Channel, field: usize, mut b: Bucket) -> Bucket {
    if !b.min.is_infinite() && !b.max.is_infinite() {
        return b;
    }
    let rows = b.first_row..=b.last_row;
    b.first = f64::NAN;
    b.last = f64::NAN;
    b.min = f64::NAN;
    b.max = f64::NAN;
    for row in rows {
        let Some(v) = channel.get(row, field).as_f64().filter(|v| v.is_finite()) else {
            continue;
        };
        if b.first.is_nan() {
            (b.first, b.first_row) = (v, row);
            (b.min, b.min_row) = (v, row);
            (b.max, b.max_row) = (v, row);
        }
        if v < b.min {
            (b.min, b.min_row) = (v, row);
        }
        if v > b.max {
            (b.max, b.max_row) = (v, row);
        }
        (b.last, b.last_row) = (v, row);
    }
    b
}

/// One snapshot and projection shared by all lines in a plot. Rows are
/// sorted by x. Coordinates are local logical pixels, with y increasing
/// down the screen.
pub struct SeriesWindow {
    channel: Channel,
    rows: Range<usize>,
    visible: Range<usize>,
    x: usize,
    projection: Projection,
}

struct Projection {
    origin: i64,
    x: Range<f64>,
    y: Range<f64>,
    width: f64,
    height: f64,
}

impl SeriesWindow {
    /// Reduce one bucket per two logical pixels. Align the first bucket
    /// to a multiple of its row count so a one-row pan preserves interior
    /// peaks. The caller can include neighbours outside the visible range
    /// for interpolation and clip the result at the plot's edges.
    pub fn new(
        channel: &Channel,
        x_column: usize,
        rows: Range<usize>,
        x: Range<impl Into<SeriesX>>,
        y: Range<f64>,
        size: Size,
    ) -> Result<Self, ChannelError> {
        let x: Range<SeriesX> = x.start.into()..x.end.into();
        let projection = Projection::new(x.clone(), y, size)?;
        // Validate even on an empty plot. Locate the visible edges once
        // so one-shot and cached projections split the same buckets.
        channel.reduce(x_column, 0, 0, 0)?;
        let end = rows.end.min(channel.len());
        let rows = rows.start.min(end)..end;
        // Distant timestamps may project to the same pixel even in f64.
        // Split overscan from visible samples before rounding either one.
        let boundary = |edge: SeriesX, inclusive: bool| {
            let (mut a, mut b) = (rows.start, rows.end);
            while a < b {
                let mid = a + (b - a) / 2;
                let order = sample_x(channel, x_column, mid).compare(edge);
                if order == Some(Ordering::Less) || (inclusive && order == Some(Ordering::Equal)) {
                    a = mid + 1;
                } else {
                    b = mid;
                }
            }
            a
        };
        let visible = boundary(x.start, false)..boundary(x.end, true);
        Ok(Self {
            channel: channel.clone(),
            x: x_column,
            rows,
            visible,
            projection,
        })
    }

    /// The immutable revision used for both x and y reads.
    pub fn channel(&self) -> &Channel {
        &self.channel
    }

    /// Each continuous run contains at least two points.
    /// Skip nonfinite y samples inside a bucket and break at an
    /// entirely missing bucket. Keep a plot width of overscan for slides.
    pub fn runs(&self, column: usize) -> Result<Vec<Vec<Vec2>>, ChannelError> {
        let mut cache = SeriesCache::default();
        cache.update(
            &self.channel,
            self.x,
            &[column],
            self.visible.clone(),
            self.rows.clone(),
            self.projection.width as f32,
        )?;
        Ok(self.projection.project(&cache.columns[0], cache.stride))
    }
}

fn aligned_rows(channel: &Channel, rows: Range<usize>, width: f32) -> (Range<usize>, usize) {
    let end = rows.end.min(channel.len());
    let start = rows.start.min(end);
    let buckets = ((width / 2.) as usize).max(1);
    let stride = (end - start).div_ceil(buckets).max(1);
    (start - start % stride..end, stride)
}

impl Projection {
    fn new(x: Range<impl Into<SeriesX>>, y: Range<f64>, size: Size) -> Result<Self, ChannelError> {
        // Use an exactly representable origin so a range can contain
        // both floating and integer bounds without a rounding mismatch.
        let start = x.start.into();
        let origin = match start {
            SeriesX::Integer(v) if v.unsigned_abs() >= (1 << 52) => v & !1023,
            SeriesX::Float(v) if v.abs() >= (1u64 << 52) as f64 => (v as i64) & !1023,
            _ => 0,
        };
        let x = start.offset(origin)..x.end.into().offset(origin);
        let (w, h) = (f64::from(size.w), f64::from(size.h));
        if ![w, h, x.start, x.end, y.start, y.end]
            .into_iter()
            .all(f64::is_finite)
            || w < 0.
            || h < 0.
            || x.start >= x.end
            || y.start >= y.end
        {
            return Err(ChannelError(
                "invalid series dimensions or axis bounds".into(),
            ));
        }
        Ok(Self {
            origin,
            x,
            y,
            width: w,
            height: h,
        })
    }

    fn project(&self, field: &CachedColumn, stride: usize) -> Vec<Vec<Vec2>> {
        let mut runs = Vec::new();
        let mut run = Vec::with_capacity(field.buckets.len() * stride.min(4));
        // A huge polygon would lose subpixel precision when normalized
        // to its bounding box. Keep generous overscan for a y-axis glide.
        let limit = (4. * self.height).max(4096.);
        let point = |x: f64, y: f64| Vec2::new(x as f32, y.clamp(-limit, limit) as f32);
        let mut prev: Option<(f64, f64, f64, f64)> = None;
        for ([first, min, max, end], y) in field.samples() {
            if y.first.is_nan() {
                finish(&mut run, &mut runs);
                prev = None;
                continue;
            }
            let mut lo = (y.min_row, y.min, min);
            let mut hi = (y.max_row, y.max, max);
            if hi.0 < lo.0 {
                std::mem::swap(&mut lo, &mut hi);
            }
            // First, the two extrema in row order, then last. Tied rows
            // are adjacent, including the case of a single-sample bucket.
            let mut last = None;
            for (row, v, x) in [
                (y.first_row, y.first, first),
                lo,
                hi,
                (y.last_row, y.last, end),
            ] {
                if last == Some(row) {
                    continue;
                }
                last = Some(row);
                let t = x.offset(self.origin);
                if !t.is_finite() || !v.is_finite() {
                    finish(&mut run, &mut runs);
                    prev = None;
                    continue;
                }
                let px = scale(t, &self.x, self.width);
                let py = self.height - scale(v, &self.y, self.height);
                if let Some((ax, ay, from_t, from_v)) = prev {
                    // Clip before narrowing to f32. Two samples can span
                    // millions of pixels in a deeply zoomed window.
                    let (left, right) = (-self.width, 2. * self.width);
                    // A finite neighbour can overflow in pixels. Find the
                    // crossing in source units then project just that point.
                    let overflow = || !(px - ax).is_finite() || !(py - ay).is_finite();
                    let y_at = |edge| {
                        if !overflow() {
                            return interpolate(edge, ax, px, ay, py);
                        }
                        let x = self.x.start + (edge / self.width) * (self.x.end - self.x.start);
                        let y = interpolate(x, from_t, t, from_v, v);
                        self.height - scale(y, &self.y, self.height)
                    };
                    if ax < left && left < px {
                        run.push(point(left, y_at(left)));
                    }
                    // A neighbour outside the scale can be trillions of
                    // pixels away. Preserve both crossings before clamping
                    // the offscreen portion, so stroke and fill still agree.
                    if ay.abs() > limit || py.abs() > limit {
                        let first = if ay < py { -limit } else { limit };
                        for edge in [first, -first] {
                            if (ay < edge && edge < py) || (ay > edge && edge > py) {
                                let x = if !overflow() {
                                    interpolate(edge, ay, py, ax, px)
                                } else {
                                    let y = self.y.start
                                        + (1. - edge / self.height) * (self.y.end - self.y.start);
                                    let x = interpolate(y, from_v, v, from_t, t);
                                    scale(x, &self.x, self.width)
                                };
                                if x > left && x < right {
                                    run.push(point(x, edge));
                                }
                            }
                        }
                    }
                    if ax < right && right < px {
                        run.push(point(right, y_at(right)));
                    }
                }
                if px >= -self.width && px <= 2. * self.width {
                    run.push(point(px, py));
                }
                prev = Some((px, py, t, v));
            }
        }
        finish(&mut run, &mut runs);
        runs
    }
}

// Normalize before scaling so even a range narrower than 1e-12 fills
// the plot. Halve first when opposite finite endpoints overflow a span.
fn scale(v: f64, axis: &Range<f64>, size: f64) -> f64 {
    if size == 0. {
        return 0.;
    }
    let span = axis.end - axis.start;
    let fraction = if span.is_infinite() || (v - axis.start).is_infinite() {
        (v * 0.5 - axis.start * 0.5) / (axis.end * 0.5 - axis.start * 0.5)
    } else {
        (v - axis.start) / span
    };
    fraction * size
}

fn interpolate(v: f64, a: f64, b: f64, start: f64, end: f64) -> f64 {
    if (b - a).is_infinite() {
        return interpolate(v * 0.5, a * 0.5, b * 0.5, start, end);
    }
    if (end - start).is_infinite() {
        return 2. * interpolate(v, a, b, start * 0.5, end * 0.5);
    }
    // Work from the closer endpoint to avoid catastrophic cancellation
    // when the other one is far outside the plot.
    if (v - a).abs() < (v - b).abs() {
        start + (end - start) * ((v - a) / (b - a))
    } else {
        end + (start - end) * ((v - b) / (a - b))
    }
}

fn finish(run: &mut Vec<Vec2>, runs: &mut Vec<Vec<Vec2>>) {
    if run.len() >= 2 {
        runs.push(std::mem::take(run));
    } else {
        run.clear();
    }
}

/// The previous aligned reduction of one plot. A cache owns only buckets,
/// never a reference to the source channel. Give each independently panned
/// chart its own cache. Use [`SeriesWindow`] for a one-shot projection.
#[derive(Default)]
pub struct SeriesCache {
    source: Option<(u64, u64)>,
    x: usize,
    visible: Range<usize>,
    drawn: Range<usize>,
    bounds: (f64, f64),
    full: Range<usize>,
    stride: usize,
    width: f32,
    columns: Vec<CachedColumn>,
    scratch: Vec<Bucket>,
}

#[derive(Default)]
struct CachedColumn {
    index: usize,
    buckets: Vec<TimedBucket>,
    // Temporary replacements for up to two buckets straddling the viewport.
    // The original complete buckets stay available to the next pan.
    edges: Vec<Edge>,
}

// Keep extrema and their timestamps together through every pan and resize.
#[derive(Clone, Copy)]
struct TimedBucket {
    times: Times,
    values: Bucket,
}

struct Edge {
    slot: usize,
    bucket: TimedBucket,
}

impl CachedColumn {
    fn samples(&self) -> impl Iterator<Item = (Times, &Bucket)> {
        let mut edges = self.edges.as_slice();
        let mut i = 0;
        std::iter::from_fn(move || {
            if let Some((edge, rest)) = edges.split_first().filter(|(e, _)| e.slot == i) {
                edges = rest;
                if edges.first().is_none_or(|e| e.slot != i) {
                    i += 1;
                }
                return Some((edge.bucket.times, &edge.bucket.values));
            }
            let b = self.buckets.get(i)?;
            i += 1;
            Some((b.times, &b.values))
        })
    }
}

impl SeriesCache {
    /// Prepare x and the listed y columns and return their combined visible
    /// finite y bounds (NaN, NaN for no finite values). The drawn interval contains
    /// the visible interval and may extend either edge for interpolation
    /// or sliding. Only complete aligned buckets from the same revision
    /// and column may be reused. An error invalidates all prepared runs.
    pub fn update(
        &mut self,
        channel: &Channel,
        x: usize,
        fields: &[usize],
        visible: Range<usize>,
        drawn: Range<usize>,
        width: f32,
    ) -> Result<(f64, f64), ChannelError> {
        // Invalidate before validation as well as before mutation.
        let prior = self.source.take();
        if !width.is_finite()
            || width < 0.
            || drawn.start > visible.start
            || visible.start > visible.end
            || visible.end > drawn.end
        {
            return Err(ChannelError("invalid series width or row interval".into()));
        }
        // Pointer movement leaves the interval unchanged. Reuse the
        // edges and extrema too, even when the last bucket is partial.
        let source = (channel.id(), channel.rev());
        if prior == Some(source)
            && self.visible == visible
            && self.drawn == drawn
            && self.width == width
            && self.x == x
            && self
                .columns
                .iter()
                .map(|c| c.index)
                .eq(fields.iter().copied())
        {
            self.source = prior;
            return Ok(self.bounds);
        }
        let (rows, stride) = aligned_rows(channel, drawn.clone(), width);
        let stop = visible.end.min(rows.end);
        let full = rows.start..rows.end - rows.len() % stride;
        channel.reduce(x, 0, 0, 0)?;
        let reusable = prior == Some(source) && self.stride == stride && self.x == x;
        let overlap = self.full.start.max(full.start)..self.full.end.min(full.end);
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        self.columns
            .resize_with(fields.len(), CachedColumn::default);
        for (column, &index) in self.columns.iter_mut().zip(fields) {
            let buckets = &mut column.buckets;
            let timed = |bucket| {
                let values = finite_bucket(channel, index, bucket);
                TimedBucket {
                    times: times(channel, x, &values),
                    values,
                }
            };
            let mut append_from = full.start;
            if reusable && column.index == index && !buckets.is_empty() && !overlap.is_empty() {
                let old = (overlap.start - self.full.start) / stride;
                let new = (overlap.start - full.start) / stride;
                let kept = overlap.len() / stride;
                if new + kept > buckets.len() {
                    buckets.resize(new + kept, buckets[old]);
                }
                if old != new {
                    buckets.copy_within(old..old + kept, new);
                }
                buckets.truncate(new + kept);
                if new != 0 {
                    channel.reduce_into(
                        index,
                        full.start,
                        overlap.start,
                        new,
                        &mut self.scratch,
                    )?;
                    for (dest, &values) in buckets[..new].iter_mut().zip(&self.scratch) {
                        *dest = timed(values);
                    }
                }
                append_from = overlap.end;
            } else {
                buckets.clear();
            }
            column.index = index;
            // Validate even an empty field on a cold update.
            if append_from < full.end || buckets.is_empty() {
                let count = (full.end - append_from) / stride;
                channel.reduce_into(index, append_from, full.end, count, &mut self.scratch)?;
                buckets.extend(self.scratch.iter().copied().map(timed));
            }
            if full.end < rows.end {
                channel.reduce_into(index, full.end, rows.end, 1, &mut self.scratch)?;
                buckets.push(timed(self.scratch[0]));
            }
            column.edges.clear();
            let start = visible.start.min(stop);
            let mut prior_slot = None;
            for cut in [start, stop] {
                if cut == rows.end || (cut - rows.start) % stride == 0 {
                    continue;
                }
                let slot = (cut - rows.start) / stride;
                if prior_slot == Some(slot) {
                    continue;
                }
                prior_slot = Some(slot);
                let a = rows.start + slot * stride;
                let b = rows.end.min(a + stride);
                // Split once or twice, retaining both adjacent samples
                // even for a viewport entirely between two rows.
                let mut from = a;
                for to in [start.clamp(a, b), stop.clamp(a, b), b] {
                    if from == to {
                        continue;
                    }
                    channel.reduce_into(index, from, to, 1, &mut self.scratch)?;
                    let bucket = timed(self.scratch[0]);
                    if from >= start && to <= stop {
                        lo = lo.min(bucket.values.min);
                        hi = hi.max(bucket.values.max);
                    }
                    column.edges.push(Edge { slot, bucket });
                    from = to;
                }
            }
            let first = (start - rows.start).div_ceil(stride);
            let last = if stop == rows.end {
                buckets.len()
            } else {
                (stop - rows.start) / stride
            };
            for b in &buckets[first..last.max(first)] {
                lo = lo.min(b.values.min);
                hi = hi.max(b.values.max);
            }
        }
        self.x = x;
        self.source = Some(source);
        self.full = full;
        self.stride = stride;
        self.width = width;
        self.visible = visible;
        self.drawn = drawn;
        self.bounds = if lo > hi {
            (f64::NAN, f64::NAN)
        } else {
            (lo, hi)
        };
        Ok(self.bounds)
    }

    /// Project the y field at zero-based position `series` in the last
    /// successful update. Axis changes do not change the bucket contents.
    pub fn runs(
        &self,
        series: usize,
        x: Range<impl Into<SeriesX>>,
        y: Range<f64>,
        height: f32,
    ) -> Result<Vec<Vec<Vec2>>, ChannelError> {
        let field = self
            .columns
            .get(series)
            .filter(|_| self.source.is_some())
            .ok_or_else(|| ChannelError("no such prepared series".into()))?;
        let projection = Projection::new(x, y, Size::new(self.width, height))?;
        Ok(projection.project(field, self.stride))
    }

    /// Current allocated bucket storage, including the shared edge scratch.
    pub fn allocated_bytes(&self) -> usize {
        self.scratch.capacity() * size_of::<Bucket>()
            + self
                .columns
                .iter()
                .map(|c| {
                    c.buckets.capacity() * size_of::<TimedBucket>()
                        + c.edges.capacity() * size_of::<Edge>()
                })
                .sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::Column;

    fn channel(y: Vec<f64>) -> Channel {
        Channel::table(vec![
            ("t".into(), Column::I64((0..y.len() as i64).collect())),
            ("v".into(), Column::F64(y)),
        ])
        .unwrap()
    }

    #[test]
    fn stationary_window_skips_edge_reduction_until_the_visible_interval_changes() {
        let ch = channel((0..120).map(f64::from).collect());
        let mut cache = SeriesCache::default();
        for start in [1, 2] {
            cache.scratch.clear();
            let bounds = cache.update(&ch, 0, &[1], start..108, 0..111, 20.).unwrap();
            assert_eq!(bounds, (start as f64, 107.));
            assert!(!cache.scratch.is_empty());
            cache.scratch.clear();
            assert_eq!(
                cache.update(&ch, 0, &[1], start..108, 0..111, 20.).unwrap(),
                bounds
            );
            assert!(cache.scratch.is_empty(), "a hover reduced an edge again");
        }
    }

    #[test]
    fn aligned_extrema_survive_a_pan_and_keep_the_partial_tail() {
        // Two full four-row buckets and a tail. The first includes a
        // neighbour outside the window, the second has repeated extrema.
        let ch = channel(vec![5., 9., 1., 3., 1., 1., 9., 9., 4., 2.]);
        let pan = |start: usize| {
            let x = start as f64;
            SeriesWindow::new(
                &ch,
                0,
                start..start + 8,
                x..x + 8.,
                0.0..10.,
                Size::new(4., 10.),
            )
            .unwrap()
            .runs(1)
            .unwrap()
        };
        let a = pan(1);
        let b = pan(2);
        assert_eq!(a.len(), 1);
        assert_eq!(
            a[0],
            vec![
                Vec2::new(-0.5, 5.),
                Vec2::new(0., 1.),
                Vec2::new(0.5, 9.),
                Vec2::new(1., 7.),
                Vec2::new(1.5, 9.),
                Vec2::new(2.5, 1.),
                Vec2::new(3., 1.),
                Vec2::new(3.5, 6.),
            ]
        );
        for (p, q) in a[0].iter().zip(&b[0]) {
            assert_eq!(p.x - 0.5, q.x);
            assert_eq!(p.y, q.y);
        }
        assert_eq!(b[0].last(), Some(&Vec2::new(3.5, 8.)));
    }

    #[test]
    fn missing_buckets_split_runs_and_isolated_points_are_omitted() {
        let ch = channel(vec![0., 1., f64::NAN, 3., f64::NAN, 5., 6.]);
        let plot = SeriesWindow::new(&ch, 0, 0..100, 0.0..6., 0.0..6., Size::new(18., 6.)).unwrap();
        assert_eq!(
            plot.runs(1).unwrap(),
            vec![
                vec![Vec2::new(0., 6.), Vec2::new(3., 5.)],
                vec![Vec2::new(15., 1.), Vec2::new(18., 0.)],
            ]
        );
        assert!(plot.runs(2).is_err());
        let empty = SeriesWindow::new(&ch, 0, 7..7, 0.0..6., 0.0..6., Size::ZERO).unwrap();
        assert!(empty.runs(1).unwrap().is_empty());
    }

    #[test]
    fn zoom_between_samples_interpolates_both_clip_edges() {
        let ch = channel(vec![0., 1.]);
        let plot =
            SeriesWindow::new(&ch, 0, 0..2, 0.5..0.501, 0.0..1., Size::new(100., 1000.)).unwrap();
        assert_eq!(
            plot.runs(1).unwrap(),
            vec![vec![Vec2::new(-100., 501.), Vec2::new(200., 498.)]]
        );
        assert!(SeriesWindow::new(&ch, 0, 0..2, 1.0..1., 0.0..1., Size::ZERO).is_err());
    }
    #[test]
    fn finite_neighbours_span_the_plot_even_when_pixel_coordinates_overflow() {
        let ch = channel(vec![0., 1.]);
        let runs = |x, y| {
            SeriesWindow::new(&ch, 0, 0..2, x, y, Size::new(100., 100.))
                .unwrap()
                .runs(1)
                .unwrap()
        };
        let tiny = 0.0..1e-320;
        let origin = Vec2::new(0., 100.);
        assert_eq!(
            runs(tiny.clone(), 0.0..1.),
            vec![vec![origin, Vec2::new(200., 100.)]]
        );
        assert_eq!(
            runs(tiny.clone(), tiny.clone()),
            vec![vec![origin, Vec2::new(200., -100.)]]
        );
        let vertical = runs(0.0..1., tiny);
        assert_eq!(vertical[0][..2], [origin, Vec2::new(0., -4096.)]);
    }

    #[test]
    fn auto_range_keeps_finite_peaks_in_whole_and_split_buckets() {
        // One bucket. Its ordinary extrema are both infinite. On the
        // inner interval neither finite peak is its first or last value.
        let ch = channel(vec![
            50.,
            f64::INFINITY,
            3.,
            9.,
            1.,
            4.,
            f64::NEG_INFINITY,
            -50.,
        ]);
        let mut cache = SeriesCache::default();
        for (visible, expected) in [(0..8, (-50., 50.)), (1..7, (1., 9.)), (0..8, (-50., 50.))] {
            assert_eq!(
                cache.update(&ch, 0, &[1], visible, 0..8, 2.).unwrap(),
                expected
            );
        }
        let (lo, hi) = cache.update(&ch, 0, &[1], 1..7, 1..7, 2.).unwrap();
        assert_eq!((lo, hi), (1., 9.));
        // Alignment retains row 0 for interpolation outside the visible
        // range. With an eight-pixel height, y = 9 - sample.
        let runs = cache.runs(0, 2.0..5., lo..hi, 8.).unwrap();
        assert_eq!(
            runs[0].iter().map(|p| p.y).collect::<Vec<_>>(),
            [-41., 6., 0., 8., 5.]
        );
        let empty = cache.update(&ch, 0, &[1], 1..2, 0..8, 2.).unwrap();
        assert!(empty.0.is_nan() && empty.1.is_nan());
    }

    #[test]
    fn infinite_samples_still_break_the_run() {
        for column in [0, 1] {
            let ch = Channel::table(vec![
                ("x".into(), Column::F64(vec![0., f64::INFINITY])),
                ("y".into(), Column::F64(vec![0., 1.])),
            ])
            .unwrap();
            let plot =
                SeriesWindow::new(&ch, column, 0..2, 0.0..1., 0.0..1., Size::new(100., 100.))
                    .unwrap();
            assert!(plot.runs(1 - column).unwrap().is_empty());
        }
    }

    #[test]
    fn small_ranges_and_large_offsets_share_the_same_endpoints() {
        for (a, b) in [
            (0., 1e-13),
            (1e15, 1e15 + 0.125),
            (0., 1e-320),
            (-1e308, 1e308),
        ] {
            let ch = Channel::table(vec![("t".into(), Column::F64(vec![a, b]))]).unwrap();
            let plot = SeriesWindow::new(&ch, 0, 0..2, a..b, a..b, Size::new(100., 100.)).unwrap();
            assert_eq!(
                plot.runs(0).unwrap(),
                vec![vec![Vec2::new(0., 100.), Vec2::new(100., 0.)]]
            );
        }
    }

    #[test]
    fn integer_timestamps_keep_their_spacing_across_a_change_of_origin() {
        let mut cache = SeriesCache::default();
        for step in [1i64, 64] {
            let t = 1_700_000_000_000_000_000i64;
            let xs = vec![t - 1024, t, t + step, t + 4 * step, t + 1024];
            let ch = Channel::table(vec![
                ("x".into(), Column::I64(xs)),
                ("v".into(), Column::F64(vec![1., 1., 2., 1., 1.])),
            ])
            .unwrap();
            cache.update(&ch, 0, &[1], 0..4, 0..4, 100.).unwrap();
            cache.update(&ch, 0, &[1], 1..4, 1..5, 100.).unwrap();
            let axes = t..t + 4 * step;
            let fresh =
                SeriesWindow::new(&ch, 0, 1..5, axes.clone(), 0.0..2., Size::new(100., 100.))
                    .unwrap();
            let runs = cache.runs(0, axes, 0.0..2., 100.).unwrap();
            assert_eq!(runs, fresh.runs(1).unwrap());
            assert_eq!(runs[0][1], Vec2::new(25., 0.));
            if step == 64 {
                assert_eq!(
                    cache
                        .runs(0, t as f64..(t + 256) as f64, 0.0..2., 100.)
                        .unwrap(),
                    runs
                );
            }
        }
    }

    #[test]
    fn exact_endpoints_follow_the_drawn_window_across_appended_chunks() {
        let t = 1_700_000_000_000_000_000i64;
        let ch = Channel::table(vec![("x".into(), Column::I64(vec![0, 1, t]))]).unwrap();
        let ch = ch
            .append(vec![("x".into(), Column::I64(vec![t + 1]))], None)
            .unwrap();
        let mut cache = SeriesCache::default();
        cache.update(&ch, 0, &[0], 0..2, 0..2, 100.).unwrap();
        assert_eq!(cache.columns[0].buckets.len(), 2);
        cache.update(&ch, 0, &[0], 2..4, 2..4, 100.).unwrap();
        let xs = &cache.columns[0].buckets;
        assert_eq!(
            [xs[0].times[0].offset(t), xs[1].times[0].offset(t)],
            [0., 1.]
        );
        cache.update(&ch, 0, &[0], 0..2, 0..2, 100.).unwrap();
        assert_eq!(cache.columns[0].buckets[0].times[0].offset(0), 0.);
    }

    #[test]
    fn irregular_samples_keep_the_peak_at_the_actual_x_after_panning() {
        let ch = Channel::table(vec![
            (
                "x".into(),
                Column::F64(vec![
                    0., 100000., 100001., 100002., 100003., 100004., 100005., 100006., 100007.,
                ]),
            ),
            (
                "v".into(),
                Column::F64(vec![0., 10., 0., 0., 1., 0., 0., 0., 0.]),
            ),
        ])
        .unwrap();
        let mut cache = SeriesCache::default();
        for first in [0, 3, 0] {
            let drawn = first..first + 6;
            cache
                .update(&ch, 0, &[1], first + 1..drawn.end, drawn.clone(), 4.)
                .unwrap();
            let x = (100000. + first as f64)..(100004. + first as f64);
            let fresh =
                SeriesWindow::new(&ch, 0, drawn, x.clone(), 0.0..10., Size::new(4., 10.)).unwrap();
            let runs = cache.runs(0, x, 0.0..10., 10.).unwrap();
            assert_eq!(runs, fresh.runs(1).unwrap());
            assert!(runs[0].contains(&Vec2::new(0., if first == 0 { 0. } else { 9. })));
        }
    }

    #[test]
    fn exact_integer_bounds_can_touch_two_to_53_or_lie_in_a_wide_gap() {
        let t = 1_700_000_000_000_000_000i64;
        for (xs, axis) in [
            (
                vec![1i64 << 53, (1i64 << 53) + 1],
                (1i64 << 53)..(1i64 << 53) + 1,
            ),
            (vec![0, t], t - 2..t - 1),
        ] {
            let ch = Channel::table(vec![
                ("x".into(), Column::I64(xs)),
                ("y".into(), Column::F64(vec![0., 1.])),
            ])
            .unwrap();
            let mut cache = SeriesCache::default();
            cache.update(&ch, 0, &[1], 0..2, 0..2, 100.).unwrap();
            let fresh =
                SeriesWindow::new(&ch, 0, 0..2, axis.clone(), 0.0..1., Size::new(100., 100.))
                    .unwrap();
            let runs = cache.runs(0, axis, 0.0..1., 100.).unwrap();
            assert_eq!(fresh.runs(1).unwrap(), runs);
            assert!(!runs.is_empty());
        }
    }

    #[test]
    fn wide_integer_window_keeps_the_last_visible_peak_separate_from_overscan() {
        let t = 1_700_000_000_000_000_000i64;
        let ch = Channel::table(vec![
            ("x".into(), Column::I64(vec![0, t, t + 1, t + 2])),
            ("y".into(), Column::F64(vec![0., 10., 20., 30.])),
        ])
        .unwrap();
        for end in [SeriesX::Integer(t), SeriesX::Float(t as f64)] {
            let axis = SeriesX::Integer(0)..end;
            let plot = SeriesWindow::new(&ch, 0, 0..4, axis, 0.0..30., Size::new(1., 30.)).unwrap();
            assert_eq!(plot.visible, 0..2);
            assert!(plot.runs(1).unwrap()[0].contains(&Vec2::new(1., 20.)));
        }
    }

    #[test]
    fn float_samples_respect_unrepresentable_integer_bounds() {
        let t = 1_700_000_000_000_000_000i64;
        let ch = Channel::table(vec![("x".into(), Column::F64(vec![t as f64]))]).unwrap();
        for (axis, visible) in [(0..t - 1, 0..0), (t + 1..t + 2, 1..1), (t..t + 1, 0..1)] {
            let plot = SeriesWindow::new(&ch, 0, 0..1, axis, 0.0..1., Size::new(1., 1.)).unwrap();
            assert_eq!(plot.visible, visible);
        }
    }

    #[test]
    fn integer_projection_uses_the_axis_origin_even_with_a_distant_neighbour() {
        let t = 1_700_000_000_000_000_000i64;
        let ch = Channel::table(vec![
            ("x".into(), Column::I64(vec![0, t, t + 1, t + 4])),
            ("y".into(), Column::F64(vec![1., 1., 2., 1.])),
        ])
        .unwrap();
        let mut cache = SeriesCache::default();
        cache.update(&ch, 0, &[1], 1..4, 0..4, 100.).unwrap();
        let fresh =
            SeriesWindow::new(&ch, 0, 0..4, t..t + 4, 0.0..2., Size::new(100., 100.)).unwrap();
        assert_eq!(
            fresh.runs(1).unwrap(),
            cache.runs(0, t..t + 4, 0.0..2., 100.).unwrap()
        );
    }

    #[test]
    fn a_tiny_fractional_window_between_integer_rows_keeps_its_span() {
        let ch = Channel::table(vec![("x".into(), Column::I64(vec![-1, 1]))]).unwrap();
        let plot =
            SeriesWindow::new(&ch, 0, 0..2, 0.0..1e-13, -1.0..1., Size::new(100., 100.)).unwrap();
        assert_eq!(plot.runs(0).unwrap()[0].len(), 2);
    }

    #[test]
    fn distant_neighbours_keep_their_intersection_with_the_visible_plot() {
        let ch = channel(vec![1e6, 0., 1., -1e6]);
        let mut cache = SeriesCache::default();
        assert_eq!(
            cache.update(&ch, 0, &[1], 1..3, 0..4, 160.).unwrap(),
            (0., 1.)
        );
        let runs = cache.runs(0, 1.0..2., 0.0..1., 160.).unwrap();
        assert_eq!(runs[0].len(), 6);
        assert!(runs[0].iter().all(|p| p.y.abs() <= 4096.));
        assert!(
            (runs[0][1].x + 4256. / 1e6).abs() < 1e-7,
            "preserve slope: {runs:?}"
        );
        assert!((runs[0][4].x - (160. + 4096. / 1_000_001.)).abs() < 1e-5);
    }

    #[test]
    fn offscreen_outliers_do_not_hide_extrema_at_either_visible_edge() {
        let ch = Channel::table(vec![
            (
                "x".into(),
                Column::I64(vec![0, 1, 2, 3, 900, 901, 902, 903, 904, 905, 906, 907]),
            ),
            (
                "v".into(),
                Column::F64(vec![
                    1000., -1000., 0., 100., 0., 0., 0., 0., 0., 0., -100., -1000.,
                ]),
            ),
        ])
        .unwrap();
        let mut cache = SeriesCache::default();
        for width in [4., 1., 20., 4.] {
            let bounds = cache.update(&ch, 0, &[1], 3..11, 2..12, width).unwrap();
            assert_eq!(bounds, (-100., 100.));
            let runs = cache.runs(0, 3i64..906, -100.0..100., 10.).unwrap();
            let fresh = SeriesWindow::new(
                &ch,
                0,
                2..12,
                3i64..906,
                -100.0..100.,
                Size::new(width, 10.),
            )
            .unwrap();
            assert_eq!(runs, fresh.runs(1).unwrap());
            assert!(runs[0].contains(&Vec2::new(0., 0.)));
            assert!(runs[0].contains(&Vec2::new(width, 10.)));
        }
    }

    #[test]
    fn both_edges_of_the_scale_can_fall_inside_a_single_bucket() {
        let ch = channel(vec![900., 3., 4., 5., 6., 7., -500., -800.]);
        let mut cache = SeriesCache::default();
        for width in [1., 4., 6., 10., 64.] {
            for start in 0..8 {
                for stop in start + 1..=8 {
                    let b = ch.reduce(1, start, stop, 1).unwrap()[0];
                    assert_eq!(
                        cache
                            .update(&ch, 0, &[1], start..stop, 0..8, width)
                            .unwrap(),
                        (b.min, b.max)
                    );
                }
            }
            let bounds = cache.update(&ch, 0, &[1], 4..4, 3..5, width).unwrap();
            assert!(bounds.0.is_nan() && bounds.1.is_nan());
        }
    }

    #[test]
    fn panning_matches_fresh_geometry_and_exact_visible_bounds() {
        // Same stride across both pan directions, crossing bucket edges,
        // then a distant jump, resize, and y column changes.
        let ch = channel(
            (0..500)
                .map(|i| match i {
                    0 | 17 => -500.,
                    39..=53 => f64::NAN,
                    _ => (i * 73 % 101) as f64,
                })
                .collect(),
        );
        let mut cache = SeriesCache::default();
        for width in [20., 17., 1., 500.] {
            for first in (0usize..28)
                .chain((0..28).rev())
                .chain([217, 260, 159, 12, 389, 419])
            {
                let visible = first..first + 99;
                let drawn = first.saturating_sub(2);
                let fields: &[usize] = if first == 12 { &[1, 0] } else { &[1] };
                let (lo, hi) = cache
                    .update(&ch, 0, fields, visible.clone(), drawn..visible.end, width)
                    .unwrap();
                let mut bounds = (f64::INFINITY, f64::NEG_INFINITY);
                let x = first as f64..visible.end as f64;
                let y = -500.0..500.;
                let fresh = SeriesWindow::new(
                    &ch,
                    0,
                    drawn..visible.end,
                    x.clone(),
                    y.clone(),
                    Size::new(width, 91.),
                )
                .unwrap();
                for (i, &field) in fields.iter().enumerate() {
                    let b = ch.reduce(field, first, visible.end, 1).unwrap()[0];
                    bounds = (bounds.0.min(b.min), bounds.1.max(b.max));
                    assert_eq!(
                        cache.runs(i, x.clone(), y.clone(), 91.).unwrap(),
                        fresh.runs(field).unwrap()
                    );
                }
                assert_eq!((lo, hi), bounds, "first={first}, width={width}");
            }
        }
    }

    #[test]
    fn changes_of_source_revision_and_column_and_failed_updates_do_not_leak_buckets() {
        let original = channel(vec![1.; 120]);
        let revised = original
            .publish(vec![
                ("t".into(), Column::I64((0..120).collect())),
                ("v".into(), Column::F64(vec![2.; 120])),
            ])
            .unwrap();
        let other = channel(vec![3.; 120]);
        let mut cache = SeriesCache::default();
        for (source, expected) in [
            (&original, 1.),
            (&revised, 2.),
            (&original, 1.),
            (&other, 3.),
        ] {
            assert_eq!(
                cache.update(source, 0, &[1], 1..110, 0..110, 20.).unwrap(),
                (expected, expected)
            );
        }
        assert_eq!(
            cache.update(&other, 0, &[0], 1..110, 0..110, 20.).unwrap(),
            (1., 109.)
        );
        assert!(
            cache
                .update(&other, 0, &[1, 8], 5..114, 4..114, 20.)
                .is_err()
        );
        assert!(cache.runs(0, 0.0..100., 0.0..20., 10.).is_err());
        assert_eq!(
            cache.update(&other, 0, &[1], 1..110, 0..110, 20.).unwrap(),
            (3., 3.)
        );
        for (visible, drawn, width) in [
            (1..110, 0..110, -1.),
            (1..110, 2..110, 20.),
            (1..110, 0..109, 20.),
        ] {
            cache.update(&other, 0, &[1], 1..110, 0..110, 20.).unwrap();
            assert!(
                cache
                    .update(&other, 0, &[1], visible, drawn, width)
                    .is_err()
            );
            assert!(cache.runs(0, 0.0..100., 0.0..20., 10.).is_err());
        }
        let empty = cache.update(&other, 0, &[1], 5..5, 5..5, 20.).unwrap();
        assert!(empty.0.is_nan() && empty.1.is_nan());
        assert!(cache.runs(0, 0.0..100., 0.0..20., 10.).unwrap().is_empty());
    }
}
