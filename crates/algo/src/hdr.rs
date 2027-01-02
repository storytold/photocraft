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
/// consecutive images (sorted by visible brightness) are compared on pixels visible and well
/// exposed in both. Fully transparent images keep a factor of 1 and do not set the baseline.
pub fn estimate_exposures(imgs: &[&[[f32; 4]]]) -> Vec<f64> {
    let mut order = Vec::with_capacity(imgs.len());
    for (i, im) in imgs.iter().enumerate() {
        let mut sum = 0.0;
        let mut count = 0usize;
        for p in im.iter().filter(|p| p[3] > 0.0) {
            sum += f64::from(luma(*p));
            count += 1;
        }
        if count > 0 {
            order.push((i, sum / count as f64));
        }
    }
    order.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut ex = vec![1.0f64; imgs.len()];
    let mut lowest = 1.0f64;
    for k in 1..order.len() {
        let (a, b) = (order[k - 1].0, order[k].0);
        let mut different_masks = false;
        let mut ratios: Vec<f64> = imgs[a]
            .iter()
            .zip(imgs[b].iter())
            .filter(|(pa, pb)| {
                let (va, vb) = (pa[3] > 0.0, pb[3] > 0.0);
                different_masks |= va != vb;
                va && vb
            })
            .step_by(7)
            .filter_map(|(pa, pb)| {
                let (la, lb) = (luma(*pa), luma(*pb));
                ((0.08..0.92).contains(&la) && (0.08..0.92).contains(&lb)).then(|| srgb_to_linear(lb) as f64 / srgb_to_linear(la).max(1e-6) as f64)
            })
            .collect();
        ratios.sort_by(f64::total_cmp);
        // Different visible regions can reverse the order of the means.
        // Trust the shared pixels in that case, including ratios below one.
        let r = ratios.get(ratios.len() / 2).copied().unwrap_or(2.0);
        let r = if different_masks { r } else { r.max(1.0) };
        ex[b] = (ex[a] * r).clamp(f64::MIN_POSITIVE, f64::MAX);
        lowest = lowest.min(ex[b]);
    }
    if lowest < 1.0 {
        for (i, _) in order {
            ex[i] = (ex[i] / lowest).min(f64::MAX);
        }
    }
    ex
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

/// Share of the compared pixels (both outside the noise band) whose bitmaps disagree when `img`
/// is shifted by `(ox, oy)` onto `reference`. A rate and not a count: a shift shrinks the overlap,
/// and a count would favour it.
fn mismatch(w: usize, h: usize, (tr, er): (&[bool], &[bool]), (ti, ei): (&[bool], &[bool]), (ox, oy): (i32, i32)) -> f64 {
    let (mut err, mut seen) = (0u64, 0u64);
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
            seen += 1;
            let (a, b) = ((y as usize) * w + x as usize, (sy as usize) * w + sx as usize);
            if (tr[a] != ti[b]) && er[a] && ei[b] {
                err += 1;
            }
        }
    }
    err as f64 / seen.max(1) as f64
}

/// A shift may normally add at most this fraction (1 in 4) of the mismatches it removes to the tiles that agreed without it.
const MAX_ADDED_SHARE_INV: u64 = 4;

/// Tiles per side of the grid a found shift is judged on.
const GATE_TILES: usize = 8;

/// The share of a tile's unshifted mismatch a shift must remove for the tile to count as explained by it:
/// the majority. A real shift removes nearly all of it (a frame shifted 1 to 2 px: the rate falls to 0 from
/// 0.04 to 0.08).
const MIN_EXPLAINED: f64 = 0.5;

/// The mismatch rate and its compared pixels of each tile of the grid, as [`mismatch`] counts them, for `img`
/// shifted by `(ox, oy)` onto `reference`.
fn tile_mismatch(w: usize, h: usize, (tr, er): (&[bool], &[bool]), (ti, ei): (&[bool], &[bool]), (ox, oy): (i32, i32)) -> Vec<(u64, u64)> {
    let (tw, th) = (w.div_ceil(GATE_TILES), h.div_ceil(GATE_TILES));
    let mut tiles = vec![(0u64, 0u64); GATE_TILES * GATE_TILES];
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
            let tile = &mut tiles[(y as usize / th).min(GATE_TILES - 1) * GATE_TILES + (x as usize / tw).min(GATE_TILES - 1)];
            tile.1 += 1;
            let (a, b) = ((y as usize) * w + x as usize, (sy as usize) * w + sx as usize);
            if (tr[a] != ti[b]) && er[a] && ei[b] {
                tile.0 += 1;
            }
        }
    }
    tiles
}

/// Whether most of the frame, tile by tile, is explained by the shift `found`: of the tiles that disagree
/// without a shift, more than half must lose at least [`MIN_EXPLAINED`] of their mismatch. A real shift
/// disagrees everywhere there is texture and removes it everywhere; a ghost disagrees in the few tiles it
/// covers and no shift removes that, and a spurious shift that scores a little better on the ghost's edge
/// removes nothing from the rest of the frame, where the frames agree already (#15236), and a shift that
/// disagrees with the tiles that agreed before it is suspect too. But when the shift explains background
/// texture across most of the rows or columns independently of the newly disagreeing tiles, we can tolerate
/// more mismatch from local motion (#22744).
fn explained_by(w: usize, h: usize, r: (&[bool], &[bool]), i: (&[bool], &[bool]), found: (i32, i32)) -> bool {
    let (none, shifted) = (tile_mismatch(w, h, r, i, (0, 0)), tile_mismatch(w, h, r, i, found));
    // A tile disagrees when 2 % of its compared pixels do.
    let (mut disagree, mut explained) = (0usize, 0usize);
    // Mismatches the shift removes from the tiles that disagree, and adds to the tiles that agreed without it.
    let (mut removed, mut added) = (0u64, 0u64);
    // Bits for the tile rows and columns containing improvements or newly disagreeing tiles.
    let (mut explained_rows, mut explained_cols) = (0u64, 0u64);
    let (mut harmed_rows, mut harmed_cols) = (0u64, 0u64);
    for (tile, ((err0, seen0), (err, seen))) in none.into_iter().zip(shifted).enumerate() {
        if seen0 == 0 || seen == 0 {
            continue;
        }
        let (row, col) = (1 << (tile / GATE_TILES), 1 << (tile % GATE_TILES));
        if err0 * 50 < seen0 {
            added += err.saturating_sub(err0);
            if err * 50 >= seen {
                harmed_rows |= row;
                harmed_cols |= col;
            }
            continue;
        }
        disagree += 1;
        removed += err0.saturating_sub(err);
        if (err as f64 / seen as f64) <= (1.0 - MIN_EXPLAINED) * (err0 as f64 / seen0 as f64) {
            explained += 1;
            explained_rows |= row;
            explained_cols |= col;
        }
    }
    // A moving object can explain every tile that disagrees while the shift misaligns the static rest of the
    // frame: what it adds there must stay small beside what it removes. Relax the budget to 1 in 2 only
    // if a majority of tile rows or columns independently confirm the shift with no newly disagreeing tile.
    // A compact ghost cannot supply that evidence, but sparse background texture running across the frame can.
    let widespread_support =
        (explained_rows & !harmed_rows).count_ones() as usize > GATE_TILES / 2 || (explained_cols & !harmed_cols).count_ones() as usize > GATE_TILES / 2;
    let within_budget = added * MAX_ADDED_SHARE_INV <= removed || (widespread_support && added * 2 <= removed);
    explained >= 2 && explained * 2 > disagree && within_budget
}

/// Translation `(dx, dy)` that aligns grey image `img` to `reference` (Ward's MTB), searching
/// up to `2^levels` px. A shift that most of the frame doesn't confirm ([`explained_by`]) is not
/// taken: where something moved between the frames (a ghost), the mismatch left by the moved part
/// can score a spurious shift slightly better, and it would misalign the whole frame (#15236).
pub fn mtb_offset(w: usize, h: usize, reference: &[f32], img: &[f32], levels: usize) -> (i32, i32) {
    let found = mtb_search(w, h, reference, img, levels);
    if found == (0, 0) || w < 16 || h < 16 {
        return found;
    }
    let (r, i) = (bitmaps(reference), bitmaps(img));
    let (r, i) = ((r.0.as_slice(), r.1.as_slice()), (i.0.as_slice(), i.1.as_slice()));
    if explained_by(w, h, r, i, found) { found } else { (0, 0) }
}

fn mtb_search(w: usize, h: usize, reference: &[f32], img: &[f32], levels: usize) -> (i32, i32) {
    if levels == 0 || w < 16 || h < 16 {
        return (0, 0);
    }
    let (cur_x, cur_y) = {
        let (sw, sh, sr) = shrink(w, h, reference);
        let (_, _, si) = shrink(w, h, img);
        let (x, y) = mtb_search(sw, sh, &sr, &si, levels - 1);
        (x * 2, y * 2)
    };
    let (tr, er) = bitmaps(reference);
    let (ti, ei) = bitmaps(img);
    let mut best = (f64::MAX, 0, 0);
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (ox, oy) = (cur_x + dx, cur_y + dy);
            let rate = mismatch(w, h, (&tr, &er), (&ti, &ei), (ox, oy));
            // A tie keeps the candidate nearest the offset found so far: content that doesn't vary
            // along an axis scores the same at every shift there, and would otherwise drift a pixel
            // per level, also when the other axis moves.
            let nearest = |x: i32, y: i32| x.abs() + y.abs();
            if rate < best.0 || (rate == best.0 && nearest(dx, dy) < nearest(best.1 - cur_x, best.2 - cur_y)) {
                best = (rate, ox, oy);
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
    let mut by_bin: Vec<Vec<usize>> = vec![Vec::new(); 32];
    let step = ((w * h / (count * 40).max(1)) as f64).sqrt().max(1.0) as usize;
    for y in (2..h.saturating_sub(2)).step_by(step) {
        for x in (2..w.saturating_sub(2)).step_by(step) {
            let i = y * w + x;
            let l = luma(middle[i]);
            let flat = [i - 2, i + 2, i - 2 * w, i + 2 * w].iter().all(|&j| (luma(middle[j]) - l).abs() < 0.04);
            if flat {
                by_bin[((l * 31.99) as usize).min(31)].push(i);
            }
        }
    }
    // Round-robin over the bins so every intensity is represented.
    let mut out = Vec::new();
    let mut k = 0;
    while out.len() < count && by_bin.iter().any(|b| k < b.len()) {
        for b in &by_bin {
            if let Some(&i) = b.get(k * 7 % b.len().max(1)).filter(|_| k < b.len()) {
                out.push(i);
                if out.len() >= count {
                    break;
                }
            }
        }
        k += 1;
    }
    out.sort_unstable();
    out.dedup();
    out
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

/// Merges aligned exposures (`w × h` each) into a radiance map with a uniform gain.
/// Keep this path for camera metadata and estimated exposures.
pub fn merge(w: usize, h: usize, imgs: &[&[[f32; 4]]], opts: &MergeOptions) -> Merged {
    merge_impl(w, h, imgs, opts, false)
}

/// Merge a manually specified EV bracket. On short brackets with a dark base, anchor
/// the midtones and recover contrast in the shadows and highlights (#14021).
pub fn merge_manual(w: usize, h: usize, imgs: &[&[[f32; 4]]], opts: &MergeOptions) -> Merged {
    merge_impl(w, h, imgs, opts, true)
}

fn merge_impl(w: usize, h: usize, imgs: &[&[[f32; 4]]], opts: &MergeOptions, manual: bool) -> Merged {
    let p = imgs.len();
    let log_dt: Vec<f64> = opts.exposures.iter().map(|e| e.max(1e-12).ln()).collect();
    let well = |im: &[[f32; 4]]| {
        let count = im.iter().step_by(3).filter(|q| q[3] > 0.0 && (0.1..0.9).contains(&luma(**q))).count();
        // Even a completely clipped frame is preferable to a transparent one.
        (count > 0 || im.iter().any(|q| q[3] > 0.0)).then_some(count)
    };
    let base = opts.ghost_base.filter(|b| *b < p).unwrap_or_else(|| (0..p).max_by_key(|&j| well(imgs[j])).unwrap_or(0));
    let mut order: Vec<usize> = (0..p).collect();
    order.sort_by(|&a, &b| opts.exposures[a].total_cmp(&opts.exposures[b]));
    let mid = order[p / 2];
    let response = opts.response.clone().unwrap_or_else(|| {
        let samples = sample_pixels(w, h, imgs[mid], 160);
        std::array::from_fn(|c| {
            let z: Vec<Vec<u8>> = imgs.iter().map(|im| samples.iter().map(|&i| (im[i][c].clamp(0.0, 1.0) * 255.0).round() as u8).collect()).collect();
            response_curve(&z, &log_dt, 40.0)
        })
    });
    let mut px = vec![[0.0f32; 4]; w * h];
    let mut ghost = vec![0.0f32; w * h];
    let resp = &response;
    par_rows(&mut px, w, 1, |y, row| {
        for (x, out) in row.iter_mut().enumerate() {
            let i = y * w + x;
            let alpha = imgs.iter().fold(0.0f32, |a, im| a.max(im[i][3]));
            if alpha == 0.0 {
                continue;
            }
            let visible = (0..p).filter(|&j| imgs[j][i][3] > 0.0);
            for c in 0..3 {
                let (mut num, mut den) = (0.0f64, 0.0f64);
                for j in visible.clone() {
                    let v = imgs[j][i][c];
                    let wt = hat(v.clamp(0.0, 1.0) as f64 * 255.0);
                    num += wt * (g_at(&resp[c], v) - log_dt[j]);
                    den += wt;
                }
                let le = if den > 1e-6 {
                    num / den
                } else {
                    // Saturated everywhere: darkest exposure if bright, brightest if dark.
                    let (sum, count) = visible.clone().fold((0.0, 0usize), |(s, n), j| (s + imgs[j][i][c], n + 1));
                    let bright = sum / count as f32 > 0.5;
                    let j =
                        visible.clone().min_by(|&a, &b| if bright { log_dt[a].total_cmp(&log_dt[b]) } else { log_dt[b].total_cmp(&log_dt[a]) }).unwrap_or(0);
                    g_at(&resp[c], imgs[j][i][c]) - log_dt[j]
                };
                out[c] = le.exp() as f32;
            }
            out[3] = alpha;
        }
    });
    let mut ghost_fraction = 0.0;
    if opts.remove_ghosts && p > 1 {
        // Weighted variance of per-exposure log radiance (luminance).
        let score: Vec<f32> = crate::photo_util::par_map(w * h, |i| {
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
        });
        // A frame whose radiance can't agree with the base's is a ghost too, also where the frames
        // are clipped or black and so carry no weight above (#14020): each value bounds the log
        // radiance (an interval; one-sided where it is clipped), and a pixel is a ghost when some
        // frame's interval misses the base's by more than a factor of two in any channel.
        let clash: Vec<bool> = crate::photo_util::par_map(w * h, |i| {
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
        });
        for i in 0..w * h {
            ghost[i] = if score[i] > 0.35 || clash[i] { 1.0 } else { 0.0 };
        }
        // Grow and feather the mask.
        let r = (w.max(h) as f32 / 200.0).max(2.0);
        crate::fxutil::gauss_blur_n(&mut ghost, w, h, 1, r);
        for g in ghost.iter_mut() {
            *g = (*g * 3.0).min(1.0);
        }
        ghost_fraction = ghost.iter().filter(|g| **g > 0.5).count() as f64 / (w * h).max(1) as f64;
        let ld = log_dt[base];
        for i in 0..w * h {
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
    // One gain for all channels, so the base exposure's well-exposed values map to their linear
    // values on average. A gain per channel would re-balance the colour wherever the camera's
    // response is not the sRGB curve: each channel's median then sits at a different code value
    // (a blue sky has dark red, mid green and bright blue values) and greys pick up a cast (#18562).
    let mut r: Vec<f64> = (0..w * h)
        .step_by(37)
        .flat_map(|i| (0..3).map(move |c| (i, c)))
        .filter_map(|(i, c)| {
            let v = imgs[base][i][c];
            (imgs[base][i][3] > 0.0 && (0.15..0.85).contains(&v) && px[i][c] > 0.0).then(|| srgb_to_linear(v) as f64 / (px[i][c] as f64 * opts.exposures[base]))
        })
        .collect();
    r.sort_by(f64::total_cmp);
    let k = if r.is_empty() { 1.0 } else { r[r.len() / 2] } * opts.exposures[base];
    // A short bracket can choose its darkest shot as base, putting white at 0.25 for
    // EV -2. Raising k would lift the correctly exposed middle grey too (#14021). Fit
    // the reference contrast in the middle shot's linear space instead. At two stops
    // below middle, the measured gains are ~0.28 in deep shadow and 1.34 / 0.25 at
    // white. Fade the correction out as the base approaches the middle exposure.
    // Keep supplied response curves and wider, unmeasured brackets on the linear path.
    let middle = (log_dt[order[(p - 1) / 2]] + log_dt[mid]) * 0.5;
    let gap = middle - log_dt[base];
    // Fractional EVs exactly four stops apart can divide to just over 16 (-2.2 and 1.8).
    let short = opts.exposures[order[p - 1]] <= 16.0 * (1.0 + 1e-9) * opts.exposures[order[0]];
    let contrast = if manual && opts.response.is_none() && short { (gap / (2.0 * std::f64::consts::LN_2)).clamp(0.0, 1.0) } else { 0.0 };
    let to_middle = k * gap.exp();
    let grey = srgb_to_linear(128.0 / 255.0);
    par_rows(&mut px, w, 1, |_, row| {
        for q in row {
            let mut gain = k;
            if contrast > 0.0 {
                // One gain from the strongest channel preserves RGB ratios even for a
                // saturated primary. Ease into shadow below grey and lift the last stop
                // before white, keeping a constant gain for unclipped radiance above it.
                let peak = (f64::from(q[0].max(q[1]).max(q[2])) * to_middle) as f32;
                let shadow = 1.0 - crate::fxutil::smoothstep(0.0, grey, peak);
                let highlight = crate::fxutil::smoothstep(0.5, 1.0, peak);
                gain *= 1.0 + contrast * (4.36 * f64::from(highlight) - 0.72 * f64::from(shadow));
            }
            for channel in &mut q[..3] {
                *channel = (f64::from(*channel) * gain) as f32;
            }
        }
    });
    let mut l: Vec<f32> = px.iter().step_by(13).filter(|q| q[3] > 0.0).map(|q| luma(*q).max(1e-9)).collect();
    l.sort_by(f32::total_cmp);
    let stops = if l.is_empty() { 0.0 } else { (l[(l.len() as f64 * 0.999) as usize % l.len()] as f64 / l[l.len() / 100] as f64).log2() };
    Merged { px, response, ghost_base: base, ghost_fraction, stops }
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
    fn exposure_estimation_ignores_transparent_padding_and_hidden_rgb() {
        let dark = [[0.25, 0.25, 0.25, 1.0]; 21];
        let mut light = [[0.5, 0.5, 0.5, 1.0]; 21];
        // Keep the existing stride of seven on opaque inputs.
        for row in light.as_chunks_mut::<7>().0 {
            row[1..].fill([0.3, 0.3, 0.3, 1.0]);
        }
        let expected = [1.0, f64::from(srgb_to_linear(0.5)) / f64::from(srgb_to_linear(0.25))];
        assert_eq!(estimate_exposures(&[&dark, &light]), expected);

        // Transparent black would reverse the brightness order. Hidden grey would
        // supply two of the three sampled ratios and pull the median down to 1.
        for hidden in [[0.0; 4], [0.25, 0.25, 0.25, 0.0]] {
            light[7..].fill(hidden);
            assert_eq!(estimate_exposures(&[&dark, &light]), expected);
        }
    }

    #[test]
    fn exposure_estimation_samples_the_overlap_and_skips_empty_frames() {
        let dark = [0.25, 0.25, 0.25, 1.0];
        let light = [0.5, 0.5, 0.5, 0.5];
        let clear = [0.0; 4];
        let expected = estimate_exposures(&[&[dark], &[light]]);
        assert!(expected[1] > 4.0);
        // The only shared pixel is off the original sampling grid.
        assert_eq!(estimate_exposures(&[&[clear, dark], &[light, light]]), expected);
        assert_eq!(estimate_exposures(&[&[dark], &[clear], &[light]]), [1.0, 1.0, expected[1]]);
        // Nonempty frames without overlap keep the one-stop fallback.
        assert_eq!(estimate_exposures(&[&[dark, clear], &[clear, light]]), [1.0, 2.0]);
    }

    #[test]
    fn exposure_estimation_trusts_the_overlap_when_visible_means_reverse() {
        let grey = |v| [v, v, v, 1.0];
        let clear = [0.0; 4];
        let dark = [grey(0.25), grey(0.75), clear, clear, clear];
        let light = [grey(0.5), clear, grey(0.25), grey(0.25), grey(0.25)];
        // The light frame's mean is lower, but the one shared pixel is brighter.
        let ex = estimate_exposures(&[&dark, &[clear; 5], &light]);
        let expected = f64::from(srgb_to_linear(0.5)) / f64::from(srgb_to_linear(0.25));
        assert_eq!(&ex[..2], &[1.0, 1.0]);
        assert!((ex[2] - expected).abs() < 1e-12, "{ex:?}");

        // On identical support the original monotone estimate still applies.
        assert_eq!(estimate_exposures(&[&dark[..2], &[grey(0.5), grey(0.25)]]), [1.0, 1.0]);
    }

    #[test]
    fn merge_ignores_hidden_samples_in_radiance_and_saturated_fallback() {
        let visible = [[0.5, 0.5, 0.5, 1.0], [0.5, 0.5, 0.5, 0.4], [1.0, 0.0, 1.0, 1.0], [0.0; 4]];
        let hidden = [[0.25, 0.25, 0.25, 0.0], [0.75, 0.75, 0.75, 0.0], [0.0, 1.0, 0.0, 0.0], [0.5, 0.5, 0.5, 0.0]];
        let run = |imgs: &[&[[f32; 4]]]| {
            // Fix the camera curve so only the merge itself is under test.
            let response = std::array::from_fn(|_| (0..256).map(|z| f64::from(z) / 255.0).collect());
            let opts = MergeOptions { exposures: vec![1.0; imgs.len()], remove_ghosts: false, ghost_base: None, response: Some(response) };
            merge(4, 1, imgs, &opts)
        };
        let expected = run(&[&visible]);
        assert_eq!(run(&[&visible, &hidden]).px, expected.px);
        // Equal exposures tie in the saturated fallback. The first, hidden
        // sample must not win that tie, even at the fully clipped pixel.
        assert_eq!(run(&[&hidden, &visible]).px, expected.px);
        assert_eq!(expected.px[3], [0.0; 4]);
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
#[path = "hdr_mtb_tests.rs"]
mod hdr_mtb_tests;

#[cfg(test)]
#[path = "hdr_ghost_clipped_tests.rs"]
mod hdr_ghost_clipped_tests;

#[cfg(test)]
#[path = "hdr_colour_cast_tests.rs"]
mod hdr_colour_cast_tests;

#[cfg(test)]
#[path = "hdr_radiance_scale_tests.rs"]
mod hdr_radiance_scale_tests;
