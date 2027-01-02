//! Shape Blur's row-wise convolution. Each sample sees the same f64 additions,
//! in the same span order as the scalar implementation, but contiguous slices
//! let the compiler vectorize without architecture-specific code or unsafe.
use photocraft_geom::Rect;
use photocraft_raster::Interrupt;

use crate::{
    BlurShape, Ctx,
    blur2::{Spans, shape_inside},
    fxutil::unpremul_px,
    image::Image,
};

/// The command supports at most 1000 px. Bound direct API input too, before
/// halo arithmetic or O(r²) kernel rasterization. Nonfinite input uses zero radius.
pub(crate) fn radius(r: f32) -> f32 {
    if r.is_finite() { r.clamp(0.0, 1000.0) } else { 0.0 }
}

/// The most coverage runs a custom kernel of side `size` may hold. Every output row adds one
/// window per run, so a fragmented mask (alternating or ever-changing coverage, up to `size²`
/// runs) would cost as much as a direct convolution. Smooth anti-aliased shapes need about one
/// run per edge pixel plus one per interior stretch (a radius-1000 disc about 8k, 4 per row);
/// this allows 64 per row on average and never limits kernels of up to 256 × 256.
pub(crate) fn max_spans(size: usize) -> usize {
    size.saturating_mul(64).max(1 << 16)
}

/// Samples per pixel and direction on the outline of a built-in shape.
const SAMPLES: usize = 8;

/// The largest side of a built-in shape whose pixels are all sampled in detail: the parts of a small one, such as the
/// ring's, are too thin for the pixel corners to show them.
const SMALL: usize = 33;

/// How much of each pixel `inside(u, v)` (u, v in −1…1, v down) covers, drawn into the (2 ceil(radius) + 1) square of a
/// custom kernel. In a large shape only pixels near the outline are sampled in detail. `None` without the memory for it.
pub(crate) fn coverage(r: f32, inside: impl Fn(f32, f32) -> bool) -> Option<Image> {
    let side = 2 * r.ceil() as i32 + 1;
    let size = side as usize;
    let at = |p: f32| p * 2.0 / side as f32 - 1.0;
    let mut corners: Vec<bool> = Vec::new();
    corners.try_reserve_exact((size + 1).checked_mul(size + 1)?).ok()?;
    corners.extend((0..=size).flat_map(|y| (0..=size).map(move |x| (x, y))).map(|(x, y)| inside(at(x as f32), at(y as f32))));
    let steps: [f32; SAMPLES] = std::array::from_fn(|i| (i as f32 + 0.5) / SAMPLES as f32);
    // From the scratch pool, as an `Image` gives its samples back to it; it also frees pooled memory before it gives up.
    let mut data = photocraft_raster::scratch::try_take_exact(size.checked_mul(size)?, 0.0f32)?;
    for (i, cover) in data.iter_mut().enumerate() {
        let (x, y) = (i % size, i / size);
        // The pixel's corners and those of its neighbours: where they agree there is no outline.
        let near = x.saturating_sub(1)..=(x + 2).min(size);
        let mut rows = (y.saturating_sub(1)..=(y + 2).min(size)).filter_map(|cy| corners.get(cy * (size + 1) + near.start()..=cy * (size + 1) + near.end()));
        let hit = corners.get(y * (size + 1) + x).copied().unwrap_or(false);
        // The heart's cleft ends between the corners of the middle column.
        let middle = x.abs_diff(size / 2) <= 1;
        if size > SMALL && !middle && rows.all(|row| row.iter().all(|corner| *corner == hit)) {
            *cover = f32::from(hit);
            continue;
        }
        let hits = steps.iter().flat_map(|sy| steps.iter().map(move |sx| (sx, sy))).filter(|(sx, sy)| inside(at(x as f32 + **sx), at(y as f32 + **sy))).count();
        *cover = hits as f32 / (SAMPLES * SAMPLES) as f32;
    }
    Some(Image { rect: Rect::new(0, 0, side, side), ch: 1, data })
}

/// A kernel row as the prefix sums it reads: `(dx, factor)` pairs from `terms`, and its `dy`.
struct Steps {
    rows: Vec<(i32, std::ops::Range<usize>)>,
    terms: Vec<(i32, f64)>,
}

/// Prefix sums one pass over an output row reads. A soft edge takes a few, close together in memory, so reading them in
/// one pass keeps a soft shape about as fast as a hard one.
const PASS: usize = 6;

/// The largest sample, and the smallest alpha but 0, that a source is summed by its kernel's [`Steps`] for. They subtract
/// sums only after weighing them, so what the kernel does not reach cancels out up to rounding: next to a large HDR sample,
/// or divided by a tiny alpha, that would show. Run by run it cancels exactly. The alpha is less than a 16-bit document's.
const STEADY: (f32, f32) = (16.0, 1.0 / 70_000.0);

/// Whether the rounding of [`Steps`] stays below what a sample of `src` can show (see [`STEADY`]).
fn steady(src: &Image, alpha: bool) -> bool {
    src.data.iter().all(|v| v.abs() <= STEADY.0) && (!alpha || src.data.iter().skip(src.ch - 1).step_by(src.ch).all(|a| *a == 0.0 || *a >= STEADY.1))
}

impl Steps {
    /// The runs of `spans`, those of one row together: a run of weight `w` over `a..=b` is `w` times the sum up to its
    /// end less `w` times the sum before its start, and runs that touch share the sum between them.
    /// `None` without the memory for them.
    fn new(spans: &Spans, weights: &[f64]) -> Option<Self> {
        let mut steps = Steps { rows: Vec::new(), terms: Vec::new() };
        // Every run adds two sums at most, and every row has a run.
        steps.rows.try_reserve_exact(spans.rows.chunk_by(|a, b| a.0 == b.0).count()).ok()?;
        steps.terms.try_reserve(spans.rows.len() + spans.rows.len() / 2).ok()?;
        let mut row: Vec<(i32, f64)> = Vec::new();
        let mut runs = spans.rows.iter().zip(weights).peekable();
        while let Some((&(dy, a, b), &weight)) = runs.next() {
            row.try_reserve(2).ok()?;
            row.extend([(a, -weight), (b + 1, weight)]);
            if runs.peek().is_some_and(|((next, ..), _)| *next == dy) {
                continue;
            }
            row.sort_unstable_by_key(|(dx, _)| *dx);
            let start = steps.terms.len();
            steps.terms.try_reserve(row.len()).ok()?;
            for (dx, factor) in row.drain(..) {
                match steps.terms.get_mut(start..).and_then(<[(i32, f64)]>::last_mut) {
                    Some((last, sum)) if *last == dx => *sum += factor,
                    _ => steps.terms.push((dx, factor)),
                }
            }
            steps.rows.push((dy, start..steps.terms.len()));
        }
        Some(steps)
    }
}

pub(crate) struct Prepared {
    spans: Spans,
    weights: Option<Vec<f64>>,
    /// How a built-in shape is summed instead of run by run. A custom shape keeps its runs, and so its results.
    steps: Option<Steps>,
}

impl Prepared {
    /// A built-in shape, drawn and turned as a library shape is: soft on its outline, its top at the top (#31911).
    /// Below half a pixel nothing is blurred. A square covers whole pixels only, so it is the hard one it was, as is any shape
    /// without the memory to draw it.
    pub(crate) fn new(r: f32, shape: BlurShape) -> Self {
        let r = radius(r);
        let inside = shape_inside(shape);
        let soft = r >= 0.5 && shape != BlurShape::Square;
        let drawn = soft.then(|| coverage(r, &inside)).flatten().and_then(|mask| Self::custom(r, &mask, &Interrupt::NONE));
        let mut prepared = drawn.unwrap_or_else(|| Self { spans: Spans::new(r, |u, v| inside(-u, -v)), weights: None, steps: None });
        prepared.steps = prepared.weights.as_ref().and_then(|weights| Steps::new(&prepared.spans, weights));
        prepared
    }

    /// Coverage of a custom shape, centred in a (2 ceil(radius) + 1) square. `None` for a
    /// malformed or empty mask, a cancelled `ctl`, or one too fragmented to convolve (see
    /// [`max_spans`]).
    pub(crate) fn custom(r: f32, mask: &Image, ctl: &Interrupt) -> Option<Self> {
        let ri = radius(r).ceil() as i32;
        let size = usize::try_from(ri.checked_mul(2)?.checked_add(1)?).ok()?;
        if mask.ch != 1
            || mask.rect.width() as usize != size
            || mask.rect.height() as usize != size
            || mask.data.len() != size.checked_mul(size)?
            || mask.data.iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
        {
            return None;
        }
        let mut rows = Vec::new();
        let mut weights = Vec::new();
        let mut count = 0.0;
        let limit = max_spans(size);
        for (y, row) in mask.data.chunks_exact(size).enumerate() {
            if ctl.cancelled() || rows.len() > limit {
                return None;
            }
            rows.try_reserve(size).ok()?;
            weights.try_reserve(size).ok()?;
            let mut x = 0;
            while let Some(&coverage) = row.get(x) {
                let start = x;
                x += 1;
                while row.get(x) == Some(&coverage) {
                    x += 1;
                }
                if coverage > 0.0 {
                    // Convolution samples source(x-offset), so an impulse draws the selected
                    // kernel in its original orientation rather than a mirrored shape.
                    rows.push((ri - y as i32, ri - x as i32 + 1, ri - start as i32));
                    weights.push(f64::from(coverage));
                    count += (x - start) as f64 * f64::from(coverage);
                }
            }
        }
        if rows.len() > limit {
            return None;
        }
        (count > 0.0).then_some(Self { spans: Spans { rows, count }, weights: Some(weights), steps: None })
    }

    pub(crate) fn run(&self, src: &Image, out: Rect, ctx: &Ctx) -> Vec<f32> {
        self.checked_run(src, out, ctx, &Interrupt::NONE).unwrap_or_default()
    }

    /// `None` for malformed input, an allocation that does not fit, or a cancelled `ctl`
    /// (polled per input and output row).
    pub(crate) fn checked_run(&self, src: &Image, out: Rect, ctx: &Ctx, ctl: &Interrupt) -> Option<Vec<f32>> {
        let n = src.ch;
        if n == 0 || n > crate::fxutil::MAXC || out.is_empty() {
            return Some(Vec::new());
        }
        let w = src.rect.width() as usize;
        let h = src.rect.height() as usize;
        let input_row = w.checked_mul(n)?;
        if src.data.len() != input_row.checked_mul(h)? {
            return None;
        }
        let stride = w.checked_add(1)?.checked_mul(n)?;
        let prefix_len = stride.checked_mul(h)?;
        let row_len = (out.width() as usize).checked_mul(n)?;
        let output_len = row_len.checked_mul(out.height() as usize)?;
        // Bound scratch and output allocations, including hostile public Image/Rect input.
        // Also accommodate direct full-image kernels (36 MP at all eight
        // channels), not just the application's halo-expanded tiles.
        const MAX_SAMPLES: usize = 512 * 1024 * 1024;
        if prefix_len > MAX_SAMPLES || output_len > MAX_SAMPLES {
            return None;
        }
        // Built-in and custom kernels both group spans by dy, in opposite directions.
        let first = i64::from(self.spans.rows.first()?.0);
        let last = i64::from(self.spans.rows.last()?.0);
        let low = first.min(last);
        let high = first.max(last);
        let rows = h.min((high - low + 1) as usize);
        let mut data = Vec::new();
        data.try_reserve_exact(stride * rows).ok()?;
        data.resize(stride * rows, 0.0);
        let mut prefix = Prefix { data, stride, n, w, h, rows };
        let clip_y = |y: i64| (y - i64::from(src.rect.y0)).clamp(0, h as i64) as usize;
        let mut next = clip_y(i64::from(out.y0) + low);
        let mut result = Vec::new();
        result.try_reserve_exact(output_len).ok()?;
        let steps = self.steps.as_ref().filter(|_| steady(src, ctx.alpha));
        let mut acc = Vec::new();
        acc.try_reserve_exact(row_len).ok()?;
        acc.resize(row_len, 0.0f64);
        for y in out.y0..out.y1 {
            if ctl.cancelled() {
                return None;
            }
            let end = clip_y(i64::from(y) + high + 1);
            for sy in next..end {
                if ctl.cancelled() {
                    return None;
                }
                prefix.fill_row(src, sy, ctx.alpha)?;
            }
            next = end;
            self.accumulate_row(steps, &prefix, src, out, y, &mut acc)?;
            for px in acc.chunks_exact(n) {
                let mut sample = [0.0f32; crate::fxutil::MAXC];
                let sample = sample.get_mut(..n)?;
                for (dst, sum) in sample.iter_mut().zip(px) {
                    *dst = (*sum / self.spans.count) as f32;
                }
                unpremul_px(sample, ctx.alpha);
                result.extend_from_slice(sample);
            }
        }
        Some(result)
    }

    /// What the runs, their weights and their steps take, in bytes.
    #[cfg(test)]
    pub(crate) fn held_bytes(&self) -> usize {
        let steps = self.steps.as_ref().map_or(0, |steps| size_of_val(&steps.rows[..]) + size_of_val(&steps.terms[..]));
        size_of_val(&self.spans.rows[..]) + self.weights.as_ref().map_or(0, |weights| size_of_val(&weights[..])) + steps
    }

    /// The kernel's runs and the weight of each; `count` is what they add up to.
    #[cfg(test)]
    pub(crate) fn runs(&self) -> (&Spans, Vec<f64>) {
        (&self.spans, self.weights.clone().unwrap_or_else(|| vec![1.0; self.spans.rows.len()]))
    }

    /// Sum every kernel row's window for output row `y` into `acc`, by `steps` or run by run.
    fn accumulate_row(&self, steps: Option<&Steps>, prefix: &Prefix, src: &Image, out: Rect, y: i32, acc: &mut [f64]) -> Option<()> {
        let x = i64::from(out.x0) - i64::from(src.rect.x0);
        acc.fill(0.0);
        if let Some(steps) = steps {
            for (dy, terms) in &steps.rows {
                let yy = i64::from(y) - i64::from(src.rect.y0) + i64::from(*dy);
                if let Some(yy) = usize::try_from(yy).ok().filter(|yy| *yy < prefix.h) {
                    let terms = steps.terms.get(terms.clone())?;
                    terms.chunks(PASS).try_for_each(|terms| prefix.add_terms(prefix.row(yy)?, acc, x, terms))?;
                }
            }
            return Some(());
        }
        for (index, &(dy, a, b)) in self.spans.rows.iter().enumerate() {
            let yy = i64::from(y) - i64::from(src.rect.y0) + i64::from(dy);
            let Ok(yy) = usize::try_from(yy) else {
                continue;
            };
            if yy >= prefix.h {
                continue;
            }
            let row = prefix.row(yy)?;
            let weight = self.weights.as_ref().and_then(|w| w.get(index)).copied().unwrap_or(1.0);
            prefix.add_window(row, acc, x + i64::from(a), x + i64::from(b) + 1, out.width() as i64, weight)?;
        }
        Some(())
    }
}

/// Horizontal prefix sums for the source rows within reach of one output row.
/// A new row reuses the slot of a row the kernel has finished reading.
struct Prefix {
    data: Vec<f64>,
    stride: usize,
    n: usize,
    w: usize,
    h: usize,
    rows: usize,
}

impl Prefix {
    fn slot(&self, y: usize) -> std::ops::Range<usize> {
        let start = (y % self.rows) * self.stride;
        start..start + self.stride
    }

    fn fill_row(&mut self, src: &Image, y: usize, alpha: bool) -> Option<()> {
        let n = self.n;
        let width = self.w * n;
        let input = src.data.get(y * width..(y + 1) * width)?;
        let slot = self.slot(y);
        let row = self.data.get_mut(slot)?;
        let mut sum = [0.0f64; crate::fxutil::MAXC];
        for (px, dst) in input.chunks_exact(n).zip(row.get_mut(n..)?.chunks_exact_mut(n)) {
            let a = if alpha { *px.last()? } else { 1.0 };
            for (c, ((v, sum), dst)) in px.iter().zip(sum.iter_mut()).zip(dst).enumerate() {
                // Multiplication stays f32, exactly as premul_window.
                let v = if alpha && c + 1 < n { *v * a } else { *v };
                *sum += f64::from(v);
                *dst = *sum;
            }
        }
        Some(())
    }

    fn row(&self, y: usize) -> Option<&[f64]> {
        self.data.get(self.slot(y))
    }

    /// Add up to [`PASS`] prefix sums of `row`, each at its offset from `x` and times its factor.
    fn add_terms(&self, row: &[f64], acc: &mut [f64], x: i64, terms: &[(i32, f64)]) -> Option<()> {
        match terms.len() {
            1 | 2 => self.add_sums::<2>(row, acc, x, terms),
            3 | 4 => self.add_sums::<4>(row, acc, x, terms),
            _ => self.add_sums::<PASS>(row, acc, x, terms),
        }
    }

    fn add_sums<const N: usize>(&self, row: &[f64], acc: &mut [f64], x: i64, terms: &[(i32, f64)]) -> Option<()> {
        let (n, w) = (self.n, self.w as i64);
        // A pass with fewer sums reads the first one again, times zero.
        let first = terms.first()?.0;
        let terms: [(i64, f64); N] = std::array::from_fn(|i| terms.get(i).map_or((x + i64::from(first), 0.0), |(dx, factor)| (x + i64::from(*dx), *factor)));
        let pixels = (acc.len() / n) as i64;
        if terms.iter().all(|(at, _)| *at >= 0 && at + pixels - 1 <= w) {
            let len = acc.len();
            let mut sums = [row.get(..0)?; N];
            for (sum, (at, _)) in sums.iter_mut().zip(&terms) {
                *sum = row.get(usize::try_from(*at).ok()?.checked_mul(n)?..)?.get(..len)?;
            }
            for (i, acc) in acc.iter_mut().enumerate() {
                let mut add = 0.0;
                for (sum, (_, factor)) in sums.iter().zip(&terms) {
                    add += sum.get(i)? * factor;
                }
                *acc += add;
            }
        } else {
            // Zero beyond `src`, as in `add_window`.
            for (i, px) in acc.chunks_exact_mut(n).enumerate() {
                for (at, factor) in &terms {
                    let at = (at + i as i64).clamp(0, w) as usize * n;
                    for (acc, sum) in px.iter_mut().zip(row.get(at..at + n)?) {
                        *acc += sum * factor;
                    }
                }
            }
        }
        Some(())
    }

    /// Add the `[lo, hi)` window difference of `row` for `acc.len() / n` output pixels.
    fn add_window(&self, row: &[f64], acc: &mut [f64], lo: i64, hi: i64, end: i64, weight: f64) -> Option<()> {
        let (n, w) = (self.n, self.w);
        let row_len = acc.len();
        if lo >= 0 && hi + end <= w as i64 {
            let start_lo = usize::try_from(lo).ok()?.checked_mul(n)?;
            let start_hi = usize::try_from(hi).ok()?.checked_mul(n)?;
            let low = row.get(start_lo..start_lo.checked_add(row_len)?)?;
            let high = row.get(start_hi..start_hi.checked_add(row_len)?)?;
            for ((acc, hi), lo) in acc.iter_mut().zip(high).zip(low) {
                *acc += if weight == 1.0 { hi - lo } else { (hi - lo) * weight };
            }
        } else {
            // Direct kernel callers may omit the halo or request pixels outside src.
            // Retain the scalar kernel's zero extension and fixed normalization.
            for (i, px) in acc.chunks_exact_mut(n).enumerate() {
                let low = (lo + i as i64).clamp(0, w as i64) as usize * n;
                let high = (hi + i as i64).clamp(0, w as i64) as usize * n;
                for ((acc, hi), lo) in px.iter_mut().zip(row.get(high..high + n)?).zip(row.get(low..low + n)?) {
                    *acc += if weight == 1.0 { hi - lo } else { (hi - lo) * weight };
                }
            }
        }
        Some(())
    }
}
