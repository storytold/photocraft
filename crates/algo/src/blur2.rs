//! Smart Blur, Shape Blur and Lens Blur.
//!
//! Shaped kernels are applied as horizontal spans over per-row prefix sums
//! (f64, to keep 16-bit precision), so a kernel of radius r costs O(r) per
//! pixel instead of O(r²).

use std::f32::consts::{PI, TAU};

use photocraft_geom::Rect;

use crate::fxutil::{MAXC, luma, native, ncol, premul_window, smoothstep, unpremul_px, xy};
use crate::image::Image;
use crate::noise::hash01;
use crate::{BlurQuality, BlurShape, Ctx, DepthSource, Distribution, SmartBlurMode};

// ---------- span kernels ----------

/// A binary kernel as horizontal runs `(dy, dx0, dx1)` (inclusive).
pub(crate) struct Spans {
    pub rows: Vec<(i32, i32, i32)>,
    pub count: f64,
}

impl Spans {
    /// Rasterizes `inside(u, v)` (u, v in −1…1) over a disc of radius `r`.
    pub(crate) fn new(r: f32, inside: impl Fn(f32, f32) -> bool) -> Spans {
        let ri = r.max(0.0).ceil() as i32;
        let mut rows = Vec::new();
        let mut count = 0.0;
        if r < 0.5 {
            return Spans { rows: vec![(0, 0, 0)], count: 1.0 };
        }
        for dy in -ri..=ri {
            let mut run: Option<i32> = None;
            for dx in -ri..=ri + 1 {
                let hit = dx <= ri && inside(dx as f32 / r, dy as f32 / r);
                match (hit, run) {
                    (true, None) => run = Some(dx),
                    (false, Some(s)) => {
                        rows.push((dy, s, dx - 1));
                        count += (dx - s) as f64;
                        run = None;
                    }
                    _ => {}
                }
            }
        }
        if rows.is_empty() {
            rows.push((0, 0, 0));
            count = 1.0;
        }
        Spans { rows, count }
    }
}

/// Per-row prefix sums of an interleaved window: `(w + 1) × h × n`.
pub(crate) struct Prefix {
    w: usize,
    n: usize,
    data: Vec<f64>,
}

impl Prefix {
    pub(crate) fn new(p: &[f32], w: usize, h: usize, n: usize) -> Prefix {
        let mut data = vec![0.0f64; (w + 1) * h * n];
        for y in 0..h {
            let src = &p[y * w * n..(y + 1) * w * n];
            let dst = &mut data[y * (w + 1) * n..(y + 1) * (w + 1) * n];
            for x in 0..w {
                for c in 0..n {
                    dst[(x + 1) * n + c] = dst[x * n + c] + src[x * n + c] as f64;
                }
            }
        }
        Prefix { w, n, data }
    }

    /// Kernel mean at window pixel `(x, y)` into `acc` (n values).
    #[inline]
    pub(crate) fn mean(&self, spans: &Spans, x: i32, y: i32, acc: &mut [f64]) {
        let n = self.n;
        acc[..n].fill(0.0);
        let h = (self.data.len() / ((self.w + 1) * n)) as i32;
        for &(dy, a, b) in &spans.rows {
            let yy = y + dy;
            if yy < 0 || yy >= h {
                continue;
            }
            let x0 = (x + a).clamp(0, self.w as i32) as usize;
            let x1 = (x + b + 1).clamp(0, self.w as i32) as usize;
            let row = yy as usize * (self.w + 1) * n;
            let (hi, lo) = (&self.data[row + x1 * n..row + x1 * n + n], &self.data[row + x0 * n..row + x0 * n + n]);
            for ((a, h), l) in acc.iter_mut().zip(hi).zip(lo) {
                *a += h - l;
            }
        }
        for v in acc.iter_mut().take(n) {
            *v /= spans.count;
        }
    }
}

/// Point-in-polygon (even–odd) for `pts`.
fn in_poly(u: f32, v: f32, pts: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let mut j = pts.len() - 1;
    for i in 0..pts.len() {
        let (xi, yi) = pts[i];
        let (xj, yj) = pts[j];
        if (yi > v) != (yj > v) && u < (xj - xi) * (v - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Radius of a regular `n`-gon (circumradius 1) in direction `theta`.
fn polygon_radius(theta: f32, n: u32, rot: f32) -> f32 {
    let seg = TAU / n as f32;
    let a = (theta - rot).rem_euclid(seg) - seg / 2.0;
    (PI / n as f32).cos() / a.cos()
}

pub(crate) fn shape_inside(shape: BlurShape) -> Box<dyn Fn(f32, f32) -> bool + Send + Sync> {
    match shape {
        BlurShape::Circle => Box::new(|u, v| u * u + v * v <= 1.0),
        BlurShape::Ring => Box::new(|u, v| {
            let d = u * u + v * v;
            (0.36..=1.0).contains(&d)
        }),
        BlurShape::Square => Box::new(|_, _| true),
        BlurShape::Diamond => Box::new(|u, v| u.abs() + v.abs() <= 1.0),
        BlurShape::Triangle => Box::new(|u, v| v <= 0.75 && u.abs() <= (v + 1.0) / 1.75),
        BlurShape::Hexagon => Box::new(|u, v| (u * u + v * v).sqrt() <= polygon_radius(v.atan2(u), 6, 0.0)),
        BlurShape::Star => {
            let pts: Vec<(f32, f32)> = (0..10)
                .map(|i| {
                    let r = if i % 2 == 0 { 1.0 } else { 0.42 };
                    let a = -PI / 2.0 + i as f32 * PI / 5.0;
                    (r * a.cos(), r * a.sin())
                })
                .collect();
            Box::new(move |u, v| in_poly(u, v, &pts))
        }
        BlurShape::Heart => Box::new(|u, v| {
            // (x² + y² − 1)³ − x²y³ ≤ 0, scaled into the unit square and flipped (y up).
            let (x, y) = (u * 1.2, -v * 1.2 + 0.15);
            (x * x + y * y - 1.0).powi(3) - x * x * y * y * y <= 0.0
        }),
        BlurShape::Cross => Box::new(|u, v| u.abs() <= 0.3 || v.abs() <= 0.3),
    }
}

/// Shape Blur: mean over a built-in shape of the given radius.
pub(crate) fn shape_blur(src: &Image, out: Rect, ctx: &Ctx, radius: f32, shape: BlurShape) -> Vec<f32> {
    crate::shape_blur::Prepared::new(radius, shape).run(src, out, ctx)
}

#[cfg(test)]
fn conv_spans(src: &Image, out: Rect, ctx: &Ctx, spans: &Spans) -> Vec<f32> {
    let n = src.ch;
    let win = src.rect;
    let (ww, wh) = (win.width() as usize, win.height() as usize);
    let p = premul_window(src, win, ctx.alpha);
    let pre = Prefix::new(&p, ww, wh, n);
    let mut acc = [0.0f64; MAXC];
    let mut px = [0.0f32; MAXC];
    let mut res = Vec::with_capacity(out.width() as usize * out.height() as usize * n);
    for y in out.y0..out.y1 {
        for x in out.x0..out.x1 {
            pre.mean(spans, x - win.x0, y - win.y0, &mut acc);
            for (p, a) in px.iter_mut().zip(&acc).take(n) {
                *p = *a as f32;
            }
            unpremul_px(&mut px[..n], ctx.alpha);
            res.extend_from_slice(&px[..n]);
        }
    }
    res
}

#[cfg(test)]
mod shape_tests;

// ---------- smart blur ----------

#[inline]
pub(super) fn smart_range_weight(diff: f32, lo: f32, hi: f32, inv_span: f32) -> f32 {
    if diff <= lo {
        1.0
    } else if diff < hi {
        let u = (hi - diff) * inv_span;
        u * u * u
    } else {
        0.0
    }
}

/// 1D Smart Blur taps `(offset_px, spatial_weight, mean_weight)` for radius `r` and `quality`.
pub(super) fn smart_taps(r: f32, quality: BlurQuality) -> Vec<(i32, f32, f32)> {
    if r <= 1.0 {
        // At small radii the neighbours gain weight gradually (#31992), while the local mean
        // keeps uniform 3-tap weights so fine stripes still trigger smoothly around the threshold.
        let mix = (r - 0.1) / 0.9;
        let w1 = mix / (3.0 - 2.0 * mix);
        return vec![(-1, w1, 1.0), (0, 1.0, 1.0), (1, w1, 1.0)];
    }
    let ri = r.ceil() as i32;
    let target = match quality {
        BlurQuality::Low => 4,
        BlurQuality::Medium => 7,
        BlurQuality::High => 12,
    };
    let stride = ((ri + target - 1) / target).max(1);
    let sigma = (0.5 * r).max(0.95);
    let inv_2s2 = 0.5 / (sigma * sigma);
    (-ri..=ri)
        .step_by(stride as usize)
        .map(|d| {
            let w = (-((d * d) as f32) * inv_2s2).exp();
            (d, w, w)
        })
        .collect()
}

/// Smart Blur: separable local-mean soft-threshold blur (edges stay crisp while fine texture
/// fades in smoothly around `threshold`, #31990); Edge Only / Overlay Edge draw the edges
/// ([`draw_edges`]) in white, on black or on the blurred image. Alpha weighs the colours and
/// stays as it is (#31988).
///
/// Neighbours outside `src` read as zero, as [`Image::get`] does. Interior pixels go through
/// [`smart_rows`] (or [`dense_rgba::blur_1d`] for opaque RGBA) (#7921).
pub(crate) fn smart_blur(src: &Image, out: Rect, ctx: &Ctx, radius: f32, threshold: f32, quality: BlurQuality, mode: SmartBlurMode) -> Vec<f32> {
    if mode != SmartBlurMode::Normal {
        let mut res = match mode {
            SmartBlurMode::EdgeOnly => src.crop(out),
            _ => smart_blur(src, out, ctx, radius, threshold, quality, SmartBlurMode::Normal),
        };
        draw_edges(src, out, ctx, threshold, mode == SmartBlurMode::EdgeOnly, &mut res);
        return res;
    }
    if out.is_empty() {
        return Vec::new();
    }
    let r = radius.clamp(0.1, 100.0);
    let t = threshold.clamp(0.1, 100.0) / 255.0;
    let ri = r.ceil() as i32;
    let taps = smart_taps(r, quality);

    // Pass 1 (horizontal): covers `out` plus vertical halo `ri` so Pass 2 is tile-independent.
    let tmp_rect = Rect::new(out.x0, out.y0.saturating_sub(ri), out.x1, out.y1.saturating_add(ri));
    let tmp_data = smart_pass_1d(src, tmp_rect, ctx, &taps, ri, t, true);
    let tmp = Image { rect: tmp_rect, ch: src.ch, data: tmp_data };

    // Pass 2 (vertical): every vertical tap for `out` lies inside `tmp.rect`.
    smart_pass_1d(&tmp, out, ctx, &taps, ri, t, false)
}

fn smart_pass_1d(src: &Image, out: Rect, ctx: &Ctx, taps: &[(i32, f32, f32)], ri: i32, t: f32, horizontal: bool) -> Vec<f32> {
    let n = src.ch;
    let cc = ncol(ctx, n);
    let win = src.rect;
    let ww = win.width() as isize;
    let mut res = src.crop(out);
    let inner = if horizontal {
        Rect::new(win.x0.saturating_add(ri), win.y0, win.x1.saturating_sub(ri), win.y1).intersect(&out)
    } else {
        Rect::new(win.x0, win.y0.saturating_add(ri), win.x1, win.y1.saturating_sub(ri)).intersect(&out)
    };
    let step = if horizontal { 1isize } else { ww };
    let rows = match (n, ctx.alpha) {
        (1, false) => smart_rows::<1, false>(src, out, inner, taps, step, t, &mut res),
        (1, true) => smart_rows::<1, true>(src, out, inner, taps, step, t, &mut res),
        (2, false) => smart_rows::<2, false>(src, out, inner, taps, step, t, &mut res),
        (2, true) => smart_rows::<2, true>(src, out, inner, taps, step, t, &mut res),
        (3, false) => smart_rows::<3, false>(src, out, inner, taps, step, t, &mut res),
        (3, true) => smart_rows::<3, true>(src, out, inner, taps, step, t, &mut res),
        (4, false) => smart_rows::<4, false>(src, out, inner, taps, step, t, &mut res),
        (4, true) if !inner.is_empty() && dense_rgba::eligible(src) => {
            dense_rgba::blur_1d(src, out, inner, taps, step, t, &mut res);
            inner
        }
        (4, true) => smart_rows::<4, true>(src, out, inner, taps, step, t, &mut res),
        (5, false) => smart_rows::<5, false>(src, out, inner, taps, step, t, &mut res),
        (5, true) => smart_rows::<5, true>(src, out, inner, taps, step, t, &mut res),
        _ => Rect::EMPTY,
    };
    if rows == out {
        return res;
    }
    let at = |x: i32, y: i32| win.contains(x, y).then(|| ((y - win.y0) as usize * ww as usize + (x - win.x0) as usize) * n);
    let zeros = [0.0f32; MAXC];
    let data = &src.data[..];
    let sample = |i: Option<usize>| i.and_then(|i| data.get(i..i + n)).unwrap_or(&zeros[..n]);
    let pre_t = 1.5 * t;
    let lo = 0.53 * t;
    let hi = 0.60 * t;
    let inv_span = 1.0 / (hi - lo);
    let mut m_acc = [0.0f32; MAXC];
    let mut mean = [0.0f32; MAXC];
    let mut acc = [0.0f32; MAXC];
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        if rows.contains(x, y) {
            continue;
        }
        let me: [f32; MAXC] = std::array::from_fn(|c| if c < n { px[c] } else { 0.0 });
        m_acc[..cc].fill(0.0);
        let mut m_w = 0.0f32;
        for &(d, _sw, mw) in taps {
            let q = sample(if horizontal { at(x + d, y) } else { at(x, y + d) });
            let far = q[..cc].iter().zip(&me).any(|(q, m)| (q - m).abs() > pre_t);
            let w = if ctx.alpha { mw * q[n - 1] } else { mw };
            for c in 0..cc {
                m_acc[c] += if !far { q[c] * w } else { -0.0 };
            }
            m_w += if !far { w } else { 0.0 };
        }
        for c in 0..cc {
            mean[c] = if m_w > 0.0 { m_acc[c] / m_w } else { me[c] };
        }
        acc[..cc].fill(0.0);
        let mut wsum = 0.0f32;
        for &(d, sw, _mw) in taps {
            let q = sample(if horizontal { at(x + d, y) } else { at(x, y + d) });
            let mut diff = 0.0f32;
            for c in 0..cc {
                let dc = (q[c] - mean[c]).abs();
                if dc > diff {
                    diff = dc;
                }
            }
            let rw = smart_range_weight(diff, lo, hi, inv_span);
            let w = if ctx.alpha { sw * rw * q[n - 1] } else { sw * rw };
            let keep = w > 0.0;
            for c in 0..cc {
                acc[c] += if keep { q[c] * w } else { -0.0 };
            }
            wsum += if keep { w } else { 0.0 };
        }
        if wsum > 0.0 {
            let mut diff_me = 0.0f32;
            for c in 0..cc {
                let dc = (me[c] - mean[c]).abs();
                if dc > diff_me {
                    diff_me = dc;
                }
            }
            let rw_me = smart_range_weight(diff_me, lo, hi, inv_span);
            if rw_me > 0.0 {
                for c in 0..cc {
                    let avg = acc[c] / wsum;
                    px[c] = if rw_me >= 1.0 { avg } else { me[c] + rw_me * (avg - me[c]) };
                }
            }
        }
    }
    res
}

/// Paints the edges of `src` white in `res`, on black if `only`; alpha stays. An edge is one pixel wide: the pixel
/// whose right or lower neighbour differs by more than the threshold (#31987).
fn draw_edges(src: &Image, out: Rect, ctx: &Ctx, threshold: f32, only: bool, res: &mut [f32]) {
    let (n, cc) = (src.ch, ncol(ctx, src.ch));
    let t = threshold.clamp(0.1, 100.0) / 255.0;
    let (white, black) = (native(ctx, [1.0; 4]), native(ctx, [0.0, 0.0, 0.0, 1.0]));
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        let differs = |dx: i32, dy: i32| (0..cc).any(|c| (src.get(x + dx, y + dy, c) - src.get(x, y, c)).abs() > t);
        if differs(1, 0) || differs(0, 1) {
            px[..cc].copy_from_slice(&white[..cc]);
        } else if only {
            px[..cc].copy_from_slice(&black[..cc]);
        }
    }
}

/// Smart Blur's normal mode 1D pass over `inner` (pixels whose whole 1D kernel lies in `src`)
/// for `N` channels, the last alpha if `A`; `step` is the pixel stride (`1` for horizontal,
/// `src.rect.width()` for vertical). Each tap sweeps a whole row, so neighbours load contiguously
/// and rejected ones add `-0.0` (an exact identity) instead of branching: every pixel sums its
/// neighbours in the same order as [`smart_pass_1d`]'s scalar loop, giving the same bits.
fn smart_rows<const N: usize, const A: bool>(src: &Image, out: Rect, inner: Rect, taps: &[(i32, f32, f32)], step: isize, t: f32, res: &mut [f32]) -> Rect {
    let win = src.rect;
    if src.ch != N || inner.is_empty() || !win.contains_rect(&inner) || !out.contains_rect(&inner) {
        return Rect::EMPTY;
    }
    let cc = if A { N - 1 } else { N };
    let (ww, ow, len) = (win.width() as usize, out.width() as usize, inner.width() as usize);
    let pixels = len * N;
    let pre_t = 1.5 * t;
    let lo = 0.53 * t;
    let hi = 0.60 * t;
    let inv_span = 1.0 / (hi - lo);
    let mut m_acc = vec![[0.0f32; N]; len];
    let mut m_w = vec![0.0f32; len];
    let mut mean = vec![[0.0f32; N]; len];
    let mut acc = vec![[0.0f32; N]; len];
    let mut wsum = vec![0.0f32; len];
    // Rows before `y` are done; a row is written only once all its neighbours were read.
    let done = |y: i32| Rect::new(inner.x0, inner.y0, inner.x1, y);
    for y in inner.y0..inner.y1 {
        let centre = ((y - win.y0) as usize * ww + (inner.x0 - win.x0) as usize) * N;
        let Some(me) = src.data.get(centre..centre + pixels) else {
            return done(y);
        };
        let me = me.as_chunks::<N>().0;
        m_acc.fill([0.0; N]);
        m_w.fill(0.0);
        for &(d, _sw, mw) in taps {
            let off = d as isize * step * N as isize;
            let Some(q) = centre.checked_add_signed(off).and_then(|i| src.data.get(i..i + pixels)) else {
                return done(y);
            };
            for (((s, ws), q), m) in m_acc.iter_mut().zip(m_w.iter_mut()).zip(q.as_chunks::<N>().0).zip(me) {
                let mut far = false;
                for c in 0..cc {
                    far |= (q[c] - m[c]).abs() > pre_t;
                }
                let keep = !far;
                let w = if A { mw * q[N - 1] } else { mw };
                for c in 0..cc {
                    s[c] += if keep { q[c] * w } else { -0.0 };
                }
                *ws += if keep { w } else { 0.0 };
            }
        }
        for (((dst_m, s), &ws), m) in mean.iter_mut().zip(&m_acc).zip(&m_w).zip(me) {
            if ws > 0.0 {
                for c in 0..cc {
                    dst_m[c] = s[c] / ws;
                }
            } else {
                dst_m[..cc].copy_from_slice(&m[..cc]);
            }
        }
        acc.fill([0.0; N]);
        wsum.fill(0.0);
        for &(d, sw, _mw) in taps {
            let off = d as isize * step * N as isize;
            let Some(q) = centre.checked_add_signed(off).and_then(|i| src.data.get(i..i + pixels)) else {
                return done(y);
            };
            for (((s, ws), q), m) in acc.iter_mut().zip(wsum.iter_mut()).zip(q.as_chunks::<N>().0).zip(&mean) {
                let mut diff = 0.0f32;
                for c in 0..cc {
                    let dc = (q[c] - m[c]).abs();
                    if dc > diff {
                        diff = dc;
                    }
                }
                let rw = smart_range_weight(diff, lo, hi, inv_span);
                let w = if A { sw * rw * q[N - 1] } else { sw * rw };
                let keep = w > 0.0;
                for c in 0..cc {
                    s[c] += if keep { q[c] * w } else { -0.0 };
                }
                *ws += if keep { w } else { 0.0 };
            }
        }
        let o = ((y - out.y0) as usize * ow + (inner.x0 - out.x0) as usize) * N;
        let Some(dst) = res.get_mut(o..o + pixels) else {
            return done(y);
        };
        for ((((px, s), &w), m), orig) in dst.as_chunks_mut::<N>().0.iter_mut().zip(&acc).zip(&wsum).zip(&mean).zip(me) {
            if w > 0.0 {
                let mut diff_me = 0.0f32;
                for c in 0..cc {
                    let dc = (orig[c] - m[c]).abs();
                    if dc > diff_me {
                        diff_me = dc;
                    }
                }
                let rw_me = smart_range_weight(diff_me, lo, hi, inv_span);
                if rw_me > 0.0 {
                    for c in 0..cc {
                        let avg = s[c] / w;
                        px[c] = if rw_me >= 1.0 { avg } else { orig[c] + rw_me * (avg - orig[c]) };
                    }
                }
            }
        }
    }
    inner
}

mod dense_rgba;

#[cfg(test)]
mod smart_alpha_tests;
#[cfg(test)]
mod smart_edge_modes_tests;
#[cfg(test)]
mod smart_tests;

#[cfg(test)]
mod smart_small_radius_tests;
#[cfg(test)]
mod smart_threshold_tests;

// ---------- lens blur ----------

pub(crate) struct LensSpec<'a> {
    pub radius: f32,
    pub blades: u32,
    pub curvature: f32,
    pub rotation: f32,
    pub depth: DepthSource,
    pub focal: f32,
    pub invert: bool,
    pub brightness: f32,
    pub threshold: f32,
    pub noise: f32,
    pub distribution: Distribution,
    pub mono: bool,
    pub seed: u32,
    pub depth_map: Option<&'a Image>,
    /// Keep the earlier noise scaling (a quarter of the amount, Gaussian halved again) for
    /// documents whose full-range noise was not measured: all but 8-bit RGB.
    pub legacy_noise: bool,
}

/// Depth levels the per-pixel iris radius is interpolated between.
const LENS_LEVELS: usize = 8;

/// Lens Blur: an iris-shaped (polygon → circle by curvature) bokeh kernel,
/// with highlights above the threshold brightened first so they bloom into
/// iris shapes. With a depth map the iris radius grows with distance from
/// the focal plane. Finally optional noise restores grain.
pub(crate) fn lens_blur(src: &Image, out: Rect, ctx: &Ctx, spec: &LensSpec) -> Vec<f32> {
    let n = src.ch;
    let cc = ncol(ctx, n);
    let win = src.rect;
    let (ww, wh) = (win.width() as usize, win.height() as usize);
    let rmax = spec.radius.clamp(0.0, 100.0);
    let blades = spec.blades.clamp(3, 8);
    let curv = spec.curvature.clamp(0.0, 100.0) / 100.0;
    // A point spreads opposite the offsets we gather, so a left-facing corner needs a
    // right-facing sample. Image y increases downwards, hence the negative rotation.
    let rot = if (0.0..=360.0).contains(&spec.rotation) {
        -spec.rotation.to_radians()
    } else {
        // Preserve the previous interpretation of out-of-range scripted angles.
        spec.rotation.to_radians() - PI / 2.0
    };
    let iris = move |u: f32, v: f32| {
        let rho = (u * u + v * v).sqrt();
        let pr = polygon_radius(v.atan2(u), blades, rot);
        rho <= pr + (1.0 - pr) * curv
    };
    let levels: Vec<Spans> = (0..=LENS_LEVELS).map(|k| Spans::new(rmax * k as f32 / LENS_LEVELS as f32, iris)).collect();
    // Specular highlight boost before blurring.
    let mut p = premul_window(src, win, ctx.alpha);
    let boost = spec.brightness.clamp(0.0, 100.0) / 100.0 * 4.0;
    if boost > 0.0 {
        let th = spec.threshold.clamp(0.0, 255.0) / 255.0;
        let sub = crate::fxutil::subtractive(ctx);
        for px in p.chunks_exact_mut(n) {
            let a = if ctx.alpha { px[n - 1] } else { 1.0 };
            if a <= 0.0 {
                continue;
            }
            let mut st = [0.0f32; MAXC];
            for c in 0..n {
                st[c] = if ctx.alpha && c < n - 1 { px[c] / a } else { px[c] };
            }
            let l = luma(ctx, &st[..n]);
            let k = 1.0 + boost * smoothstep(th, th + 0.02, l);
            for v in px.iter_mut().take(cc) {
                *v = if sub { a - (a - *v) / k } else { *v * k };
            }
        }
    }
    let pre = Prefix::new(&p, ww, wh, n);
    let depth_at = |x: i32, y: i32| -> Option<f32> {
        let d = match spec.depth {
            DepthSource::None => return None,
            DepthSource::Transparency => {
                if !ctx.alpha {
                    return None;
                }
                src.get(x, y, n - 1)
            }
            DepthSource::LayerMask | DepthSource::Channel => spec.depth_map?.get(x, y, 0),
        };
        Some(if spec.invert { 1.0 - d } else { d })
    };
    let focal = spec.focal.clamp(0.0, 255.0) / 255.0;
    let (amount_scale, gaussian_scale) = if spec.legacy_noise { (0.25, 0.5) } else { (1.0, 1.0) };
    let amount = spec.noise.clamp(0.0, 100.0) / 100.0 * amount_scale;
    let mut acc = [0.0f64; MAXC];
    let mut acc2 = [0.0f64; MAXC];
    let mut px = [0.0f32; MAXC];
    let mut res = Vec::with_capacity(out.width() as usize * out.height() as usize * n);
    for y in out.y0..out.y1 {
        for x in out.x0..out.x1 {
            let (wx, wy) = (x - win.x0, y - win.y0);
            let level = match depth_at(x, y) {
                None => LENS_LEVELS as f32,
                Some(d) => ((d - focal).abs() * LENS_LEVELS as f32).min(LENS_LEVELS as f32),
            };
            let lo = level.floor() as usize;
            let f = level - lo as f32;
            pre.mean(&levels[lo], wx, wy, &mut acc);
            if f > 1e-4 && lo < LENS_LEVELS {
                pre.mean(&levels[lo + 1], wx, wy, &mut acc2);
                for c in 0..n {
                    acc[c] += (acc2[c] - acc[c]) * f as f64;
                }
            }
            for c in 0..n {
                px[c] = acc[c] as f32;
            }
            unpremul_px(&mut px[..n], ctx.alpha);
            if amount > 0.0 && (!ctx.alpha || px[n - 1] > 0.0) {
                for (c, v) in px.iter_mut().enumerate().take(cc) {
                    let ch = if spec.mono { 0 } else { c as u32 };
                    *v += match spec.distribution {
                        Distribution::Uniform => (hash01(x, y, ch + 200, spec.seed) - 0.5) * 2.0 * amount,
                        Distribution::Gaussian => {
                            let u1 = hash01(x, y, ch * 2 + 301, spec.seed).max(1e-7);
                            let u2 = hash01(x, y, ch * 2 + 302, spec.seed);
                            (-2.0 * u1.ln()).sqrt() * (TAU * u2).cos() * amount * gaussian_scale
                        }
                    };
                }
            }
            res.extend_from_slice(&px[..n]);
        }
    }
    res
}
