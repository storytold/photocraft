//! GrabCut and rectangle Object Selection.
//!
//! Implemented from C. Rother, V. Kolmogorov and A. Blake, "GrabCut: Interactive Foreground
//! Extraction using Iterated Graph Cuts", SIGGRAPH 2004: a trimap (definite / probable
//! foreground and background), 5-component full-covariance GMMs per side, and iterated
//! "assign components → learn GMMs → min cut" steps with the contrast-sensitive smoothness term
//! `γ e^{−β‖z_m − z_n‖²} / dist(m, n)` (γ = 50, β from the mean squared neighbour difference).

use photocraft_geom::Rect;
use photocraft_raster::{Cancelled, Interrupt};

use super::gmm::{DEFAULT_REG, Gmm};
use super::{FREE, HARD_BG, HARD_FG, Region, RgbImage, Sampler, contrast_beta, data_costs, grid_cut_bk_cancellable, subsample};

/// Definite background.
pub const BG: u8 = 0;
/// Definite foreground.
pub const FG: u8 = 1;
/// Probable background.
pub const PR_BG: u8 = 2;
/// Probable foreground.
pub const PR_FG: u8 = 3;

/// GrabCut's smoothness weight.
pub const GAMMA: f32 = 50.0;
/// Components per GMM.
pub const K: usize = 5;
const MAX_SAMPLES: usize = 40_000;

fn is_fg(t: u8) -> bool {
    t == FG || t == PR_FG
}

/// Runs `iters` GrabCut iterations, updating the probable labels of `trimap` in place. Returns
/// the final (foreground, background) models, or `None` if either side has no pixels.
pub fn grabcut(img: &RgbImage, trimap: &mut [u8], iters: usize) -> Option<(Gmm, Gmm)> {
    grabcut_with(img, trimap, iters, &Interrupt::NONE).unwrap_or_default()
}

/// [`grabcut`] that stops with `Err(Cancelled)` once `ctl` is cancelled, asked each iteration
/// and inside its min cut. `trimap` is then partly updated.
pub fn grabcut_with(img: &RgbImage, trimap: &mut [u8], iters: usize, ctl: &Interrupt) -> Result<Option<(Gmm, Gmm)>, Cancelled> {
    let cancel = || ctl.cancelled();
    let beta = contrast_beta(img);
    let fixed: Vec<u8> = trimap
        .iter()
        .map(|t| match *t {
            FG => HARD_FG,
            BG => HARD_BG,
            _ => FREE,
        })
        .collect();
    let mut models: Option<(Gmm, Gmm)> = None;
    for _ in 0..iters.max(1) {
        ctl.check()?;
        let (mut fs, mut bs) = (Vec::new(), Vec::new());
        for (p, t) in img.px.iter().zip(trimap.iter()) {
            if is_fg(*t) { fs.push(*p) } else { bs.push(*p) }
        }
        let (fs, bs) = (subsample(&fs, MAX_SAMPLES), subsample(&bs, MAX_SAMPLES));
        let (fg, bg) = match &models {
            None => match (Gmm::fit(&fs, K, DEFAULT_REG), Gmm::fit(&bs, K, DEFAULT_REG)) {
                (Some(f), Some(b)) => (f, b),
                _ => return Ok(None),
            },
            Some((f, b)) => (f.refit(&fs).unwrap_or_else(|| f.clone()), b.refit(&bs).unwrap_or_else(|| b.clone())),
        };
        let (cf, cb) = data_costs(img, &fg, &bg);
        // `grid_cut`'s weight, with the cut stopping on cancel.
        let cut = grid_cut_bk_cancellable(img, &cf, &cb, &fixed, |d2| GAMMA * (-beta * d2).exp(), &cancel).ok_or(Cancelled)?;
        let mut changed = 0usize;
        for (t, fgnd) in trimap.iter_mut().zip(&cut) {
            if *t == PR_BG || *t == PR_FG {
                let nt = if *fgnd { PR_FG } else { PR_BG };
                changed += (nt != *t) as usize;
                *t = nt;
            }
        }
        models = Some((fg, bg));
        if changed * 2000 < trimap.len() {
            break;
        }
    }
    Ok(models)
}

/// Pass cap for [`object_select`]. Only the ring outside the rectangle seeds the background
/// model, so on a backdrop lit brighter towards the subject each pass gives up just the next
/// brightness band of it; a cap of 8 stopped half way and selected a straight-edged patch of
/// backdrop (#6975). Cuts that settle earlier stop at `grabcut_with`'s change check.
const OBJECT_SELECT_ITERS: usize = 30;

/// Object Selection (rectangle mode): GrabCut initialised from `rect` (outside = background,
/// inside = probable foreground). Runs on a working copy of about `work_px` pixels, then re-cuts
/// the boundary at full resolution. `canvas` bounds the analysis.
pub fn object_select(sampler: &dyn Sampler, canvas: Rect, rect: Rect, work_px: usize) -> Option<Region> {
    let rect = rect.intersect(&canvas);
    if rect.width() < 2 || rect.height() < 2 {
        return None;
    }
    let margin = ((rect.width().max(rect.height()) as f32 * 0.15).ceil() as i32).max(8);
    let window = rect.inflate(margin).intersect(&canvas);
    let step = super::scale_for(window, work_px);
    let img = sampler.rgb_scaled(window, step);
    let (lw, lh) = (img.w, img.h);
    let mut trimap = vec![BG; lw * lh];
    // Working pixel (x, y) covers doc pixels [x0 + x·step, …); its centre decides inside/outside.
    let inside = |x: usize, y: usize| {
        let (cx, cy) = (window.x0 + (x * step + step / 2) as i32, window.y0 + (y * step + step / 2) as i32);
        rect.contains(cx, cy)
    };
    let mut any_bg = false;
    for y in 0..lh {
        for x in 0..lw {
            if inside(x, y) {
                trimap[y * lw + x] = PR_FG;
            } else {
                any_bg = true;
            }
        }
    }
    if !any_bg {
        // The rectangle covers the whole canvas: use a thin outer ring as background.
        let ring = (lw.min(lh) / 50).max(1);
        for y in 0..lh {
            for x in 0..lw {
                if x < ring || y < ring || x + ring >= lw || y + ring >= lh {
                    trimap[y * lw + x] = BG;
                }
            }
        }
    }
    let (fg, bg) = grabcut(&img, &mut trimap, OBJECT_SELECT_ITERS)?;
    let low: Vec<bool> = trimap.iter().map(|t| is_fg(*t)).collect();
    let low = super::clean_mask(&low, lw, lh, 0.1, 0.0);
    // Every enclosed hole, however small, fills only when it looks like the object, so background seen through it stays open.
    let low = super::fill_holes_by_model(&low, &img, &fg, &bg, 0.0, 0.05);
    super::finish_region(sampler, window, step, &low, lw, lh, Some((&fg, &bg)))
}

/// Maximum vertex count admitted by [`object_select_lasso`].
pub const MAX_OBJECT_LASSO_POINTS: usize = 16_384;

/// Maximum working-row edge samples admitted by [`object_select_lasso`] so a tall, narrow canvas
/// with many full-height edges cannot stall synchronous segmentation.
pub const MAX_OBJECT_LASSO_EDGE_SAMPLES: u64 = 1_000_000;

/// One non-horizontal polygon edge kept in `f64` for active-edge scanline rasterisation.
struct ScanEdge {
    top: f64,
    bottom: f64,
    xi: f64,
    yi: f64,
    xj: f64,
    yj: f64,
}

/// Working window and downsampling step for a lasso polygon over `canvas`.
fn lasso_window(canvas: Rect, points: &[(f32, f32)], work_px: usize) -> Option<(Rect, usize)> {
    if points.len() < 3 || points.len() > MAX_OBJECT_LASSO_POINTS || points.iter().any(|&(x, y)| !x.is_finite() || !y.is_finite()) {
        return None;
    }
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
    for &(x, y) in points {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    let clamp = |v: f32| v.clamp(-1e7, 1e7) as i32;
    let bbox = Rect::new(clamp(min_x.floor()), clamp(min_y.floor()), clamp(max_x.ceil()), clamp(max_y.ceil())).intersect(&canvas);
    if bbox.width() < 2 || bbox.height() < 2 {
        return None;
    }
    let margin = ((bbox.width().max(bbox.height()) as f32 * 0.15).ceil() as i32).max(8);
    let window = bbox.inflate(margin).intersect(&canvas);
    let step = super::scale_for(window, work_px);
    Some((window, step))
}

/// Whether rasterising `points` at `work_px` over `canvas` would exceed [`MAX_OBJECT_LASSO_EDGE_SAMPLES`].
pub fn object_lasso_exceeds_work_limit(canvas: Rect, points: &[(f32, f32)], work_px: usize) -> bool {
    let Some((window, step)) = lasso_window(canvas, points, work_px) else {
        return false;
    };
    let step_f = step as f64;
    let y0_f = window.y0 as f64;
    let y_hi = window.y1 as f64 + step_f * 0.5;
    let mut edge_samples: u64 = 0;
    let mut j = points.len() - 1;
    for i in 0..points.len() {
        let yi = points[i].1 as f64;
        let yj = points[j].1 as f64;
        j = i;
        if yi == yj {
            continue;
        }
        let (top, bottom) = if yi < yj { (yi, yj) } else { (yj, yi) };
        if bottom <= y0_f || top > y_hi {
            continue;
        }
        let span = (bottom.min(y_hi) - top.max(y0_f)).max(0.0);
        edge_samples = edge_samples.saturating_add((span / step_f).ceil() as u64 + 1);
        if edge_samples > MAX_OBJECT_LASSO_EDGE_SAMPLES {
            return true;
        }
    }
    false
}

/// Object Selection (lasso mode): GrabCut initialised from the closed polygon `points` (outside =
/// definite background, inside = probable foreground). Runs on a working copy of about `work_px`
/// pixels, then re-cuts the boundary at full resolution. `canvas` bounds the analysis.
pub fn object_select_lasso(sampler: &dyn Sampler, canvas: Rect, points: &[(f32, f32)], work_px: usize) -> Option<Region> {
    let (window, step) = lasso_window(canvas, points, work_px)?;
    let img = sampler.rgb_scaled(window, step);
    let (lw, lh) = (img.w, img.h);
    if lw == 0 || lh == 0 {
        return None;
    }
    let half_step = step as f64 * 0.5;
    let step_f = step as f64;
    let x0_f = window.x0 as f64;
    let y0_f = window.y0 as f64;
    let y_hi = window.y1 as f64 + half_step;
    let mut edges: Vec<ScanEdge> = Vec::with_capacity(points.len());
    let mut edge_samples: u64 = 0;
    let mut j = points.len() - 1;
    for i in 0..points.len() {
        let (xi, yi) = (points[i].0 as f64, points[i].1 as f64);
        let (xj, yj) = (points[j].0 as f64, points[j].1 as f64);
        j = i;
        if yi == yj {
            continue;
        }
        let (top, bottom) = if yi < yj { (yi, yj) } else { (yj, yi) };
        if bottom <= y0_f || top > y_hi {
            continue;
        }
        let span = (bottom.min(y_hi) - top.max(y0_f)).max(0.0);
        edge_samples = edge_samples.saturating_add((span / step_f).ceil() as u64 + 1);
        if edge_samples > MAX_OBJECT_LASSO_EDGE_SAMPLES {
            return None;
        }
        edges.push(ScanEdge { top, bottom, xi, yi, xj, yj });
    }
    edges.sort_by(|a, b| a.top.total_cmp(&b.top));
    let mut trimap = vec![BG; lw * lh];
    let mut pending = edges.iter().peekable();
    let mut active: Vec<&ScanEdge> = Vec::new();
    let mut xs: Vec<f64> = Vec::new();
    let mut any_fg = false;
    for y in 0..lh {
        let cy = y0_f + (y * step) as f64 + half_step;
        while let Some(e) = pending.next_if(|e| e.top <= cy) {
            if e.bottom > cy {
                active.push(e);
            }
        }
        active.retain(|e| e.bottom > cy);
        if active.is_empty() {
            continue;
        }
        xs.clear();
        for e in &active {
            // `xi`, `yi`, `xj`, `yj` come from `f32` (24-bit significand), so `xi * yj` and
            // `xj * yi` are exact in `f64` (53-bit significand), avoiding cancellation on
            // large-coordinate diagonal edges.
            let dx = e.xj - e.xi;
            let dy = e.yj - e.yi;
            xs.push((e.xi * e.yj - e.xj * e.yi) / dy + cy * (dx / dy));
        }
        xs.sort_by(f64::total_cmp);
        for pair in xs.chunks_exact(2) {
            let x_start = ((pair[0] - x0_f - half_step) / step_f).ceil().clamp(0.0, lw as f64) as usize;
            let x_end = ((pair[1] - x0_f - half_step) / step_f).ceil().clamp(0.0, lw as f64) as usize;
            for x in x_start..x_end {
                trimap[y * lw + x] = PR_FG;
                any_fg = true;
            }
        }
    }
    if !any_fg {
        return None;
    }
    if !trimap.contains(&BG) {
        // The polygon covers the whole canvas: use a thin outer ring as background.
        let ring = (lw.min(lh) / 50).max(1);
        for y in 0..lh {
            for x in 0..lw {
                if x < ring || y < ring || x + ring >= lw || y + ring >= lh {
                    trimap[y * lw + x] = BG;
                }
            }
        }
    }
    let (fg, bg) = grabcut(&img, &mut trimap, OBJECT_SELECT_ITERS)?;
    let low: Vec<bool> = trimap.iter().map(|t| is_fg(*t)).collect();
    let low = super::clean_mask(&low, lw, lh, 0.1, 0.0);
    let low = super::fill_holes_by_model(&low, &img, &fg, &bg, 0.0, 0.05);
    super::finish_region(sampler, window, step, &low, lw, lh, Some((&fg, &bg)))
}

/// Working-resolution budget (pixels) for [`object_at`]: small enough to run while the pointer
/// hovers.
pub const OBJECT_AT_WORK_PX: usize = 60_000;

const OBJECT_ALPHA_THRESHOLD: f32 = 0.5;

/// [`object_at`]'s largest CIELAB step between neighbours its growth crosses, on the smoothed copy.
const EDGE_STEP: f32 = 10.0;

/// The same for the fine pass ([`object_at_tuned`]) on the unsmoothed copy: a flat-coloured edge of
/// 15 units of lightness (grey squares in a Grayscale document) still stops it where its working
/// pixel straddles the edge and splits the step in two.
const FINE_EDGE_STEP: f32 = 5.0;

/// Whether the pixel at `(x, y)` in the selected sampler can seed Object Finder.
/// Read at full resolution: a coarse pixel can hide a small transparent gap (#13070).
pub fn can_seed_object(sampler: &dyn Sampler, canvas: Rect, x: i32, y: i32) -> bool {
    canvas.contains(x, y) && sampler.rgba(Rect::from_xywh(x, y, 1, 1)).first().is_some_and(|pixel| pixel[3] >= OBJECT_ALPHA_THRESHOLD)
}

/// Object Selection's Object Finder (hover / click): the object under document point `(x, y)`.
///
/// A heuristic, not a semantic segmenter (that is #2788): on a working-resolution copy of the
/// canvas the area around the point is grown over pixels of similar colour (CIELAB, bounded both
/// by the distance to the seed's running mean and by the local edge step), so it stops at the
/// object's outline. A region covering most of the canvas boundary is treated as background.
/// Otherwise GrabCut refines it inside its padded bounding box (the grown area probable
/// foreground, the cursor definite foreground, outside the box definite background), the part
/// connected to the cursor is kept and the boundary is re-cut at full resolution, as the
/// rectangle mode does.
///
/// When the whole-canvas pass finds nothing in a large document (an object only a few working
/// pixels wide blurs into its surroundings), the search is repeated at finer steps in windows of
/// the same working size around the point, down to full resolution.
pub fn object_at(sampler: &dyn Sampler, canvas: Rect, x: f32, y: f32, work_px: usize) -> Option<Region> {
    object_at_tuned(sampler, canvas, x, y, work_px, false, None)
}

/// [`object_at`], or with `fine` its growth on the unsmoothed working copy with a smaller edge step,
/// so it also stops at edges of low contrast between flat areas ("Choose an object"'s retry, never
/// Object Selection's).
/// `sampled` may supply the first whole-canvas working copy. Finer windows still sample their own pixels.
fn object_at_tuned(
    sampler: &dyn Sampler,
    canvas: Rect,
    x: f32,
    y: f32,
    work_px: usize,
    fine: bool,
    sampled: Option<(Rect, usize, &[[f32; 4]])>,
) -> Option<Region> {
    if canvas.width() < 4 || canvas.height() < 4 || !x.is_finite() || !y.is_finite() {
        return None;
    }
    let (px, py) = (x.floor() as i32, y.floor() as i32);
    if !can_seed_object(sampler, canvas, px, py) {
        return None;
    }
    let work_px = work_px.max(1024);
    let mut step = super::scale_for(canvas, work_px);
    let first = match sampled {
        Some((rect, sampled_step, pixels)) if rect == canvas && sampled_step == step => object_in_scaled(sampler, canvas, canvas, (px, py), step, fine, pixels),
        _ => object_in(sampler, canvas, canvas, px, py, step, fine),
    };
    if first.is_some() {
        return first;
    }
    // Side (working pixels) of the square windows of the finer passes.
    let side = (work_px as f64).sqrt() as usize;
    while step > 1 {
        step = (step / 4).max(1);
        let half = (side.saturating_mul(step) / 2).min(i32::MAX as usize / 4) as i32;
        let window = Rect::new(px.saturating_sub(half), py.saturating_sub(half), px.saturating_add(half), py.saturating_add(half)).intersect(&canvas);
        if window.width() < 4 || window.height() < 4 {
            continue;
        }
        if let Some(r) = object_in(sampler, canvas, window, px, py, step, fine) {
            return Some(r);
        }
    }
    None
}

/// One [`object_at`] pass over `canvas` (the document or a window of it) at working step `step`;
/// `(px, py)` lies inside `canvas`; `fine` as in [`object_at_tuned`]. `document` is the whole
/// canvas `canvas` is a window of.
fn object_in(sampler: &dyn Sampler, document: Rect, canvas: Rect, px: i32, py: i32, step: usize, fine: bool) -> Option<Region> {
    let rgba = sampler.rgba_scaled(canvas, step);
    object_in_scaled(sampler, document, canvas, (px, py), step, fine, &rgba)
}

/// One pass over a working copy already sampled for the same canvas and step.
fn object_in_scaled(sampler: &dyn Sampler, document: Rect, canvas: Rect, seed: (i32, i32), step: usize, fine: bool, rgba: &[[f32; 4]]) -> Option<Region> {
    let (px, py) = seed;
    // Alpha is kept, so a transparent pixel is a boundary rather than the mid grey `from_rgba`
    // would composite it to: a mid-grey object on a transparent layer stays an object (#12852).
    let (w, h) = ((canvas.width() as usize).div_ceil(step), (canvas.height() as usize).div_ceil(step));
    if w < 2 || h < 2 || rgba.len() < w * h {
        return None;
    }
    let opaque: Vec<bool> = rgba.iter().take(w * h).map(|p| p[3] >= OBJECT_ALPHA_THRESHOLD).collect();
    let img = RgbImage::from_rgba(rgba, w, h);
    // Lightly smoothed, so noise and texture don't stop the growth; edges survive. The fine pass
    // keeps every edge at full height, so a small step stops at it.
    let lab: Vec<[f32; 3]> = if fine { img.px.clone() } else { box3(&box3(&img.px, w, h), w, h) }.iter().map(|c| super::slic::rgb_to_lab(*c)).collect();
    let sx = (((px - canvas.x0) as usize) / step).min(w - 1);
    let sy = (((py - canvas.y0) as usize) / step).min(h - 1);
    if !opaque[sy * w + sx] {
        return None;
    }
    let grown = grow_similar(&lab, w, h, sx, sy, &opaque, if fine { FINE_EDGE_STEP } else { EDGE_STEP });
    let count = grown.iter().filter(|g| **g).count();
    let boundary = grown.iter().enumerate().filter(|(i, on)| **on && (i % w == 0 || i % w + 1 == w || i / w == 0 || i / w + 1 == h)).count();
    // shortcut: cropped objects covering most of the frame need a semantic segmenter (#2788).
    if boundary * 2 >= 2 * w + 2 * h - 4 || count < 4 {
        return None;
    }
    // The fine pass is for flat-coloured areas: a gradient it crept along keeps today's nothing.
    if fine && !mostly_one_colour(&lab, &grown, lab[sy * w + sx]) {
        return None;
    }
    // Nor an area cut off by the edge of a window that is not an edge of the document: the fine
    // growth stopped there at noise or at the window, not at the object's outline.
    if fine {
        let on_edge = |f: &dyn Fn(usize) -> bool| grown.iter().enumerate().any(|(i, on)| *on && f(i));
        if (canvas.x0 > document.x0 && on_edge(&|i| i % w == 0))
            || (canvas.x1 < document.x1 && on_edge(&|i| i % w + 1 == w))
            || (canvas.y0 > document.y0 && on_edge(&|i| i / w == 0))
            || (canvas.y1 < document.y1 && on_edge(&|i| i / w + 1 == h))
        {
            return None;
        }
    }
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0usize, 0usize);
    for (i, g) in grown.iter().enumerate() {
        if *g {
            let (gx, gy) = (i % w, i / w);
            (x0, y0, x1, y1) = (x0.min(gx), y0.min(gy), x1.max(gx + 1), y1.max(gy + 1));
        }
    }
    let pad = ((x1 - x0).max(y1 - y0) / 6).max(2);
    let (bx0, by0, bx1, by1) = (x0.saturating_sub(pad), y0.saturating_sub(pad), (x1 + pad).min(w), (y1 + pad).min(h));
    let mut trimap = vec![BG; w * h];
    let mut any_bg = false;
    for yy in 0..h {
        for xx in 0..w {
            let i = yy * w + xx;
            let inside = xx >= bx0 && xx < bx1 && yy >= by0 && yy < by1;
            trimap[i] = if grown[i] {
                PR_FG
            } else if !opaque[i] {
                // Transparency is background, whatever it was composited to.
                any_bg = true;
                BG
            } else if inside {
                PR_BG
            } else {
                any_bg = true;
                BG
            };
        }
    }
    if !any_bg {
        // The box is the whole canvas: the frame is background.
        for yy in 0..h {
            for xx in 0..w {
                if (xx == 0 || yy == 0 || xx + 1 == w || yy + 1 == h) && !(xx == sx && yy == sy) {
                    trimap[yy * w + xx] = BG;
                }
            }
        }
    }
    trimap[sy * w + sx] = FG;
    let (fg, bg) = grabcut(&img, &mut trimap, 5)?;
    let low: Vec<bool> = trimap.iter().map(|t| is_fg(*t)).collect();
    let mut seeds = vec![false; w * h];
    seeds[sy * w + sx] = true;
    let low = super::keep_seeded(&low, &seeds, w, h);
    let low = super::clean_mask(&low, w, h, 0.1, 0.0);
    // As in the rectangle mode: enclosed holes fill only when they look like the object.
    let low = super::fill_holes_by_model(&low, &img, &fg, &bg, 0.0, 0.05);
    if !low.iter().any(|v| *v) {
        return None;
    }
    super::finish_region(sampler, canvas, step, &low, w, h, Some((&fg, &bg)))
}

/// Most enclosing objects [`choose_object_at`] adds around the one under the point.
const CHOOSE_NEST_DEPTH: usize = 3;

/// The share of an object a probed one must cover, holes filled, to enclose it.
const CHOOSE_ENCLOSES: f32 = 0.9;

/// Per channel, how close a probe's colour must be to one that found nothing to be skipped.
const PROBE_MATCH: f32 = 2.0 / 255.0;

/// CIELAB distance under which an enclosed hole looks like the backdrop around the object.
const CHOOSE_HOLE_BACKDROP_DE: f32 = 12.0;

/// The Adjustment Brush's "Choose an object" (hover and click): the object under document point
/// `(x, y)`, from the same non-AI finder as [`object_at`] with three rules of its own, which Object
/// Selection does not use:
///
/// * An object inside another is part of it: an object around the one found (probed just past its
///   edge, straight left, right, up and down from the point) that covers it once its holes are
///   filled is added, up to [`CHOOSE_NEST_DEPTH`] levels. An enclosed hole fills unless it shows
///   the colour around the object (backdrop seen through it, as before) or is transparent.
/// * Where the plain finder finds nothing and the point is on a texture, the area of the same
///   texture around it ([`texture_at`]).
/// * A flat canvas, every pixel opaque and of one colour, is one object covering all of it at 255.
/// * Where the plain finder found nothing on a flat area, its growth leaked across an edge of low
///   contrast (grey squares of a Grayscale document): a fine pass that keeps every edge, taken only
///   when the area it finds is one flat colour.
///
/// Elsewhere (a smooth backdrop, a gradient) nothing, as before.
pub fn choose_object_at(sampler: &dyn Sampler, canvas: Rect, x: f32, y: f32, work_px: usize) -> Option<Region> {
    if canvas.width() < 4 || canvas.height() < 4 || !x.is_finite() || !y.is_finite() {
        return None;
    }
    let (px, py) = (x.floor() as i32, y.floor() as i32);
    if !can_seed_object(sampler, canvas, px, py) {
        return None;
    }
    let work_px = work_px.max(1024);
    let nested = |found: Region| {
        let mut r = fill_holes_but_backdrop(sampler, canvas, found, work_px);
        for _ in 0..CHOOSE_NEST_DEPTH {
            let Some(outer) = enclosing(sampler, canvas, px, py, &r, work_px) else { break };
            r = fill_holes_but_backdrop(sampler, canvas, union(&outer, &r), work_px);
        }
        r
    };
    // The same working copy serves the initial pass and any whole-canvas fallbacks.
    // Move no pixels into a cache on the successful first path.
    let step = super::scale_for(canvas, work_px);
    let pixels = sampler.rgba_scaled(canvas, step);
    let sampled = Some((canvas, step, pixels.as_slice()));
    if let Some(found) = object_at_tuned(sampler, canvas, x, y, work_px, false, sampled) {
        drop(pixels);
        return Some(nested(found));
    }
    if is_flat(sampler, canvas, &pixels) {
        let n = canvas.width() as usize * canvas.height() as usize;
        return Some(Region { bbox: canvas, mask: vec![255; n] });
    }
    if let Some(r) = texture_at(sampler, canvas, px, py, work_px, sampled) {
        return Some(r);
    }
    // A flat area the smoothed growth leaked out of across a low-contrast edge (grey squares of
    // a Grayscale document): once more with every edge kept. Not on a texture, where the fine
    // growth would stop at the grain.
    let half = 2 * super::scale_for(canvas, work_px).max(3) as i32;
    let around = Rect::new(px - half, py - half, px + half + 1, py + half + 1).intersect(&canvas);
    let local: Vec<f32> = sampler.rgba(around).iter().filter(|p| p[3] >= OBJECT_ALPHA_THRESHOLD).map(lightness).collect();
    if local.len() < 4 || spread(&local) >= FLAT_POINT_SPREAD {
        return None;
    }
    object_at_tuned(sampler, canvas, x, y, work_px, true, sampled).map(nested)
}

/// Lightness spread under which the point of [`choose_object_at`]'s fine retry is on a flat area.
const FLAT_POINT_SPREAD: f32 = 2.0;

/// Every pixel of `canvas` opaque and within a small CIELAB distance of the mean colour: a flat
/// image. The working copy at `step` rejects most images cheaply and gives the mean; a flat one is
/// then read at full resolution in strips, so a speck or fine grain its blocks average away counts.
fn is_flat(sampler: &dyn Sampler, canvas: Rect, rgba: &[[f32; 4]]) -> bool {
    const FLAT_DE: f32 = 3.0;
    let to_lab = |p: &[f32; 4]| super::slic::rgb_to_lab([p[0], p[1], p[2]].map(|v| v.clamp(0.0, 1.0)));
    if rgba.is_empty() || rgba.iter().any(|p| p[3] < 0.999) {
        return false;
    }
    let lab: Vec<[f32; 3]> = rgba.iter().map(to_lab).collect();
    let n = lab.len() as f64;
    let mean = [0, 1, 2].map(|c| (lab.iter().map(|l| f64::from(l[c])).sum::<f64>() / n) as f32);
    if lab.iter().any(|l| lab_dist(*l, mean) > FLAT_DE) {
        return false;
    }
    const STRIP_ROWS: i32 = 64;
    let mut last: Option<[f32; 4]> = None;
    let mut y = canvas.y0;
    while y < canvas.y1 {
        let strip = sampler.rgba(Rect::new(canvas.x0, y, canvas.x1, (y + STRIP_ROWS).min(canvas.y1)));
        for p in &strip {
            // A flat image repeats one colour: only a new one is converted.
            if last == Some(*p) {
                continue;
            }
            if p[3] < 0.999 || lab_dist(to_lab(p), mean) > FLAT_DE {
                return false;
            }
            last = Some(*p);
        }
        y += STRIP_ROWS;
    }
    true
}

fn lab_dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The pixels of `r` at least half covered.
fn covered(r: &Region) -> usize {
    r.mask.iter().filter(|m| **m >= 128).count()
}

/// `a` and `b` as one region: the larger coverage of the two at each pixel.
fn union(a: &Region, b: &Region) -> Region {
    let bbox = a.bbox.union(&b.bbox);
    let w = bbox.width() as usize;
    let mut mask = vec![0u8; w * bbox.height() as usize];
    for r in [a, b] {
        let rw = r.bbox.width() as usize;
        for (yy, row) in r.mask.chunks_exact(rw.max(1)).enumerate() {
            let o = (r.bbox.y0 - bbox.y0) as usize * w + yy * w + (r.bbox.x0 - bbox.x0) as usize;
            for (m, v) in mask[o..o + rw].iter_mut().zip(row) {
                *m = (*m).max(*v);
            }
        }
    }
    Region { bbox, mask }
}

/// The enclosed holes of `r`: 4-connected areas under half coverage not touching its box's edge.
/// Gives the hole label of every pixel of the box (0: none) and the number of labels.
fn holes(r: &Region) -> (Vec<u32>, usize) {
    let (w, h) = (r.bbox.width() as usize, r.bbox.height() as usize);
    if w == 0 || h == 0 || r.mask.len() < w * h {
        return (vec![0; r.mask.len()], 0);
    }
    let inv: Vec<bool> = r.mask.iter().map(|m| *m < 128).collect();
    let (mut lab, sizes) = super::components4(&inv, w, h);
    let mut touches = vec![false; sizes.len()];
    touches[0] = true;
    for x in 0..w {
        touches[lab[x] as usize] = true;
        touches[lab[(h - 1) * w + x] as usize] = true;
    }
    for y in 0..h {
        touches[lab[y * w] as usize] = true;
        touches[lab[y * w + w - 1] as usize] = true;
    }
    for l in lab.iter_mut() {
        if touches[*l as usize] {
            *l = 0;
        }
    }
    (lab, sizes.len())
}

/// `r` with every enclosed hole filled at 255.
fn fill_all_holes(r: &Region) -> Region {
    let (lab, _) = holes(r);
    let mask = r.mask.iter().zip(&lab).map(|(m, l)| if *l != 0 { 255 } else { *m }).collect();
    Region { bbox: r.bbox, mask }
}

/// `r` with its enclosed holes filled at 255, except a hole whose mean colour is within
/// [`CHOOSE_HOLE_BACKDROP_DE`] of the colour around the object (backdrop seen through it) or that
/// is mostly transparent: those stay open. Colours are read from a working copy of the box and a margin around it.
fn fill_holes_but_backdrop(sampler: &dyn Sampler, canvas: Rect, r: Region, work_px: usize) -> Region {
    let (lab, n) = holes(&r);
    if n == 0 || lab.iter().all(|l| *l == 0) {
        return r;
    }
    let b = r.bbox;
    let w = b.width() as usize;
    let margin = ((b.width().max(b.height()) as f32 * 0.05).ceil() as i32).max(4);
    let window = b.inflate(margin).intersect(&canvas);
    let step = super::scale_for(window, work_px);
    let px = sampler.rgba_scaled(window, step);
    let (ww, wh) = ((window.width() as usize).div_ceil(step), (window.height() as usize).div_ceil(step));
    // Lab sums and counts per hole label, and its transparent samples; index 0 gathers the
    // outside of the object.
    let mut sums = vec![([0.0f64; 3], 0usize); n];
    let mut clear = vec![0usize; n];
    for oy in 0..wh {
        for ox in 0..ww {
            let Some(p) = px.get(oy * ww + ox) else { continue };
            let (cx, cy) = (window.x0 + (ox * step + step / 2) as i32, window.y0 + (oy * step + step / 2) as i32);
            let slot = if b.contains(cx, cy) {
                let i = (cy - b.y0) as usize * w + (cx - b.x0) as usize;
                match lab.get(i) {
                    Some(l) if *l != 0 => *l as usize,
                    _ if r.mask.get(i).is_some_and(|m| *m < 128) => 0,
                    _ => continue,
                }
            } else {
                0
            };
            if p[3] < OBJECT_ALPHA_THRESHOLD {
                clear[slot] += 1;
                continue;
            }
            let c = super::slic::rgb_to_lab([p[0], p[1], p[2]].map(|v| v.clamp(0.0, 1.0)));
            let s = &mut sums[slot];
            s.0 = [s.0[0] + f64::from(c[0]), s.0[1] + f64::from(c[1]), s.0[2] + f64::from(c[2])];
            s.1 += 1;
        }
    }
    let mean = |s: &([f64; 3], usize)| (s.1 > 0).then(|| s.0.map(|v| (v / s.1 as f64) as f32));
    let outside = mean(&sums[0]);
    let fill: Vec<bool> = sums
        .iter()
        .enumerate()
        // A hole mostly transparent shows nothing to choose (a click there finds nothing either).
        .map(|(l, s)| {
            l != 0 && clear[l] < s.1.max(1) && !matches!((mean(s), outside), (Some(hole), Some(out)) if lab_dist(hole, out) <= CHOOSE_HOLE_BACKDROP_DE)
        })
        .collect();
    let mask = r.mask.iter().zip(&lab).map(|(m, l)| if fill[*l as usize] { 255 } else { *m }).collect();
    Region { bbox: b, mask }
}

/// An object around `r` (found from `(px, py)`): probing straight left, right, up and down from
/// the point, just past the edge of `r`, the first object found there that covers
/// [`CHOOSE_ENCLOSES`] of `r` once its holes are filled. An object beside `r` (one it overlaps)
/// does not cover it and is passed over.
fn enclosing(sampler: &dyn Sampler, canvas: Rect, px: i32, py: i32, r: &Region, work_px: usize) -> Option<Region> {
    // Past the anti-aliased edge and the working copy's blocks.
    let gap = 2 * super::scale_for(canvas, work_px) as i32 + 2;
    let inner = covered(r);
    if inner == 0 {
        return None;
    }
    let mut seen: Vec<Region> = Vec::new();
    // Colours of probes that found nothing: the backdrop around an object on its own is probed
    // once, not in all four directions.
    let mut misses: Vec<[f32; 4]> = Vec::new();
    for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        let (mut x, mut y) = (px, py);
        while r.at(x, y) >= 0.5 && canvas.contains(x, y) {
            (x, y) = (x + dx, y + dy);
        }
        let (x, y) = (x + dx * gap, y + dy * gap);
        if !canvas.contains(x, y) || seen.iter().any(|s| s.at(x, y) >= 0.5) {
            continue;
        }
        let Some(colour) = sampler.rgba(Rect::from_xywh(x, y, 1, 1)).first().copied() else { continue };
        if misses.iter().any(|m| m.iter().zip(&colour).all(|(a, b)| (a - b).abs() <= PROBE_MATCH)) {
            continue;
        }
        let Some(g) = object_at(sampler, canvas, x as f32 + 0.5, y as f32 + 0.5, work_px) else {
            misses.push(colour);
            continue;
        };
        let filled = fill_all_holes(&g);
        let mut inside = 0usize;
        let rw = r.bbox.width() as usize;
        for (i, m) in r.mask.iter().enumerate() {
            if *m >= 128 && filled.at(r.bbox.x0 + (i % rw) as i32, r.bbox.y0 + (i / rw) as i32) >= 0.5 {
                inside += 1;
            }
        }
        if inside as f32 >= inner as f32 * CHOOSE_ENCLOSES && covered(&filled) > inner {
            return Some(g);
        }
        seen.push(g);
    }
    None
}

/// The textured area around `(px, py)` for [`choose_object_at`] where the plain finder found
/// nothing. On its own working copy of the canvas (blocks of at least 3 × 3 document pixels), each
/// block's texture is the spread of CIELAB lightness inside it at full resolution, and a pixel's
/// texture the median of its block's and its neighbours' (so a single edge, which crosses only a
/// few blocks, does not count as texture). From a textured point the area grows (4-connected) over
/// pixels whose texture stays near the grown area's and whose smoothed colour stays near its mean.
/// A smooth point, an area covering most of the canvas boundary or a sliver finds nothing.
fn texture_at(sampler: &dyn Sampler, canvas: Rect, px: i32, py: i32, work_px: usize, reusable: Option<(Rect, usize, &[[f32; 4]])>) -> Option<Region> {
    /// Lightness spread a textured point has at least.
    const TEXTURED: f32 = 3.0;
    /// Window radius, in working pixels, of the texture's median.
    const RADIUS: usize = 2;
    /// How far a grown pixel's texture may be from the area's: within this factor either way.
    const SPREAD_RATIO: f32 = 2.0;
    /// CIELAB distance of a grown pixel's smoothed colour from the area's mean.
    const MEAN_DIST: f32 = 20.0;
    let step = super::scale_for(canvas, work_px).max(3);
    let (w, h) = ((canvas.width() as usize).div_ceil(step), (canvas.height() as usize).div_ceil(step));
    if w < 2 * RADIUS + 2 || h < 2 * RADIUS + 2 {
        return None;
    }
    let sx = (((px - canvas.x0) as usize) / step).min(w - 1);
    let sy = (((py - canvas.y0) as usize) / step).min(h - 1);
    // A cheap look around the point first: a smooth one stops here, before the whole canvas is
    // read. The median of the blocks' spreads can be up to about 1.4 times the window's spread.
    let r = (RADIUS * step) as i32;
    let probe = Rect::new(px - r, py - r, px + r + step as i32, py + r + step as i32).intersect(&canvas);
    let local: Vec<f32> = sampler.rgba(probe).iter().filter(|p| p[3] >= OBJECT_ALPHA_THRESHOLD).map(lightness).collect();
    if local.len() < 4 || spread(&local) * 1.5 < TEXTURED {
        return None;
    }
    let owned;
    let rgba: &[[f32; 4]] = match reusable {
        Some((cached_canvas, cached_step, pixels)) if cached_canvas == canvas && cached_step == step => pixels,
        _ => {
            owned = sampler.rgba_scaled(canvas, step);
            &owned
        }
    };
    if rgba.len() < w * h {
        return None;
    }
    let opaque: Vec<bool> = rgba.iter().take(w * h).map(|p| p[3] >= OBJECT_ALPHA_THRESHOLD).collect();
    let texture = median_map(&block_spreads(sampler, canvas, step, w, h), w, h, RADIUS);
    let img = RgbImage::from_rgba(&rgba[..w * h], w, h);
    let lab: Vec<[f32; 3]> = box3(&box3(&img.px, w, h), w, h).iter().map(|c| super::slic::rgb_to_lab(*c)).collect();
    let seed = sy * w + sx;
    if !opaque[seed] || texture[seed] < TEXTURED {
        return None;
    }
    let mut grown = vec![false; w * h];
    grown[seed] = true;
    let (mut csum, mut tsum, mut n) = (lab[seed].map(f64::from), f64::from(texture[seed]), 1.0f64);
    let mut stack = vec![seed];
    while let Some(i) = stack.pop() {
        let (x, y) = (i % w, i / w);
        let mean = csum.map(|v| (v / n) as f32);
        let t = (tsum / n) as f32;
        let nbrs = [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)];
        for j in nbrs.into_iter().flatten() {
            if grown[j] || !opaque[j] {
                continue;
            }
            let tj = texture[j];
            if tj >= TEXTURED && tj >= t / SPREAD_RATIO && tj <= t * SPREAD_RATIO && lab_dist(lab[j], mean) <= MEAN_DIST {
                grown[j] = true;
                csum = [0, 1, 2].map(|c| csum[c] + f64::from(lab[j][c]));
                tsum += f64::from(tj);
                n += 1.0;
                stack.push(j);
            }
        }
    }
    // An opening cuts thin trails the growth may follow.
    let low = dilate(&erode(&grown, w, h), w, h);
    let mut seeds = vec![false; w * h];
    for yy in sy.saturating_sub(1)..(sy + 2).min(h) {
        for xx in sx.saturating_sub(1)..(sx + 2).min(w) {
            seeds[yy * w + xx] = true;
        }
    }
    let low = super::keep_seeded(&low, &seeds, w, h);
    if !low.iter().any(|v| *v) {
        return None;
    }
    let low = super::clean_mask(&low, w, h, 0.1, 0.0);
    let count = low.iter().filter(|v| **v).count();
    let boundary = low.iter().enumerate().filter(|(i, on)| **on && (i % w == 0 || i % w + 1 == w || i / w == 0 || i / w + 1 == h)).count();
    // As in `object_in`: an area covering most of the frame is the backdrop, not an object.
    if boundary * 2 >= 2 * w + 2 * h - 4 || count < 16 {
        return None;
    }
    super::finish_region(sampler, canvas, step, &low, w, h, None)
}

/// CIELAB lightness of a straight RGBA sample.
fn lightness(p: &[f32; 4]) -> f32 {
    super::slic::rgb_to_lab([p[0], p[1], p[2]].map(|v| v.clamp(0.0, 1.0)))[0]
}

/// Standard deviation of `v`.
fn spread(v: &[f32]) -> f32 {
    let n = v.len().max(1) as f64;
    let m = v.iter().map(|x| f64::from(*x)).sum::<f64>() / n;
    let var = v.iter().map(|x| (f64::from(*x) - m).powi(2)).sum::<f64>() / n;
    var.max(0.0).sqrt() as f32
}

/// For each block of `step` × `step` document pixels of `canvas` (`w` × `h` of them), the standard
/// deviation of full-resolution CIELAB lightness of its opaque samples. Read in strips of block rows, in
/// parallel on native targets.
fn block_spreads(sampler: &dyn Sampler, canvas: Rect, step: usize, w: usize, h: usize) -> Vec<f32> {
    let rows_per = (64usize.div_ceil(step)).max(1);
    let strips: Vec<usize> = (0..h.div_ceil(rows_per)).collect();
    let cw = canvas.width() as usize;
    let run = |si: &usize| -> Vec<f32> {
        let oy0 = si * rows_per;
        let oy1 = (oy0 + rows_per).min(h);
        let y0 = canvas.y0 + (oy0 * step) as i32;
        let y1 = (canvas.y0 + (oy1 * step) as i32).min(canvas.y1);
        let strip = sampler.rgba(Rect::new(canvas.x0, y0, canvas.x1, y1));
        let mut acc = vec![(0.0f64, 0.0f64, 0.0f64); w * (oy1 - oy0)];
        for (i, p) in strip.iter().enumerate() {
            let (x, y) = (i % cw, i / cw);
            // Transparent samples have no texture, whatever colour they store (as the growth).
            if p[3] < OBJECT_ALPHA_THRESHOLD {
                continue;
            }
            let Some(a) = acc.get_mut((y / step) * w + x / step) else { continue };
            let l = f64::from(lightness(p));
            *a = (a.0 + l, a.1 + l * l, a.2 + 1.0);
        }
        acc.into_iter().map(|(s, s2, n)| if n > 0.0 { (s2 / n - (s / n) * (s / n)).max(0.0).sqrt() as f32 } else { 0.0 }).collect()
    };
    #[cfg(not(target_arch = "wasm32"))]
    let parts: Vec<Vec<f32>> = {
        use rayon::prelude::*;
        strips.par_iter().map(run).collect()
    };
    #[cfg(target_arch = "wasm32")]
    let parts: Vec<Vec<f32>> = strips.iter().map(run).collect();
    parts.into_iter().flatten().collect()
}

/// The median of `v` (`w` × `h`) over the square window of `radius` around each pixel.
fn median_map(v: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; w * h];
    let mut window = Vec::with_capacity((2 * radius + 1).pow(2));
    for y in 0..h {
        for x in 0..w {
            window.clear();
            for yy in y.saturating_sub(radius)..(y + radius + 1).min(h) {
                for xx in x.saturating_sub(radius)..(x + radius + 1).min(w) {
                    window.push(v.get(yy * w + xx).copied().unwrap_or(0.0));
                }
            }
            window.sort_unstable_by(f32::total_cmp);
            out[y * w + x] = window.get(window.len() / 2).copied().unwrap_or(0.0);
        }
    }
    out
}

/// 3×3 erosion of a mask (outside counts as set, so the frame does not eat into it).
fn erode(m: &[bool], w: usize, h: usize) -> Vec<bool> {
    morph(m, w, h, true)
}

/// 3×3 dilation of a mask.
fn dilate(m: &[bool], w: usize, h: usize) -> Vec<bool> {
    morph(m, w, h, false)
}

fn morph(m: &[bool], w: usize, h: usize, erode: bool) -> Vec<bool> {
    let mut out = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut v = erode;
            for yy in y.saturating_sub(1)..(y + 2).min(h) {
                for xx in x.saturating_sub(1)..(x + 2).min(w) {
                    let s = m[yy * w + xx];
                    if erode { v &= s } else { v |= s }
                }
            }
            out[y * w + x] = v;
        }
    }
    out
}

/// Whether nearly every `grown` pixel's colour is within a few CIELAB units of `seed`'s.
fn mostly_one_colour(lab: &[[f32; 3]], grown: &[bool], seed: [f32; 3]) -> bool {
    const SAME_DE: f32 = 4.0;
    let (mut n, mut same) = (0usize, 0usize);
    for (c, g) in lab.iter().zip(grown) {
        if *g {
            n += 1;
            same += usize::from(lab_dist(*c, seed) <= SAME_DE);
        }
    }
    same * 10 >= n * 9
}

/// Region growing (4-connected) from `(sx, sy)` over pixels whose CIELAB colour is within a
/// distance of the seed area's running mean and whose step from the neighbour it was reached
/// from is at most `edge_step`, so it stops at edges. A pixel that is not `opaque` is never
/// entered, so transparency stops the growth too.
fn grow_similar(lab: &[[f32; 3]], w: usize, h: usize, sx: usize, sy: usize, opaque: &[bool], edge_step: f32) -> Vec<bool> {
    const MEAN_DIST: f32 = 32.0;
    let d = |a: [f32; 3], b: [f32; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    let mut out = vec![false; w * h];
    let Some(&seed) = lab.get(sy * w + sx) else { return out };
    if !opaque.get(sy * w + sx).copied().unwrap_or(false) {
        return out;
    }
    let (mut sum, mut n) = ([seed[0] as f64, seed[1] as f64, seed[2] as f64], 1.0f64);
    let mut stack = vec![(sx, sy)];
    out[sy * w + sx] = true;
    while let Some((x, y)) = stack.pop() {
        let c = lab[y * w + x];
        let mean = [(sum[0] / n) as f32, (sum[1] / n) as f32, (sum[2] / n) as f32];
        let nbrs = [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)];
        for (nx, ny) in nbrs {
            if nx >= w || ny >= h {
                continue;
            }
            let i = ny * w + nx;
            if out[i] || !opaque.get(i).copied().unwrap_or(true) {
                continue;
            }
            let q = lab[i];
            if d(q, c) <= edge_step && d(q, mean) <= MEAN_DIST {
                out[i] = true;
                sum = [sum[0] + q[0] as f64, sum[1] + q[1] as f64, sum[2] + q[2] as f64];
                n += 1.0;
                stack.push((nx, ny));
            }
        }
    }
    out
}

/// 3×3 box blur (clamped at the edges).
fn box3(px: &[[f32; 3]], w: usize, h: usize) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0f32; 3]; px.len()];
    for y in 0..h {
        for x in 0..w {
            let (mut acc, mut n) = ([0.0f32; 3], 0.0f32);
            for yy in y.saturating_sub(1)..(y + 2).min(h) {
                for xx in x.saturating_sub(1)..(x + 2).min(w) {
                    if let Some(p) = px.get(yy * w + xx) {
                        acc = [acc[0] + p[0], acc[1] + p[1], acc[2] + p[2]];
                        n += 1.0;
                    }
                }
            }
            if let Some(o) = out.get_mut(y * w + x) {
                *o = acc.map(|v| v / n.max(1.0));
            }
        }
    }
    out
}
