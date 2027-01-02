//! Image › Adjustments › Shadows/Highlights, as Photoshop 25.4 does it.
//!
//! Measured on Photoshop as a black box (synthetic 16-bit images through the adjustment, results
//! read back exactly); no Photoshop code was read. The pieces:
//!
//! - **Neighbourhood brightness.** Per pixel, the mean of its brightest channel and its Rec. 601
//!   luma. Its neighbourhood value is an edge-aware average: a Gaussian of σ = 1.14 · Radius whose
//!   weights fall linearly with the difference from the pixel's own (lightly blurred) brightness,
//!   so pixels across a strong edge count less and halos stay small. Beyond the image its border pixels
//!   repeat, so a very wide Gaussian levels out at an average of the borders. It is quantised to 8 bits.
//! - **Tonal mask.** Tone sets which neighbourhoods are treated: shadows take the complement of a
//!   Beta distribution function of the neighbourhood brightness, from Beta(1.95, 23) at Tone 0 to
//!   1 − L at Tone 95 and over; highlights take the same of 1 − L.
//! - **Curve.** Amount sets a curve that screens the image with itself: 1 − (1 − v)^q, blended
//!   between q = 1, 2, 4 and 8 by a strength s = 3 at 100, 2 at 50 and 1 near 15. Shadows lift each
//!   channel by mask × (curve − v); highlights darken with the mirrored curve.
//! - **Colour.** Only the luma of that result is kept: the pixel's own colour differences are
//!   added back, scaled by the Color slider (by exp(h · F^p) for positive values, by 1 − h · F^p
//!   for negative ones, with F = ΔY / max Y) and shortened where they would leave the gamut.
//! - **Midtone** is a global S-curve on the luma, k · (Y − ½) · (4Y(1 − Y))^p.

use crate::fxutil::gauss_blur_n;
use crate::photo_util::par_rows;

use super::ShadowsHighlights;

const W: [f32; 3] = [0.299, 0.587, 0.114];

fn luma(c: [f32; 3]) -> f32 {
    W[0] * c[0] + W[1] * c[1] + W[2] * c[2]
}

/// Neighbourhood σ per pixel of Radius.
const SPATIAL: f32 = 1.1424;
/// σ of the blur of the pixel's own brightness the edge weights compare with.
const GUIDE: f32 = 1.3559;
/// Brightness difference at which a neighbour's weight reaches zero.
const RANGE: f32 = 1.0;
/// With repeated borders the bright side of a step contributes too much to the dark
/// side (#27846). Fit the range of the wide Gaussian separately from the box passes.
const WIDE_RANGE: f32 = 0.98;
/// Brightness levels of the piecewise-linear edge-aware average.
const LEVELS: usize = 17;

/// How one axis of the image is divided into the cells of the reduced grid.
struct Axis {
    /// The pixel after each cell's last one.
    ends: Vec<usize>,
    /// Per pixel, the two cells its value is interpolated between and the second one's share.
    between: Vec<(usize, usize, f32)>,
}

impl Axis {
    /// `n` pixels in cells of `d`.
    fn even(n: usize, d: usize) -> Self {
        let cells = n.div_ceil(d);
        let between = (0..n)
            .map(|x| {
                let f = ((x as f32 + 0.5) / d as f32 - 0.5).clamp(0.0, (cells - 1) as f32);
                (f.floor() as usize, (f.floor() as usize + 1).min(cells - 1), f.fract())
            })
            .collect();
        Self { ends: (1..=cells).map(|k| (k * d).min(n)).collect(), between }
    }

    /// `n` pixels for a Gaussian of `sigma` that reaches far past the image: the first and the last pixel have a cell
    /// of their own, because they stand for everything outside.
    fn with_borders(n: usize, sigma: f32) -> Self {
        let d = (sigma as usize / 4).clamp(1, (n / 32).max(1));
        let mut ends = vec![1];
        ends.extend((1..n.saturating_sub(1)).step_by(d).map(|x| (x + d).min(n - 1)));
        if n > 1 {
            ends.push(n);
        }
        let axis = Self { ends, between: Vec::new() };
        let centres = axis.doubled_centres();
        let last = centres.len() - 1;
        let mut k = 0;
        let between = (0..n)
            .map(|x| {
                while k < last && centres[k + 1] <= 2 * x {
                    k += 1;
                }
                let next = (k + 1).min(last);
                let t = if next > k { (2 * x - centres[k]) as f32 / (centres[next] - centres[k]) as f32 } else { 0.0 };
                (k, next, t)
            })
            .collect();
        Self { between, ..axis }
    }

    /// Twice each cell's centre, a whole number of pixels.
    fn doubled_centres(&self) -> Vec<usize> {
        let starts = std::iter::once(0).chain(self.ends.iter().copied());
        starts.zip(&self.ends).map(|(start, end)| start + end - 1).collect()
    }

    /// For each cell, the first cell a Gaussian of `sigma` around it reaches and the weights from there on. The border
    /// cells also weigh for the pixels beyond them, which repeat the border.
    fn kernel(&self, sigma: f32) -> Vec<(usize, Vec<f32>)> {
        let centres = self.doubled_centres();
        let last = centres.len() - 1;
        let reach = (8.0 * sigma).ceil() as usize; // 4 σ, in half pixels
        let gauss: Vec<f64> = (0..centres[last] + reach + 3).map(|i| (-0.125 * (i as f64 / sigma as f64).powi(2)).exp()).collect();
        // The sum of `gauss` from an entry on, in steps of a whole pixel.
        let mut tail = gauss.clone();
        for i in (0..tail.len().saturating_sub(2)).rev() {
            tail[i] += tail[i + 2];
        }
        let weigh = |o: usize, i: usize| {
            let mut weight = gauss[o.abs_diff(centres[i])];
            if i == 0 {
                weight += tail[o + 2];
            }
            if i == last {
                weight += tail[centres[last] - o + 2];
            }
            weight as f32
        };
        centres
            .iter()
            .map(|&o| {
                let first = centres.partition_point(|&c| c + reach < o);
                let end = centres.partition_point(|&c| c <= o + reach);
                (first, (first..end).map(|i| weigh(o, i)).collect())
            })
            .collect()
    }
}

/// Blurs the grid of (weighted brightness, weight) sums with the kernels of its columns and rows.
fn blur_with_borders(grid: &mut [[f32; 2]], columns: &[(usize, Vec<f32>)], rows: &[(usize, Vec<f32>)]) {
    let width = columns.len();
    let mut across = vec![[0.0f32; 2]; grid.len()];
    for (out, cells) in across.chunks_exact_mut(width).zip(grid.chunks_exact(width)) {
        for (o, (first, weights)) in out.iter_mut().zip(columns) {
            for (cell, weight) in cells[*first..].iter().zip(weights) {
                *o = [o[0] + cell[0] * weight, o[1] + cell[1] * weight];
            }
        }
    }
    grid.fill([0.0; 2]);
    for (out, (first, weights)) in grid.chunks_exact_mut(width).zip(rows) {
        for (cells, weight) in across.chunks_exact(width).skip(*first).zip(weights) {
            for (o, cell) in out.iter_mut().zip(cells) {
                *o = [o[0] + cell[0] * weight, o[1] + cell[1] * weight];
            }
        }
    }
}

/// Accumulate weighted brightness and total weight for one guide level on the reduced grid, whose columns and rows end
/// before the pixels in `columns` and `rows`.
fn reduce_level(lum: &[f32], width: usize, columns: &[usize], rows: &[usize], guide: f32, range: f32, grid: &mut [[f32; 2]]) {
    let falloff = range.recip();
    let fill_row = |y: usize, cells: &mut [[f32; 2]]| {
        let first = if y == 0 { 0 } else { rows[y - 1] };
        cells.fill([0.0; 2]);
        for row in lum[first * width..rows[y] * width].chunks_exact(width) {
            let mut start = 0;
            for ([sum, weight], &end) in cells.iter_mut().zip(columns) {
                // Each cell still adds its pixels in raster order, independent of worker count.
                for &brightness in &row[start..end] {
                    let sample_weight = (1.0 - (brightness - guide).abs() * falloff).max(0.0);
                    *sum += sample_weight * brightness;
                    *weight += sample_weight;
                }
                start = end;
            }
        }
    };
    if lum.len() < 64 * 1024 {
        grid.chunks_exact_mut(columns.len()).enumerate().for_each(|(y, cells)| fill_row(y, cells));
    } else {
        par_rows(grid, columns.len(), 1, fill_row);
    }
}

/// Edge-aware neighbourhood brightness of `lum` (`w × h`) for Photoshop's Radius.
fn neighbourhood(lum: &[f32], w: usize, h: usize, radius: f32) -> Vec<f32> {
    let mut guide = lum.to_vec();
    gauss_blur_n(&mut guide, w, h, 1, GUIDE);
    let sigma = SPATIAL * radius;
    if sigma < 0.3 {
        return guide;
    }
    // Past the image the border pixels repeat. A Gaussian about as wide as the image sees mostly those, so they need
    // cells of their own and exact weights: in ever larger cells, and with the three box passes, the borders got lost
    // and the result went to the plain mean of the image (#26557). Between a quarter and half of the shorter side the
    // one fades into the other, so that no step of the Radius jumps.
    let wide = (4.0 * sigma / w.min(h) as f32 - 1.0).clamp(0.0, 1.0);
    if wide == 0.0 || wide == 1.0 {
        return edge_aware_average(lum, &guide, w, h, sigma, wide == 1.0);
    }
    let mut out = edge_aware_average(lum, &guide, w, h, sigma, false);
    for (o, exact) in out.iter_mut().zip(edge_aware_average(lum, &guide, w, h, sigma, true)) {
        *o += (exact - *o) * wide;
    }
    out
}

/// The average of `lum` under a Gaussian of `sigma`, weighted by the closeness to each pixel's `guide`. With `borders`
/// the weights are exact and the border pixels have cells of their own, for a Gaussian about as wide as the image.
fn edge_aware_average(lum: &[f32], guide: &[f32], w: usize, h: usize, sigma: f32, borders: bool) -> Vec<f32> {
    // The average at each of a few brightness levels, interpolated at the pixel's own level
    // (Durand and Dorsey, "Fast bilateral filtering", 2002). The averages are smooth, so they are
    // taken on a grid `d` times coarser, with σ ≥ 4 cells there.
    let d = ((sigma / 4.0).floor() as usize).max(1);
    let (columns, rows) = if borders { (Axis::with_borders(w, sigma), Axis::with_borders(h, sigma)) } else { (Axis::even(w, d), Axis::even(h, d)) };
    let range = if borders { WIDE_RANGE } else { RANGE };
    let kernels = borders.then(|| (columns.kernel(sigma), rows.kernel(sigma)));
    let (rw, rh) = (columns.ends.len(), rows.ends.len());
    let cells = rw * rh;
    let step = 1.0 / (LEVELS - 1) as f32;
    let mut avg = vec![0.0f32; LEVELS * cells];
    let mut buf = vec![0.0f32; 2 * cells];
    for (k, out) in avg.chunks_exact_mut(cells).enumerate() {
        let g = k as f32 * step;
        reduce_level(lum, w, &columns.ends, &rows.ends, g, range, buf.as_chunks_mut::<2>().0);
        match &kernels {
            Some((across, down)) => blur_with_borders(buf.as_chunks_mut::<2>().0, across, down),
            None => gauss_blur_n(&mut buf, rw, rh, 2, sigma / d as f32),
        }
        for (o, b) in out.iter_mut().zip(buf.as_chunks::<2>().0) {
            *o = if b[1] > 1e-6 { b[0] / b[1] } else { g };
        }
    }
    let mut out = vec![0.0f32; lum.len()];
    par_rows(&mut out, w, 1, |y, row| {
        let (y0, y1, ty) = rows.between[y];
        for (x, (o, &(x0, x1, tx))) in row.iter_mut().zip(&columns.between).enumerate() {
            let at = |k: usize| {
                let a = &avg[k * cells..(k + 1) * cells];
                let top = a[y0 * rw + x0] + (a[y0 * rw + x1] - a[y0 * rw + x0]) * tx;
                let bot = a[y1 * rw + x0] + (a[y1 * rw + x1] - a[y1 * rw + x0]) * tx;
                top + (bot - top) * ty
            };
            let t = (guide[y * w + x].clamp(0.0, 1.0) / step).min((LEVELS - 1) as f32 - 1e-4);
            let k = t.floor() as usize;
            let f = t - k as f32;
            *o = at(k) * (1.0 - f) + at(k + 1) * f;
        }
    });
    out
}

/// Beta(α, β) parameters of the tonal mask for Tone 0, 5, …, 95 (fitted to Photoshop's masks
/// within 2/255).
const MASK_BETA: [(f32, f32); 20] = [
    (1.9468, 22.9366),
    (1.7770, 18.3471),
    (1.6403, 14.7559),
    (1.5270, 11.9346),
    (1.4269, 9.6467),
    (1.3470, 7.8430),
    (1.2807, 6.4038),
    (1.2240, 5.2384),
    (1.1772, 4.2967),
    (1.1373, 3.5350),
    (1.1021, 2.9109),
    (1.0755, 2.4186),
    (1.0508, 2.0189),
    (1.0307, 1.7034),
    (1.0140, 1.4583),
    (1.0015, 1.2758),
    (1.0, 1.1403),
    (1.0, 1.0510),
    (1.0, 1.0002),
    (1.0, 1.0),
];

/// The tonal mask for `tone` (0..=100) at the 256 neighbourhood levels: 1 − I_L(α, β).
fn tonal_mask(tone: f32) -> [f32; 256] {
    let t = (tone.clamp(0.0, 95.0)) / 5.0;
    let i = (t.floor() as usize).min(MASK_BETA.len() - 2);
    let f = t - i as f32;
    let (a0, b0) = MASK_BETA[i];
    let (a1, b1) = MASK_BETA[i + 1];
    let (a, b) = ((a0 + (a1 - a0) * f) as f64, (b0 + (b1 - b0) * f) as f64);
    // Midpoint sums of the Beta density, 16 per level.
    const SUB: usize = 16;
    let n = 255 * SUB;
    let dens = |x: f64| ((a - 1.0) * x.ln() + (b - 1.0) * (1.0 - x).ln()).exp();
    let mut cum = vec![0.0f64; 256];
    let mut acc = 0.0;
    for j in 0..n {
        acc += dens((j as f64 + 0.5) / n as f64);
        if (j + 1) % SUB == 0 {
            cum[(j + 1) / SUB] = acc;
        }
    }
    let total = acc.max(f64::MIN_POSITIVE);
    std::array::from_fn(|k| (1.0 - cum[k] / total) as f32)
}

/// Curve strength for Amount `a` (0..=100): 0 at 0, 1 near 15, 2 at 50, 3 at 100.
fn strength(a: f32) -> f32 {
    let u = (a.clamp(0.0, 100.0) / 100.0).powf(0.6216);
    if u <= 0.3 { u / 0.3 } else { (1.0 + 20.0 * u) / 7.0 }
}

/// The full-strength curve of strength `s`: 1 − (1 − v)^q between q = 2^⌊s⌋ and 2^(⌊s⌋+1).
fn lift(s: f32, v: f32) -> f32 {
    let n = (s.floor() as i32).clamp(0, 2);
    let t = (s - n as f32).clamp(0.0, 1.0);
    let c = (1.0 - v).clamp(0.0, 1.0);
    let lo = c.powi(1 << n);
    let hi = lo * lo;
    1.0 - ((1.0 - t) * lo + t * hi)
}

/// Linear interpolation in a table of `(x, y)` sorted by `x`.
fn interp(table: &[(f32, f32)], x: f32) -> f32 {
    let Some(&(x0, y0)) = table.first() else { return 0.0 };
    if x <= x0 {
        return y0;
    }
    for p in table.windows(2) {
        let ((xa, ya), (xb, yb)) = (p[0], p[1]);
        if x <= xb {
            return ya + (yb - ya) * (x - xa) / (xb - xa);
        }
    }
    table.last().map_or(0.0, |p| p.1)
}

/// Color: the h of the colour-difference gain for positive values, exp(h · F^p). From 40 up, h and
/// p are fitted to the reference's results at Color 40, 60, 75 and 100 (#26558). The entry at 300 is for a scripted
/// Color (#26563): the one measured +300 result is at the gamut's edge, which any h from about 2.8 up gives, so it
/// goes on along the segment before it; nothing between 100 and 300 was measured.
const COLOR_UP: [(f32, f32); 11] = [
    (0.0, 0.0),
    (1.0, 0.1566),
    (2.0, 0.2271),
    (5.0, 0.3776),
    (10.0, 0.5653),
    (20.0, 0.8669),
    (40.0, 1.315),
    (60.0, 1.578),
    (75.0, 1.747),
    (100.0, 1.965),
    (300.0, 3.709),
];
/// The p of the positive gain: 1 up to Color 20, then falling, so small and large corrections
/// saturate closer together as Color rises.
const COLOR_UP_POWER: [(f32, f32); 5] = [(20.0, 1.0), (40.0, 0.99), (60.0, 0.94), (75.0, 0.905), (100.0, 0.87)];
/// … and the h of the gain for negative values, 1 − h · F^[`COLOR_DOWN_POWER`], by −Color. The entry at 300 is fitted
/// to the reference's one result at a scripted Color −300 (#26563); nothing between 100 and 300 was measured.
const COLOR_DOWN: [(f32, f32); 6] = [(0.0, 0.0), (25.0, 0.494), (50.0, 0.813), (75.0, 1.027), (100.0, 1.212), (300.0, 1.70)];
const COLOR_DOWN_POWER: f32 = 1.26;

/// Midtone: (value, k, p) of k · (Y − ½) · (4Y(1 − Y))^p.
const MIDTONE: [(f32, f32, f32); 11] = [
    (-100.0, -0.6955, 2.267),
    (-75.0, -0.5873, 2.362),
    (-50.0, -0.4429, 2.492),
    (-25.0, -0.2514, 2.667),
    (-10.0, -0.1088, 2.803),
    (0.0, 0.0, 2.9),
    (10.0, 0.1206, 3.016),
    (25.0, 0.3262, 3.216),
    (50.0, 0.7423, 3.625),
    (75.0, 1.2635, 4.160),
    (100.0, 1.9032, 4.850),
];

fn midtone_curve(amount: f32) -> impl Fn(f32) -> f32 {
    let ks = MIDTONE.map(|(value, k, _)| (value, k));
    let ps = MIDTONE.map(|(value, _, p)| (value, p));
    let (k, p) = (interp(&ks, amount), interp(&ps, amount));
    move |y| {
        if amount == 0.0 {
            return y;
        }
        (y + k * (y - 0.5) * (4.0 * y * (1.0 - y)).max(0.0).powf(p)).clamp(0.0, 1.0)
    }
}

fn level(v: f32) -> usize {
    (v.clamp(0.0, 1.0) * 255.0).round() as usize
}

/// Image › Adjustments › Shadows/Highlights on straight RGBA `w × h`.
pub fn shadows_highlights(px: &mut [[f32; 4]], w: usize, h: usize, p: &ShadowsHighlights) {
    if px.is_empty() || px.len() != w * h {
        return;
    }
    let (sa, ha) = (p.shadow_amount, p.highlight_amount);
    // Black Clip, White Clip and Color act only with a Shadows or Highlights amount, as in the
    // reference (#26552): without one, Midtone alone changes the image, and nothing else does.
    let amounts = sa > 0.0 || ha > 0.0;
    if !amounts && p.midtone == 0.0 {
        return;
    }
    let lum: Vec<f32> = px.iter().map(|q| (q[0].max(q[1]).max(q[2]) + luma([q[0], q[1], q[2]])) / 2.0).collect();
    // The clips stretch the image the curves then lift; the neighbourhood above keeps the brightness it had (#26554).
    if amounts {
        clip_levels(px, p.black_clip, p.white_clip);
    }
    let ls = (sa > 0.0).then(|| neighbourhood(&lum, w, h, p.shadow_radius));
    let share_neighbourhood = ls.is_some() && (p.highlight_radius - p.shadow_radius).abs() < 1e-3;
    let highlight = (ha > 0.0 && !share_neighbourhood).then(|| neighbourhood(&lum, w, h, p.highlight_radius));
    let lh = if ha > 0.0 && share_neighbourhood { ls.as_deref() } else { highlight.as_deref() };
    let (ms, mh) = (tonal_mask(p.shadow_tone), tonal_mask(p.highlight_tone));
    let (ss, hs) = (strength(sa), strength(ha));
    let midtone = midtone_curve(p.midtone);
    // The new luma of every pixel.
    let mut y2 = vec![0.0f32; px.len()];
    par_rows(&mut y2, w, 1, |y, row| {
        for (x, out) in row.iter_mut().enumerate() {
            let i = y * w + x;
            let q = px[i];
            let mut adj = [q[0], q[1], q[2]];
            if let Some(l) = &ls {
                let m = ms[level(l[i])];
                for v in &mut adj {
                    *v += m * (lift(ss, *v) - *v);
                }
            }
            if let Some(l) = lh {
                let m = mh[255 - level(l[i])];
                for (v, &o) in adj.iter_mut().zip(&q[..3]) {
                    *v -= m * (lift(hs, 1.0 - o) - (1.0 - o));
                }
            }
            *out = midtone(luma(adj).clamp(0.0, 1.0));
        }
    });
    let color = if amounts { p.color } else { 0.0 };
    let positive_color = color >= 0.0;
    let color_gain = if positive_color { interp(&COLOR_UP, color) } else { interp(&COLOR_DOWN, -color) };
    // The h at Color −100, where the dialog's range ends.
    let dialog_down_gain = interp(&COLOR_DOWN, 100.0);
    let color_power = if positive_color { interp(&COLOR_UP_POWER, color) } else { COLOR_DOWN_POWER };
    par_rows(px, w, 1, |y, row| {
        for (x, q) in row.iter_mut().enumerate() {
            if q[3] <= 0.0 {
                continue;
            }
            let y1 = luma([q[0], q[1], q[2]]);
            let yn = y2[y * w + x];
            let f = (yn - y1).abs() / yn.max(y1).max(1e-6);
            let fp = f.powf(color_power);
            // Down to Color −100 the gain stops at grey. A scripted Color past −100 takes the rest of its h below
            // that, which turns the hue over as in the reference (#26563).
            let g = if positive_color {
                (color_gain * fp).exp()
            } else {
                (1.0 - color_gain.min(dialog_down_gain) * fp).max(0.0) - (color_gain - dialog_down_gain).max(0.0) * fp
            };
            let d = [(q[0] - y1) * g, (q[1] - y1) * g, (q[2] - y1) * g];
            // Shorten the colour difference where it would leave 0..=1.
            let mut k = 1.0f32;
            for v in d {
                if v > 1e-9 {
                    k = k.min((1.0 - yn) / v);
                } else if v < -1e-9 {
                    k = k.min(yn / -v);
                }
            }
            let k = k.clamp(0.0, 1.0);
            for c in 0..3 {
                q[c] = (yn + k * d[c]).clamp(0.0, 1.0);
            }
        }
    });
}

/// Apply one levels mapping to RGB before the tone curves (#26554). Count three samples for each pixel with positive alpha.
/// When both clips are at least 50 %, keep the median split. If extended levels meet, use the old ranks for that filter.
/// Skip the stretch if the resulting bins are less than a thousandth apart.
fn clip_levels(px: &mut [[f32; 4]], mut black: f32, mut white: f32) {
    if black <= 0.0 && white <= 0.0 {
        return;
    }
    if black.min(white) >= 50.0 {
        threshold_at_median(px);
        return;
    }
    let bin = |v: f32| (v.clamp(0.0, 1.0) * 4095.0).round() as usize;
    let mut hist = vec![0u64; 4096];
    let mut n = 0u64;
    for q in px.iter().filter(|q| q[3] > 0.0) {
        for &v in &q[..3] {
            hist[bin(v)] += 1;
            n += 1;
        }
    }
    if n == 0 {
        return;
    }
    // The bin that holds the clip's value, and how many values of that bin lie outside the clip.
    let find = |pct: f32, rev: bool| -> (usize, usize) {
        let target = clip_rank(pct, n);
        let mut acc = 0;
        for k in 0..4096 {
            let i = if rev { 4095 - k } else { k };
            if acc + hist[i] > target {
                return (i, (target - acc) as usize);
            }
            acc += hist[i];
        }
        (if rev { 0 } else { 4095 }, 0)
    };
    let (a, b) = loop {
        let a = if black > 0.0 { find(black, false) } else { (0, 0) };
        let b = if white > 0.0 { find(white, true) } else { (4095, 0) };
        if (b.0 as f32 - a.0 as f32) / 4095.0 >= 1e-3 {
            break (a, b);
        }
        // For unmeasured full or crossed levels, use the ranks that existing filters used (#26554).
        if black > 50.0 {
            black = 50.0;
        } else if white > 50.0 {
            white = 50.0;
        } else {
            return;
        }
    };
    // The bins only find the two values: the mapping takes the values themselves, so that levels a few bins apart
    // still reach 0 and 1 and not the distance of a bin centre from them.
    let level = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    let value_in = |(i, rank): (usize, usize), rev: bool| -> Option<f32> {
        let mut values: Vec<f32> = px.iter().filter(|q| q[3] > 0.0).flat_map(|q| [q[0], q[1], q[2]]).filter(|&v| bin(v) == i).map(level).collect();
        let at = if rev { values.len().checked_sub(rank + 1)? } else { rank };
        (at < values.len()).then(|| *values.select_nth_unstable_by(at, f32::total_cmp).1)
    };
    let lo = if black > 0.0 { value_in(a, false).unwrap_or(a.0 as f32 / 4095.0) } else { 0.0 };
    let hi = if white > 0.0 { value_in(b, true).unwrap_or(b.0 as f32 / 4095.0) } else { 1.0 };
    for q in px.iter_mut().filter(|q| q[3] > 0.0) {
        for v in &mut q[..3] {
            *v = ((*v - lo) / (hi - lo)).clamp(0.0, 1.0);
        }
    }
}

/// `pct` % (0..=100) of `n`, rounded down, with `pct` taken as the decimal it was written as: the shortest one, of two
/// to nine places, that gives this `f32`. In floating point alone, 29 % of 3000 and 0.01 % of 30000 come out just
/// under the whole number.
fn clip_rank(pct: f32, n: u64) -> u64 {
    let pct = pct.clamp(0.0, 100.0);
    for places in 2..=9 {
        let scale = 10u64.pow(places);
        let units = (f64::from(pct) * scale as f64).round();
        if (units / scale as f64) as f32 == pct {
            return (u128::from(n) * units as u128 / (100 * u128::from(scale))) as u64;
        }
    }
    (f64::from(pct) * n as f64 / 100.0) as u64
}

/// Clips of 50 % each: half of the channel values of the opaque pixels go to 0 and half to 1. The median is taken
/// from the values themselves, not from histogram bins, so two levels are told apart however close they are. The
/// median level joins the smaller side, which is the split nearest to half and half; an image of one level has no
/// side to send anywhere and is left alone.
fn threshold_at_median(px: &mut [[f32; 4]]) {
    let level = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    let opaque = px.iter().filter(|q| q[3] > 0.0).count();
    let mut values: Vec<f32> = Vec::with_capacity(opaque * 3);
    values.extend(px.iter().filter(|q| q[3] > 0.0).flat_map(|q| [q[0], q[1], q[2]]).map(level));
    if values.is_empty() {
        return;
    }
    let middle = values.len() / 2;
    let median = *values.select_nth_unstable_by(middle, f32::total_cmp).1;
    let below = values.iter().filter(|&&v| v < median).count();
    let above = values.iter().filter(|&&v| v > median).count();
    if below == 0 && above == 0 {
        return;
    }
    let median_is_white = below >= above;
    for q in px.iter_mut().filter(|q| q[3] > 0.0) {
        for v in &mut q[..3] {
            let l = level(*v);
            *v = if l > median || (median_is_white && l == median) { 1.0 } else { 0.0 };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduced_levels_keep_raster_order_and_partial_cells() {
        for (w, h) in [(1_usize, 1_usize), (1, 127), (129, 1), (19, 12), (389, 191)] {
            let lum: Vec<f32> = (0..w * h).map(|i| (i * 37 % 229) as f32 / 197.0 - 0.08).collect();
            for scale in [1, 2, 8, 64, 714] {
                let columns = w.div_ceil(scale);
                let cells = columns * h.div_ceil(scale);
                for guide in [0.0, 0.375, 1.0] {
                    let mut expected = vec![[0.0_f32; 2]; cells];
                    for (i, &pixel) in lum.iter().enumerate() {
                        let weight = (1.0 - (pixel - guide).abs() / RANGE).max(0.0);
                        let cell = i / w / scale * columns + i % w / scale;
                        expected[cell][0] += weight * pixel;
                        expected[cell][1] += weight;
                    }
                    let mut actual = vec![[1.0_f32; 2]; cells];
                    reduce_level(&lum, w, &Axis::even(w, scale).ends, &Axis::even(h, scale).ends, guide, RANGE, &mut actual);
                    for (cell, (a, e)) in actual.iter().zip(&expected).enumerate() {
                        assert_eq!(a.map(f32::to_bits), e.map(f32::to_bits), "{w}x{h}, scale {scale}, guide {guide}, cell {cell}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_full_clip_ranks_all_visible_channel_samples() {
        for n in [1, 3 * 4097 * 4097, u64::MAX] {
            for pct in [100.0, 250.0] {
                assert_eq!(clip_rank(pct, n), n);
            }
        }
    }

    #[test]
    fn crossed_script_clips_keep_the_existing_levels() {
        let source = [[0.125, 0.5, 0.875, 1.0], [0.25, 0.625, 1.0, 0.5], [0.375, 0.75, 0.0, 1.0], [0.5, 0.0, 1.0, 0.0]];
        let clip = |black, white| {
            let mut px = source;
            clip_levels(&mut px, black, white);
            px
        };
        let split = [[0.0, 1.0, 1.0, 1.0], [0.0, 1.0, 1.0, 0.5], [0.0, 1.0, 0.0, 1.0], source[3]];
        for (black, white) in [(50.0, 50.0), (70.0, 60.0), (100.0, 50.0), (50.0, 100.0)] {
            assert_eq!(clip(black, white), split, "{black}/{white}");
        }
        // At 70/29 the two ranks select the same sample even though the percentages add to less than 100.
        for (black, white) in [(70.0_f32, 40.0_f32), (40.0, 70.0), (70.0, 29.0), (100.0, 0.0), (0.0, 100.0)] {
            let old = clip(black.min(50.0), white.min(50.0));
            assert_ne!(old, source);
            assert_eq!(clip(black, white), old, "{black}/{white}");
        }
    }

    /// A flat `w × h` grey or colour image with one different pixel in the middle; returns that
    /// pixel after Shadows/Highlights.
    fn probe(bg: [f32; 3], px: [f32; 3], p: &ShadowsHighlights) -> [f32; 3] {
        let (w, h) = (121, 121);
        let mut img = vec![[bg[0], bg[1], bg[2], 1.0]; w * h];
        img[60 * w + 60] = [px[0], px[1], px[2], 1.0];
        shadows_highlights(&mut img, w, h, p);
        let q = img[60 * w + 60];
        [q[0], q[1], q[2]]
    }

    fn levels(v: [i32; 3]) -> [f32; 3] {
        v.map(|c| c as f32 / 32768.0)
    }

    fn off(a: [f32; 3], b: [f32; 3]) -> f32 {
        a.iter().zip(b).map(|(x, y)| (x - y).abs() * 255.0).fold(0.0, f32::max)
    }

    /// Photoshop 25.4's results (16-bit levels of 32768) for grey pixels lifted by the default
    /// Shadows (35 %, Tone 50 %, Radius 30 px; Color 0), in black surroundings and in grey 0.5.
    #[test]
    fn grey_matches_photoshop() {
        let p = ShadowsHighlights { color: 0.0, black_clip: 0.0, white_clip: 0.0, ..Default::default() };
        for (bg, want) in [(0.0, [11389, 19422, 28451, 31931]), (0.5, [5211, 9909, 18229, 25700])] {
            for (v, w) in [0.125f32, 0.25, 0.5, 0.749969].into_iter().zip(want) {
                let got = probe([bg; 3], [v; 3], &p);
                assert!(off(got, levels([w; 3])) < 2.0, "bg {bg} v {v}: {} vs {}", got[0] * 32768.0, w);
            }
        }
    }

    /// Colour pixels keep their colour differences, scaled by Color (+20 here; Amount 35 %,
    /// Radius 10 px), in black, 0.15 and 0.3 grey surroundings: Photoshop's results.
    #[test]
    fn colour_matches_photoshop() {
        let p = ShadowsHighlights { shadow_radius: 10.0, black_clip: 0.0, white_clip: 0.0, ..Default::default() };
        for (bg, px, want) in [
            (0.0, [3277, 1638, 0], [8235, 5202, 2170]),
            (0.0, [8192, 6554, 4915], [19350, 16514, 13676]),
            (4915.0 / 32768.0, [4915, 3277, 1638], [10124, 7424, 4723]),
            (9830.0 / 32768.0, [11469, 9830, 8192], [16540, 14376, 12214]),
        ] {
            let got = probe([bg; 3], levels(px), &p);
            assert!(off(got, levels(want)) < 2.0, "{px:?} on {bg}: {:?} vs {want:?}", got.map(|c| (c * 32768.0).round()));
        }
    }

    /// Across a strong edge the neighbourhood barely leaks (Amount 100 %, Tone 100 %, Radius
    /// 10 px; 0.1 | 0.9): Photoshop's results 8, 2 and 1 pixels either side.
    #[test]
    fn edge_matches_photoshop() {
        let (w, h) = (200, 24);
        let (a, b) = (3277.0 / 32768.0, 29491.0 / 32768.0);
        let mut img: Vec<[f32; 4]> = (0..w * h).map(|i| if i % w < 100 { [a, a, a, 1.0] } else { [b, b, b, 1.0] }).collect();
        let p = ShadowsHighlights {
            shadow_amount: 100.0,
            shadow_tone: 100.0,
            shadow_radius: 10.0,
            color: 0.0,
            black_clip: 0.0,
            white_clip: 0.0,
            ..Default::default()
        };
        shadows_highlights(&mut img, w, h, &p);
        let row = &img[12 * w..13 * w];
        for (x, want) in [(92, 16370), (98, 14439), (99, 12146), (100, 30891), (101, 30403), (102, 30146), (108, 29979)] {
            let got = row[x][0] * 32768.0;
            assert!((got - want as f32).abs() / 32768.0 * 255.0 < 6.0, "x {x}: {got} vs {want}");
        }
    }

    #[test]
    fn strength_and_curve_follow_photoshop() {
        assert!((strength(50.0) - 2.0).abs() < 2e-3 && (strength(100.0) - 3.0).abs() < 1e-4);
        assert!((strength(15.0) - 1.02).abs() < 0.01 && (strength(1.0) - 0.19).abs() < 0.01);
        // Amount 50 is the image screened with itself twice: 1 − (1 − v)^4.
        for v in [0.1f32, 0.3, 0.6] {
            assert!((lift(2.0, v) - (1.0 - (1.0 - v).powi(4))).abs() < 1e-6);
        }
    }

    #[test]
    fn tonal_mask_spans_photoshop_tones() {
        let m95 = tonal_mask(95.0);
        assert!((m95[128] - (1.0 - 128.0 / 255.0)).abs() < 1e-3, "{}", m95[128]);
        assert_eq!(tonal_mask(100.0), m95);
        // Tone 0 still reaches about 7 % into the levels (Photoshop: half at level 18).
        let m0 = tonal_mask(0.0);
        assert!(m0[0] > 0.999 && (m0[18] - 0.5).abs() < 0.03 && m0[60] < 0.02, "{} {}", m0[18], m0[60]);
    }
}

#[cfg(test)]
#[path = "shadows_highlights_clip_gate_tests.rs"]
mod clip_gate_tests;

#[cfg(test)]
#[path = "shadows_highlights_clip_stretch_tests.rs"]
mod clip_stretch_tests;

#[cfg(test)]
#[path = "shadows_highlights_large_radius_tests.rs"]
mod large_radius_tests;

#[cfg(test)]
#[path = "shadows_highlights_color_strength_tests.rs"]
mod color_strength_tests;
