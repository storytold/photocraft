//! Clarity and Dehaze (#22746): the one adjustment whose result at a pixel reads other pixels.
//!
//! Dehaze runs first and works against the haze colour: the brightest colour of the whole image
//! (per channel, in linear light), so a scene's own brightest part stays as it is wherever it
//! lies. Each channel's distance from that colour is raised to a power and scaled
//! (`1 - q * (1 - x)^e` of the colour relative to the haze colour): positive Dehaze moves colours
//! away from the haze (deeper), negative towards it (hazier). How far depends on the pixel's
//! darkest channel, so greys, which the haze looks like, move more than saturated colours.
//!
//! Clarity then works on each pixel's luma against its surroundings at three sizes: a fine one
//! (an 8 px tent) that steepens a hard edge only a few pixels either side, a middle one (a 50 px
//! tent) that negative Clarity softens edges with, and the typical level around the pixel (the
//! median of its row and then of its column over [`WIDE_RADIUS`]). A step edge leaves the median
//! at the pixel's own level on both sides, so the wide scale changes nothing there, while a small
//! area inside a larger one (a square on a ground, a strip) moves as a whole.
//!
//! The curves and gains are fitted to measurements of the reference application on flat test
//! images (in 8-bit levels, see the tests in `tests/it` of `photocraft-engine`).
//!
//! Clarity's neighbourhoods are bounded ([`reach`]) and its sums and medians are exact (whole
//! numbers, histogram bins), so a pixel's result is the same whichever buffer it is computed in,
//! as long as the buffer holds every pixel within [`reach`] of it (or ends where the canvas
//! ends). The compositor renders that margin around each tile (`render::render_tile`), which
//! keeps tiles and bands seamless. Dehaze's haze colour is one value for the whole image: the
//! compositor finds it once for a render ([`haze_of`] over the whole input) and hands it to every
//! tile ([`with_haze`]).

use std::cell::Cell;

use photocraft_color::SampleType;
use photocraft_color::convert::{linear_to_srgb, srgb_to_linear};

use crate::Buffer;

/// Clarity's fine scale: two box passes of this radius (a tent of twice the radius).
const DETAIL_RADIUS: i32 = 4;
/// Negative Clarity's middle scale: two box passes of this radius.
const MID_RADIUS: i32 = 25;
/// Clarity's wide scale: the median over this many pixels either side, along the row and then
/// along the column.
const WIDE_RADIUS: i32 = 128;
/// Clarity +100 on the fine-scale difference where a pixel is lighter than around it.
const DETAIL_GAIN_UP: f32 = 0.92;
/// Clarity +100 where a pixel is darker than around it at the fine scale: `k * d^p` with `d` in
/// 8-bit levels (deeper edges darken more than in proportion).
const DETAIL_DOWN_SCALE: f32 = 0.0795;
const DETAIL_DOWN_POWER: f32 = 1.585;
/// Clarity +100's gains on the difference from the typical level around, lighter and darker.
const WIDE_GAIN_UP: f32 = 0.137;
const WIDE_GAIN_DOWN: f32 = 0.196;
/// Clarity -100's gains on the fine and middle differences, lighter and darker than around.
const SOFT_DETAIL_UP: f32 = 0.22;
const SOFT_DETAIL_DOWN: f32 = 0.10;
const SOFT_MID_UP: f32 = 0.299;
const SOFT_MID_DOWN: f32 = 0.329;
/// Histogram bins the wide-scale median sorts luma into (0..=1; values past it go to the ends).
const BINS: usize = 1024;
/// Dehaze's curves are set by the darkest channel relative to the haze colour (linear light),
/// at these points; between them linear, past them flat.
const HAZE_KNOTS: [f32; 4] = [0.0802, 0.1646, 0.2159, 0.4508];

/// One measured Dehaze setting: the exponent `e` and `ln q` at each of [`HAZE_KNOTS`].
struct Curve {
    exponent: f32,
    log_scale: [f32; 4],
}

const DEHAZE_50: Curve = Curve { exponent: 0.88, log_scale: [0.0416, 0.0767, 0.0981, 0.2176] };
const DEHAZE_100: Curve = Curve { exponent: 0.72, log_scale: [0.0606, 0.1103, 0.1506, 0.3645] };
const HAZE_50: Curve = Curve { exponent: 1.36, log_scale: [-0.2033, -0.2771, -0.3219, -0.3925] };
const HAZE_100: Curve = Curve { exponent: 0.875, log_scale: [-0.8527, -1.2207, -1.2825, -2.0213] };

/// Blur sums are whole numbers of 2^-24 steps: exact, so the order of the sum doesn't matter.
const FIXED: f64 = 16_777_216.0;
/// Values are clamped to this before the fixed-point sums: one pass of a 51-wide window sum of
/// 1e8 · 2^24, doubled to round it, stays inside `i64` (each pass is divided back to a mean).
/// [`local_contrast`] holds a pixel's own luma to it too, so a flat area keeps its value however bright.
const FIXED_LIMIT: f64 = 1.0e8;

thread_local! {
    /// The haze colour [`apply`] uses on this thread instead of its buffer's own ([`with_haze`]).
    static HAZE: Cell<Option<[f32; 3]>> = const { Cell::new(None) };
}

/// Runs `f` with `haze` (linear light, per channel) as the haze colour of every [`apply`] on this
/// thread, then restores the one before (also on unwind).
pub fn with_haze<R>(haze: [f32; 3], f: impl FnOnce() -> R) -> R {
    struct Restore(Option<[f32; 3]>);
    impl Drop for Restore {
        fn drop(&mut self) {
            HAZE.with(|h| h.set(self.0));
        }
    }
    let _restore = Restore(HAZE.with(|h| h.replace(Some(haze))));
    f()
}

/// A slider value (−100..=100) as a fraction; anything not finite is 0.
fn amount(v: f32) -> f32 {
    if v.is_finite() { v.clamp(-100.0, 100.0) / 100.0 } else { 0.0 }
}

/// How far (in pixels) Clarity's result at a pixel reaches for its input: 0 when it is off.
/// Dehaze reads the whole image instead ([`whole_image`]).
pub fn reach(clarity: f32) -> i32 {
    if amount(clarity) != 0.0 { (2 * DETAIL_RADIUS).max(2 * MID_RADIUS).max(WIDE_RADIUS) } else { 0 }
}

/// Whether the result reads the whole image: Dehaze's haze colour is the image's brightest.
pub fn whole_image(dehaze: f32) -> bool {
    amount(dehaze) != 0.0
}

/// Applies Clarity and Dehaze to `buf` (straight-alpha colour; alpha is kept). In a 32-bit
/// document (`depth` F32) nothing is clipped at 1. `linear`: the samples are linear light
/// (a 32-bit document's own), not encoded. Dehaze works against the colour [`with_haze`]
/// set, or else the brightest of `buf` ([`haze_of`]).
pub fn apply(buf: &mut Buffer, clarity: f32, dehaze: f32, depth: Option<SampleType>, linear: bool) {
    let (clarity, dehaze) = (amount(clarity), amount(dehaze));
    if clarity == 0.0 && dehaze == 0.0 {
        return;
    }
    let (w, h) = (buf.rect.width() as usize, buf.rect.height() as usize);
    if w == 0 || h == 0 || buf.px.len() != w * h {
        return;
    }
    let hdr = depth == Some(SampleType::F32);
    if dehaze != 0.0 {
        let haze = HAZE.with(Cell::get).unwrap_or_else(|| haze_of(buf, linear));
        dehaze_against_haze(&mut buf.px, haze, dehaze, hdr, linear);
    }
    if clarity != 0.0 {
        local_contrast(&mut buf.px, w, h, clarity, hdr);
    }
}

/// 32-bit values may run past 1 (highlights) but not below 0: a dark pixel next to a bright
/// highlight would otherwise get a negative colour.
fn clip(v: f32, hdr: bool) -> f32 {
    if hdr { v.max(0.0) } else { v.clamp(0.0, 1.0) }
}

fn coverage(p: &[f32; 4]) -> f32 {
    if p[3].is_finite() { p[3].clamp(0.0, 1.0) } else { 0.0 }
}

fn luma(p: &[f32; 4]) -> f32 {
    0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
}

fn fixed(v: f32) -> i64 {
    // `as` maps NaN to 0.
    (f64::from(v).clamp(-FIXED_LIMIT, FIXED_LIMIT) * FIXED).round() as i64
}

/// `sum / n`, rounded: a whole number again, the same whatever order the sum was taken in.
fn mean_of(sum: i64, n: i64) -> i64 {
    (2 * sum + n).div_euclid(2 * n)
}

/// Mean over the `(2r + 1)`-wide window of each row, the row's ends repeated past its edges.
fn box_rows(src: &[i64], w: usize, r: i32) -> Vec<i64> {
    let mut out = vec![0i64; src.len()];
    let n = 2 * i64::from(r) + 1;
    let r = r as isize;
    let last = w as isize - 1;
    for (row, dst) in src.chunks_exact(w).zip(out.chunks_exact_mut(w)) {
        let at = move |i: isize| row[i.clamp(0, last) as usize];
        let mut sum: i64 = (-r..=r).map(at).sum();
        for (x, slot) in dst.iter_mut().enumerate() {
            *slot = mean_of(sum, n);
            let x = x as isize;
            sum += at(x + r + 1) - at(x - r);
        }
    }
    out
}

/// Row `y` of the `w`-wide image `src` of `h` rows, the top and bottom rows repeated past the edges.
fn clamped_row<T>(src: &[T], w: usize, h: usize, y: isize) -> &[T] {
    let start = y.clamp(0, h as isize - 1) as usize * w;
    &src[start..start + w]
}

/// Mean over the `(2r + 1)`-tall window of each column, the top and bottom rows repeated.
fn box_cols(src: &[i64], w: usize, h: usize, r: i32) -> Vec<i64> {
    let mut out = vec![0i64; src.len()];
    let n = 2 * i64::from(r) + 1;
    let r = r as isize;
    let mut sum = vec![0i64; w];
    for y in -r..=r {
        for (s, v) in sum.iter_mut().zip(clamped_row(src, w, h, y)) {
            *s += v;
        }
    }
    for (y, dst) in out.chunks_exact_mut(w).enumerate() {
        for (slot, s) in dst.iter_mut().zip(&sum) {
            *slot = mean_of(*s, n);
        }
        let y = y as isize;
        for ((s, add), sub) in sum.iter_mut().zip(clamped_row(src, w, h, y + r + 1)).zip(clamped_row(src, w, h, y - r)) {
            *s += add - sub;
        }
    }
    out
}

/// Two passes of a `(2r + 1)`² box mean (a tent of radius `2r`), exact in whole numbers.
fn tent(src: &[i64], w: usize, h: usize, r: i32) -> Vec<i64> {
    let once = box_cols(&box_rows(src, w, r), w, h, r);
    box_cols(&box_rows(&once, w, r), w, h, r)
}

/// The coverage-weighted tent mean of `values` (each pixel weighted by its alpha); `fallback`
/// where nothing nearby is covered.
fn weighted_mean(px: &[[f32; 4]], values: &[f32], w: usize, h: usize, r: i32) -> Vec<f32> {
    let weights: Vec<i64> = px.iter().map(|p| fixed(coverage(p))).collect();
    let weighted: Vec<i64> = px.iter().zip(values).map(|(p, v)| fixed(coverage(p) * v)).collect();
    let (sum, total) = (tent(&weighted, w, h, r), tent(&weights, w, h, r));
    sum.iter().zip(&total).zip(values).map(|((s, t), v)| if *t > 0 { (*s as f64 / *t as f64) as f32 } else { *v }).collect()
}

/// A bin of [`BINS`] that no pixel is in: an uncovered pixel, or a window without a covered one.
const NO_BIN: u16 = u16::MAX;

/// The histogram bin of a luma value.
fn bin(v: f32) -> u16 {
    if v.is_finite() { (v.clamp(0.0, 1.0) * (BINS - 1) as f32).round() as u16 } else { 0 }
}

/// A sliding histogram that knows its lower median.
struct Window {
    counts: Vec<u32>,
    total: u32,
    /// The median's bin and how many values lie in the bins below it.
    at: usize,
    below: u32,
}

impl Window {
    fn new() -> Self {
        Self { counts: vec![0; BINS], total: 0, at: 0, below: 0 }
    }

    fn add(&mut self, b: u16) {
        if b != NO_BIN {
            self.counts[b as usize] += 1;
            self.total += 1;
            if (b as usize) < self.at {
                self.below += 1;
            }
        }
    }

    fn remove(&mut self, b: u16) {
        if b != NO_BIN {
            self.counts[b as usize] -= 1;
            self.total -= 1;
            if (b as usize) < self.at {
                self.below -= 1;
            }
        }
    }

    /// The bin holding the lower median, or [`NO_BIN`] for an empty window.
    fn median(&mut self) -> u16 {
        if self.total == 0 {
            return NO_BIN;
        }
        let k = (self.total - 1) / 2;
        while self.below > k {
            self.at -= 1;
            self.below -= self.counts[self.at];
        }
        while self.below + self.counts[self.at] <= k {
            self.below += self.counts[self.at];
            self.at += 1;
        }
        self.at as u16
    }
}

/// The lower median of the `(2r + 1)` bins around each of `line` (its ends repeated).
fn running_median(line: &[u16], r: usize, out: &mut [u16]) {
    let last = line.len() as isize - 1;
    let at = |i: isize| line[i.clamp(0, last) as usize];
    let r = r as isize;
    let mut window = Window::new();
    for i in -r..=r {
        window.add(at(i));
    }
    for (x, slot) in out.iter_mut().enumerate() {
        *slot = window.median();
        let x = x as isize;
        window.remove(at(x - r));
        window.add(at(x + r + 1));
    }
}

/// The typical bin around each pixel: the median along its row over [`WIDE_RADIUS`], then the
/// median of those along its column.
fn typical_bins(bins: &[u16], w: usize, h: usize) -> Vec<u16> {
    let r = WIDE_RADIUS as usize;
    let mut rows = vec![NO_BIN; bins.len()];
    for (src, dst) in bins.chunks_exact(w).zip(rows.chunks_exact_mut(w)) {
        running_median(src, r, dst);
    }
    let mut out = vec![NO_BIN; bins.len()];
    let (mut column, mut medians) = (vec![NO_BIN; h], vec![NO_BIN; h]);
    for x in 0..w {
        for (y, c) in column.iter_mut().enumerate() {
            *c = rows[y * w + x];
        }
        running_median(&column, r, &mut medians);
        for (y, m) in medians.iter().enumerate() {
            out[y * w + x] = *m;
        }
    }
    out
}

/// Linear light of a sample (`stored_linear`: it is that already, else encoded), held at 0 or above.
fn linear(v: f32, stored_linear: bool) -> f32 {
    match (v.is_finite(), stored_linear) {
        (false, _) => 0.0,
        (true, true) => v.max(0.0),
        (true, false) => srgb_to_linear(v.max(0.0)),
    }
}

/// The haze colour of `buf`, per channel in linear light: the brightest covered value.
/// `stored_linear`: the samples are linear light already.
pub fn haze_of(buf: &Buffer, stored_linear: bool) -> [f32; 3] {
    let mut haze = [0.0f32; 3];
    for p in buf.px.iter().filter(|p| coverage(p) > 0.0) {
        for (h, v) in haze.iter_mut().zip(&p[..3]) {
            *h = h.max(linear(*v, stored_linear));
        }
    }
    haze
}

/// Linear between the knots, flat past them.
fn at_knots(values: &[f32; 4], d: f32) -> f32 {
    if d <= HAZE_KNOTS[0] {
        return values[0];
    }
    for i in 1..HAZE_KNOTS.len() {
        if d <= HAZE_KNOTS[i] {
            let t = (d - HAZE_KNOTS[i - 1]) / (HAZE_KNOTS[i] - HAZE_KNOTS[i - 1]);
            return values[i - 1] + t * (values[i] - values[i - 1]);
        }
    }
    values[3]
}

/// The curve (`e`, `q`) for Dehaze `amount` (−1..=1) at relative darkest channel `d`: the
/// measured settings at ±50 and ±100, linear between them and from 0 (no change: e = q = 1).
fn curve(amount: f32, d: f32) -> (f32, f32) {
    let (half, full) = if amount > 0.0 { (&DEHAZE_50, &DEHAZE_100) } else { (&HAZE_50, &HAZE_100) };
    let a = amount.abs().min(1.0);
    let (lo, hi, t) = if a <= 0.5 {
        ((1.0, 0.0), (half.exponent, at_knots(&half.log_scale, d)), a / 0.5)
    } else {
        ((half.exponent, at_knots(&half.log_scale, d)), (full.exponent, at_knots(&full.log_scale, d)), (a - 0.5) / 0.5)
    };
    let exponent = lo.0 + t * (hi.0 - lo.0);
    let log_scale = lo.1 + t * (hi.1 - lo.1);
    (exponent, log_scale.exp())
}

/// Dehaze against the haze colour `a` (linear light), `amount` in −1..=1 (negative adds haze).
fn dehaze_against_haze(px: &mut [[f32; 4]], a: [f32; 3], amount: f32, hdr: bool, stored_linear: bool) {
    for p in px.iter_mut() {
        if coverage(p) <= 0.0 {
            continue;
        }
        let rel: [Option<f32>; 3] = std::array::from_fn(|c| (a[c] > 0.0).then(|| linear(p[c], stored_linear) / a[c]));
        let d = rel.iter().flatten().fold(1.0f32, |m, v| m.min(*v)).clamp(0.0, 1.0);
        let (exponent, scale) = curve(amount, d);
        for c in 0..3 {
            let Some(x) = rel[c] else { continue };
            if x >= 1.0 {
                continue;
            }
            let out = (1.0 - scale * (1.0 - x).powf(exponent)).max(0.0) * a[c];
            let out = if stored_linear { out } else { linear_to_srgb(out) };
            p[c] = clip(if out.is_finite() { out } else { p[c] }, hdr);
        }
    }
}

/// `diff` scaled by `up` where a pixel is lighter than around it, by `down` where darker.
fn gain(diff: f32, up: f32, down: f32) -> f32 {
    diff * if diff > 0.0 { up } else { down }
}

/// What Clarity +100 adds at the fine scale for a pixel `diff` lighter (negative: darker) than
/// around it.
fn detail(diff: f32) -> f32 {
    if diff > 0.0 { DETAIL_GAIN_UP * diff } else { -DETAIL_DOWN_SCALE * (-diff * 255.0).powf(DETAIL_DOWN_POWER) / 255.0 }
}

/// Clarity, `amount` in −1..=1.
fn local_contrast(px: &mut [[f32; 4]], w: usize, h: usize, amount: f32, hdr: bool) {
    let limit = FIXED_LIMIT as f32;
    let lumas: Vec<f32> = px.iter().map(|p| luma(p).clamp(-limit, limit)).collect();
    let near = weighted_mean(px, &lumas, w, h, DETAIL_RADIUS);
    let mid = if amount < 0.0 { weighted_mean(px, &lumas, w, h, MID_RADIUS) } else { Vec::new() };
    let bins: Vec<u16> = px.iter().zip(&lumas).map(|(p, l)| if coverage(p) > 0.0 { bin(*l) } else { NO_BIN }).collect();
    let typical = typical_bins(&bins, w, h);
    for (i, p) in px.iter_mut().enumerate() {
        if coverage(p) <= 0.0 {
            continue;
        }
        let l = lumas[i];
        // A pixel at the typical level around it (to the bin) is not moved by the wide scale.
        let wide = if typical[i] == NO_BIN || typical[i] == bins[i] { 0.0 } else { l - f32::from(typical[i]) / (BINS - 1) as f32 };
        let wide = gain(wide, WIDE_GAIN_UP, WIDE_GAIN_DOWN);
        let fine = l - near[i];
        let delta = if amount > 0.0 {
            amount * (detail(fine) + wide)
        } else {
            amount * (gain(fine, SOFT_DETAIL_UP, SOFT_DETAIL_DOWN) + gain(l - mid[i], SOFT_MID_UP, SOFT_MID_DOWN) + wide)
        };
        // A pixel Clarity leaves alone is still held to the range of the result (a 32-bit value
        // below 0 is lifted to 0), as every pixel it changes is.
        let delta = if delta.is_finite() { delta } else { 0.0 };
        for c in &mut p[..3] {
            *c = clip(*c + delta, hdr);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_geom::Rect;

    /// A dark square on a light ground, `n` pixels a side.
    fn edge(n: i32) -> Buffer {
        let mut b = Buffer::filled(Rect::new(0, 0, n, n), [0.7, 0.7, 0.7, 1.0]);
        for y in n / 4..3 * n / 4 {
            for x in n / 4..3 * n / 4 {
                b.px[(y * n + x) as usize] = [0.3, 0.3, 0.3, 1.0];
            }
        }
        b
    }

    #[test]
    fn a_32_bit_highlight_keeps_its_dark_neighbours_at_or_above_0() {
        let n = 128;
        let mut b = Buffer::filled(Rect::new(0, 0, n, n), [0.02, 0.02, 0.02, 1.0]);
        for y in n / 2 - 4..n / 2 + 4 {
            for x in n / 2 - 4..n / 2 + 4 {
                b.px[(y * n + x) as usize] = [50.0, 50.0, 50.0, 1.0];
            }
        }
        apply(&mut b, 100.0, 100.0, Some(SampleType::F32), true);
        let least = b.px.iter().flat_map(|p| p[..3].iter().copied()).fold(f32::INFINITY, f32::min);
        assert!(least >= 0.0, "least value {least}");
        assert!(b.px.iter().any(|p| p[0] > 1.0), "highlights stay above 1");
    }

    #[test]
    fn a_32_bit_value_below_0_is_lifted_where_clarity_adds_nothing() {
        // A negative pixel (from an Exposure layer below, say) has no midtones for Clarity to work on.
        let mut b = Buffer::filled(Rect::new(0, 0, 16, 16), [-0.25, -0.25, -0.25, 1.0]);
        apply(&mut b, 60.0, 0.0, Some(SampleType::F32), true);
        let least = b.px.iter().flat_map(|p| p[..3].iter().copied()).fold(f32::INFINITY, f32::min);
        assert!(least >= 0.0, "least value {least}");
    }

    #[test]
    fn zero_is_identity() {
        let mut b = edge(64);
        let before = b.clone();
        apply(&mut b, 0.0, 0.0, None, false);
        assert_eq!(b, before);
        assert_eq!(reach(0.0), 0);
        assert!(!whole_image(0.0));
        assert!(reach(30.0) > 0 && reach(-30.0) > 0 && whole_image(30.0) && whole_image(-30.0));
    }

    #[test]
    fn clarity_steepens_an_edge_and_negative_flattens_it() {
        let n = 640;
        let inside = ((n / 4 + 2) * n + n / 4 + 2) as usize;
        let outside = ((n / 4 - 3) * n + n / 4 - 3) as usize;
        let before = edge(n);
        let gap = |b: &Buffer| b.px[outside][0] - b.px[inside][0];
        let mut more = edge(n);
        apply(&mut more, 80.0, 0.0, None, false);
        let mut less = edge(n);
        apply(&mut less, -80.0, 0.0, None, false);
        assert!(gap(&more) > gap(&before), "{} vs {}", gap(&more), gap(&before));
        assert!(gap(&less) < gap(&before), "{} vs {}", gap(&less), gap(&before));
        // Farther from the edge than the blur reaches, nothing changes.
        assert!((more.px[0][0] - before.px[0][0]).abs() < 1e-5);
    }

    #[test]
    fn dehaze_deepens_a_hazy_image_and_negative_lightens_it() {
        // A hazy colour beside a white strip, the haze colour.
        let hazy = |v: f32| {
            let mut b = Buffer::filled(Rect::new(0, 0, 40, 40), [v, v + 0.1, v + 0.2, 1.0]);
            for y in 0..40 {
                for x in 0..4 {
                    b.px[y * 40 + x] = [1.0; 4];
                }
            }
            b
        };
        let before = hazy(0.5);
        let mut clearer = hazy(0.5);
        apply(&mut clearer, 0.0, 70.0, None, false);
        let mut hazier = hazy(0.5);
        apply(&mut hazier, 0.0, -70.0, None, false);
        assert!(clearer.px[820][0] < before.px[820][0]);
        assert!(hazier.px[820][0] > before.px[820][0]);
        // Saturation (the spread of the channels) grows with Dehaze and shrinks with haze.
        let spread = |b: &Buffer| b.px[820][2] - b.px[820][0];
        assert!(spread(&clearer) > spread(&before) && spread(&hazier) < spread(&before));
        // The haze colour itself stays.
        assert_eq!(clearer.px[0], [1.0; 4]);
        assert_eq!(hazier.px[0], [1.0; 4]);
    }

    #[test]
    fn the_brightest_colour_around_is_the_haze_and_stays() {
        // No white anywhere: the light ground is the haze colour, only the dark square moves.
        for d in [100.0, -100.0] {
            let before = edge(96);
            let mut b = edge(96);
            apply(&mut b, 0.0, d, None, false);
            assert_eq!(b.px[0], before.px[0], "dehaze {d}: the ground");
            let centre = 48 * 96 + 48;
            assert!((b.px[centre][0] < before.px[centre][0]) == (d > 0.0), "dehaze {d}: the square");
        }
    }

    #[test]
    fn the_haze_colour_is_the_brightest_of_the_whole_image() {
        // A white pixel far across the image still sets the haze colour of a grey ground.
        let grey = |white: bool| {
            let mut b = Buffer::filled(Rect::new(0, 0, 900, 4), [0.5, 0.5, 0.5, 1.0]);
            if white {
                b.px[0] = [1.0; 4];
            }
            b
        };
        let mut lone = grey(false);
        apply(&mut lone, 0.0, 100.0, None, false);
        assert_eq!(lone.px[899], [0.5, 0.5, 0.5, 1.0], "grey is the haze colour without white");
        let mut far = grey(true);
        apply(&mut far, 0.0, 100.0, None, false);
        assert!(far.px[899][0] < 0.4, "{:?}", far.px[899]);
        // The colour handed to a tile is used instead of the tile's own.
        let mut tile = grey(false);
        with_haze(haze_of(&grey(true), false), || apply(&mut tile, 0.0, 100.0, None, false));
        assert_eq!(tile.px[899], far.px[899]);
    }

    #[test]
    fn dehaze_gives_the_same_light_whether_samples_are_linear_or_encoded() {
        let mut encoded = Buffer::filled(Rect::new(0, 0, 8, 1), [0.5, 0.6, 0.7, 1.0]);
        encoded.px[0] = [1.0; 4];
        let mut stored_linear = encoded.clone();
        for p in &mut stored_linear.px {
            for c in &mut p[..3] {
                *c = srgb_to_linear(*c);
            }
        }
        apply(&mut encoded, 0.0, 60.0, None, false);
        apply(&mut stored_linear, 0.0, 60.0, Some(SampleType::F32), true);
        for c in 0..3 {
            let (e, l) = (srgb_to_linear(encoded.px[7][c]), stored_linear.px[7][c]);
            assert!((e - l).abs() < 1e-4, "channel {c}: {e} encoded, {l} linear");
        }
    }

    #[test]
    fn a_step_edge_moves_only_near_the_edge_and_a_small_area_as_a_whole() {
        // A step: the median on either side is the side's own level.
        let mut step = Buffer::filled(Rect::new(0, 0, 400, 8), [0.3, 0.3, 0.3, 1.0]);
        for (i, p) in step.px.iter_mut().enumerate() {
            if i % 400 >= 200 {
                *p = [0.7, 0.7, 0.7, 1.0];
            }
        }
        let before = step.clone();
        apply(&mut step, 100.0, 0.0, None, false);
        for x in [0, 150, 189, 211, 250, 399] {
            assert_eq!(step.px[400 + x], before.px[400 + x], "x {x}");
        }
        assert!(step.px[400 + 199][0] < 0.3 && step.px[400 + 200][0] > 0.7);
        // A square inside a larger ground: its centre, far from its edges, still darkens.
        let mut square = edge(256);
        apply(&mut square, 100.0, 0.0, None, false);
        assert!(square.px[128 * 256 + 128][0] < 0.3 - 0.02, "{:?}", square.px[128 * 256 + 128]);
    }

    #[test]
    fn a_pixel_only_sees_its_reach() {
        // The result inside a crop with a margin of `reach` equals the whole image's, given the
        // whole image's haze colour.
        let (c, d) = (60.0, 40.0);
        let r = reach(c);
        let n = 3 * r;
        let haze = haze_of(&edge(n), false);
        let mut whole = edge(n);
        apply(&mut whole, c, d, None, false);
        let crop = Rect::new(r / 2, r / 2, n, n);
        let mut part = Buffer::filled(crop, [0.0; 4]);
        let full = edge(n);
        for y in crop.y0..crop.y1 {
            for x in crop.x0..crop.x1 {
                part.px[((y - crop.y0) * crop.width() as i32 + x - crop.x0) as usize] = full.get(x, y);
            }
        }
        with_haze(haze, || apply(&mut part, c, d, None, false));
        for y in crop.y0 + r..crop.y1 {
            for x in crop.x0 + r..crop.x1 {
                assert_eq!(part.get(x, y), whole.get(x, y), "({x}, {y})");
            }
        }
    }
}
