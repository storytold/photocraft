//! File › Automate › Merge to HDR Pro: exposure estimation, alignment, camera response recovery,
//! radiance merge, ghost removal and the 16/8-bit tone mapping methods.
//!
//! * **Alignment**: G. Ward, *Fast, Robust Image Registration for Compositing High Dynamic Range
//!   Photographs from Hand-Held Exposures*, JGT 2003 — median threshold bitmaps (invariant to
//!   exposure) with an exclusion band around the median, XOR-counted over an image pyramid.
//! * **Response curve**: P. Debevec, J. Malik, *Recovering High Dynamic Range Radiance Maps from
//!   Photographs*, SIGGRAPH 1997 — `g(Z) = ln E + ln Δt` solved by weighted linear least squares
//!   with a smoothness term and `g(128) = 0`, per channel, on stratified sample pixels.
//! * **Merge**: the hat-weighted average of `g(Z) − ln Δt` over the exposures.
//! * **Ghosts**: where the per-exposure radiance estimates disagree (high weighted variance of
//!   their logarithms) the result comes from one base exposure only, as Photoshop's *Remove
//!   ghosts* does; the mask is feathered.
//! * **Tone mapping** for 16/8-bit output: Local Adaptation ([`crate::tone::hdr_toning`]),
//!   Exposure and Gamma, Highlight Compression (E. Reinhard et al., *Photographic Tone
//!   Reproduction for Digital Images*, SIGGRAPH 2002, global operator) and Equalize Histogram
//!   (histogram equalisation of log luminance, after G. Ward Larson et al., *A Visibility
//!   Matching Tone Reproduction Operator*, TVCG 1997, without the ceiling).
//!
//! Pixels are straight RGBA in `0..=1` (display-encoded inputs); radiance is linear.

#![allow(clippy::needless_range_loop)] // index loops mirror the maths (pixels × channels)

use crate::photo_util::{Normal, linear_to_srgb, par_rows, srgb_to_linear};
use crate::tone::HdrToning;

fn luma(c: [f32; 4]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Hat weight on a 0..=255 code value.
fn hat(z: f64) -> f64 {
    if z <= 127.5 { z } else { 255.0 - z }.max(0.0)
}

/// Relative exposures (linear factors, the darkest = 1) estimated from the images themselves:
/// consecutive images (sorted by brightness) are compared on pixels well exposed in both.
pub fn estimate_exposures(imgs: &[&[[f32; 4]]]) -> Vec<f64> {
    match estimate_exposures_with(imgs, &Synchronous) {
        Ok(exposures) => exposures,
        Err(never) => match never {},
    }
}

/// Preview-owned exposure estimation with fallible area-sized ratio storage and phase cancellation.
pub fn estimate_exposures_cancellable(imgs: &[&[[f32; 4]]], cancelled: &(impl Fn() -> bool + Sync)) -> Result<Vec<f64>, MergeError> {
    estimate_exposures_with(imgs, &Fallible { cancelled, stopped: std::sync::atomic::AtomicBool::new(false) })
}

fn estimate_exposures_with<C: Storage>(imgs: &[&[[f32; 4]]], storage: &C) -> Result<Vec<f64>, C::Error> {
    let n = imgs.len();
    let mean: Vec<f64> = storage.collect(imgs.iter().map(|im| im.iter().map(|p| luma(*p) as f64).sum::<f64>() / im.len().max(1) as f64))?;
    let mut order: Vec<usize> = storage.collect(0..n)?;
    storage.sort(&mut order, |&a, &b| mean[a].total_cmp(&mean[b]).then_with(|| a.cmp(&b)));
    let mut ex = storage.filled(n, 1.0f64)?;
    for k in 1..n {
        storage.checkpoint()?;
        let (a, b) = (order[k - 1], order[k]);
        let mut ratios: Vec<f64> = storage.collect(imgs[a].iter().zip(imgs[b].iter()).step_by(7).filter_map(|(pa, pb)| {
            let (la, lb) = (luma(*pa), luma(*pb));
            ((0.08..0.92).contains(&la) && (0.08..0.92).contains(&lb)).then(|| srgb_to_linear(lb) as f64 / srgb_to_linear(la).max(1e-6) as f64)
        }))?;
        storage.checkpoint()?;
        storage.sort(&mut ratios, f64::total_cmp);
        let r = if ratios.is_empty() { 2.0 } else { ratios[ratios.len() / 2].max(1.0) };
        ex[b] = ex[a] * r;
    }
    Ok(ex)
}

// ---------- alignment ----------

fn shrink(w: usize, h: usize, g: &[f32]) -> (usize, usize, Vec<f32>) {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = vec![0.0f32; nw * nh];
    for y in 0..nh {
        for x in 0..nw {
            let p = |xx: usize, yy: usize| g[yy.min(h - 1) * w + xx.min(w - 1)];
            out[y * nw + x] = 0.25 * (p(2 * x, 2 * y) + p(2 * x + 1, 2 * y) + p(2 * x, 2 * y + 1) + p(2 * x + 1, 2 * y + 1));
        }
    }
    (nw, nh, out)
}

fn bitmaps(g: &[f32]) -> (Vec<bool>, Vec<bool>) {
    let mut s: Vec<f32> = g.to_vec();
    s.sort_by(f32::total_cmp);
    let med = s[s.len() / 2];
    (g.iter().map(|v| *v > med).collect(), g.iter().map(|v| (v - med).abs() > 4.0 / 255.0).collect())
}

/// Translation `(dx, dy)` that aligns grey image `img` to `reference` (Ward's MTB), searching
/// up to `2^levels` px.
pub fn mtb_offset(w: usize, h: usize, reference: &[f32], img: &[f32], levels: usize) -> (i32, i32) {
    if levels == 0 || w < 16 || h < 16 {
        return (0, 0);
    }
    let (cur_x, cur_y) = {
        let (sw, sh, sr) = shrink(w, h, reference);
        let (_, _, si) = shrink(w, h, img);
        let (x, y) = mtb_offset(sw, sh, &sr, &si, levels - 1);
        (x * 2, y * 2)
    };
    let (tr, er) = bitmaps(reference);
    let (ti, ei) = bitmaps(img);
    let mut best = (u64::MAX, 0, 0);
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (ox, oy) = (cur_x + dx, cur_y + dy);
            let mut err = 0u64;
            for y in 0..h as i32 {
                let sy = y - oy;
                if sy < 0 || sy >= h as i32 {
                    continue;
                }
                for x in 0..w as i32 {
                    let sx = x - ox;
                    if sx < 0 || sx >= w as i32 {
                        continue;
                    }
                    let (a, b) = ((y as usize) * w + x as usize, (sy as usize) * w + sx as usize);
                    if (tr[a] != ti[b]) && er[a] && ei[b] {
                        err += 1;
                    }
                }
            }
            if err < best.0 {
                best = (err, ox, oy);
            }
        }
    }
    (best.1, best.2)
}

// ---------- response curve ----------

/// Sample pixel indices for response recovery: a spatial grid filtered to pixels whose
/// neighbourhood is flat in the middle exposure (robust to small misalignment), stratified by
/// its intensity.
pub fn sample_pixels(w: usize, h: usize, middle: &[[f32; 4]], count: usize) -> Vec<usize> {
    match sample_pixels_with(w, h, middle, count, &Synchronous) {
        Ok(samples) => samples,
        Err(never) => match never {},
    }
}

fn sample_pixels_with<C: Storage>(w: usize, h: usize, middle: &[[f32; 4]], count: usize, storage: &C) -> Result<Vec<usize>, C::Error> {
    let mut by_bin: [Vec<usize>; 32] = std::array::from_fn(|_| Vec::new());
    let step = ((w * h / (count * 40).max(1)) as f64).sqrt().max(1.0) as usize;
    for y in (2..h.saturating_sub(2)).step_by(step) {
        storage.checkpoint()?;
        for x in (2..w.saturating_sub(2)).step_by(step) {
            let i = y * w + x;
            let l = luma(middle[i]);
            let flat = [i - 2, i + 2, i - 2 * w, i + 2 * w].iter().all(|&j| (luma(middle[j]) - l).abs() < 0.04);
            if flat {
                storage.push(&mut by_bin[((l * 31.99) as usize).min(31)], i)?;
            }
        }
    }
    // Round-robin over the bins so every intensity is represented.
    let mut out = Vec::new();
    let mut k = 0;
    while out.len() < count && by_bin.iter().any(|b| k < b.len()) {
        for b in &by_bin {
            if let Some(&i) = b.get(k * 7 % b.len().max(1)).filter(|_| k < b.len()) {
                storage.push(&mut out, i)?;
                if out.len() >= count {
                    break;
                }
            }
        }
        k += 1;
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// Debevec–Malik response curve: `z[j][i]` is the code value (0..=255) of sample `i` in exposure
/// `j`; returns `g(0..=255)` (log exposure per code value, `g(128) = 0`), smoothed by `lambda`.
pub fn response_curve(z: &[Vec<u8>], log_dt: &[f64], lambda: f64) -> Vec<f64> {
    let p = z.len();
    let n = z.first().map_or(0, Vec::len);
    let mut ne = Normal::new(256 + n);
    for j in 0..p {
        for i in 0..n {
            let zz = z[j][i] as usize;
            let w = hat(zz as f64) + 1.0;
            ne.add(&[(zz, 1.0), (256 + i, -1.0)], log_dt[j], w);
        }
    }
    ne.add(&[(128, 1.0)], 0.0, 100.0);
    for k in 1..255 {
        let w = lambda.sqrt() * (hat(k as f64) + 1.0);
        ne.add(&[(k - 1, 1.0), (k, -2.0), (k + 1, 1.0)], 0.0, w);
    }
    let Some(x) = ne.solve() else {
        // Fall back to the sRGB curve.
        return (0..256).map(|k| (srgb_to_linear(k as f32 / 255.0).max(1e-5) as f64).ln() - (srgb_to_linear(128.0 / 255.0) as f64).ln()).collect();
    };
    let mut g: Vec<f64> = x[..256].to_vec();
    // Enforce monotonicity (noise at the extremes can fold the curve).
    for k in (0..128).rev() {
        g[k] = g[k].min(g[k + 1] - 1e-4);
    }
    for k in 129..256 {
        g[k] = g[k].max(g[k - 1] + 1e-4);
    }
    g
}

fn g_at(g: &[f64], v: f32) -> f64 {
    let x = (v.clamp(0.0, 1.0) * 255.0) as f64;
    let i = (x.floor() as usize).min(254);
    let t = x - i as f64;
    g[i] * (1.0 - t) + g[i + 1] * t
}

/// Merge options.
#[derive(Clone, Debug)]
pub struct MergeOptions {
    /// Linear exposure factors (time × gain), one per image.
    pub exposures: Vec<f64>,
    pub remove_ghosts: bool,
    /// Exposure used where ghosts are removed (`None`: the one with most well-exposed pixels).
    pub ghost_base: Option<usize>,
    /// Response curves per channel (`None`: recovered from the images).
    pub response: Option<[Vec<f64>; 3]>,
}

/// Result of [`merge`].
#[derive(Clone, Debug)]
pub struct Merged {
    /// Linear radiance, straight RGBA.
    pub px: Vec<[f32; 4]>,
    pub response: [Vec<f64>; 3],
    pub ghost_base: usize,
    /// Fraction of pixels handled as ghosts.
    pub ghost_fraction: f64,
    /// Dynamic range of the result in stops (1st..99.9th percentile of luminance).
    pub stops: f64,
}

/// Merges aligned exposures (`w × h` each) into a radiance map, scaled so the base exposure's
/// well-exposed pixels keep their linear values.
pub fn merge(w: usize, h: usize, imgs: &[&[[f32; 4]]], opts: &MergeOptions) -> Merged {
    match merge_with(w, h, imgs, opts, &Synchronous) {
        Ok(merged) => merged,
        Err(never) => match never {},
    }
}

/// Failure before a complete cancellable radiance result is available.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeError {
    Cancelled,
    InvalidInput,
    Allocation,
}
impl std::fmt::Display for MergeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "HDR preview canceled",
            Self::InvalidInput => "HDR source geometry or exposure buffers are incomplete",
            Self::Allocation => "not enough memory for HDR merge working buffers",
        })
    }
}
impl std::error::Error for MergeError {}

/// The same radiance calculation, with cooperative cancellation and fallible dense working buffers.
/// A single response-curve solve and ghost-mask blur have no interruption hook of their own.
pub fn merge_cancellable(w: usize, h: usize, imgs: &[&[[f32; 4]]], opts: &MergeOptions, cancelled: &(impl Fn() -> bool + Sync)) -> Result<Merged, MergeError> {
    let length = w.checked_mul(h).ok_or(MergeError::InvalidInput)?;
    if length == 0
        || imgs.is_empty()
        || opts.exposures.len() != imgs.len()
        || imgs.iter().any(|image| image.len() < length)
        || opts.response.as_ref().is_some_and(|channels| channels.iter().any(|channel| channel.len() < 256))
    {
        return Err(MergeError::InvalidInput);
    }
    merge_with(w, h, imgs, opts, &Fallible { cancelled, stopped: std::sync::atomic::AtomicBool::new(false) })
}

// Keep the established synchronous adapter's allocation behavior. The dialog worker opts into
// fallible storage without duplicating its radiance/ghost equations or choosing another size limit.
trait Storage: Sync {
    type Error;
    fn checkpoint(&self) -> Result<(), Self::Error>;
    fn filled<T: Clone>(&self, len: usize, value: T) -> Result<Vec<T>, Self::Error>;
    fn collect<T>(&self, iter: impl Iterator<Item = T>) -> Result<Vec<T>, Self::Error>;
    fn push<T>(&self, out: &mut Vec<T>, value: T) -> Result<(), Self::Error>;
    fn blur(&self, buf: &mut [f32], w: usize, h: usize, sigma: f32) -> Result<(), Self::Error>;
    fn sort<T>(&self, values: &mut [T], compare: impl Fn(&T, &T) -> std::cmp::Ordering) {
        values.sort_unstable_by(compare);
    }
    fn mapped<T: Default + Clone + Send + Sync>(&self, len: usize, width: usize, f: impl Fn(usize) -> T + Send + Sync) -> Result<Vec<T>, Self::Error> {
        let mut out = self.filled(len, T::default())?;
        par_rows(&mut out, width, 1, |y, row| {
            for (x, value) in row.iter_mut().enumerate() {
                *value = f(y * width + x);
            }
        });
        Ok(out)
    }
}
struct Synchronous;
impl Storage for Synchronous {
    type Error = std::convert::Infallible;
    fn checkpoint(&self) -> Result<(), Self::Error> {
        Ok(())
    }
    fn filled<T: Clone>(&self, len: usize, value: T) -> Result<Vec<T>, Self::Error> {
        Ok(vec![value; len])
    }
    fn collect<T>(&self, iter: impl Iterator<Item = T>) -> Result<Vec<T>, Self::Error> {
        Ok(iter.collect())
    }
    fn push<T>(&self, out: &mut Vec<T>, value: T) -> Result<(), Self::Error> {
        out.push(value);
        Ok(())
    }
    fn blur(&self, buf: &mut [f32], w: usize, h: usize, sigma: f32) -> Result<(), Self::Error> {
        crate::fxutil::gauss_blur_n(buf, w, h, 1, sigma);
        Ok(())
    }
    fn sort<T>(&self, values: &mut [T], compare: impl Fn(&T, &T) -> std::cmp::Ordering) {
        values.sort_by(compare);
    }
    fn mapped<T: Default + Clone + Send + Sync>(&self, len: usize, _width: usize, f: impl Fn(usize) -> T + Send + Sync) -> Result<Vec<T>, Self::Error> {
        Ok(crate::photo_util::par_map(len, f))
    }
}
struct Fallible<F> {
    cancelled: F,
    stopped: std::sync::atomic::AtomicBool,
}
impl<F: Fn() -> bool + Sync> Storage for Fallible<F> {
    type Error = MergeError;
    fn checkpoint(&self) -> Result<(), MergeError> {
        if self.stopped.load(std::sync::atomic::Ordering::Relaxed) || (self.cancelled)() {
            self.stopped.store(true, std::sync::atomic::Ordering::Relaxed);
            Err(MergeError::Cancelled)
        } else {
            Ok(())
        }
    }
    fn filled<T: Clone>(&self, len: usize, value: T) -> Result<Vec<T>, MergeError> {
        self.checkpoint()?;
        let mut out = Vec::new();
        out.try_reserve_exact(len).map_err(|_| MergeError::Allocation)?;
        out.resize(len, value);
        Ok(out)
    }
    fn push<T>(&self, out: &mut Vec<T>, value: T) -> Result<(), MergeError> {
        if out.len() == out.capacity() {
            out.try_reserve(1).map_err(|_| MergeError::Allocation)?;
        }
        out.push(value);
        Ok(())
    }
    fn blur(&self, buf: &mut [f32], w: usize, h: usize, sigma: f32) -> Result<(), MergeError> {
        let needed = crate::fxutil::gauss_scratch_len(w, h, 1).ok_or(MergeError::InvalidInput)?;
        let mut scratch = self.filled(needed, 0.0f32)?;
        crate::fxutil::gauss_blur_n_reusing(buf, (w, h, 1), sigma, &mut scratch, &|| self.checkpoint()).map_err(|error| match error {
            crate::fxutil::ScratchError::InvalidScratch => MergeError::InvalidInput,
            crate::fxutil::ScratchError::Compute(error) => error,
        })
    }
    fn collect<T>(&self, iter: impl Iterator<Item = T>) -> Result<Vec<T>, MergeError> {
        self.checkpoint()?;
        let mut out = Vec::new();
        out.try_reserve_exact(iter.size_hint().0).map_err(|_| MergeError::Allocation)?;
        for value in iter {
            if out.len() == out.capacity() {
                out.try_reserve(1).map_err(|_| MergeError::Allocation)?;
            }
            out.push(value);
        }
        Ok(out)
    }
}

fn merge_with<C: Storage>(w: usize, h: usize, imgs: &[&[[f32; 4]]], opts: &MergeOptions, storage: &C) -> Result<Merged, C::Error> {
    let checkpoint = || storage.checkpoint();
    checkpoint()?;
    let p = imgs.len();
    let log_dt: Vec<f64> = storage.collect(opts.exposures.iter().map(|e| e.max(1e-12).ln()))?;
    let well = |im: &[[f32; 4]]| im.iter().step_by(3).filter(|q| (0.1..0.9).contains(&luma(**q))).count();
    let base = opts.ghost_base.filter(|b| *b < p).unwrap_or_else(|| (0..p).max_by_key(|&j| well(imgs[j])).unwrap_or(0));
    checkpoint()?;
    let response = if let Some(response) = &opts.response {
        let mut copied = std::array::from_fn(|_| Vec::new());
        for (out, values) in copied.iter_mut().zip(response) {
            *out = storage.collect(values.iter().copied())?;
        }
        copied
    } else {
        let mut order: Vec<usize> = storage.collect(0..p)?;
        // An index tie-break keeps the same reference as stable sorting, without a fallible-route scratch allocation.
        storage.sort(&mut order, |&a, &b| opts.exposures[a].total_cmp(&opts.exposures[b]).then_with(|| a.cmp(&b)));
        let mid = order[p / 2];
        let samples = sample_pixels_with(w, h, imgs[mid], 160, storage)?;
        let mut response = std::array::from_fn(|_| Vec::new());
        for (c, channel) in response.iter_mut().enumerate() {
            checkpoint()?;
            let mut z = storage.collect(std::iter::repeat_with(Vec::new).take(imgs.len()))?;
            for (out, image) in z.iter_mut().zip(imgs) {
                *out = storage.collect(samples.iter().map(|&i| (image[i][c].clamp(0.0, 1.0) * 255.0).round() as u8))?;
            }
            *channel = response_curve(&z, &log_dt, 40.0);
        }
        response
    };
    checkpoint()?;
    let mut px = storage.filled(w * h, [0.0f32; 4])?;
    let mut ghost = storage.filled(w * h, 0.0f32)?;
    let resp = &response;
    par_rows(&mut px, w, 1, |y, row| {
        if checkpoint().is_err() {
            return;
        }
        for (x, out) in row.iter_mut().enumerate() {
            let i = y * w + x;
            let mut alpha = 0.0f32;
            for c in 0..3 {
                let (mut num, mut den) = (0.0f64, 0.0f64);
                for j in 0..p {
                    let v = imgs[j][i][c];
                    let wt = hat(v.clamp(0.0, 1.0) as f64 * 255.0);
                    num += wt * (g_at(&resp[c], v) - log_dt[j]);
                    den += wt;
                }
                let le = if den > 1e-6 {
                    num / den
                } else {
                    // Saturated everywhere: darkest exposure if bright, brightest if dark.
                    let bright = imgs.iter().map(|im| im[i][c]).sum::<f32>() / p as f32 > 0.5;
                    let j = (0..p).min_by(|&a, &b| if bright { log_dt[a].total_cmp(&log_dt[b]) } else { log_dt[b].total_cmp(&log_dt[a]) }).unwrap_or(0);
                    g_at(&resp[c], imgs[j][i][c]) - log_dt[j]
                };
                out[c] = le.exp() as f32;
            }
            for im in imgs {
                alpha = alpha.max(im[i][3]);
            }
            out[3] = alpha;
        }
    });
    checkpoint()?;
    let mut ghost_fraction = 0.0;
    if opts.remove_ghosts && p > 1 {
        // Weighted variance of per-exposure log radiance (luminance).
        let score: Vec<f32> = storage.mapped(w * h, w, |i| {
            if checkpoint().is_err() {
                return 0.0;
            }
            let (mut s, mut s2, mut sw) = (0.0f64, 0.0f64, 0.0f64);
            for j in 0..p {
                let q = imgs[j][i];
                let l = luma(q);
                let wt = hat(l as f64 * 255.0);
                if wt < 20.0 {
                    continue;
                }
                let lr = (0..3).map(|c| 0.33 * (g_at(&response[c], q[c]) - log_dt[j])).sum::<f64>();
                s += wt * lr;
                s2 += wt * lr * lr;
                sw += wt;
            }
            if sw <= 0.0 {
                return 0.0;
            }
            let m = s / sw;
            ((s2 / sw - m * m).max(0.0)).sqrt() as f32
        })?;
        // A frame whose radiance can't agree with the base's is a ghost too, also where the frames
        // are clipped or black and so carry no weight above (#14020): each value bounds the log
        // radiance (an interval; one-sided where it is clipped), and a pixel is a ghost when some
        // frame's interval misses the base's by more than a factor of two in any channel.
        checkpoint()?;
        let clash: Vec<bool> = storage.mapped(w * h, w, |i| {
            if checkpoint().is_err() {
                return false;
            }
            let bounds = |j: usize, c: usize| -> (f64, f64) {
                let v = imgs[j][i][c].clamp(0.0, 1.0);
                let l = g_at(&response[c], v) - log_dt[j];
                match v {
                    _ if v >= 0.98 => (l, f64::INFINITY),
                    _ if v <= 0.02 => (f64::NEG_INFINITY, l),
                    _ => (l, l),
                }
            };
            (0..3).any(|c| {
                let (blo, bhi) = bounds(base, c);
                (0..p).filter(|&j| j != base).any(|j| {
                    let (lo, hi) = bounds(j, c);
                    lo - bhi > std::f64::consts::LN_2 || blo - hi > std::f64::consts::LN_2
                })
            })
        })?;
        checkpoint()?;
        for i in 0..w * h {
            if i % w.max(1) == 0 {
                checkpoint()?;
            }
            ghost[i] = if score[i] > 0.35 || clash[i] { 1.0 } else { 0.0 };
        }
        // Grow and feather the mask.
        let r = (w.max(h) as f32 / 200.0).max(2.0);
        checkpoint()?;
        storage.blur(&mut ghost, w, h, r)?;
        checkpoint()?;
        for g in ghost.iter_mut() {
            *g = (*g * 3.0).min(1.0);
        }
        ghost_fraction = ghost.iter().filter(|g| **g > 0.5).count() as f64 / (w * h).max(1) as f64;
        let ld = log_dt[base];
        checkpoint()?;
        for i in 0..w * h {
            if i % w.max(1) == 0 {
                checkpoint()?;
            }
            if ghost[i] <= 0.0 {
                continue;
            }
            let q = imgs[base][i];
            for c in 0..3 {
                let e = (g_at(&response[c], q[c]) - ld).exp() as f32;
                px[i][c] = px[i][c] * (1.0 - ghost[i]) + e * ghost[i];
            }
        }
    }
    // One gain for all channels preserves the bracket's white balance (#18562).
    checkpoint()?;
    let mut r: Vec<f64> = storage.collect((0..w * h).step_by(37).flat_map(|i| (0..3).map(move |c| (i, c))).filter_map(|(i, c)| {
        let v = imgs[base][i][c];
        ((0.15..0.85).contains(&v) && px[i][c] > 0.0).then(|| srgb_to_linear(v) as f64 / (px[i][c] as f64 * opts.exposures[base]))
    }))?;
    checkpoint()?;
    storage.sort(&mut r, f64::total_cmp);
    let k = if r.is_empty() { 1.0 } else { r[r.len() / 2] } * opts.exposures[base];
    for (i, q) in px.iter_mut().enumerate() {
        if i % w.max(1) == 0 {
            checkpoint()?;
        }
        for c in 0..3 {
            q[c] = (q[c] as f64 * k) as f32;
        }
    }
    let mut l: Vec<f32> = storage.collect(px.iter().step_by(13).filter(|q| q[3] > 0.0).map(|q| luma(*q).max(1e-9)))?;
    checkpoint()?;
    storage.sort(&mut l, f32::total_cmp);
    checkpoint()?;
    let stops = if l.is_empty() { 0.0 } else { (l[(l.len() as f64 * 0.999) as usize % l.len()] as f64 / l[l.len() / 100] as f64).log2() };
    Ok(Merged { px, response, ghost_base: base, ghost_fraction, stops })
}

// ---------- tone mapping ----------

/// The four 16/8-bit conversion methods of Merge to HDR Pro / HDR Toning.
#[derive(Clone, Debug, PartialEq)]
pub enum ToneMethod {
    LocalAdaptation(HdrToning),
    ExposureGamma { exposure: f32, gamma: f32 },
    HighlightCompression,
    EqualizeHistogram,
}

/// Tone maps linear radiance to display-encoded (sRGB curve) values in `0..=1`.
pub fn tone_map(px: &mut [[f32; 4]], w: usize, h: usize, method: &ToneMethod) {
    let n = px.iter().filter(|q| q[3] > 0.0).count().max(1);
    let log_mean = (px.iter().filter(|q| q[3] > 0.0).map(|q| (luma(*q).max(1e-6) as f64).ln()).sum::<f64>() / n as f64).exp() as f32;
    match method {
        ToneMethod::LocalAdaptation(p) => {
            // Key the scene to middle grey, compress in log luminance, then encode.
            let k = 0.18 / log_mean.max(1e-6);
            for q in px.iter_mut() {
                for c in 0..3 {
                    q[c] *= k;
                }
            }
            // Today's merge radiance keeps the mean-anchored map until #14023 moves it (#14723).
            crate::tone::hdr_toning_mean_anchored(px, w, h, p);
            for q in px.iter_mut() {
                for c in 0..3 {
                    q[c] = linear_to_srgb(q[c].clamp(0.0, 1.0));
                }
            }
        }
        ToneMethod::ExposureGamma { exposure, gamma } => {
            let k = 2f32.powf(*exposure);
            let g = gamma.clamp(0.01, 10.0);
            for q in px.iter_mut() {
                for c in 0..3 {
                    q[c] = linear_to_srgb((q[c] * k).clamp(0.0, 1.0)).powf(1.0 / g);
                }
            }
        }
        ToneMethod::HighlightCompression => {
            let k = 0.18 / log_mean.max(1e-6);
            for q in px.iter_mut() {
                let l = luma(*q) * k;
                let ld = l / (1.0 + l);
                let r = if l > 1e-9 { ld / l * k } else { 0.0 };
                for c in 0..3 {
                    q[c] = linear_to_srgb((q[c] * r).clamp(0.0, 1.0));
                }
            }
        }
        ToneMethod::EqualizeHistogram => {
            const BINS: usize = 1024;
            let lv: Vec<f32> = px.iter().map(|q| luma(*q).max(1e-7).ln()).collect();
            let (lo, hi) = lv.iter().zip(px.iter()).filter(|(_, q)| q[3] > 0.0).fold((f32::MAX, f32::MIN), |(a, b), (v, _)| (a.min(*v), b.max(*v)));
            let span = (hi - lo).max(1e-6);
            let mut hist = vec![0f64; BINS];
            for (v, q) in lv.iter().zip(px.iter()) {
                if q[3] > 0.0 {
                    hist[(((v - lo) / span) * (BINS - 1) as f32) as usize] += 1.0;
                }
            }
            let total: f64 = hist.iter().sum::<f64>().max(1.0);
            let mut cdf = vec![0f32; BINS];
            let mut acc = 0.0;
            for b in 0..BINS {
                acc += hist[b];
                cdf[b] = (acc / total) as f32;
            }
            for (v, q) in lv.iter().zip(px.iter_mut()) {
                let target = cdf[(((v - lo) / span).clamp(0.0, 1.0) * (BINS - 1) as f32) as usize];
                // Display value from the CDF (encoded), keep colour ratios in linear light.
                let tl = srgb_to_linear(target);
                let l = luma(*q).max(1e-7);
                for c in 0..3 {
                    q[c] = linear_to_srgb((q[c] / l * tl).clamp(0.0, 1.0));
                }
            }
        }
    }
}

/// Image › Adjustments › HDR Toning's Method (#14725): tones a document's display-encoded pixels
/// in place, without Merge to HDR Pro's scene scaling ([`tone_map`]). Fitted to the reference
/// application's samples on an 8-bit sRGB test document:
///
/// * Local Adaptation is [`crate::tone::hdr_toning`].
/// * Exposure and Gamma works per channel on linear values: `(in · 2^exposure)^gamma`.
/// * Highlight Compression divides linear RGB by `1 + Y` (Y the linear Rec. 709 luminance), so
///   white becomes half-intensity white and the colour ratios stay.
/// * Equalize Histogram equalizes the log luminance (floored at [`EQUALIZE_FLOOR`]) through a
///   histogram whose bins are capped at a quarter of the mean count (a contrast-limiting ceiling,
///   after Ward Larson et al.), keeps the darkest tone black and the brightest white, and keeps
///   the colour ratios in linear light. Only the test document was measured; the constants fit it.
pub fn tone_document(px: &mut [[f32; 4]], w: usize, h: usize, method: &ToneMethod) {
    match method {
        ToneMethod::LocalAdaptation(p) => crate::tone::hdr_toning(px, w, h, p),
        ToneMethod::ExposureGamma { exposure, gamma } => {
            let k = 2f32.powf(*exposure);
            let g = if gamma.is_finite() { gamma.clamp(0.01, 9.99) } else { 1.0 };
            par_rows(px, w, 1, |_, row| {
                for q in row.iter_mut().filter(|q| q[3] > 0.0) {
                    for c in 0..3 {
                        q[c] = linear_to_srgb((srgb_to_linear(q[c].max(0.0)) * k).clamp(0.0, 1.0).powf(g));
                    }
                }
            });
        }
        ToneMethod::HighlightCompression => par_rows(px, w, 1, |_, row| {
            for q in row.iter_mut().filter(|q| q[3] > 0.0) {
                let lin = [0, 1, 2].map(|c| srgb_to_linear(q[c].max(0.0)));
                let y = luma([lin[0], lin[1], lin[2], 1.0]).max(0.0);
                for c in 0..3 {
                    q[c] = linear_to_srgb((lin[c] / (1.0 + y)).clamp(0.0, 1.0));
                }
            }
        }),
        ToneMethod::EqualizeHistogram => equalize_document(px),
    }
}

/// The linear luminance below which Equalize Histogram treats every tone as black (about sRGB
/// level 10 of 255).
pub const EQUALIZE_FLOOR: f32 = 0.003;
/// Equalize Histogram's log-luminance bins over the image's range.
const EQUALIZE_BINS: usize = 272;

fn equalize_document(px: &mut [[f32; 4]]) {
    let log_luma = |q: &[f32; 4]| {
        let lin = [0, 1, 2].map(|c| srgb_to_linear(q[c].max(0.0)));
        luma([lin[0], lin[1], lin[2], 1.0]).max(EQUALIZE_FLOOR).ln()
    };
    let (lo, hi) = px.iter().filter(|q| q[3] > 0.0).map(log_luma).filter(|v| v.is_finite()).fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
    // One tone (or nothing visible): nothing to spread.
    if hi - lo <= 1e-6 {
        return;
    }
    let span = hi - lo;
    let bin = |v: f32| ((((v - lo) / span).clamp(0.0, 1.0) * (EQUALIZE_BINS - 1) as f32) as usize).min(EQUALIZE_BINS - 1);
    let mut hist = vec![0f64; EQUALIZE_BINS];
    let mut total = 0f64;
    for q in px.iter().filter(|q| q[3] > 0.0) {
        let v = log_luma(q);
        if v.is_finite()
            && let Some(b) = hist.get_mut(bin(v))
        {
            *b += 1.0;
            total += 1.0;
        }
    }
    let ceiling = total / EQUALIZE_BINS as f64 / 4.0;
    let mut cdf = vec![0f64; EQUALIZE_BINS];
    let mut acc = 0.0;
    for (c, h) in cdf.iter_mut().zip(&hist) {
        acc += h.min(ceiling);
        *c = acc;
    }
    let first = cdf.first().copied().unwrap_or(0.0);
    let range = acc - first;
    if range <= 0.0 {
        return;
    }
    let table: Vec<f32> = cdf.iter().map(|c| srgb_to_linear(((c - first) / range).clamp(0.0, 1.0) as f32)).collect();
    for q in px.iter_mut().filter(|q| q[3] > 0.0) {
        let v = log_luma(q);
        let Some(&target) = table.get(if v.is_finite() { bin(v) } else { 0 }) else { continue };
        let lin = [0, 1, 2].map(|c| srgb_to_linear(q[c].max(0.0)));
        let y = luma([lin[0], lin[1], lin[2], 1.0]);
        for c in 0..3 {
            q[c] = if y > 1e-7 { linear_to_srgb((lin[c] / y * target).clamp(0.0, 1.0)) } else { linear_to_srgb(target) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A radiance map with a wide range, the camera's response a gamma-ish curve.
    fn scene(w: usize, h: usize) -> Vec<[f32; 3]> {
        (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
                let base = 0.002 * 2f32.powf(x * 12.0); // 12 stops left to right
                let tex = 1.0 + 0.3 * ((y * 40.0).sin());
                [base * tex, base * tex * 0.8, base * tex * 0.6]
            })
            .collect()
    }

    fn camera(e: f32) -> f32 {
        // A smooth non-sRGB response.
        (e.max(0.0).powf(0.45)).min(1.0)
    }

    fn shoot(sc: &[[f32; 3]], dt: f32) -> Vec<[f32; 4]> {
        sc.iter().map(|r| [camera(r[0] * dt), camera(r[1] * dt), camera(r[2] * dt), 1.0]).map(|p| p.map(|v| (v * 255.0).round() / 255.0)).collect()
    }

    #[test]
    fn exposure_estimation_and_merge_recover_radiance() {
        let (w, h) = (192usize, 64usize);
        let sc = scene(w, h);
        let dts = [0.25f32, 1.0, 4.0, 16.0];
        let shots: Vec<Vec<[f32; 4]>> = dts.iter().map(|d| shoot(&sc, *d)).collect();
        let refs: Vec<&[[f32; 4]]> = shots.iter().map(Vec::as_slice).collect();
        let est = estimate_exposures(&refs);
        // Ratios between consecutive exposures are 4× (estimated through an sRGB guess, so loose).
        for k in 1..4 {
            let r = est[k] / est[k - 1];
            assert!((2.0..8.0).contains(&r), "ratio {r} ({est:?})");
        }
        let m =
            merge(w, h, &refs, &MergeOptions { exposures: dts.iter().map(|d| *d as f64).collect(), remove_ghosts: false, ghost_base: None, response: None });
        // Radiance proportional to the scene: check log-ratios across the 12-stop ramp.
        let probe = |x: usize| m.px[(h / 2) * w + x][1] as f64 / sc[(h / 2) * w + x][1] as f64;
        let k0 = probe(w / 2);
        // Within the bracket's range (brighter pixels clip in every exposure).
        for x in [10, 50, 100, 150, 170] {
            let r = probe(x) / k0;
            assert!((r.ln()).abs() < 0.25, "x {x}: ratio {r}");
        }
        assert!(m.stops > 9.0, "stops {}", m.stops);
        // The recovered response is monotonic.
        assert!(m.response[0].windows(2).all(|p| p[1] > p[0]));
    }

    #[test]
    fn ghosts_come_from_the_base_exposure() {
        let (w, h) = (64usize, 64usize);
        let sc: Vec<[f32; 3]> = vec![[0.2, 0.2, 0.2]; w * h];
        let mut shots: Vec<Vec<[f32; 4]>> = [0.5f32, 1.0, 2.0].iter().map(|d| shoot(&sc, *d)).collect();
        // A "person" only in the third exposure.
        for y in 20..40 {
            for x in 20..40 {
                shots[2][y * w + x] = [0.2, 0.2, 0.2, 1.0];
            }
        }
        let refs: Vec<&[[f32; 4]]> = shots.iter().map(Vec::as_slice).collect();
        let opts = |g| MergeOptions { exposures: vec![0.5, 1.0, 2.0], remove_ghosts: g, ghost_base: Some(1), response: None };
        let plain = merge(w, h, &refs, &opts(false));
        let clean = merge(w, h, &refs, &opts(true));
        let at = |m: &Merged, x: usize, y: usize| m.px[y * w + x][1];
        let bg = at(&clean, 5, 5);
        assert!((at(&clean, 30, 30) / bg - 1.0).abs() < 0.15, "ghost kept: {} vs {}", at(&clean, 30, 30), bg);
        assert!((at(&plain, 30, 30) / at(&plain, 5, 5) - 1.0).abs() > 0.2);
        assert!(clean.ghost_fraction > 0.05 && clean.ghost_base == 1);
    }

    #[test]
    fn mtb_finds_shifts() {
        let (w, h) = (128usize, 96usize);
        let img: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                0.5 + 0.4 * ((x * 0.21).sin() * (y * 0.17).cos())
            })
            .collect();
        let (dx, dy) = (5i32, -3i32);
        let shifted: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as i32 - dx, (i / w) as i32 - dy);
                // Darker exposure of the same scene, shifted.
                img[(y.clamp(0, h as i32 - 1) as usize) * w + x.clamp(0, w as i32 - 1) as usize] * 0.6
            })
            .collect();
        let (ox, oy) = mtb_offset(w, h, &shifted, &img, 4);
        assert_eq!((ox, oy), (dx, dy));
    }

    #[test]
    fn exposure_gamma_honours_gammas_below_a_tenth() {
        // The command advertises Gamma down to 0.01; a lower gamma must not collapse to 0.1.
        let map = |gamma: f32| {
            let mut px = vec![[0.5f32, 0.5, 0.5, 1.0]];
            tone_map(&mut px, 1, 1, &ToneMethod::ExposureGamma { exposure: 0.0, gamma });
            px[0][0]
        };
        assert!(map(0.05) < map(0.1) && map(0.01) < map(0.05), "{} {} {}", map(0.01), map(0.05), map(0.1));
    }

    #[test]
    fn tone_mapping_methods_produce_display_range() {
        let (w, h) = (96usize, 32usize);
        let sc = scene(w, h);
        for method in [
            ToneMethod::LocalAdaptation(HdrToning { radius: 7.0, strength: 0.52, ..Default::default() }),
            ToneMethod::ExposureGamma { exposure: 0.0, gamma: 1.0 },
            ToneMethod::HighlightCompression,
            ToneMethod::EqualizeHistogram,
        ] {
            let mut px: Vec<[f32; 4]> = sc.iter().map(|r| [r[0], r[1], r[2], 1.0]).collect();
            tone_map(&mut px, w, h, &method);
            assert!(px.iter().all(|q| q[..3].iter().all(|v| (0.0..=1.0).contains(v))));
            let row = |x: usize| px[(h / 2) * w + x][1];
            assert!(row(w - 2) > row(2), "{method:?}: not increasing");
            if !matches!(method, ToneMethod::ExposureGamma { .. }) {
                // Compression keeps both ends of a 12-stop ramp visible.
                assert!(row(4) > 0.01 && row(w - 4) < 0.999, "{method:?}: {} {}", row(4), row(w - 4));
            }
        }
    }
}

#[cfg(test)]
#[path = "hdr_ghost_clipped_tests.rs"]
mod hdr_ghost_clipped_tests;

#[cfg(test)]
mod cancellation_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn inputs() -> (Vec<[f32; 4]>, Vec<[f32; 4]>, MergeOptions) {
        let a: Vec<_> = (0..128).map(|i| [0.1 + (i % 8) as f32 * 0.04, 0.2, 0.3, 1.0]).collect();
        let b = a.iter().map(|p| [p[0] * 2.0, p[1] * 2.0, p[2] * 2.0, 1.0]).collect();
        let response = std::array::from_fn(|_| (0..256).map(|i| ((i + 1) as f64 / 256.0).ln()).collect());
        (a, b, MergeOptions { exposures: vec![1.0, 2.0], remove_ghosts: false, ghost_base: None, response: Some(response) })
    }

    #[test]
    fn noncancelled_merge_preserves_all_existing_outputs_with_and_without_ghost_removal() {
        let (a, b, mut options) = inputs();
        for recovered_response in [false, true] {
            if recovered_response {
                options.response = None;
            }
            for ghosts in [false, true] {
                options.remove_ghosts = ghosts;
                let expected = merge(8, 16, &[&a, &b], &options);
                let actual = merge_cancellable(8, 16, &[&a, &b], &options, &|| false).unwrap();
                assert_eq!(actual.px, expected.px);
                assert_eq!(actual.response, expected.response);
                assert_eq!((actual.ghost_base, actual.ghost_fraction, actual.stops), (expected.ghost_base, expected.ghost_fraction, expected.stops));
            }
        }
    }

    #[test]
    fn cancellation_before_and_during_pixel_rows_returns_no_partial_radiance() {
        let (a, b, options) = inputs();
        assert!(merge_cancellable(8, 16, &[&a, &b], &options, &|| true).err() == Some(MergeError::Cancelled));
        let checks = AtomicUsize::new(0);
        assert!(merge_cancellable(8, 16, &[&a, &b], &options, &|| checks.fetch_add(1, Ordering::Relaxed) >= 15).err() == Some(MergeError::Cancelled));
        assert!(checks.load(Ordering::Relaxed) > 15, "the calculation reached cancellation checkpoints inside its work");
    }

    #[test]
    fn dense_buffer_failures_propagate_as_memory_errors_without_partial_results() {
        struct FailDense {
            inner: Fallible<fn() -> bool>,
            element_size: usize,
            ordinal: usize,
            matches: AtomicUsize,
        }
        impl Storage for FailDense {
            type Error = MergeError;
            fn checkpoint(&self) -> Result<(), MergeError> {
                self.inner.checkpoint()
            }
            fn filled<T: Clone>(&self, len: usize, value: T) -> Result<Vec<T>, MergeError> {
                if len == 128 && std::mem::size_of::<T>() == self.element_size && self.matches.fetch_add(1, Ordering::Relaxed) == self.ordinal {
                    return Err(MergeError::Allocation);
                }
                self.inner.filled(len, value)
            }
            fn collect<T>(&self, iter: impl Iterator<Item = T>) -> Result<Vec<T>, MergeError> {
                self.inner.collect(iter)
            }
            fn push<T>(&self, out: &mut Vec<T>, value: T) -> Result<(), MergeError> {
                self.inner.push(out, value)
            }
            fn blur(&self, buf: &mut [f32], w: usize, h: usize, sigma: f32) -> Result<(), MergeError> {
                let needed = crate::fxutil::gauss_scratch_len(w, h, 1).ok_or(MergeError::InvalidInput)?;
                let mut scratch = self.filled(needed, 0.0f32)?;
                crate::fxutil::gauss_blur_n_reusing(buf, (w, h, 1), sigma, &mut scratch, &|| self.checkpoint()).map_err(|error| match error {
                    crate::fxutil::ScratchError::InvalidScratch => MergeError::InvalidInput,
                    crate::fxutil::ScratchError::Compute(error) => error,
                })
            }
        }
        let (a, b, mut options) = inputs();
        options.remove_ghosts = true;
        for (element_size, ordinal) in [(16, 0), (4, 0), (4, 1), (1, 0), (4, 2)] {
            let storage = FailDense {
                inner: Fallible { cancelled: || false, stopped: std::sync::atomic::AtomicBool::new(false) },
                element_size,
                ordinal,
                matches: AtomicUsize::new(0),
            };
            assert_eq!(
                merge_with(8, 16, &[&a, &b], &options, &storage).err(),
                Some(MergeError::Allocation),
                "pixels, ghost, score, clash and blur scratch each have a fallible boundary"
            );
        }
        let storage = Fallible { cancelled: || false, stopped: std::sync::atomic::AtomicBool::new(false) };
        assert_eq!(storage.filled(usize::MAX, 0u8).err(), Some(MergeError::Allocation), "capacity overflow must not reach the aborting allocator");
        assert_eq!(
            storage.collect(std::iter::repeat_n(0.0f64, usize::MAX)).err(),
            Some(MergeError::Allocation),
            "area-sized collection capacity is fallible too"
        );
        assert!(MergeError::Allocation.to_string().contains("not enough memory"));
        assert_ne!(MergeError::Allocation, MergeError::Cancelled);
    }

    #[test]
    fn preview_exposure_estimation_preserves_values_and_reports_cancellation() {
        let (a, b, _) = inputs();
        for images in [vec![a.as_slice(), b.as_slice()], vec![b.as_slice(), a.as_slice()], vec![a.as_slice(), a.as_slice()], vec![]] {
            assert_eq!(estimate_exposures_cancellable(&images, &|| false).unwrap(), estimate_exposures(&images));
            assert_eq!(estimate_exposures_cancellable(&images, &|| true).err(), Some(MergeError::Cancelled));
        }
    }

    #[test]
    fn malformed_preview_geometry_and_incomplete_inputs_are_refused() {
        let (a, b, options) = inputs();
        for (w, h) in [(0, 16), (usize::MAX, 2), (9, 16)] {
            assert!(merge_cancellable(w, h, &[&a, &b], &options, &|| false).err() == Some(MergeError::InvalidInput));
        }
        assert!(merge_cancellable(8, 16, &[], &options, &|| false).err() == Some(MergeError::InvalidInput));
    }
}

#[cfg(test)]
#[path = "hdr_colour_cast_tests.rs"]
mod hdr_colour_cast_tests;
