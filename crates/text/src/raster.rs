//! Anti-aliased path rasterizer: exact signed-area accumulation (the "font-rs" technique), f32
//! coverage, nonzero-ish fill (|winding| clamped to 1). Curves are flattened to lines.

/// A 2D affine map `[a c e; b d f]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Xform(pub [f64; 6]);

impl Xform {
    pub const IDENTITY: Xform = Xform([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }
    /// `self ∘ o` (apply `o` first).
    pub fn mul(&self, o: &Xform) -> Xform {
        let [a, b, c, d, e, f] = self.0;
        let [oa, ob, oc, od, oe, of] = o.0;
        Xform([a * oa + c * ob, b * oa + d * ob, a * oc + c * od, b * oc + d * od, a * oe + c * of + e, b * oe + d * of + f])
    }
    /// The inverse map, `None` when singular or not finite.
    pub fn invert(&self) -> Option<Xform> {
        let [a, b, c, d, e, f] = self.0;
        let det = a * d - b * c;
        if !det.is_finite() || det.abs() < 1e-12 {
            return None;
        }
        let (ia, ib, ic, id) = (d / det, -b / det, -c / det, a / det);
        Some(Xform([ia, ib, ic, id, -(ia * e + ic * f), -(ib * e + id * f)]))
    }
    /// Largest scale factor (for flattening tolerance).
    pub fn max_scale(&self) -> f64 {
        let [a, b, c, d, ..] = self.0;
        (a * a + b * b).sqrt().max((c * c + d * d).sqrt())
    }
}

/// Receives flattened line segments.
pub trait LineSink {
    fn line(&mut self, p0: (f64, f64), p1: (f64, f64));
    /// Every one of `lines`, in order, as [`LineSink::line`] would take them.
    fn lines(&mut self, lines: &[Line]) {
        for &(p0, p1) in lines {
            self.line(p0, p1);
        }
    }
}

/// A line segment, from its first point to its second.
pub type Line = ((f64, f64), (f64, f64));

/// Collects the bounding box of everything drawn.
#[derive(Clone, Copy, Debug, Default)]
pub struct Bounds {
    pub rect: Option<[f64; 4]>,
}

impl Bounds {
    pub fn add(&mut self, p: (f64, f64)) {
        if !(p.0.is_finite() && p.1.is_finite()) {
            return;
        }
        self.rect = Some(match self.rect {
            None => [p.0, p.1, p.0, p.1],
            Some(r) => [r[0].min(p.0), r[1].min(p.1), r[2].max(p.0), r[3].max(p.1)],
        });
    }
}

impl Bounds {
    /// Grows these bounds to hold `other` as well.
    pub fn merge(&mut self, other: Bounds) {
        if let Some([x0, y0, x1, y1]) = other.rect {
            self.add((x0, y0));
            self.add((x1, y1));
        }
    }
}

impl LineSink for Bounds {
    fn line(&mut self, p0: (f64, f64), p1: (f64, f64)) {
        self.add(p0);
        self.add(p1);
    }

    /// Off the web, chunks of `lines` are bounded on all cores and the boxes merged: minimum and
    /// maximum take the same extremes in any order, so the bounds are the serial ones.
    #[cfg(not(target_arch = "wasm32"))]
    fn lines(&mut self, lines: &[Line]) {
        use rayon::prelude::*;
        let part = lines
            .par_chunks(8192)
            .map(|chunk| {
                let mut b = Bounds::default();
                chunk.iter().for_each(|&(p0, p1)| b.line(p0, p1));
                b
            })
            .reduce(Bounds::default, |mut a, b| {
                a.merge(b);
                a
            });
        self.merge(part);
    }
}

/// Estimate overlap work from the visible row spans. If duplicated visits alone exceed
/// a serial walk, handing each line to the serial accumulator does less work.
#[cfg(not(target_arch = "wasm32"))]
fn serial_is_cheaper(lines: &[Line], height: usize, band_rows: usize) -> bool {
    let (mut serial_rows, mut duplicated_rows) = (0u64, 0u64);
    for &(p0, p1) in lines {
        if p0.1 == p1.1 || !p0.1.is_finite() || !p1.1.is_finite() {
            continue;
        }
        let first = p0.1.min(p1.1).clamp(0.0, height as f64).floor() as usize;
        let end = p0.1.max(p1.1).clamp(0.0, height as f64).ceil() as usize;
        if end <= first {
            continue;
        }
        let n = (end - first) as u64;
        let extra_bands = ((end - 1) / band_rows - first / band_rows) as u64;
        serial_rows = serial_rows.saturating_add(n);
        duplicated_rows = duplicated_rows.saturating_add(n.saturating_mul(extra_bands));
    }
    duplicated_rows > serial_rows
}

impl LineSink for Coverage {
    fn line(&mut self, p0: (f64, f64), p1: (f64, f64)) {
        Coverage::line(self, p0, p1);
    }

    /// Off the web, the accumulator is split into bands of whole rows, one per task, and every
    /// band walks all of `lines` in order, keeping only the writes that land inside it. A line
    /// can write one past its row's end, into the next row's first slot (the next band's), and
    /// it does so here as well: a slot takes the very same additions in the very same order as
    /// one [`Coverage::line`] after another would give it, so the sums are bit for bit equal.
    #[cfg(not(target_arch = "wasm32"))]
    fn lines(&mut self, lines: &[Line]) {
        use rayon::prelude::*;
        /// Below this many lines, the bands cost more than they save.
        const PARALLEL_LINES: usize = 4096;
        let (width, height) = (self.width, self.height);
        /// Above this many rows, rounding a row's y to f32 can move it more than the band margin.
        const MAX_BANDED_ROWS: usize = 1 << 24;
        let threads = rayon::current_num_threads();
        // At most `height` rows, so a band's slots never outnumber the accumulator's.
        let band_rows = height.div_ceil(threads * 4).max(16).min(height);
        if lines.len() < PARALLEL_LINES || threads < 2 || width == 0 || height == 0 || height > MAX_BANDED_ROWS || serial_is_cheaper(lines, height, band_rows) {
            for &(p0, p1) in lines {
                Coverage::line(self, p0, p1);
            }
            return;
        }
        self.acc.par_chunks_mut(band_rows * width).enumerate().for_each(|(i, band)| {
            let start = i * band_rows * width;
            let end = start + band.len();
            // A line writes only into the rows its y span crosses, and one slot past the last of
            // them; the margin of a row either side absorbs the rounding to f32 in `accumulate`.
            let (first, last) = ((i * band_rows) as f64 - 2.0, ((i + 1) * band_rows) as f64 + 1.0);
            for &(p0, p1) in lines {
                if p0.1.max(p1.1) < first || p0.1.min(p1.1) >= last {
                    continue;
                }
                accumulate(width, height, p0, p1, |at, v| {
                    if (start..end).contains(&at) {
                        band[at - start] += v;
                    }
                });
            }
        });
    }
}

/// Adds a transformed axis-aligned rectangle.
pub fn rect_to(sink: &mut impl LineSink, xf: &Xform, x0: f64, y0: f64, x1: f64, y1: f64) {
    let p = [xf.apply(x0, y0), xf.apply(x1, y0), xf.apply(x1, y1), xf.apply(x0, y1)];
    for i in 0..4 {
        sink.line(p[i], p[(i + 1) % 4]);
    }
}

/// Coverage accumulation buffer of `width × height` pixels.
pub struct Coverage {
    pub width: usize,
    pub height: usize,
    acc: Vec<f32>,
}

impl Coverage {
    /// A zeroed accumulator, or `None` when its bytes cannot be reserved.
    pub fn try_new(width: usize, height: usize) -> Option<Self> {
        let n = width.checked_mul(height)?.checked_add(2)?;
        let mut acc = Vec::new();
        acc.try_reserve_exact(n).ok()?;
        acc.resize(n, 0.0);
        Some(Self { width, height, acc })
    }

    /// Adds a line segment (pixel coordinates, y down).
    pub fn line(&mut self, p0: (f64, f64), p1: (f64, f64)) {
        let acc = &mut self.acc;
        accumulate(self.width, self.height, p0, p1, |at, v| acc[at] += v);
    }

    /// Resolves the accumulation into per-pixel coverage in 0..=1, in place: the running sum
    /// overwrites the slots it has read, so the coverage takes no second buffer, and no fresh
    /// pages to fault in. `None` is kept for callers that budget a failed reservation.
    pub fn finish(self) -> Option<Vec<f32>> {
        let n = self.width * self.height;
        let mut acc = self.acc;
        let mut sum = 0.0f32;
        for v in &mut acc[..n] {
            sum += *v;
            *v = sum.abs().min(1.0);
        }
        acc.truncate(n);
        Some(acc)
    }
}

/// The signed-area additions a line segment (pixel coordinates, y down) makes to a `width` x
/// `height` accumulator, handed to `add` as (slot, amount) in the order [`Coverage::line`] makes
/// them. A slot may be one past its row's end: the next row's first, or past the last row.
fn accumulate(width: usize, height: usize, p0: (f64, f64), p1: (f64, f64), mut add: impl FnMut(usize, f32)) {
    let (w, h) = (width as f32, height as f32);
    if p0.1 == p1.1 || !(p0.0.is_finite() && p0.1.is_finite() && p1.0.is_finite() && p1.1.is_finite()) {
        return;
    }
    let (dir, (x0, y0), (x1, y1)) = if p0.1 < p1.1 { (1.0f32, p0, p1) } else { (-1.0f32, p1, p0) };
    let (x0, y0, x1, y1) = (x0 as f32, y0 as f32, x1 as f32, y1 as f32);
    // A finite f64 beyond f32 range becomes infinite here.
    if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
        return;
    }
    if y1 <= 0.0 || y0 >= h {
        return;
    }
    let dxdy = (x1 - x0) / (y1 - y0);
    let mut x = x0;
    let ys = y0.max(0.0);
    if y0 < 0.0 {
        x -= y0 * dxdy;
    }
    let ye = y1.min(h);
    let stride = width;
    let mut y = ys;
    let mut row = ys.floor() as usize;
    while y < ye {
        let ynext = ((row + 1) as f32).min(ye);
        let dy = ynext - y;
        let xnext = x + dxdy * dy;
        let d = dy * dir;
        let (xa, xb) = if x < xnext { (x, xnext) } else { (xnext, x) };
        let (xa, xb) = (xa.clamp(0.0, w), xb.clamp(0.0, w));
        let ls = row * stride;
        let x0f = xa.floor();
        let x0i = x0f as usize;
        let x1c = xb.ceil();
        let x1i = x1c as usize;
        if x1i <= x0i + 1 {
            let xmf = 0.5 * (xa + xb) - x0f;
            add(ls + x0i, d - d * xmf);
            add(ls + x0i + 1, d * xmf);
        } else {
            let s = 1.0 / (xb - xa);
            let x0frac = xa - x0f;
            let a0 = 0.5 * s * (1.0 - x0frac) * (1.0 - x0frac);
            let x1frac = xb - x1c + 1.0;
            let am = 0.5 * s * x1frac * x1frac;
            add(ls + x0i, d * a0);
            if x1i == x0i + 2 {
                add(ls + x0i + 1, d * (1.0 - a0 - am));
            } else {
                let a1 = s * (1.5 - x0frac);
                add(ls + x0i + 1, d * (a1 - a0));
                for xi in x0i + 2..x1i - 1 {
                    add(ls + xi, d * s);
                }
                let a2 = a1 + (x1i - x0i - 3) as f32 * s;
                add(ls + x1i - 1, d * (1.0 - a2 - am));
            }
            add(ls + x1i, d * am);
        }
        x = xnext;
        y = ynext;
        row += 1;
    }
}

/// Outline pen that transforms font-space points (y up) and flattens curves into a [`Coverage`].
pub struct Pen<'a, S: LineSink> {
    pub cov: &'a mut S,
    pub xf: Xform,
    start: (f64, f64),
    last: (f64, f64),
    /// Flattening tolerance in output pixels.
    tol: f64,
}

impl<'a, S: LineSink> Pen<'a, S> {
    pub fn new(cov: &'a mut S, xf: Xform) -> Self {
        Pen { cov, xf, start: (0.0, 0.0), last: (0.0, 0.0), tol: 0.03 }
    }
    fn to(&mut self, p: (f64, f64)) {
        self.cov.line(self.last, p);
        self.last = p;
    }
    fn segments(&self, a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> usize {
        // Deviation of the control polygon from the chord bounds the flattening error.
        let dd = ((a.0 - 2.0 * b.0 + c.0).powi(2) + (a.1 - 2.0 * b.1 + c.1).powi(2)).sqrt();
        ((0.75 * dd / self.tol).sqrt().ceil() as usize).clamp(1, 100)
    }
}

impl<S: LineSink> skrifa::outline::OutlinePen for Pen<'_, S> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        let p = self.xf.apply(x as f64, y as f64);
        self.start = p;
        self.last = p;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.xf.apply(x as f64, y as f64);
        self.to(p);
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        let a = self.last;
        let b = self.xf.apply(cx0 as f64, cy0 as f64);
        let c = self.xf.apply(x as f64, y as f64);
        let n = self.segments(a, b, c);
        for i in 1..=n {
            let t = i as f64 / n as f64;
            let mt = 1.0 - t;
            let p = (mt * mt * a.0 + 2.0 * mt * t * b.0 + t * t * c.0, mt * mt * a.1 + 2.0 * mt * t * b.1 + t * t * c.1);
            self.to(p);
        }
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let a = self.last;
        let b = self.xf.apply(cx0 as f64, cy0 as f64);
        let c = self.xf.apply(cx1 as f64, cy1 as f64);
        let d = self.xf.apply(x as f64, y as f64);
        let n = self.segments(a, b, c).max(self.segments(b, c, d));
        for i in 1..=n {
            let t = i as f64 / n as f64;
            let mt = 1.0 - t;
            let (k0, k1, k2, k3) = (mt * mt * mt, 3.0 * mt * mt * t, 3.0 * mt * t * t, t * t * t);
            let p = (k0 * a.0 + k1 * b.0 + k2 * c.0 + k3 * d.0, k0 * a.1 + k1 * b.1 + k2 * c.1 + k3 * d.1);
            self.to(p);
        }
    }
    fn close(&mut self) {
        if self.last != self.start {
            let s = self.start;
            self.to(s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sum(v: &[f32]) -> f32 {
        v.iter().sum()
    }

    /// Lines handed over together, which off the web fill bands of rows on all cores, add up to
    /// exactly what one line after another does: across band edges, past the top and bottom, and
    /// where a line spills past its row's end into the next row's first slot (#7090).
    #[test]
    fn lines_together_sum_as_one_after_another() {
        let (w, h) = (97, 301);
        let mut seed = 0x9e37_79b9_u32;
        let mut next = |lo: f64, hi: f64| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            lo + (hi - lo) * f64::from(seed) / f64::from(u32::MAX)
        };
        // Short segments as glyph outlines make, and some reaching past the right edge, which
        // clamps them onto it, so they write one past their row's end.
        let lines: Vec<Line> = (0..20_000)
            .map(|i| {
                let (x, y) = (next(-5.0, w as f64 + 5.0), next(-5.0, h as f64 + 5.0));
                let x1 = if i % 4 == 0 { w as f64 + next(0.0, 3.0) } else { x + next(-6.0, 6.0) };
                ((x, y), (x1, y + next(-6.0, 6.0)))
            })
            .collect();
        let mut one_by_one = Coverage::try_new(w, h).unwrap();
        lines.iter().for_each(|&(p0, p1)| one_by_one.line(p0, p1));
        let mut together = Coverage::try_new(w, h).unwrap();
        together.lines(&lines);
        assert!(one_by_one.acc[w..].chunks(w).any(|row| row[0] != 0.0), "some line spills into the next row");
        let differ = one_by_one.acc.iter().zip(&together.acc).filter(|(a, b)| a.to_bits() != b.to_bits()).count();
        assert_eq!(differ, 0, "slots whose sum differs from one line after another");
    }

    /// An accumulator with no rows takes a batch of lines as one line after another does: it
    /// stays empty, however wide it is.
    #[test]
    fn lines_into_no_rows_leave_no_coverage() {
        let lines: Vec<Line> = (0..5000).map(|i| ((0.0, f64::from(i) - 1.0), (8.0, f64::from(i) + 1.0))).collect();
        let mut c = Coverage::try_new(usize::MAX / 16 + 1, 0).unwrap();
        c.lines(&lines);
        assert!(c.finish().unwrap().is_empty());
    }

    #[test]
    fn square_area_exact() {
        let mut c = Coverage::try_new(10, 10).unwrap();
        rect_to(&mut c, &Xform::IDENTITY, 2.25, 3.5, 6.75, 8.0);
        let v = c.finish().unwrap();
        assert!((sum(&v) - 4.5 * 4.5).abs() < 1e-3, "{}", sum(&v));
        assert_eq!(v[5 * 10 + 4], 1.0);
        assert_eq!(v[0], 0.0);
    }

    #[test]
    fn triangle_area_and_clipping() {
        let mut c = Coverage::try_new(8, 8).unwrap();
        // Right triangle partly outside on the left and bottom.
        let pts = [(-4.0, 2.0), (6.0, 2.0), (-4.0, 12.0)];
        for i in 0..3 {
            c.line(pts[i], pts[(i + 1) % 3]);
        }
        let v = c.finish().unwrap();
        // Visible part: region x in [0,6], y in [2,8] under the hypotenuse x + y <= 8.
        // Area = ∫_{y=2}^{8} (8 - y) dy = 18.
        assert!((sum(&v) - 18.0).abs() < 1e-3, "{}", sum(&v));
        assert!(v.iter().all(|x| (0.0..=1.0).contains(x)));
    }

    #[test]
    fn circle_area_via_pen() {
        use skrifa::outline::OutlinePen;
        let mut c = Coverage::try_new(40, 40).unwrap();
        {
            let mut p = Pen::new(&mut c, Xform([1.0, 0.0, 0.0, -1.0, 20.0, 20.0]));
            // Cubic circle approximation, r = 15.
            let (r, k) = (15.0f32, 0.552_284_8f32 * 15.0);
            p.move_to(r, 0.0);
            p.curve_to(r, k, k, r, 0.0, r);
            p.curve_to(-k, r, -r, k, -r, 0.0);
            p.curve_to(-r, -k, -k, -r, 0.0, -r);
            p.curve_to(k, -r, r, -k, r, 0.0);
            p.close();
        }
        let a = sum(&c.finish().unwrap());
        let exact = std::f32::consts::PI * 225.0;
        assert!((a - exact).abs() / exact < 0.005, "{a} vs {exact}");
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn long_edges_select_serial_without_disabling_banding_for_short_edges() {
    let long = [((0.5, -5.0), (4.5, 400.0)); 8];
    let short = [((0.5, 2.0), (4.5, 7.0)); 8];
    let outside = [((0.5, 400.0), (4.5, 900.0)); 8];
    assert!(serial_is_cheaper(&long, 256, 16));
    assert!(!serial_is_cheaper(&short, 256, 16));
    assert!(!serial_is_cheaper(&outside, 256, 16));
}
