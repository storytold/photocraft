//! Gradient-domain ("Poisson") blending, the core of the Healing Brush and Spot Healing.
//!
//! Method: P. Pérez, M. Gangnet, A. Blake, *Poisson Image Editing*, ACM SIGGRAPH 2003. Seamless
//! cloning finds `f` over a region Ω minimising `∬_Ω |∇f − v|²` with `f = f*` (the destination) on
//! the boundary ∂Ω, which gives the Poisson equation `Δf = div v`. With the guidance field taken as
//! the source gradient, `v = ∇g`, the solution splits as `f = g + h` where `h` is the *membrane*
//! (harmonic) interpolant of the boundary mismatch: `Δh = 0` in Ω, `h = f* − g` on ∂Ω (§3 of the
//! paper). So the healed pixels keep the source's texture (its gradients) while their colour and
//! lighting are pulled to match the destination around the stroke.
//!
//! The Laplace equation is solved on the 4-connected pixel grid by successive over-relaxation (SOR,
//! Gauss–Seidel with over-relaxation), accelerated *cascadically*: the problem is restricted to a
//! half-resolution grid recursively, solved there, bilinearly prolonged as the initial guess, and only
//! a few SOR sweeps are needed per level to remove the remaining high-frequency error. Harmonic
//! functions are smooth, so the coarse guess is already close; this keeps a 300 px dab at a few
//! milliseconds.
//!
//! Buffers are planar-per-call but interleaved at the API: `w × h × ch` normalised floats in any
//! colour model (channels are solved independently, in parallel on native targets).

use std::collections::{HashMap, HashSet};

/// Convergence threshold (max per-sweep update) for the SOR sweeps.
const TOL: f32 = 2e-5;
/// SOR sweeps (cap) and relaxation factor on every level above the coarsest: tuned so a 96×72 disc
/// is within ~1e-3 of a fully converged Gauss–Seidel solve (below one 8-bit step).
const FINE_ITERS: usize = 30;
const FINE_OMEGA: f32 = 1.7;

/// Solve `Δv = 0` on `unknown` pixels with Dirichlet values from the known pixels of `v`
/// (out-of-grid neighbours are ignored, i.e. a Neumann boundary). `v` holds the known values on
/// entry and the solution on exit. Cascadic multigrid + SOR.
pub fn solve_membrane(w: usize, h: usize, unknown: &[bool], v: &mut [f32]) {
    assert_eq!(unknown.len(), w * h);
    assert_eq!(v.len(), w * h);
    solve_rec(w, h, unknown, v, 0, &|| false);
}

fn solve_rec(w: usize, h: usize, unknown: &[bool], v: &mut [f32], depth: usize, stop: &(dyn Fn() -> bool + Sync)) {
    if stop() {
        return;
    }
    let n_unknown = unknown.iter().filter(|u| **u).count();
    if n_unknown == 0 {
        return;
    }
    let known: Vec<f32> = v.iter().zip(unknown).filter(|(_, u)| !**u).map(|(x, _)| *x).collect();
    if known.is_empty() {
        return; // nothing to interpolate from
    }
    if w >= 8 && h >= 8 && n_unknown > 64 && depth < 16 {
        // Restrict: a coarse pixel is known if any of its children is (value = mean of known children).
        let (cw, chh) = (w.div_ceil(2), h.div_ceil(2));
        let mut cu = vec![true; cw * chh];
        let mut cv = vec![0.0f32; cw * chh];
        for cy in 0..chh {
            for cx in 0..cw {
                let (mut s, mut n) = (0.0f32, 0u32);
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (x, y) = (cx * 2 + dx, cy * 2 + dy);
                    if x < w && y < h && !unknown[y * w + x] {
                        s += v[y * w + x];
                        n += 1;
                    }
                }
                if n > 0 {
                    cu[cy * cw + cx] = false;
                    cv[cy * cw + cx] = s / n as f32;
                }
            }
        }
        solve_rec(cw, chh, &cu, &mut cv, depth + 1, stop);
        // Prolong: bilinear sample of the coarse solution as the initial guess.
        for y in 0..h {
            let fy = ((y as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (chh - 1) as f32);
            let y0 = fy.floor() as usize;
            let y1 = (y0 + 1).min(chh - 1);
            let ty = fy - y0 as f32;
            for x in 0..w {
                if !unknown[y * w + x] {
                    continue;
                }
                let fx = ((x as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (cw - 1) as f32);
                let x0 = fx.floor() as usize;
                let x1 = (x0 + 1).min(cw - 1);
                let tx = fx - x0 as f32;
                let a = cv[y0 * cw + x0] + (cv[y0 * cw + x1] - cv[y0 * cw + x0]) * tx;
                let b = cv[y1 * cw + x0] + (cv[y1 * cw + x1] - cv[y1 * cw + x0]) * tx;
                v[y * w + x] = a + (b - a) * ty;
            }
        }
        sor(w, h, unknown, v, FINE_ITERS, FINE_OMEGA, stop);
    } else {
        let mean = known.iter().sum::<f32>() / known.len() as f32;
        for (x, u) in v.iter_mut().zip(unknown) {
            if *u {
                *x = mean;
            }
        }
        sor(w, h, unknown, v, 2000, 1.85, stop);
    }
}

/// Sweeps that run together in [`sor`].
const TOGETHER: usize = 3;

/// SOR sweeps over the unknown pixels until the largest update drops below [`TOL`].
///
/// Each pixel of a sweep needs the new value of the one before it, so a single sweep mostly waits for
/// its own last result. [`TOGETHER`] sweeps therefore run side by side, each one row behind the sweep
/// before it: every update reads the same values as when the sweeps run one after the other. `stop`
/// is asked before each group, the tolerance is checked on its last sweep, and `max_iter` is rounded
/// up to whole groups.
fn sor(w: usize, h: usize, unknown: &[bool], v: &mut [f32], max_iter: usize, omega: f32, stop: &(dyn Fn() -> bool + Sync)) {
    // When the first sweep is at row `front`, the last one is at `front + 1 - TOGETHER`.
    let rows_at = |front: usize| front.saturating_sub(TOGETHER - 1)..(front + 1).min(h);
    // The columns with an unknown pixel in one of those rows, as (`front`, first, past the last).
    let used: Vec<bool> = unknown.chunks_exact(w).map(|row| row.contains(&true)).collect();
    let mut runs: Vec<(usize, usize, usize)> = Vec::new();
    for front in (0..h + TOGETHER - 1).filter(|f| used[rows_at(*f)].contains(&true)) {
        for x in (0..w).filter(|x| rows_at(front).any(|y| unknown[y * w + x])) {
            match runs.last_mut() {
                Some((f, _, end)) if *f == front && *end == x => *end += 1,
                _ => runs.push((front, x, x + 1)),
            }
        }
    }
    for _ in 0..max_iter.div_ceil(TOGETHER) {
        if stop() {
            return;
        }
        let mut max_d = 0.0f32;
        for &(front, x0, x1) in &runs {
            let rows = rows_at(front);
            let inner = rows.start > 0 && rows.end < h && x0 > 0 && x1 < w;
            for x in x0..x1 {
                for y in rows.clone().rev() {
                    if unknown[y * w + x] {
                        let d = relax(w, h, v, (x, y), inner, omega);
                        if front - y == TOGETHER - 1 {
                            max_d = max_d.max(d);
                        }
                    }
                }
            }
        }
        if max_d < TOL {
            break;
        }
    }
}

/// One SOR update of pixel (`x`, `y`); returns its size. `inner`: all four neighbours exist.
#[inline(always)]
fn relax(w: usize, h: usize, v: &mut [f32], (x, y): (usize, usize), inner: bool, omega: f32) -> f32 {
    let i = y * w + x;
    let (s, n) = if inner {
        (v[i - 1] + v[i + 1] + v[i - w] + v[i + w], 4.0)
    } else {
        let (mut s, mut n) = (0.0, 0.0);
        if x > 0 {
            s += v[i - 1];
            n += 1.0;
        }
        if x + 1 < w {
            s += v[i + 1];
            n += 1.0;
        }
        if y > 0 {
            s += v[i - w];
            n += 1.0;
        }
        if y + 1 < h {
            s += v[i + w];
            n += 1.0;
        }
        // Never 0: `solve_rec` needs a known pixel beside the unknown ones.
        (s, n)
    };
    let d = omega * (s / n - v[i]);
    v[i] += d;
    d.abs()
}

/// Reference solver for tests: plain Gauss–Seidel from a zero start until the update is below `tol`.
pub fn solve_membrane_reference(w: usize, h: usize, unknown: &[bool], v: &mut [f32], tol: f32, max_iter: usize) {
    for (x, u) in v.iter_mut().zip(unknown) {
        if *u {
            *x = 0.0;
        }
    }
    for _ in 0..max_iter {
        let mut max_d = 0.0f32;
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if !unknown[i] {
                    continue;
                }
                let (mut s, mut n) = (0.0, 0.0);
                for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
                    if nx < w && ny < h {
                        s += v[ny * w + nx];
                        n += 1.0;
                    }
                }
                if n > 0.0 {
                    let nv = s / n;
                    max_d = max_d.max((nv - v[i]).abs());
                    v[i] = nv;
                }
            }
        }
        if max_d < tol {
            break;
        }
    }
}

/// Map `f` over the channels of an interleaved buffer as planar slices (parallel on native).
fn per_channel(w: usize, h: usize, ch: usize, f: impl Fn(usize) -> Vec<f32> + Sync + Send) -> Vec<f32> {
    #[cfg(not(target_arch = "wasm32"))]
    let planes: Vec<Vec<f32>> = if w * h >= 64 * 64 {
        use rayon::prelude::*;
        (0..ch).into_par_iter().map(&f).collect()
    } else {
        (0..ch).map(&f).collect()
    };
    #[cfg(target_arch = "wasm32")]
    let planes: Vec<Vec<f32>> = (0..ch).map(&f).collect();
    let mut out = vec![0.0f32; w * h * ch];
    for (c, p) in planes.iter().enumerate() {
        for (i, v) in p.iter().enumerate() {
            out[i * ch + c] = *v;
        }
    }
    out
}

/// Seamless cloning (Pérez et al. 2003, guidance field `v = ∇src`): returns `f` with `f = dst` outside
/// `mask` and, inside, `src` plus the membrane that removes the boundary mismatch. So the result keeps
/// the source's texture and takes the destination's colour and lighting.
///
/// `src`/`dst` are interleaved `w × h × ch`; `mask` has `w × h` entries (`true` = healed). Pixels on the
/// grid edge that are in the mask see a Neumann (free) boundary there, so callers should leave a one
/// pixel unmasked margin for a fully Dirichlet problem.
pub fn seamless_clone(w: usize, h: usize, ch: usize, src: &[f32], dst: &[f32], mask: &[bool]) -> Vec<f32> {
    assert_eq!(src.len(), w * h * ch);
    assert_eq!(dst.len(), w * h * ch);
    assert_eq!(mask.len(), w * h);
    per_channel(w, h, ch, |c| {
        let mut hv: Vec<f32> = (0..w * h).map(|i| if mask[i] { 0.0 } else { dst[i * ch + c] - src[i * ch + c] }).collect();
        solve_membrane(w, h, mask, &mut hv);
        (0..w * h).map(|i| if mask[i] { src[i * ch + c] + hv[i] } else { dst[i * ch + c] }).collect()
    })
}

/// A boundary pixel whose mismatch is at least this large (normalised units) and more than
/// [`TRIM_FACTOR`] times the median boundary mismatch, and whose source colour is none that the
/// boundary has, is not trusted by [`seamless_clone_trimmed`].
const TRIM_FLOOR: f32 = 0.1;
const TRIM_FACTOR: f32 = 3.0;

/// [`seamless_clone`] for a source that may be wrong along part of the boundary, such as a
/// translated patch whose window runs off the textured area into a different background. A few
/// boundary pixels whose mismatch far exceeds that of the rest, and whose source colour the boundary
/// does not have, would otherwise pull their colour across the whole region; there the source is
/// replaced by the destination, as far into the region as the disagreement reaches. Without such
/// pixels (also when the source colour is one the boundary has, as where a line or an edge of the
/// destination crosses the boundary) it equals [`seamless_clone`].
pub fn seamless_clone_trimmed(w: usize, h: usize, ch: usize, src: &[f32], dst: &[f32], mask: &[bool]) -> Vec<f32> {
    assert_eq!(src.len(), w * h * ch);
    assert_eq!(dst.len(), w * h * ch);
    assert_eq!(mask.len(), w * h);
    let touches_mask = |i: usize| {
        let (x, y) = (i % w, i / w);
        (x > 0 && mask[i - 1]) || (x + 1 < w && mask[i + 1]) || (y > 0 && mask[i - w]) || (y + 1 < h && mask[i + w])
    };
    let boundary: Vec<usize> = (0..w * h).filter(|&i| !mask[i] && touches_mask(i)).collect();
    let mismatch = |i: usize| (0..ch).map(|c| (dst[i * ch + c] - src[i * ch + c]).abs()).fold(0.0f32, f32::max);
    let mut sorted: Vec<f32> = boundary.iter().map(|&i| mismatch(i)).collect();
    sorted.sort_by(f32::total_cmp);
    let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
    let limit = (median * TRIM_FACTOR).max(TRIM_FLOOR);
    // The distinct surroundings colours, binned in a grid of cells `limit` wide over the first three
    // channels: a colour within `limit` of another lies in the same or a neighbouring cell, so a
    // lookup compares with the few colours nearby instead of the whole boundary.
    let close = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0f32, f32::max) <= limit;
    let binned = ch.min(3);
    let cell = |px: &[f32]| {
        let mut c = [0i32; 3];
        for (slot, v) in c.iter_mut().zip(px.iter().take(binned)) {
            *slot = (v / limit).floor() as i32;
        }
        c
    };
    let mut grid: HashMap<[i32; 3], Vec<usize>> = HashMap::new();
    let mut seen: HashSet<Vec<u32>> = HashSet::new();
    for &i in &boundary {
        let px = &dst[i * ch..(i + 1) * ch];
        if seen.insert(px.iter().map(|v| v.to_bits()).collect()) {
            grid.entry(cell(px)).or_default().push(i);
        }
    }
    let span = |n: usize| if n < binned { -1..=1 } else { 0..=0 };
    let off_palette = |px: &[f32]| {
        let c = cell(px);
        for a in span(0) {
            for b in span(1) {
                for d in span(2) {
                    let key = [c[0].saturating_add(a), c[1].saturating_add(b), c[2].saturating_add(d)];
                    if grid.get(&key).is_some_and(|near| near.iter().any(|&i| close(&dst[i * ch..(i + 1) * ch], px))) {
                        return false;
                    }
                }
            }
        }
        true
    };
    // A boundary pixel is not trusted only if its source colour is also none that the surroundings
    // have, such as another background: a dark line or an edge that crosses the dab's boundary shows a
    // colour the boundary itself carries, and there the plain solve fades it smoothly into the dab.
    let foreign_start: Vec<usize> = boundary.iter().copied().filter(|&i| mismatch(i) > limit && off_palette(&src[i * ch..(i + 1) * ch])).collect();
    // Trust nothing less than half of the boundary: then there is nothing to tell the outliers from.
    if foreign_start.is_empty() || foreign_start.len() * 2 > boundary.len() {
        return seamless_clone(w, h, ch, src, dst, mask);
    }
    // Where the source disagrees with the surroundings by that much, take the destination
    // instead: the whole connected stretch of disagreeing pixels reaching into the region from
    // those boundary pixels, and one pixel more, so none of the foreign colour is carried in.
    // Inside the region the destination is what is being removed, not the surroundings: a source
    // pixel with a colour the surroundings have is not foreign however far it is from the spot, and
    // a destination pixel with none is taken from the surroundings carried in instead.
    let mut foreign = vec![false; w * h];
    let mut queue = foreign_start;
    queue.iter().for_each(|&i| foreign[i] = true);
    while let Some(i) = queue.pop() {
        let (x, y) = (i % w, i / w);
        let near = [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)];
        for j in near.into_iter().flatten() {
            if !foreign[j] && mask[j] && mismatch(j) > limit && off_palette(&src[j * ch..(j + 1) * ch]) {
                foreign[j] = true;
                queue.push(j);
            }
        }
    }
    let mut taken = vec![false; w * h];
    for i in (0..w * h).filter(|&i| foreign[i]) {
        let (x, y) = (i % w, i / w);
        for j in y.saturating_sub(1)..=(y + 1).min(h - 1) {
            for k in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                taken[j * w + k] = true;
            }
        }
    }
    let damaged: Vec<bool> = (0..w * h).map(|p| taken[p] && mask[p] && off_palette(&dst[p * ch..(p + 1) * ch])).collect();
    let clean = damaged.iter().any(|&d| d).then(|| membrane_fill(w, h, ch, dst, mask));
    let mut patched = src.to_vec();
    for p in (0..w * h).filter(|&p| taken[p]) {
        let from = match &clean {
            Some(clean) if damaged[p] => clean,
            _ => dst,
        };
        patched[p * ch..(p + 1) * ch].copy_from_slice(&from[p * ch..(p + 1) * ch]);
    }
    seamless_clone(w, h, ch, &patched, dst, mask)
}

/// Membrane fill (no source texture): harmonic interpolation of the known pixels into `hole`.
pub fn membrane_fill(w: usize, h: usize, ch: usize, img: &[f32], hole: &[bool]) -> Vec<f32> {
    per_channel(w, h, ch, |c| {
        let mut v: Vec<f32> = (0..w * h).map(|i| if hole[i] { 0.0 } else { img[i * ch + c] }).collect();
        solve_membrane(w, h, hole, &mut v);
        v
    })
}

/// [`membrane_fill`] that stops at the next group of SOR sweeps once `ctl` is cancelled.
pub fn membrane_fill_with(
    w: usize,
    h: usize,
    ch: usize,
    img: &[f32],
    hole: &[bool],
    ctl: &photocraft_raster::Interrupt,
) -> Result<Vec<f32>, photocraft_raster::Cancelled> {
    ctl.check()?;
    let stop = || ctl.cancelled();
    let out = per_channel(w, h, ch, |c| {
        let mut v: Vec<f32> = (0..w * h).map(|i| if hole[i] { 0.0 } else { img[i * ch + c] }).collect();
        if hole.len() == w * h && v.len() == w * h {
            solve_rec(w, h, hole, &mut v, 0, &stop);
        }
        v
    });
    ctl.check()?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disc(w: usize, h: usize, cx: f32, cy: f32, r: f32) -> Vec<bool> {
        (0..w * h).map(|i| ((i % w) as f32 - cx).hypot((i / w) as f32 - cy) < r).collect()
    }

    #[test]
    fn membrane_reproduces_linear_boundary() {
        // A linear function is harmonic: the solve must reproduce it exactly inside the hole.
        let (w, h) = (80, 60);
        let unknown = disc(w, h, 40.0, 30.0, 20.0);
        let truth: Vec<f32> = (0..w * h).map(|i| 0.2 + 0.005 * (i % w) as f32 + 0.003 * (i / w) as f32).collect();
        let mut v: Vec<f32> = truth.iter().zip(&unknown).map(|(t, u)| if *u { 0.0 } else { *t }).collect();
        solve_membrane(w, h, &unknown, &mut v);
        let err = v.iter().zip(&truth).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(err < 2e-3, "{err}");
    }

    #[test]
    fn multigrid_matches_reference_solve() {
        let (w, h) = (96, 72);
        let unknown = disc(w, h, 45.0, 36.0, 28.0);
        // Arbitrary, non-harmonic boundary data.
        let init: Vec<f32> = (0..w * h).map(|i| ((i % w) as f32 * 0.21).sin() * 0.3 + ((i / w) as f32 * 0.13).cos() * 0.2 + 0.5).collect();
        let mut fast = init.clone();
        solve_membrane(w, h, &unknown, &mut fast);
        let mut reference = init.clone();
        solve_membrane_reference(w, h, &unknown, &mut reference, 1e-7, 100_000);
        let err = fast.iter().zip(&reference).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(err < 2e-3, "max error vs reference {err}");
        // Known pixels untouched.
        assert!(fast.iter().zip(&init).zip(&unknown).all(|((a, b), u)| *u || a == b));
    }

    #[test]
    fn sweeps_run_together_match_sweeps_in_turn() {
        // Holes with gaps, reaching the grid's edge or `m` pixels away from it.
        for (w, h, m) in [(37, 29, 0), (37, 29, 1), (2, 40, 0), (40, 2, 0)] {
            let hole = |x: usize, y: usize| x >= m && x + m < w && y >= m && y + m < h && x % 15 != 14 && !(x * 7 + y * 3).is_multiple_of(11);
            let unknown: Vec<bool> = (0..w * h).map(|i| hole(i % w, i / w)).collect();
            let mut in_turn: Vec<f32> = (0..w * h).map(|i| ((i * 37) % 101) as f32 / 100.0).collect();
            let mut together = in_turn.clone();
            sor(w, h, &unknown, &mut together, 6, FINE_OMEGA, &|| false);
            for _ in 0..6 {
                for (x, y) in (0..w * h).filter(|i| unknown[*i]).map(|i| (i % w, i / w)) {
                    let next = [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)];
                    let near: Vec<f32> = next.iter().filter(|(x, y)| *x < w && *y < h).map(|(x, y)| in_turn[y * w + x]).collect();
                    let v = &mut in_turn[y * w + x];
                    *v += FINE_OMEGA * (near.iter().sum::<f32>() / near.len() as f32 - *v);
                }
            }
            assert_eq!(together, in_turn, "{w}x{h}, {m} from the edge");
        }
    }

    #[test]
    fn seamless_clone_takes_destination_colour_and_source_texture() {
        let (w, h, ch) = (64, 64, 3);
        let mask = disc(w, h, 32.0, 32.0, 20.0);
        // Destination: flat reddish; source: bluish with a stripe texture.
        let dst: Vec<f32> = (0..w * h).flat_map(|_| [0.7, 0.3, 0.2]).collect();
        let tex = |x: usize| if (x / 4).is_multiple_of(2) { 0.05 } else { -0.05 };
        let src: Vec<f32> = (0..w * h)
            .flat_map(|i| {
                let t = tex(i % w);
                [0.1 + t, 0.2 + t, 0.8 + t]
            })
            .collect();
        let out = seamless_clone(w, h, ch, &src, &dst, &mask);
        // Mean colour inside the mask matches the destination.
        let inside: Vec<usize> = (0..w * h).filter(|&i| mask[i]).collect();
        for c in 0..ch {
            let m = inside.iter().map(|&i| out[i * ch + c]).sum::<f32>() / inside.len() as f32;
            assert!((m - dst[c]).abs() < 0.02, "channel {c} mean {m}");
        }
        // Source gradients carried: horizontal differences inside match the source's.
        let (mut e, mut n) = (0.0f32, 0);
        for &i in &inside {
            if mask[i + 1] {
                e += ((out[(i + 1) * ch] - out[i * ch]) - (src[(i + 1) * ch] - src[i * ch])).abs();
                n += 1;
            }
        }
        assert!(e / (n as f32) < 0.01, "gradient error {}", e / n as f32);
        // Outside untouched.
        assert_eq!(&out[..3], &dst[..3]);
    }

    #[test]
    fn trimmed_clone_ignores_a_foreign_strip_of_the_source() {
        let (w, h, ch) = (40, 24, 1);
        let mask: Vec<bool> = (0..w * h).map(|i| (6..34).contains(&(i % w)) && (4..20).contains(&(i / w))).collect();
        let dst: Vec<f32> = (0..w * h).map(|i| if (i % w / 4 + i / w / 4) % 2 == 0 { 0.25 } else { 0.75 }).collect();
        // The source is the same texture except for a strip of another colour along the left edge.
        let src: Vec<f32> = (0..w * h).map(|i| if i % w < 9 { 0.0 } else { dst[i] }).collect();
        let plain = seamless_clone(w, h, ch, &src, &dst, &mask);
        let trimmed = seamless_clone_trimmed(w, h, ch, &src, &dst, &mask);
        let error = |out: &[f32]| (0..w * h).filter(|&i| mask[i]).map(|i| (out[i] - dst[i]).abs()).fold(0.0f32, f32::max);
        assert!(error(&trimmed) < error(&plain), "trimmed {} plain {}", error(&trimmed), error(&plain));
        assert!(error(&trimmed) < 0.05, "{}", error(&trimmed));
        // With nothing foreign in the source the two solves agree.
        assert_eq!(seamless_clone_trimmed(w, h, ch, &dst, &dst, &mask), seamless_clone(w, h, ch, &dst, &dst, &mask));
    }

    #[test]
    fn trimmed_clone_does_not_bring_back_the_spot_a_foreign_strip_reaches() {
        let (w, h, ch) = (48, 24, 1);
        let inside = |x: usize, y: usize, x0: usize, x1: usize, y0: usize, y1: usize| (x0..x1).contains(&x) && (y0..y1).contains(&y);
        let mask: Vec<bool> = (0..w * h).map(|i| inside(i % w, i / w, 6, 42, 4, 20)).collect();
        let spot = |i: usize| inside(i % w, i / w, 22, 28, 10, 14);
        // The destination is flat apart from the spot being removed; the source is that flat colour with a faint
        // texture, except for a foreign strip that runs in from the left edge as far as the spot.
        let dst: Vec<f32> = (0..w * h).map(|i| if spot(i) { 0.0 } else { 0.6 }).collect();
        let src: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                if inside(x, y, 0, 22, 9, 15) { 0.2 } else { 0.6 + if (x / 4) % 2 == 0 { 0.02 } else { -0.02 } }
            })
            .collect();
        let out = seamless_clone_trimmed(w, h, ch, &src, &dst, &mask);
        let healed = (0..w * h).filter(|&i| spot(i)).map(|i| out[i]).sum::<f32>() / 24.0;
        assert!((healed - 0.6).abs() < (healed - 0.0).abs(), "the spot's colour came back: {healed}");
    }

    #[test]
    fn trimmed_clone_keeps_fine_boundary_stripes_when_perimeter_exceeds_palette_budget() {
        // The boundary is long (2 * 88 + 2 * 44 = 264 pixels) but holds two colours: odd columns >= 6
        // carry 0.75, the rest 0.25. Clean 0.75 stripe pixels inside the trimmed margin have that colour
        // on the boundary, so they must not be treated as damaged however long the boundary is.
        let (w, h, ch) = (100, 52, 1);
        let mask: Vec<bool> = (0..w * h).map(|i| (6..94).contains(&(i % w)) && (4..48).contains(&(i / w))).collect();
        let dst: Vec<f32> = (0..w * h).map(|i| if i % w >= 6 && i % w % 2 == 1 { 0.75 } else { 0.25 }).collect();
        let src: Vec<f32> = (0..w * h).map(|i| if i % w < 9 { 0.0 } else { dst[i] }).collect();
        let trimmed = seamless_clone_trimmed(w, h, ch, &src, &dst, &mask);
        let error = (0..w * h).filter(|&i| mask[i]).map(|i| (trimmed[i] - dst[i]).abs()).fold(0.0f32, f32::max);
        assert!(error < 0.05, "clean 0.75 stripe texture was replaced: max error {error}");
    }

    #[test]
    fn trimmed_clone_leaves_a_line_crossing_the_boundary_to_the_plain_solve() {
        // A dark line of the destination crosses the boundary on both sides. The source has no line but
        // only colours the boundary has, so nothing in it is foreign: the result is the plain solve's.
        let (w, h, ch) = (48, 24, 1);
        let mask: Vec<bool> = (0..w * h).map(|i| (6..42).contains(&(i % w)) && (4..20).contains(&(i / w))).collect();
        let dst: Vec<f32> = (0..w * h).map(|i| if (11..13).contains(&(i / w)) { 0.1 } else { 0.6 }).collect();
        let src: Vec<f32> = (0..w * h).map(|i| 0.6 + if (i % w / 4) % 2 == 0 { 0.02 } else { -0.02 }).collect();
        assert_eq!(seamless_clone_trimmed(w, h, ch, &src, &dst, &mask), seamless_clone(w, h, ch, &src, &dst, &mask));
    }

    #[test]
    fn trimmed_clone_finds_a_clean_colour_among_many_distinct_boundary_colours() {
        // The top and side boundary pixels (188 + 2 * 44 = 276) each have a colour of their own, all
        // within the trim limit of 0.25; the 0.75 of the stripes appears only on the bottom row. The
        // clean 0.75 stripe pixels in the trimmed margin must still be found on the boundary.
        let (w, h, ch) = (200, 52, 1);
        let mask: Vec<bool> = (0..w * h).map(|i| (6..194).contains(&(i % w)) && (4..48).contains(&(i / w))).collect();
        let stripe = |i: usize| if i % w >= 6 && i % w % 2 == 1 { 0.75 } else { 0.25 };
        let mut dst: Vec<f32> = (0..w * h).map(stripe).collect();
        let mut n = 0;
        for i in (0..w * h).filter(|&i| i / w < 48) {
            let (x, y) = (i % w, i / w);
            let on_boundary = (y == 3 && (6..194).contains(&x)) || ((x == 5 || x == 194) && (4..48).contains(&y));
            if on_boundary {
                dst[i] = 0.25 + 1e-4 * n as f32;
                n += 1;
            }
        }
        assert!(n > 256, "{n}");
        let src: Vec<f32> = (0..w * h).map(|i| if i % w < 9 { 0.0 } else { dst[i] }).collect();
        let trimmed = seamless_clone_trimmed(w, h, ch, &src, &dst, &mask);
        let error = (0..w * h).filter(|&i| mask[i]).map(|i| (trimmed[i] - dst[i]).abs()).fold(0.0f32, f32::max);
        assert!(error < 0.05, "clean 0.75 stripe texture was replaced: max error {error}");
    }
}
