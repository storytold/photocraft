//! Sampled tips painted below their defined size, as measured in the reference application
//! (#18235, #19087): a pyramid of `[1, 2, 1] / 4` tent levels centred on the even source pixels,
//! two neighbouring levels blended linearly in the brush size, placed on the same hot spot as
//! the tip at its defined size (the centre of source pixel `floor(side / 2)`).

use crate::tile::{Mips, bilinear_zero};

/// One pyramid level: width, height, values.
pub(crate) type Level = (usize, usize, Vec<f32>);

/// Slack for the footprint's edges, in document pixels, so rounding never adds a pixel that only
/// touches the edge.
const TOUCH: f32 = 1e-3;

/// One axis of a level: `out[j] = (s[2j - 1] + 2 s[2j] + s[2j + 1]) / 4`, outside = 0.
fn tent(n: usize, get: impl Fn(usize) -> f32) -> impl Fn(usize) -> f32 {
    let at = move |i: usize| if i < n { get(i) } else { 0.0 };
    move |j| {
        let c = 2 * j;
        let left = if c == 0 { 0.0 } else { at(c - 1) };
        (left + 2.0 * at(c) + at(c + 1)) * 0.25
    }
}

/// The levels below the full-size bitmap `(w, h, v)`, each half the size of the one before. A
/// level has a last texel centred just past an even side; only the first level's width lacks it.
/// A solid 10 px tip starts with rows `[0.75, 1, 1, 1, 1]` and columns `[0.75, 1, 1, 1, 1, 0.25]`.
pub(crate) fn levels(full: &Level) -> Vec<Level> {
    let mut out: Vec<Level> = Vec::new();
    loop {
        let (w, h, v) = out.last().unwrap_or(full);
        let (w, h) = (*w, *h);
        if w <= 2 && h <= 2 && !out.is_empty() || w <= 1 && h <= 1 {
            return out;
        }
        let nw = if out.is_empty() { w.div_ceil(2) } else { w / 2 + 1 };
        let nh = if h == 1 { 1 } else { h / 2 + 1 };
        let mut cols = Vec::with_capacity(nw * h);
        for row in v.chunks_exact(w) {
            let f = tent(w, |x| row[x]);
            cols.extend((0..nw).map(f));
        }
        let mut next = vec![0.0f32; nw * nh];
        for x in 0..nw {
            let f = tent(h, |y| cols[y * nw + x]);
            for y in 0..nh {
                next[y * nw + x] = f(y);
            }
        }
        out.push((nw, nh, next));
    }
}

/// The size a reduced tip is painted at. The reference paints whole-pixel sizes: 4.3 like 4, 7.5
/// like 8. The cursor ring takes the same size.
pub(crate) fn whole_size(size: f32) -> f32 {
    (size + 0.5).floor().max(1.0)
}

/// How one dab samples the pyramid. The dab is axis-aligned, unflipped and at full roundness.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ReducedTip {
    /// Source pixels per document pixel.
    step: f32,
    /// Index of the source pixel on the dab position, per axis.
    hot: (f32, f32),
    /// The finer level (0 = the full-size bitmap) and the share of the next one.
    level: usize,
    blend: f32,
    /// Pixel centres strictly between these offsets from the dab position are painted.
    x: (f32, f32),
    y: (f32, f32),
}

impl ReducedTip {
    /// The mapping of a `size` px dab, or `None` at the defined size and above.
    pub(crate) fn new(m: &Mips, size: f32) -> Option<Self> {
        let (w, h, _) = m.levels.first()?;
        let (w, h) = (*w, *h);
        let side = w.max(h) as f32;
        if m.reduced.is_empty() || !size.is_finite() || size <= 0.0 || size >= side {
            return None;
        }
        let step = side / whole_size(size);
        let level = (step.log2().floor() as usize).min(m.reduced.len());
        // Linear in the brush size between the two levels' own sizes.
        let blend = if level < m.reduced.len() { (2.0 - 2.0 * (1u64 << level.min(40)) as f32 / step).clamp(0.0, 1.0) } else { 0.0 };
        let hot = ((w / 2) as f32, (h / 2) as f32);
        // Pixel centres count from one document pixel before the hot spot's scaled offset. A
        // blurred level reaches one pixel further, and an odd width counts as the next even one.
        let more = if level >= 1 { 1.0 } else { 0.0 };
        let span = |hot: f32, n: usize| {
            let from = -hot / step - 1.0;
            (from + TOUCH, from + 1.0 + n as f32 / step + more - TOUCH)
        };
        let x = span(hot.0, w + w % 2);
        let y = if h.is_multiple_of(2) {
            span(hot.1, h)
        } else {
            // An odd height is centred. Measured at its edges: the full-size bitmap stops a little
            // early below, and from the second level on touching is enough.
            let half = h as f32 / step * 0.5 + 0.5;
            let (up, down) = match level {
                0 => (-TOUCH, -0.12),
                1 => (-TOUCH, -TOUCH),
                _ => (0.02, 0.02),
            };
            (-half - up, half + down)
        };
        Some(Self { step, hot, level, blend, x, y })
    }

    /// The document pixels a dab at `center` can paint: `[x0, y0, x1, y1]`, ends excluded.
    pub(crate) fn bounds(&self, center: (f64, f64)) -> [i32; 4] {
        // The casts saturate, so a far or non-finite centre gives a (possibly empty) rectangle.
        let lo = |c: f64, v: f32| (c + f64::from(v)).floor() as i32;
        let hi = |c: f64, v: f32| (c + f64::from(v)).ceil() as i32;
        [lo(center.0, self.x.0), lo(center.1, self.y.0), hi(center.0, self.x.1), hi(center.1, self.y.1)]
    }

    /// The tip's value for a pixel centre at `dx, dy` from the dab position, `None` outside the
    /// footprint.
    #[inline(always)]
    pub(crate) fn sample(&self, m: &Mips, dx: f32, dy: f32) -> Option<f32> {
        if !(dx > self.x.0 && dx < self.x.1 && dy > self.y.0 && dy < self.y.1) {
            return None;
        }
        let (u, v) = (dx * self.step + self.hot.0, dy * self.step + self.hot.1);
        let at = |level: usize| {
            let grid = if level == 0 { m.levels.first() } else { m.reduced.get(level - 1) };
            let k = 1.0 / (1u64 << level.min(40)) as f32;
            grid.map_or(0.0, |(w, h, d)| bilinear_zero(*w, *h, d, u * k, v * k))
        };
        let fine = at(self.level);
        Some(if self.blend > 0.0 { fine + (at(self.level + 1) - fine) * self.blend } else { fine })
    }
}
