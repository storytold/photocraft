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

use crate::fxutil::{gauss_blur_n, gauss_box_radii};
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
    /// `n` pixels in cells of `d`, reserving buffers fallibly.
    fn try_even<E>(n: usize, d: usize, on_oom: &impl Fn(usize) -> E) -> Result<Self, E> {
        let cells = n.div_ceil(d);
        let mut ends = try_vec_with_capacity(cells, on_oom)?;
        for k in 1..=cells {
            ends.push((k * d).min(n));
        }
        let mut between = try_vec_with_capacity(n, on_oom)?;
        for x in 0..n {
            let f = ((x as f32 + 0.5) / d as f32 - 0.5).clamp(0.0, (cells - 1) as f32);
            between.push((f.floor() as usize, (f.floor() as usize + 1).min(cells - 1), f.fract()));
        }
        Ok(Self { ends, between })
    }

    /// `n` pixels for a Gaussian of `sigma` that reaches far past the image: the first and the last pixel have a cell
    /// of their own, because they stand for everything outside. Reserves buffers fallibly.
    fn try_with_borders<E>(n: usize, sigma: f32, on_oom: &impl Fn(usize) -> E) -> Result<Self, E> {
        let d = (sigma as usize / 4).clamp(1, (n / 32).max(1));
        let mut ends = try_vec_with_capacity(with_borders_len(n, sigma), on_oom)?;
        ends.push(1);
        ends.extend((1..n.saturating_sub(1)).step_by(d).map(|x| (x + d).min(n - 1)));
        if n > 1 {
            ends.push(n);
        }
        let axis = Self { ends, between: Vec::new() };
        let centres = axis.try_doubled_centres(on_oom)?;
        let last = centres.len().saturating_sub(1);
        let mut k = 0;
        let mut between = try_vec_with_capacity(n, on_oom)?;
        for x in 0..n {
            while k < last && centres[k + 1] <= 2 * x {
                k += 1;
            }
            let next = (k + 1).min(last);
            let t = if next > k { (2 * x - centres[k]) as f32 / (centres[next] - centres[k]) as f32 } else { 0.0 };
            between.push((k, next, t));
        }
        Ok(Self { between, ..axis })
    }

    /// Twice each cell's centre, a whole number of pixels.
    fn try_doubled_centres<E>(&self, on_oom: &impl Fn(usize) -> E) -> Result<Vec<usize>, E> {
        let mut centres = try_vec_with_capacity(self.ends.len(), on_oom)?;
        let starts = std::iter::once(0).chain(self.ends.iter().copied());
        centres.extend(starts.zip(&self.ends).map(|(start, end)| start + end - 1));
        Ok(centres)
    }

    /// For each cell, the first cell a Gaussian of `sigma` around it reaches and the weights from there on. The border
    /// cells also weigh for the pixels beyond them, which repeat the border. Reserves buffers fallibly.
    fn try_kernel<E>(&self, sigma: f32, on_oom: &impl Fn(usize) -> E) -> Result<Vec<(usize, Vec<f32>)>, E> {
        let centres = self.try_doubled_centres(on_oom)?;
        let Some(&last_centre) = centres.last() else {
            return Ok(Vec::new());
        };
        let last = centres.len() - 1;
        let reach = (8.0 * sigma).ceil() as usize; // 4 σ, in half pixels
        let gauss_len = last_centre.checked_add(reach).and_then(|v| v.checked_add(3)).ok_or_else(|| on_oom(usize::MAX))?;
        let mut gauss = try_vec_with_capacity::<f64, E>(gauss_len, on_oom)?;
        gauss.extend((0..gauss_len).map(|i| (-0.125 * (i as f64 / sigma as f64).powi(2)).exp()));
        // The sum of `gauss` from an entry on, in steps of a whole pixel.
        let mut tail = try_vec_with_capacity::<f64, E>(gauss_len, on_oom)?;
        tail.extend_from_slice(&gauss);
        for i in (0..tail.len().saturating_sub(2)).rev() {
            tail[i] += tail[i + 2];
        }
        let weigh = |o: usize, i: usize| {
            let mut weight = gauss[o.abs_diff(centres[i])];
            if i == 0 {
                weight += tail[o + 2];
            }
            if i == last {
                weight += tail[last_centre - o + 2];
            }
            weight as f32
        };
        let mut out = try_vec_with_capacity(centres.len(), on_oom)?;
        for &o in &centres {
            let first = centres.partition_point(|&c| c + reach < o);
            let end = centres.partition_point(|&c| c <= o + reach);
            let mut weights = try_vec_with_capacity(end.saturating_sub(first), on_oom)?;
            weights.extend((first..end).map(|i| weigh(o, i)));
            out.push((first, weights));
        }
        Ok(out)
    }
}

/// Blurs the grid of (weighted brightness, weight) sums with the kernels of its columns and rows,
/// reusing the caller-supplied `across` scratch buffer (`across.len() == grid.len()`).
fn blur_with_borders(grid: &mut [[f32; 2]], columns: &[(usize, Vec<f32>)], rows: &[(usize, Vec<f32>)], across: &mut [[f32; 2]]) {
    let width = columns.len();
    across.fill([0.0; 2]);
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
fn reduce_level(lum: &[f32], width: usize, columns: &[usize], rows: &[usize], guide: f32, grid: &mut [[f32; 2]]) {
    reduce_level_sub(lum, width, 0, columns, rows, guide, grid);
}

/// [`reduce_level`] over a contiguous slice of rows starting at pixel row `py_start`, with `row_ends` giving each
/// grid row's exclusive end pixel row in full-image coordinates.
fn reduce_level_sub(lum: &[f32], width: usize, py_start: usize, columns: &[usize], row_ends: &[usize], guide: f32, grid: &mut [[f32; 2]]) {
    let fill_row = |y: usize, cells: &mut [[f32; 2]]| {
        let first = if y == 0 { py_start } else { row_ends[y - 1] };
        let rel_first = first.saturating_sub(py_start);
        let rel_end = row_ends[y].saturating_sub(py_start);
        cells.fill([0.0; 2]);
        for row in lum[rel_first * width..rel_end * width].chunks_exact(width) {
            let mut start = 0;
            for ([sum, weight], &end) in cells.iter_mut().zip(columns) {
                // Each cell still adds its pixels in raster order, independent of worker count.
                for &brightness in &row[start..end] {
                    let sample_weight = (1.0 - (brightness - guide).abs() / RANGE).max(0.0);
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
    let no_oom = |_| ();
    let (Ok(columns), Ok(rows)) = (
        if borders { Axis::try_with_borders(w, sigma, &no_oom) } else { Axis::try_even(w, d, &no_oom) },
        if borders { Axis::try_with_borders(h, sigma, &no_oom) } else { Axis::try_even(h, d, &no_oom) },
    ) else {
        return guide.to_vec();
    };
    let kernels = if borders {
        let (Ok(across), Ok(down)) = (columns.try_kernel(sigma, &no_oom), rows.try_kernel(sigma, &no_oom)) else {
            return guide.to_vec();
        };
        Some((across, down))
    } else {
        None
    };
    let (rw, rh) = (columns.ends.len(), rows.ends.len());
    let cells = rw * rh;
    let step = 1.0 / (LEVELS - 1) as f32;
    let mut avg = vec![0.0f32; LEVELS * cells];
    let mut buf = vec![0.0f32; 2 * cells];
    let mut across_buf = if borders { vec![[0.0f32; 2]; cells] } else { Vec::new() };
    for (k, out) in avg.chunks_exact_mut(cells).enumerate() {
        let g = k as f32 * step;
        reduce_level(lum, w, &columns.ends, &rows.ends, g, buf.as_chunks_mut::<2>().0);
        match &kernels {
            Some((across, down)) => blur_with_borders(buf.as_chunks_mut::<2>().0, across, down, &mut across_buf),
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
    let mut cum = [0.0f64; 256];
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
/// p are fitted to the reference's results at Color 40, 60, 75 and 100 (#26558).
const COLOR_UP: [(f32, f32); 10] =
    [(0.0, 0.0), (1.0, 0.1566), (2.0, 0.2271), (5.0, 0.3776), (10.0, 0.5653), (20.0, 0.8669), (40.0, 1.315), (60.0, 1.578), (75.0, 1.747), (100.0, 1.965)];
/// The p of the positive gain: 1 up to Color 20, then falling, so small and large corrections
/// saturate closer together as Color rises.
const COLOR_UP_POWER: [(f32, f32); 5] = [(20.0, 1.0), (40.0, 0.99), (60.0, 0.94), (75.0, 0.905), (100.0, 0.87)];
/// … and the h of the gain for negative values, 1 − h · F^[`COLOR_DOWN_POWER`], by −Color.
const COLOR_DOWN: [(f32, f32); 5] = [(0.0, 0.0), (25.0, 0.494), (50.0, 0.813), (75.0, 1.027), (100.0, 1.212)];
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
    let lum: Vec<f32> = px.iter().map(|&q| pixel_lum(q)).collect();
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
    let color_power = if positive_color { interp(&COLOR_UP_POWER, color) } else { COLOR_DOWN_POWER };
    par_rows(px, w, 1, |y, row| {
        for (x, q) in row.iter_mut().enumerate() {
            if q[3] <= 0.0 {
                continue;
            }
            let y1 = luma([q[0], q[1], q[2]]);
            let yn = y2[y * w + x];
            let f = (yn - y1).abs() / yn.max(y1).max(1e-6);
            let change = color_gain * f.powf(color_power);
            let g = if positive_color { change.exp() } else { (1.0 - change).max(0.0) };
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

/// Black and White Clip: one levels mapping for all three channels, so grays stay gray. It is set from every channel
/// value of the opaque pixels together, so that `black`% of those values reach 0 and `white`% reach 1, and stretches
/// the image before the curves lift it, as the reference application does (#26554). Clips of 50 % each leave no
/// range to stretch and threshold the image instead. Levels closer than a thousandth are left alone, which with
/// both clips set covers an image of one level; a single clip maps such an image to the end it moves, unless the
/// image lies within a thousandth of the other end.
fn clip_levels(px: &mut [[f32; 4]], black: f32, white: f32) {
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
    let (a, b) = (if black > 0.0 { find(black, false) } else { (0, 0) }, if white > 0.0 { find(white, true) } else { (4095, 0) });
    if (b.0 as f32 - a.0 as f32) / 4095.0 < 1e-3 {
        return;
    }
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

/// `pct` % (0..=50) of `n`, rounded down, with `pct` taken as the decimal it was written as: the shortest one, of two
/// to nine places, that gives this `f32`. In floating point alone, 29 % of 3000 and 0.01 % of 30000 come out just
/// under the whole number.
fn clip_rank(pct: f32, n: u64) -> u64 {
    let pct = pct.clamp(0.0, 50.0);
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

/// Cell size at or above which [`EvenNeighbourhood`] keeps a sliding ring of reduced-grid rows
/// rather than re-reading halo `lum` rows per band (`136 * w / d <= 4 * d * w` at `d >= 6`).
const RING_MIN_D: usize = 6;

/// Finite, `[0.0, 1.0]`-bounded neighbourhood brightness of a straight RGBA pixel.
/// Clamping non-finite and out-of-range float samples here keeps the box-blur running sums
/// free of NaN/Inf poisoning and catastrophic cancellation, so whole-image and banded paths
/// produce identical output regardless of band height.
fn pixel_lum(q: [f32; 4]) -> f32 {
    let c = [clip_level(q[0]), clip_level(q[1]), clip_level(q[2])];
    (c[0].max(c[1]).max(c[2]) + luma(c)) / 2.0
}

fn clip_level(v: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }
}

/// Order-preserving `u32` key for a finite `f32` in `0.0..=1.0` (mapping `-0.0` to `0`).
fn ordered_unit_bits(v: f32) -> u32 {
    if v == 0.0 { 0 } else { v.to_bits() }
}

fn wide_factor(w: usize, h: usize, radius: f32) -> f32 {
    let sigma = SPATIAL * radius;
    if sigma < 0.3 { 0.0 } else { (4.0 * sigma / w.min(h) as f32 - 1.0).clamp(0.0, 1.0) }
}

fn with_borders_len(n: usize, sigma: f32) -> usize {
    let d = (sigma as usize / 4).clamp(1, (n / 32).max(1));
    1 + n.saturating_sub(2).div_ceil(d) + usize::from(n > 1)
}

fn guide_halo_rows() -> usize {
    gauss_box_radii(GUIDE).into_iter().sum()
}

fn try_vec_filled<T: Clone, E>(len: usize, value: T, on_oom: &impl Fn(usize) -> E) -> Result<Vec<T>, E> {
    let bytes = len.checked_mul(std::mem::size_of::<T>()).ok_or_else(|| on_oom(usize::MAX))?;
    let mut out = Vec::new();
    out.try_reserve_exact(len).map_err(|_| on_oom(bytes))?;
    out.resize(len, value);
    Ok(out)
}

fn try_vec_with_capacity<T, E>(len: usize, on_oom: &impl Fn(usize) -> E) -> Result<Vec<T>, E> {
    let bytes = len.checked_mul(std::mem::size_of::<T>()).ok_or_else(|| on_oom(usize::MAX))?;
    let mut out = Vec::new();
    out.try_reserve_exact(len).map_err(|_| on_oom(bytes))?;
    Ok(out)
}

/// Peak working bytes held inside [`shadows_highlights_banded`] for an image of `w × h` pixels
/// processed in horizontal bands of at most `band_h` rows.
pub fn shadows_highlights_working_bytes(w: usize, h: usize, band_h: usize, p: &ShadowsHighlights) -> u64 {
    if w == 0 || h == 0 {
        return 0;
    }
    let (sa, ha) = (p.shadow_amount, p.highlight_amount);
    let amounts = sa > 0.0 || ha > 0.0;
    if !amounts && p.midtone == 0.0 {
        return 0;
    }
    let w64 = w as u64;
    let bh = band_h.max(1).min(h) as u64;
    let mut persistent = w64.saturating_mul(bh).saturating_mul(32); // px_band + px_buf
    let mut transient_max = 0u64;

    if amounts {
        let g_halo = guide_halo_rows() as u64;
        let guide_rows = bh.saturating_add(g_halo.saturating_mul(2)).min(h as u64);
        persistent = persistent.saturating_add(w64.saturating_mul(guide_rows).saturating_mul(4));
        if p.black_clip > 0.0 || p.white_clip > 0.0 {
            persistent = persistent.saturating_add(4096 * 16);
        }
        let share = sa > 0.0 && (p.highlight_radius - p.shadow_radius).abs() < 1e-3;
        let radii: [(bool, f32); 2] = [(sa > 0.0, p.shadow_radius), (ha > 0.0 && !share, p.highlight_radius)];
        for (active, radius) in radii {
            if !active {
                continue;
            }
            persistent = persistent.saturating_add(w64.saturating_mul(bh).saturating_mul(4)); // ls / lh band
            let sigma = SPATIAL * radius;
            if sigma < 0.3 {
                continue;
            }
            let wide = wide_factor(w, h, radius);
            if wide > 0.0 {
                let rw = with_borders_len(w, sigma) as u64;
                let rh = with_borders_len(h, sigma) as u64;
                let cells = rw.saturating_mul(rh);
                // `BordersGrid::finish` holds `acc` (8 B/cell * LEVELS), `avg` (4 B/cell * LEVELS),
                // and the `blur_with_borders` scratch buffer (8 B/cell) at once. A flat 12 B/cell
                // per level also bounds two active grids whose `finish` phases run in sequence.
                persistent = persistent.saturating_add(cells.saturating_mul((LEVELS as u64).saturating_mul(12).saturating_add(8)));
                // `Axis::between` and `Axis::ends` stay live until the banded call ends.
                persistent = persistent
                    .saturating_add(w64.saturating_add(h as u64).saturating_mul(std::mem::size_of::<(usize, usize, f32)>() as u64))
                    .saturating_add(rw.saturating_add(rh).saturating_mul(std::mem::size_of::<usize>() as u64));
            }
            if wide < 1.0 {
                let d = ((sigma / 4.0).floor() as usize).max(1);
                let rw = w.div_ceil(d) as u64;
                let rh = h.div_ceil(d) as u64;
                let cell_halo: u64 = gauss_box_radii(sigma / d as f32).into_iter().sum::<usize>() as u64;
                let band_grid_rows = (bh.div_ceil(d as u64).saturating_add(2)).min(rh);
                let win_grid_rows = band_grid_rows.saturating_add(cell_halo.saturating_mul(2)).min(rh);
                let buf_bytes = rw.saturating_mul(win_grid_rows).saturating_mul(8);
                let avg_bytes = rw.saturating_mul(band_grid_rows).saturating_mul(4);
                let mut transient = buf_bytes.saturating_add(avg_bytes);
                if d >= RING_MIN_D {
                    persistent = persistent.saturating_add(rw.saturating_mul(win_grid_rows).saturating_mul(LEVELS as u64).saturating_mul(8));
                } else {
                    let halo_px_rows = win_grid_rows.saturating_mul(d as u64).min(h as u64);
                    transient = transient.saturating_add(w64.saturating_mul(halo_px_rows).saturating_mul(4));
                }
                transient_max = transient_max.max(transient);
            }
        }
    }
    persistent.saturating_add(transient_max)
}

#[derive(Clone, Copy)]
enum ClipMapping {
    Identity,
    Stretch { lo: f32, hi: f32 },
    Threshold { median: f32, median_is_white: bool },
}

impl ClipMapping {
    fn apply(self, px: &mut [[f32; 4]]) {
        match self {
            Self::Identity => {}
            Self::Stretch { lo, hi } => {
                for q in px.iter_mut().filter(|q| q[3] > 0.0) {
                    for v in &mut q[..3] {
                        *v = ((*v - lo) / (hi - lo)).clamp(0.0, 1.0);
                    }
                }
            }
            Self::Threshold { median, median_is_white } => {
                for q in px.iter_mut().filter(|q| q[3] > 0.0) {
                    for v in &mut q[..3] {
                        let l = clip_level(*v);
                        *v = if l > median || (median_is_white && l == median) { 1.0 } else { 0.0 };
                    }
                }
            }
        }
    }
}

/// 4096-bin streaming histogram that also tracks per-bin `(min, max)` so exact clip values are
/// known in one pass whenever a target bin holds one distinct value (all 8-bit images).
struct ClipHistogram {
    count: Vec<u64>,
    min: Vec<f32>,
    max: Vec<f32>,
    total: u64,
}

impl ClipHistogram {
    fn try_new<E>(on_oom: &impl Fn(usize) -> E) -> Result<Self, E> {
        Ok(Self {
            count: try_vec_filled(4096, 0, on_oom)?,
            min: try_vec_filled(4096, f32::INFINITY, on_oom)?,
            max: try_vec_filled(4096, f32::NEG_INFINITY, on_oom)?,
            total: 0,
        })
    }

    fn feed(&mut self, px: &[[f32; 4]]) {
        for q in px.iter().filter(|q| q[3] > 0.0) {
            for &raw in &q[..3] {
                let v = clip_level(raw);
                let i = (v * 4095.0).round() as usize;
                self.count[i] += 1;
                if v < self.min[i] {
                    self.min[i] = v;
                }
                if v > self.max[i] {
                    self.max[i] = v;
                }
                self.total += 1;
            }
        }
    }

    fn find(&self, pct: f32, rev: bool) -> (usize, u64) {
        let target = clip_rank(pct, self.total);
        let mut acc = 0u64;
        for k in 0..4096 {
            let i = if rev { 4095 - k } else { k };
            if acc + self.count[i] > target {
                return (i, target - acc);
            }
            acc += self.count[i];
        }
        (if rev { 0 } else { 4095 }, 0)
    }
}

/// Multi-pass O(1)-memory order-statistic refiner over the ordered `u32` bit range `[lo_bits, hi_bits]`
/// of values in `0.0..=1.0`, converging in at most 3 passes for any `f32` distribution.
struct BitRefiner {
    /// If `Some(bin)`, only values with `clip_bin(v) == bin` participate (matching `clip_levels`).
    only_bin: Option<usize>,
    lo_bits: u32,
    hi_bits: u32,
    target_rank: u64,
    below: u64,
    above: u64,
    count: Vec<u64>,
    min: Vec<f32>,
    max: Vec<f32>,
}

impl BitRefiner {
    fn try_new<E>(only_bin: Option<usize>, min_v: f32, max_v: f32, target_rank: u64, below: u64, above: u64, on_oom: &impl Fn(usize) -> E) -> Result<Self, E> {
        Ok(Self {
            only_bin,
            lo_bits: ordered_unit_bits(min_v),
            hi_bits: ordered_unit_bits(max_v),
            target_rank,
            below,
            above,
            count: try_vec_filled(4096, 0, on_oom)?,
            min: try_vec_filled(4096, f32::INFINITY, on_oom)?,
            max: try_vec_filled(4096, f32::NEG_INFINITY, on_oom)?,
        })
    }

    fn reset_bins(&mut self) {
        self.count.fill(0);
        self.min.fill(f32::INFINITY);
        self.max.fill(f32::NEG_INFINITY);
    }

    fn feed(&mut self, px: &[[f32; 4]]) {
        let span = u64::from(self.hi_bits - self.lo_bits) + 1;
        for q in px.iter().filter(|q| q[3] > 0.0) {
            for &raw in &q[..3] {
                let v = clip_level(raw);
                if let Some(bin) = self.only_bin
                    && (v * 4095.0).round() as usize != bin
                {
                    continue;
                }
                let bits = ordered_unit_bits(v);
                if bits < self.lo_bits || bits > self.hi_bits {
                    continue;
                }
                let b = ((u64::from(bits - self.lo_bits) * 4096) / span) as usize;
                self.count[b] += 1;
                if v < self.min[b] {
                    self.min[b] = v;
                }
                if v > self.max[b] {
                    self.max[b] = v;
                }
            }
        }
    }

    /// Advances one refinement pass; returns `Some((value, below, above))` once exact.
    fn finish_pass(&mut self) -> Option<(f32, u64, u64)> {
        let total_in_range: u64 = self.count.iter().sum();
        let mut acc = 0u64;
        for b in 0..4096 {
            let c = self.count[b];
            if c == 0 {
                continue;
            }
            if acc + c > self.target_rank {
                self.below += acc;
                self.above += total_in_range - acc - c;
                self.target_rank -= acc;
                let lo = self.min[b];
                let hi = self.max[b];
                if lo == hi {
                    return Some((lo, self.below, self.above));
                }
                self.lo_bits = ordered_unit_bits(lo);
                self.hi_bits = ordered_unit_bits(hi);
                self.reset_bins();
                return None;
            }
            acc += c;
        }
        Some((f32::from_bits(self.lo_bits), self.below, self.above))
    }
}

fn resolve_clip_mapping<E>(
    h: usize,
    band_h: usize,
    p: &ShadowsHighlights,
    hist: &ClipHistogram,
    px_buf: &mut Vec<[f32; 4]>,
    read_rows: &mut impl FnMut(usize, usize, &mut Vec<[f32; 4]>) -> Result<(), E>,
    on_oom: &impl Fn(usize) -> E,
) -> Result<ClipMapping, E> {
    let (black, white) = (p.black_clip, p.white_clip);
    if (black <= 0.0 && white <= 0.0) || hist.total == 0 {
        return Ok(ClipMapping::Identity);
    }
    if black.min(white) >= 50.0 {
        let middle = hist.total / 2;
        let mut acc = 0u64;
        for b in 0..4096 {
            let c = hist.count[b];
            if acc + c > middle {
                let below = acc;
                let above = hist.total - acc - c;
                let (median, below, above) = if hist.min[b] == hist.max[b] {
                    (hist.min[b], below, above)
                } else {
                    let mut refiner = BitRefiner::try_new(None, hist.min[b], hist.max[b], middle - acc, below, above, on_oom)?;
                    loop {
                        for y0 in (0..h).step_by(band_h) {
                            let y1 = (y0 + band_h).min(h);
                            read_rows(y0, y1, px_buf)?;
                            refiner.feed(px_buf);
                        }
                        if let Some(found) = refiner.finish_pass() {
                            break found;
                        }
                    }
                };
                if below == 0 && above == 0 {
                    return Ok(ClipMapping::Identity);
                }
                return Ok(ClipMapping::Threshold { median, median_is_white: below >= above });
            }
            acc += c;
        }
        return Ok(ClipMapping::Identity);
    }

    let a = if black > 0.0 { hist.find(black, false) } else { (0, 0) };
    let b = if white > 0.0 { hist.find(white, true) } else { (4095, 0) };
    if (b.0 as f32 - a.0 as f32) / 4095.0 < 1e-3 {
        return Ok(ClipMapping::Identity);
    }

    let mut lo = if black <= 0.0 {
        Some(0.0)
    } else if hist.count[a.0] == 0 {
        Some(a.0 as f32 / 4095.0)
    } else if hist.min[a.0] == hist.max[a.0] {
        Some(hist.min[a.0])
    } else {
        None
    };
    let mut lo_refiner = if lo.is_none() { Some(BitRefiner::try_new(Some(a.0), hist.min[a.0], hist.max[a.0], a.1, 0, 0, on_oom)?) } else { None };

    let mut hi = if white <= 0.0 {
        Some(1.0)
    } else if hist.count[b.0] == 0 {
        Some(b.0 as f32 / 4095.0)
    } else if hist.min[b.0] == hist.max[b.0] {
        Some(hist.min[b.0])
    } else {
        None
    };
    let mut hi_refiner = if hi.is_none() {
        let rank = hist.count[b.0].saturating_sub(b.1 + 1);
        Some(BitRefiner::try_new(Some(b.0), hist.min[b.0], hist.max[b.0], rank, 0, 0, on_oom)?)
    } else {
        None
    };

    while lo_refiner.is_some() || hi_refiner.is_some() {
        for y0 in (0..h).step_by(band_h) {
            let y1 = (y0 + band_h).min(h);
            read_rows(y0, y1, px_buf)?;
            if let Some(r) = &mut lo_refiner {
                r.feed(px_buf);
            }
            if let Some(r) = &mut hi_refiner {
                r.feed(px_buf);
            }
        }
        if let Some(r) = &mut lo_refiner
            && let Some((v, _, _)) = r.finish_pass()
        {
            lo = Some(v);
            lo_refiner = None;
        }
        if let Some(r) = &mut hi_refiner
            && let Some((v, _, _)) = r.finish_pass()
        {
            hi = Some(v);
            hi_refiner = None;
        }
    }

    let lo = lo.unwrap_or(a.0 as f32 / 4095.0);
    let hi = hi.unwrap_or(b.0 as f32 / 4095.0);
    if hi <= lo {
        return Ok(ClipMapping::Identity);
    }
    Ok(ClipMapping::Stretch { lo, hi })
}

/// Reduced grid for the exact-border Gaussian (`wide > 0`), accumulated in one streaming pass over
/// the image and then sampled per output band.
struct BordersGrid {
    columns: Axis,
    rows: Axis,
    cur_cy: usize,
    acc: Vec<[f32; 2]>,
    avg: Vec<f32>,
}

impl BordersGrid {
    fn new<E>(w: usize, h: usize, sigma: f32, on_oom: &impl Fn(usize) -> E) -> Result<Self, E> {
        let columns = Axis::try_with_borders(w, sigma, on_oom)?;
        let rows = Axis::try_with_borders(h, sigma, on_oom)?;
        let cells = columns.ends.len().checked_mul(rows.ends.len()).ok_or_else(|| on_oom(usize::MAX))?;
        let total = LEVELS.checked_mul(cells).ok_or_else(|| on_oom(usize::MAX))?;
        let acc = try_vec_filled(total, [0.0f32; 2], on_oom)?;
        Ok(Self { columns, rows, cur_cy: 0, acc, avg: Vec::new() })
    }

    fn feed_lum_rows(&mut self, w: usize, y0: usize, lum: &[f32]) {
        let rw = self.columns.ends.len();
        let rh = self.rows.ends.len();
        let cells = rw * rh;
        let step = 1.0 / (LEVELS - 1) as f32;
        for (dy, row) in lum.chunks_exact(w).enumerate() {
            let y = y0 + dy;
            while self.cur_cy + 1 < rh && y >= self.rows.ends[self.cur_cy] {
                self.cur_cy += 1;
            }
            let cy = self.cur_cy;
            for k in 0..LEVELS {
                let g = k as f32 * step;
                let dst = &mut self.acc[(k * cells + cy * rw)..(k * cells + (cy + 1) * rw)];
                let mut start = 0;
                for ([sum, weight], &end) in dst.iter_mut().zip(&self.columns.ends) {
                    for &brightness in &row[start..end] {
                        let sample_weight = (1.0 - (brightness - g).abs() / RANGE).max(0.0);
                        *sum += sample_weight * brightness;
                        *weight += sample_weight;
                    }
                    start = end;
                }
            }
        }
    }

    fn finish<E>(&mut self, sigma: f32, on_oom: &impl Fn(usize) -> E) -> Result<(), E> {
        let rw = self.columns.ends.len();
        let rh = self.rows.ends.len();
        let cells = rw.checked_mul(rh).ok_or_else(|| on_oom(usize::MAX))?;
        let total = LEVELS.checked_mul(cells).ok_or_else(|| on_oom(usize::MAX))?;
        let step = 1.0 / (LEVELS - 1) as f32;
        let col_kernel = self.columns.try_kernel(sigma, on_oom)?;
        let row_kernel = self.rows.try_kernel(sigma, on_oom)?;
        let mut avg = try_vec_filled(total, 0.0f32, on_oom)?;
        let mut across = try_vec_filled(cells, [0.0f32; 2], on_oom)?;
        for (k, out) in avg.chunks_exact_mut(cells).enumerate() {
            let g = k as f32 * step;
            let level_grid = &mut self.acc[k * cells..(k + 1) * cells];
            blur_with_borders(level_grid, &col_kernel, &row_kernel, &mut across);
            for (o, b) in out.iter_mut().zip(level_grid.iter()) {
                *o = if b[1] > 1e-6 { b[0] / b[1] } else { g };
            }
        }
        self.acc = Vec::new();
        self.avg = avg;
        Ok(())
    }

    fn sample_band(&self, w: usize, y0: usize, guide: &[f32], out: &mut [f32], blend: Option<f32>) {
        let rw = self.columns.ends.len();
        let cells = rw * self.rows.ends.len();
        let step = 1.0 / (LEVELS - 1) as f32;
        par_rows(out, w, 1, |dy, row| {
            let (ry0, ry1, ty) = self.rows.between[y0 + dy];
            let guide_row = &guide[dy * w..(dy + 1) * w];
            for (x, (o, &(x0, x1, tx))) in row.iter_mut().zip(&self.columns.between).enumerate() {
                let at = |k: usize| {
                    let a = &self.avg[k * cells..(k + 1) * cells];
                    let top = a[ry0 * rw + x0] + (a[ry0 * rw + x1] - a[ry0 * rw + x0]) * tx;
                    let bot = a[ry1 * rw + x0] + (a[ry1 * rw + x1] - a[ry1 * rw + x0]) * tx;
                    top + (bot - top) * ty
                };
                let t = (guide_row[x].clamp(0.0, 1.0) / step).min((LEVELS - 1) as f32 - 1e-4);
                let k = t.floor() as usize;
                let f = t - k as f32;
                let val = at(k) * (1.0 - f) + at(k + 1) * f;
                match blend {
                    None => *o = val,
                    Some(wide) => *o += (val - *o) * wide,
                }
            }
        });
    }
}

/// Banded evaluator for the regular-grid (`borders == false`) edge-aware average.
///
/// For `d >= RING_MIN_D`, keeps a sliding ring buffer of raw reduced-grid rows so every input
/// pixel row is read at most once. For `d < RING_MIN_D`, reads the small pixel halo per band
/// (at most `24 * 5 = 120` rows) to avoid holding 17 levels of full-width grid cells.
struct EvenNeighbourhood {
    columns: Axis,
    rows: Axis,
    sigma_grid: f32,
    cell_halo: usize,
    ring: Vec<[f32; 2]>,
    cap: usize,
    filled_up_to: usize,
}

struct BandSlice<'a> {
    w: usize,
    y0: usize,
    y1: usize,
    band_h: usize,
    guide: &'a [f32],
}

impl EvenNeighbourhood {
    fn new<E>(w: usize, h: usize, band_h: usize, sigma: f32, on_oom: &impl Fn(usize) -> E) -> Result<Self, E> {
        let d = ((sigma / 4.0).floor() as usize).max(1);
        let columns = Axis::try_even(w, d, on_oom)?;
        let rows = Axis::try_even(h, d, on_oom)?;
        let rw = columns.ends.len();
        let rh = rows.ends.len();
        let sigma_grid = sigma / d as f32;
        let cell_halo: usize = gauss_box_radii(sigma_grid).into_iter().sum();
        let (ring, cap) = if d >= RING_MIN_D {
            let max_band_grid = (band_h.div_ceil(d) + 2).min(rh);
            let cap = (max_band_grid + 2 * cell_halo).min(rh);
            let len = cap.checked_mul(LEVELS).and_then(|n| n.checked_mul(rw)).ok_or_else(|| on_oom(usize::MAX))?;
            (try_vec_filled(len, [0.0f32; 2], on_oom)?, cap)
        } else {
            (Vec::new(), 0)
        };
        Ok(Self { columns, rows, sigma_grid, cell_halo, ring, cap, filled_up_to: 0 })
    }

    fn compute_band<E>(
        &mut self,
        band: &BandSlice<'_>,
        out: &mut [f32],
        px_buf: &mut Vec<[f32; 4]>,
        read_rows: &mut impl FnMut(usize, usize, &mut Vec<[f32; 4]>) -> Result<(), E>,
        on_oom: &impl Fn(usize) -> E,
    ) -> Result<(), E> {
        let (w, y0, y1, band_h) = (band.w, band.y0, band.y1, band.band_h);
        let rw = self.columns.ends.len();
        let rh = self.rows.ends.len();
        let cy_out0 = self.rows.between[y0].0;
        let cy_out1 = self.rows.between[y1 - 1].1 + 1;
        let cy_in0 = cy_out0.saturating_sub(self.cell_halo);
        let cy_in1 = (cy_out1 + self.cell_halo).min(rh);
        let win_h = cy_in1 - cy_in0;
        let out_h = cy_out1 - cy_out0;
        let step = 1.0 / (LEVELS - 1) as f32;

        let mut buf = try_vec_filled(win_h * rw * 2, 0.0f32, on_oom)?;
        let mut level_avg = try_vec_filled(out_h * rw, 0.0f32, on_oom)?;
        out.fill(0.0);

        if self.cap > 0 {
            if self.filled_up_to < cy_in1 {
                let start_cy = self.filled_up_to;
                for cy in start_cy..cy_in1 {
                    let slot = cy % self.cap;
                    self.ring[slot * LEVELS * rw..(slot + 1) * LEVELS * rw].fill([0.0; 2]);
                }
                let py_start = if start_cy == 0 { 0 } else { self.rows.ends[start_cy - 1] };
                let py_end = self.rows.ends[cy_in1 - 1];
                let mut cur_cy = start_cy;
                let mut py = py_start;
                while py < py_end {
                    let py_chunk_end = (py + band_h).min(py_end);
                    read_rows(py, py_chunk_end, px_buf)?;
                    for (dy, px_row) in px_buf.chunks_exact(w).enumerate() {
                        let y = py + dy;
                        while cur_cy + 1 < cy_in1 && y >= self.rows.ends[cur_cy] {
                            cur_cy += 1;
                        }
                        let slot = cur_cy % self.cap;
                        for k in 0..LEVELS {
                            let g = k as f32 * step;
                            let dst = &mut self.ring[(slot * LEVELS + k) * rw..(slot * LEVELS + k + 1) * rw];
                            let mut start = 0;
                            for ([sum, weight], &end) in dst.iter_mut().zip(&self.columns.ends) {
                                for &q in &px_row[start..end] {
                                    let brightness = pixel_lum(q);
                                    let sample_weight = (1.0 - (brightness - g).abs() / RANGE).max(0.0);
                                    *sum += sample_weight * brightness;
                                    *weight += sample_weight;
                                }
                                start = end;
                            }
                        }
                    }
                    py = py_chunk_end;
                }
                self.filled_up_to = cy_in1;
            }

            for k in 0..LEVELS {
                let g = k as f32 * step;
                let buf_pairs = buf.as_chunks_mut::<2>().0;
                for (wy, cy) in (cy_in0..cy_in1).enumerate() {
                    let slot = cy % self.cap;
                    let src = &self.ring[(slot * LEVELS + k) * rw..(slot * LEVELS + k + 1) * rw];
                    buf_pairs[wy * rw..(wy + 1) * rw].copy_from_slice(src);
                }
                gauss_blur_n(&mut buf, rw, win_h, 2, self.sigma_grid);
                let buf_pairs = buf.as_chunks::<2>().0;
                let skip = (cy_out0 - cy_in0) * rw;
                for (o, b) in level_avg.iter_mut().zip(&buf_pairs[skip..skip + out_h * rw]) {
                    *o = if b[1] > 1e-6 { b[0] / b[1] } else { g };
                }
                self.accumulate_level(band, out, cy_out0, &level_avg, k);
            }
        } else {
            let py_in0 = if cy_in0 == 0 { 0 } else { self.rows.ends[cy_in0 - 1] };
            let py_in1 = self.rows.ends[cy_in1 - 1];
            let mut lum_halo = try_vec_with_capacity((py_in1 - py_in0) * w, on_oom)?;
            read_lum_rows(py_in0, py_in1, band_h, px_buf, &mut lum_halo, read_rows)?;
            for k in 0..LEVELS {
                let g = k as f32 * step;
                reduce_level_sub(&lum_halo, w, py_in0, &self.columns.ends, &self.rows.ends[cy_in0..cy_in1], g, buf.as_chunks_mut::<2>().0);
                gauss_blur_n(&mut buf, rw, win_h, 2, self.sigma_grid);
                let buf_pairs = buf.as_chunks::<2>().0;
                let skip = (cy_out0 - cy_in0) * rw;
                for (o, b) in level_avg.iter_mut().zip(&buf_pairs[skip..skip + out_h * rw]) {
                    *o = if b[1] > 1e-6 { b[0] / b[1] } else { g };
                }
                self.accumulate_level(band, out, cy_out0, &level_avg, k);
            }
        }
        Ok(())
    }

    fn accumulate_level(&self, band: &BandSlice<'_>, out: &mut [f32], cy_out0: usize, level_avg: &[f32], k: usize) {
        let w = band.w;
        let rw = self.columns.ends.len();
        let step = 1.0 / (LEVELS - 1) as f32;
        par_rows(out, w, 1, |dy, row| {
            let (ry0, ry1, ty) = self.rows.between[band.y0 + dy];
            let ly0 = ry0 - cy_out0;
            let ly1 = ry1 - cy_out0;
            let guide_row = &band.guide[dy * w..(dy + 1) * w];
            for (x, (o, &(x0, x1, tx))) in row.iter_mut().zip(&self.columns.between).enumerate() {
                let t = (guide_row[x].clamp(0.0, 1.0) / step).min((LEVELS - 1) as f32 - 1e-4);
                let pk = t.floor() as usize;
                if pk != k && pk + 1 != k {
                    continue;
                }
                let f = t - pk as f32;
                let weight = if pk == k { 1.0 - f } else { f };
                let top = level_avg[ly0 * rw + x0] + (level_avg[ly0 * rw + x1] - level_avg[ly0 * rw + x0]) * tx;
                let bot = level_avg[ly1 * rw + x0] + (level_avg[ly1 * rw + x1] - level_avg[ly1 * rw + x0]) * tx;
                *o += (top + (bot - top) * ty) * weight;
            }
        });
    }
}

fn read_lum_rows<E>(
    y0: usize,
    y1: usize,
    chunk_h: usize,
    px_buf: &mut Vec<[f32; 4]>,
    lum_out: &mut Vec<f32>,
    read_rows: &mut impl FnMut(usize, usize, &mut Vec<[f32; 4]>) -> Result<(), E>,
) -> Result<(), E> {
    let mut py = y0;
    while py < y1 {
        let py_end = (py + chunk_h).min(y1);
        read_rows(py, py_end, px_buf)?;
        lum_out.extend(px_buf.iter().map(|&q| pixel_lum(q)));
        py = py_end;
    }
    Ok(())
}

struct BandNeighbourhood {
    sigma: f32,
    wide: f32,
    even: Option<EvenNeighbourhood>,
    borders: Option<BordersGrid>,
}

impl BandNeighbourhood {
    fn new<E>(w: usize, h: usize, band_h: usize, radius: f32, on_oom: &impl Fn(usize) -> E) -> Result<Self, E> {
        let sigma = SPATIAL * radius;
        if sigma < 0.3 {
            return Ok(Self { sigma, wide: 0.0, even: None, borders: None });
        }
        let wide = wide_factor(w, h, radius);
        let even = if wide < 1.0 { Some(EvenNeighbourhood::new(w, h, band_h, sigma, on_oom)?) } else { None };
        let borders = if wide > 0.0 { Some(BordersGrid::new(w, h, sigma, on_oom)?) } else { None };
        Ok(Self { sigma, wide, even, borders })
    }

    fn needs_global_pass(&self) -> bool {
        self.borders.is_some()
    }

    fn feed_global_lum(&mut self, w: usize, y0: usize, lum: &[f32]) {
        if let Some(b) = &mut self.borders {
            b.feed_lum_rows(w, y0, lum);
        }
    }

    fn finish_global<E>(&mut self, on_oom: &impl Fn(usize) -> E) -> Result<(), E> {
        if let Some(b) = &mut self.borders {
            b.finish(self.sigma, on_oom)?;
        }
        Ok(())
    }

    fn compute_band<E>(
        &mut self,
        band: &BandSlice<'_>,
        out: &mut [f32],
        px_buf: &mut Vec<[f32; 4]>,
        read_rows: &mut impl FnMut(usize, usize, &mut Vec<[f32; 4]>) -> Result<(), E>,
        on_oom: &impl Fn(usize) -> E,
    ) -> Result<(), E> {
        if self.sigma < 0.3 {
            out.copy_from_slice(band.guide);
            return Ok(());
        }
        if let Some(even) = &mut self.even {
            even.compute_band(band, out, px_buf, read_rows, on_oom)?;
        }
        if let Some(borders) = &self.borders {
            let blend = if self.even.is_some() { Some(self.wide) } else { None };
            borders.sample_band(band.w, band.y0, band.guide, out, blend);
        }
        Ok(())
    }
}

/// Runs Image › Adjustments › Shadows/Highlights over a `w × h` straight RGBA image in horizontal
/// bands of at most `band_h` rows, matching [`shadows_highlights`] without holding the whole image
/// in memory at once.
///
/// `read_rows(y0, y1, &mut dst)` fills `dst` with `(y1 - y0) * w` straight RGBA pixels of the
/// unmodified source image (it is always called with `y1 - y0 <= band_h`). `write_rows(y0, y1,
/// edited)` receives each adjusted output band in top-to-bottom order. `on_oom(bytes)` constructs
/// an error if an internal buffer cannot be reserved.
pub fn shadows_highlights_banded<E, R, W, F>(
    w: usize,
    h: usize,
    band_h: usize,
    p: &ShadowsHighlights,
    mut read_rows: R,
    mut write_rows: W,
    on_oom: F,
) -> Result<(), E>
where
    R: FnMut(usize, usize, &mut Vec<[f32; 4]>) -> Result<(), E>,
    W: FnMut(usize, usize, &[[f32; 4]]) -> Result<(), E>,
    F: Fn(usize) -> E,
{
    if w == 0 || h == 0 {
        return Ok(());
    }
    let (sa, ha) = (p.shadow_amount, p.highlight_amount);
    let amounts = sa > 0.0 || ha > 0.0;
    if !amounts && p.midtone == 0.0 {
        return Ok(());
    }
    let band_h = band_h.max(1).min(h);
    let share_neighbourhood = sa > 0.0 && (p.highlight_radius - p.shadow_radius).abs() < 1e-3;
    let mut nb_s = if sa > 0.0 { Some(BandNeighbourhood::new(w, h, band_h, p.shadow_radius, &on_oom)?) } else { None };
    let mut nb_h = if ha > 0.0 && !share_neighbourhood { Some(BandNeighbourhood::new(w, h, band_h, p.highlight_radius, &on_oom)?) } else { None };

    let need_clip = amounts && (p.black_clip > 0.0 || p.white_clip > 0.0);
    let need_borders = nb_s.as_ref().is_some_and(BandNeighbourhood::needs_global_pass) || nb_h.as_ref().is_some_and(BandNeighbourhood::needs_global_pass);

    let mut px_buf = try_vec_with_capacity::<[f32; 4], E>(w.checked_mul(band_h).ok_or_else(|| on_oom(usize::MAX))?, &on_oom)?;
    let clip_map = if need_clip || need_borders {
        let mut hist = if need_clip { Some(ClipHistogram::try_new(&on_oom)?) } else { None };
        let mut lum_strip = if need_borders { try_vec_with_capacity::<f32, E>(w * band_h, &on_oom)? } else { Vec::new() };
        for y0 in (0..h).step_by(band_h) {
            let y1 = (y0 + band_h).min(h);
            read_rows(y0, y1, &mut px_buf)?;
            if let Some(h) = &mut hist {
                h.feed(&px_buf);
            }
            if need_borders {
                lum_strip.clear();
                lum_strip.extend(px_buf.iter().map(|&q| pixel_lum(q)));
                if let Some(nb) = &mut nb_s {
                    nb.feed_global_lum(w, y0, &lum_strip);
                }
                if let Some(nb) = &mut nb_h {
                    nb.feed_global_lum(w, y0, &lum_strip);
                }
            }
        }
        if let Some(nb) = &mut nb_s {
            nb.finish_global(&on_oom)?;
        }
        if let Some(nb) = &mut nb_h {
            nb.finish_global(&on_oom)?;
        }
        if let Some(hist) = &hist { resolve_clip_mapping(h, band_h, p, hist, &mut px_buf, &mut read_rows, &on_oom)? } else { ClipMapping::Identity }
    } else {
        ClipMapping::Identity
    };

    let (ms, mh) = (tonal_mask(p.shadow_tone), tonal_mask(p.highlight_tone));
    let (ss, hs) = (strength(sa), strength(ha));
    let midtone = midtone_curve(p.midtone);
    let color = if amounts { p.color } else { 0.0 };
    let positive_color = color >= 0.0;
    let color_gain = if positive_color { interp(&COLOR_UP, color) } else { interp(&COLOR_DOWN, -color) };
    let color_power = if positive_color { interp(&COLOR_UP_POWER, color) } else { COLOR_DOWN_POWER };
    let g_halo = guide_halo_rows();

    let mut px_band = try_vec_with_capacity::<[f32; 4], E>(w * band_h, &on_oom)?;
    let mut lum_guide = if amounts { try_vec_with_capacity::<f32, E>(w * (band_h + 2 * g_halo).min(h), &on_oom)? } else { Vec::new() };
    let mut ls_buf = if nb_s.is_some() { try_vec_filled(w * band_h, 0.0f32, &on_oom)? } else { Vec::new() };
    let mut lh_buf = if nb_h.is_some() { try_vec_filled(w * band_h, 0.0f32, &on_oom)? } else { Vec::new() };

    for y0 in (0..h).step_by(band_h) {
        let y1 = (y0 + band_h).min(h);
        let bh = y1 - y0;
        let count = bh * w;
        read_rows(y0, y1, &mut px_band)?;

        if amounts {
            let gy0 = y0.saturating_sub(g_halo);
            let gy1 = (y1 + g_halo).min(h);
            lum_guide.clear();
            if gy0 < y0 {
                read_lum_rows(gy0, y0, band_h, &mut px_buf, &mut lum_guide, &mut read_rows)?;
            }
            lum_guide.extend(px_band.iter().map(|&q| pixel_lum(q)));
            if y1 < gy1 {
                read_lum_rows(y1, gy1, band_h, &mut px_buf, &mut lum_guide, &mut read_rows)?;
            }
            gauss_blur_n(&mut lum_guide, w, gy1 - gy0, 1, GUIDE);
            let guide = &lum_guide[(y0 - gy0) * w..(y1 - gy0) * w];
            let band = BandSlice { w, y0, y1, band_h, guide };

            if let Some(nb) = &mut nb_s {
                nb.compute_band(&band, &mut ls_buf[..count], &mut px_buf, &mut read_rows, &on_oom)?;
            }
            if let Some(nb) = &mut nb_h {
                nb.compute_band(&band, &mut lh_buf[..count], &mut px_buf, &mut read_rows, &on_oom)?;
            }
            clip_map.apply(&mut px_band);
        }

        let ls = nb_s.as_ref().map(|_| &ls_buf[..count]);
        let lh = if ha > 0.0 && share_neighbourhood { ls } else { nb_h.as_ref().map(|_| &lh_buf[..count]) };

        par_rows(&mut px_band, w, 1, |dy, row| {
            for (x, q) in row.iter_mut().enumerate() {
                if q[3] <= 0.0 {
                    continue;
                }
                let i = dy * w + x;
                let orig = *q;
                let mut adj = [orig[0], orig[1], orig[2]];
                if let Some(l) = ls {
                    let m = ms[level(l[i])];
                    for v in &mut adj {
                        *v += m * (lift(ss, *v) - *v);
                    }
                }
                if let Some(l) = lh {
                    let m = mh[255 - level(l[i])];
                    for (v, &o) in adj.iter_mut().zip(&orig[..3]) {
                        *v -= m * (lift(hs, 1.0 - o) - (1.0 - o));
                    }
                }
                let yn = midtone(luma(adj).clamp(0.0, 1.0));
                let y1_luma = luma([orig[0], orig[1], orig[2]]);
                let f = (yn - y1_luma).abs() / yn.max(y1_luma).max(1e-6);
                let change = color_gain * f.powf(color_power);
                let g = if positive_color { change.exp() } else { (1.0 - change).max(0.0) };
                let d = [(orig[0] - y1_luma) * g, (orig[1] - y1_luma) * g, (orig[2] - y1_luma) * g];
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

        write_rows(y0, y1, &px_band)?;
    }

    Ok(())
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
                    reduce_level(
                        &lum,
                        w,
                        &Axis::try_even(w, scale, &|_| ()).unwrap().ends,
                        &Axis::try_even(h, scale, &|_| ()).unwrap().ends,
                        guide,
                        &mut actual,
                    );
                    for (cell, (a, e)) in actual.iter().zip(&expected).enumerate() {
                        assert_eq!(a.map(f32::to_bits), e.map(f32::to_bits), "{w}x{h}, scale {scale}, guide {guide}, cell {cell}");
                    }
                }
            }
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

    fn run_banded(src: &[[f32; 4]], w: usize, h: usize, band_h: usize, p: &ShadowsHighlights) -> Vec<[f32; 4]> {
        let mut out = src.to_vec();
        shadows_highlights_banded(
            w,
            h,
            band_h,
            p,
            |y0, y1, dst| -> Result<(), String> {
                assert!(y1 - y0 <= band_h.max(1).min(h), "read_rows exceeded band_h: {}..{} > {band_h}", y0, y1);
                dst.clear();
                dst.extend_from_slice(&src[y0 * w..y1 * w]);
                Ok(())
            },
            |y0, y1, edited| -> Result<(), String> {
                out[y0 * w..y1 * w].copy_from_slice(edited);
                Ok(())
            },
            |bytes| format!("oom {bytes}"),
        )
        .unwrap();
        out
    }

    fn synthetic_image(w: usize, h: usize) -> Vec<[f32; 4]> {
        (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                // Mix of step edges, ramps, vivid colours, and a transparent patch.
                if x < 6 && y < 6 {
                    return [0.3, 0.6, 0.9, 0.0];
                }
                let r = ((x * 7 + y * 13) % 256) as f32 / 255.0;
                let g = if x < w / 2 { (y as f32 / h.max(1) as f32) * 0.45 } else { 0.55 + (x as f32 / w.max(1) as f32) * 0.45 };
                let b = (((x * 3) ^ (y * 5)) % 256) as f32 / 255.0;
                [r, g, b, 1.0]
            })
            .collect()
    }

    fn max_diff(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
        a.iter().zip(b).flat_map(|(p, q)| p.iter().zip(q).map(|(x, y)| (x - y).abs())).fold(0.0f32, f32::max)
    }

    #[test]
    fn banded_matches_whole_image_across_radii_clips_and_band_heights() {
        let (w, h) = (97, 83);
        let src = synthetic_image(w, h);
        let cases = [
            ("default", ShadowsHighlights::default()),
            (
                "small radius (d < 6) + clips + midtone + positive color",
                ShadowsHighlights {
                    shadow_amount: 65.0,
                    shadow_tone: 40.0,
                    shadow_radius: 5.0,
                    highlight_amount: 45.0,
                    highlight_tone: 60.0,
                    highlight_radius: 12.0,
                    color: 40.0,
                    midtone: 30.0,
                    black_clip: 2.5,
                    white_clip: 3.0,
                },
            ),
            (
                "ring radius (d >= 6) + different highlight radius + negative color",
                ShadowsHighlights {
                    shadow_amount: 50.0,
                    shadow_tone: 55.0,
                    shadow_radius: 30.0,
                    highlight_amount: 40.0,
                    highlight_tone: 45.0,
                    highlight_radius: 60.0,
                    color: -50.0,
                    midtone: -25.0,
                    black_clip: 0.5,
                    white_clip: 0.5,
                },
            ),
            (
                "wide border blend and full border Gaussian",
                ShadowsHighlights {
                    shadow_amount: 80.0,
                    shadow_tone: 50.0,
                    shadow_radius: 25.0,
                    highlight_amount: 70.0,
                    highlight_tone: 50.0,
                    highlight_radius: 2500.0,
                    color: 20.0,
                    midtone: 10.0,
                    black_clip: 0.01,
                    white_clip: 0.01,
                },
            ),
            (
                "tiny radius (sigma < 0.3)",
                ShadowsHighlights { shadow_amount: 50.0, shadow_radius: 0.1, highlight_amount: 50.0, highlight_radius: 0.1, ..Default::default() },
            ),
            (
                "midtone only",
                ShadowsHighlights { shadow_amount: 0.0, highlight_amount: 0.0, midtone: 45.0, black_clip: 10.0, white_clip: 10.0, ..Default::default() },
            ),
            ("50/50 median threshold", ShadowsHighlights { shadow_amount: 40.0, black_clip: 50.0, white_clip: 50.0, ..Default::default() }),
        ];

        for (label, p) in cases {
            let mut whole = src.clone();
            shadows_highlights(&mut whole, w, h, &p);
            for band_h in [1, 7, 13, 31, h] {
                let got = run_banded(&src, w, h, band_h, &p);
                let d = max_diff(&whole, &got);
                assert!(d < 1e-5, "{label} (band_h={band_h}): max diff {d}");
            }
        }
    }

    #[test]
    fn banded_clip_refinement_matches_whole_image_for_sub_bin_values() {
        // Close 16-bit / float values falling inside the same 12-bit histogram bin exercise BitRefiner.
        let (w, h) = (32, 24);
        let src: Vec<[f32; 4]> = (0..w * h)
            .map(|i| {
                let v = match i % 5 {
                    0 => 0.500_000,
                    1 => 0.500_020,
                    2 => 0.500_070,
                    3 => 0.500_110,
                    _ => 0.500_900,
                };
                [v, v, v, 1.0]
            })
            .collect();
        for p in [
            ShadowsHighlights { shadow_amount: 50.0, black_clip: 50.0, white_clip: 50.0, ..Default::default() },
            ShadowsHighlights { shadow_amount: 50.0, black_clip: 5.0, white_clip: 5.0, ..Default::default() },
        ] {
            let mut whole = src.clone();
            shadows_highlights(&mut whole, w, h, &p);
            let got = run_banded(&src, w, h, 5, &p);
            let d = max_diff(&whole, &got);
            assert!(d < 1e-5, "sub-bin clip refinement diff {d}");
        }
    }

    #[test]
    fn banded_propagates_read_and_write_errors() {
        let p = ShadowsHighlights::default();
        let err = shadows_highlights_banded(16, 16, 4, &p, |y0, _, _| if y0 >= 4 { Err("stop read") } else { Ok(()) }, |_, _, _| Ok(()), |_| "oom");
        assert_eq!(err, Err("stop read"));

        let src = synthetic_image(16, 16);
        let err = shadows_highlights_banded(
            16,
            16,
            4,
            &p,
            |y0, y1, dst| {
                dst.clear();
                dst.extend_from_slice(&src[y0 * 16..y1 * 16]);
                Ok(())
            },
            |y0, _, _| if y0 >= 4 { Err("stop write") } else { Ok(()) },
            |_| "oom",
        );
        assert_eq!(err, Err("stop write"));
    }

    #[test]
    fn working_bytes_stays_small_for_gigapixel_bands() {
        let p = ShadowsHighlights { shadow_amount: 17.0, highlight_amount: 17.0, ..Default::default() };
        // 72710 x 11313 (823 MP panorama from #35277) in 32-row bands needs well under 256 MiB.
        let bytes = shadows_highlights_working_bytes(72_710, 11_313, 32, &p);
        assert!(bytes < 256 << 20, "expected < 256 MiB, got {} MiB", bytes >> 20);
        // 40000 x 30000 (1.2 GP) in 64-row bands also stays well under 256 MiB.
        let bytes_gp = shadows_highlights_working_bytes(40_000, 30_000, 64, &p);
        assert!(bytes_gp < 256 << 20, "expected < 256 MiB, got {} MiB", bytes_gp >> 20);
    }

    #[test]
    fn working_bytes_covers_wide_border_grid_finish_peak_and_axes() {
        let p = ShadowsHighlights { shadow_amount: 35.0, shadow_radius: 6.9, highlight_amount: 0.0, black_clip: 0.0, white_clip: 0.0, ..Default::default() };
        let (w, h) = (31, 300_000);
        let sigma = SPATIAL * p.shadow_radius;
        let rw = with_borders_len(w, sigma) as u64;
        let rh = with_borders_len(h, sigma) as u64;
        let cells = rw * rh;
        let acc_plus_avg = cells * LEVELS as u64 * 12;
        let blur_scratch = cells * 8;
        let axis_between = (w as u64 + h as u64) * std::mem::size_of::<(usize, usize, f32)>() as u64;
        let est = shadows_highlights_working_bytes(w, h, 1, &p);
        assert!(
            est >= acc_plus_avg + blur_scratch + axis_between,
            "wide-grid estimate {est} must cover acc+avg ({acc_plus_avg}) + scratch ({blur_scratch}) + axes ({axis_between})"
        );
    }

    #[test]
    fn axis_and_neighbourhood_allocations_return_oom_error_instead_of_aborting() {
        let huge = usize::MAX / 2;
        let err = Axis::try_even(huge, 1, &|b| b).err();
        assert!(err.is_some(), "Axis::try_even should return OOM on huge length");

        let err = Axis::try_with_borders(huge, 30.0, &|b| b).err();
        assert!(err.is_some(), "Axis::try_with_borders should return OOM on huge length");

        let err = shadows_highlights_banded(1000, huge, 1, &ShadowsHighlights::default(), |_, _, _| Ok(()), |_, _, _| Ok(()), |bytes| bytes);
        assert!(err.is_err(), "banded Shadows/Highlights should report OOM on impossible dimensions");
    }

    #[test]
    fn banded_matches_whole_image_with_non_finite_and_extreme_f32_samples() {
        let (w, h) = (16, 64);
        for (label, bad) in [("NaN", f32::NAN), ("+inf", f32::INFINITY), ("-inf", f32::NEG_INFINITY), ("3e38", 3e38)] {
            let mut src = vec![[0.2, 0.2, 0.2, 1.0]; w * h];
            src[0] = [bad, bad, bad, 1.0];
            for radius in [1.0, 30.0] {
                let p = ShadowsHighlights {
                    shadow_amount: 35.0,
                    shadow_radius: radius,
                    highlight_amount: 0.0,
                    black_clip: 0.0,
                    white_clip: 0.0,
                    ..Default::default()
                };
                let mut whole = src.clone();
                shadows_highlights(&mut whole, w, h, &p);
                let last_whole = whole[w * h - 1];
                assert!(last_whole.iter().all(|v| v.is_finite()), "{label} (r={radius}): whole-image final pixel non-finite: {last_whole:?}");
                for band_h in [1, 7, 13, h] {
                    let got = run_banded(&src, w, h, band_h, &p);
                    // Compare all finite channels (ordinary pixels and any finite result on pixel 0).
                    for (idx, (a, b)) in whole.iter().zip(&got).enumerate() {
                        for c in 0..4 {
                            if a[c].is_nan() && b[c].is_nan() {
                                continue;
                            }
                            assert!((a[c] - b[c]).abs() < 1e-5, "{label} (r={radius}, band_h={band_h}) pixel {idx} ch {c}: whole={} vs banded={}", a[c], b[c]);
                        }
                    }
                }
            }
        }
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
