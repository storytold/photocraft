//! Pixel work of the Filter Gallery ([`crate::artistic`]).
//!
//! Every effect runs on an sRGB working copy of the tile's input window (straight colour; the
//! source alpha is kept) and may read up to [`effect_reach`] pixels around each output pixel,
//! so a stack of effects reads the sum of their reaches. Noise, strokes and textures are
//! functions of document coordinates, so results do not depend on the tiling.

// Effects walk several per-pixel planes in lockstep; index loops read clearest.
#![allow(clippy::needless_range_loop)]

use std::f32::consts::PI;

use crate::photo_util::{par_rows, par_rows2};

use craft::cutout;
use photocraft_geom::Rect;

use crate::Ctx;
use crate::artistic::GalleryEffect;
use crate::artistic::GalleryFilter as F;
use crate::fxutil::{box_blur_n, cell_point, gauss_blur_n, gauss_box_radii, rgba, set_rgba};
use crate::image::Image;
use crate::noise::hash01;

type Px = [f32; 3];

/// The working window: sRGB colour of every pixel of `r`.
pub(crate) struct Win {
    r: Rect,
    w: usize,
    h: usize,
    c: Vec<Px>,
}

impl Win {
    #[inline]
    fn xy(&self, i: usize) -> (i32, i32) {
        (self.r.x0 + (i % self.w) as i32, self.r.y0 + (i / self.w) as i32)
    }
    fn lum(&self) -> Vec<f32> {
        self.c.iter().map(lum).collect()
    }
    /// Bilinear sample at document coordinates (pixel centres at .5), clamped to the window.
    fn sample(&self, x: f32, y: f32) -> Px {
        let fx = (x - 0.5 - self.r.x0 as f32).clamp(0.0, (self.w - 1) as f32);
        let fy = (y - 0.5 - self.r.y0 as f32).clamp(0.0, (self.h - 1) as f32);
        let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (ax, ay) = (fx - x0 as f32, fy - y0 as f32);
        let g = |xx: usize, yy: usize| self.c[yy * self.w + xx];
        let top = mix(g(x0, y0), g(x1, y0), ax);
        let bot = mix(g(x0, y1), g(x1, y1), ax);
        mix(top, bot, ay)
    }
    /// The pixel nearest to document `(x, y)`, clamped to the window.
    fn at(&self, x: i32, y: i32) -> Px {
        let xx = (x - self.r.x0).clamp(0, self.w as i32 - 1) as usize;
        let yy = (y - self.r.y0).clamp(0, self.h as i32 - 1) as usize;
        self.c[yy * self.w + xx]
    }
}

/// Hermite step from `e0` to `e1`; `e0 > e1` gives the falling step.
#[inline]
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if (e1 - e0).abs() < 1e-9 {
        return if x >= e1 { 1.0 } else { 0.0 };
    }
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn lum(p: &Px) -> f32 {
    0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
}
#[inline]
fn mix(a: Px, b: Px, t: f32) -> Px {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
#[inline]
fn map(p: Px, f: impl Fn(f32) -> f32) -> Px {
    [f(p[0]), f(p[1]), f(p[2])]
}
#[inline]
fn grey(v: f32) -> Px {
    [v, v, v]
}
#[inline]
fn rgb(c: [f32; 4]) -> Px {
    [c[0], c[1], c[2]]
}
#[inline]
fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}
#[inline]
fn posterize(v: f32, levels: f32) -> f32 {
    let l = (levels - 1.0).max(1.0);
    (clamp01(v) * l).round() / l
}
#[inline]
fn saturate(p: Px, k: f32) -> Px {
    let l = lum(&p);
    map(p, |v| l + (v - l) * k)
}

const HATCH_SIGMA: f32 = 1.2;

/// Pixels a Gaussian blur of `sigma` reads (three box passes per axis).
fn gs(sigma: f32) -> i32 {
    if sigma < 0.3 { 0 } else { gauss_box_radii(sigma).iter().sum::<usize>() as i32 + 1 }
}

fn blur1(p: &mut [f32], w: usize, h: usize, sigma: f32) {
    gauss_blur_n(p, w, h, 1, sigma);
}
fn blur3(c: &mut [Px], w: usize, h: usize, sigma: f32) {
    gauss_blur_n(c.as_flattened_mut(), w, h, 3, sigma);
}

/// Sobel gradient (per pixel, edges clamped) of a plane.
fn sobel(p: &[f32], w: usize, h: usize) -> (Vec<f32>, Vec<f32>) {
    let at = |x: isize, y: isize| p[(y.clamp(0, h as isize - 1) as usize) * w + x.clamp(0, w as isize - 1) as usize];
    let mut gx = vec![0.0; w * h];
    let mut gy = vec![0.0; w * h];
    par_rows2(&mut gx, &mut gy, w, |y, gxr, gyr| {
        let y = y as isize;
        for x in 0..w as isize {
            let xi = x as usize;
            gxr[xi] = ((at(x + 1, y - 1) + 2.0 * at(x + 1, y) + at(x + 1, y + 1)) - (at(x - 1, y - 1) + 2.0 * at(x - 1, y) + at(x - 1, y + 1))) / 8.0;
            gyr[xi] = ((at(x - 1, y + 1) + 2.0 * at(x, y + 1) + at(x + 1, y + 1)) - (at(x - 1, y - 1) + 2.0 * at(x, y - 1) + at(x + 1, y - 1))) / 8.0;
        }
    });
    (gx, gy)
}

fn grad_mag(p: &[f32], w: usize, h: usize) -> Vec<f32> {
    let (gx, gy) = sobel(p, w, h);
    gx.iter().zip(&gy).map(|(a, b)| (a * a + b * b).sqrt()).collect()
}

/// Running-mean blur of radius `r` steps along direction `d` ((1,0), (0,1), (1,1) or (1,-1))
/// of an interleaved `n`-channel buffer.
fn line_blur(buf: &mut [f32], n: usize, w: usize, h: usize, d: (i32, i32), r: usize) {
    line_blur_masked_padded(buf, n, None, w, h, d, r, false);
}

/// Alpha-aware single-channel directional blur that ignores `hidden` (zero-alpha) samples and
/// normalizes by the remaining visible weight.
fn line_blur_visible(buf: &mut [f32], hidden: &[bool], w: usize, h: usize, d: (i32, i32), r: usize) {
    let mask = hidden.contains(&true).then_some(hidden);
    line_blur_masked_padded(buf, 1, mask, w, h, d, r, false);
}

/// `line_blur` for a signal that is zero outside the image (such as a corner signal): the
/// window reads zero past the end of a line instead of repeating its end pixel, so a pixel at
/// the border averages like an interior one.
fn line_blur_zero3(c: &mut [Px], w: usize, h: usize, d: (i32, i32), r: usize) {
    line_blur_masked_padded(c.as_flattened_mut(), 3, None, w, h, d, r, true);
}

/// Shared body of `line_blur`: past the end of a line the window repeats the end pixel, or
/// reads zero when `zero_pad` is set, and ignores `hidden` samples when a mask is supplied.
#[allow(clippy::too_many_arguments)]
fn line_blur_masked_padded(buf: &mut [f32], n: usize, hidden: Option<&[bool]>, w: usize, h: usize, d: (i32, i32), r: usize, zero_pad: bool) {
    if r == 0 || w == 0 || h == 0 {
        return;
    }
    let (wi, hi) = (w as i32, h as i32);
    let inside = |x: i32, y: i32| x >= 0 && y >= 0 && x < wi && y < hi;
    let norm = 1.0 / (2 * r + 1) as f64;
    let mut idx = Vec::new();
    let mut vals = Vec::new();
    let mut weights = Vec::new();
    for sy in 0..hi {
        for sx in 0..wi {
            if inside(sx - d.0, sy - d.1) {
                continue; // not the start of a line
            }
            idx.clear();
            let (mut x, mut y) = (sx, sy);
            while inside(x, y) {
                idx.push((y as usize * w + x as usize) * n);
                x += d.0;
                y += d.1;
            }
            let m = idx.len() as isize;
            if let Some(hid) = hidden {
                weights.clear();
                weights.extend(idx.iter().map(|&o| if hid[o / n] { 0.0f64 } else { 1.0f64 }));
                let w_at = |k: isize| weights[k.clamp(0, m - 1) as usize];
                for c in 0..n {
                    vals.clear();
                    vals.extend(idx.iter().map(|&o| {
                        let v = buf[o + c] as f64;
                        if hid[o / n] || !v.is_finite() { 0.0 } else { v }
                    }));
                    let at = |k: isize| vals[k.clamp(0, m - 1) as usize];
                    let mut acc: f64 = (-(r as isize)..=r as isize).map(at).sum();
                    let mut wsum: f64 = (-(r as isize)..=r as isize).map(w_at).sum();
                    for (k, &o) in idx.iter().enumerate() {
                        buf[o + c] = if wsum > 0.0 { (acc / wsum) as f32 } else { 0.0 };
                        let ki = k as isize;
                        acc += at(ki + r as isize + 1) - at(ki - r as isize);
                        wsum += w_at(ki + r as isize + 1) - w_at(ki - r as isize);
                    }
                }
            } else {
                for c in 0..n {
                    vals.clear();
                    vals.extend(idx.iter().map(|&o| buf[o + c] as f64));
                    let at = |k: isize| {
                        if zero_pad { if (0..m).contains(&k) { vals[k as usize] } else { 0.0 } } else { vals[k.clamp(0, m - 1) as usize] }
                    };
                    let mut acc: f64 = (-(r as isize)..=r as isize).map(at).sum();
                    for (k, &o) in idx.iter().enumerate() {
                        buf[o + c] = (acc * norm) as f32;
                        acc += at(k as isize + r as isize + 1) - at(k as isize - r as isize);
                    }
                }
            }
        }
    }
}

fn line_blur3(c: &mut [Px], w: usize, h: usize, d: (i32, i32), r: usize) {
    line_blur(c.as_flattened_mut(), 3, w, h, d, r);
}

fn direction(name: &str) -> (i32, i32) {
    match name {
        "horizontal" => (1, 0),
        "vertical" => (0, 1),
        "leftDiagonal" => (1, 1),
        _ => (1, -1), // rightDiagonal: bottom-left to top-right
    }
}

/// Kuwahara smoothing (the flattest of four quadrant means): the painterly base of several
/// Artistic filters. Box means make the cost independent of `r`.
fn kuwahara(win: &mut Win, r: usize) {
    let h2 = r.div_ceil(2).max(1);
    let (w, h) = (win.w, win.h);
    let mut m: Vec<f32> = Vec::with_capacity(w * h * 5);
    for p in &win.c {
        let l = lum(p);
        m.extend_from_slice(&[p[0], p[1], p[2], l, l * l]);
    }
    box_blur_n(&mut m, w, h, 5, h2);
    let o = h2 as isize;
    let get = |x: isize, y: isize| {
        let i = ((y.clamp(0, h as isize - 1) as usize) * w + x.clamp(0, w as isize - 1) as usize) * 5;
        &m[i..i + 5]
    };
    par_rows(&mut win.c, w, 1, |y, row| {
        let y = y as isize;
        for x in 0..w as isize {
            let mut best = f32::MAX;
            let mut col = [0.0; 3];
            for (dx, dy) in [(-o, -o), (o, -o), (-o, o), (o, o)] {
                let q = get(x + dx, y + dy);
                let var = q[4] - q[3] * q[3];
                if var < best {
                    best = var;
                    col = [q[0], q[1], q[2]];
                }
            }
            row[x as usize] = col;
        }
    });
}

/// Watercolor's own Kuwahara wash: the same flattest-quadrant mean as [`kuwahara`], but fully
/// transparent pixels (`hidden`) contribute zero weight to the means and variances, so their
/// hidden colour never leaks into visible pixels. A pixel with no visible quadrant keeps its colour.
fn watercolor_wash(win: &mut Win, r: usize, hidden: &[bool]) {
    let h2 = r.div_ceil(2).max(1);
    let (w, h) = (win.w, win.h);
    let mut m: Vec<f32> = Vec::with_capacity(w * h * 6);
    for (i, p) in win.c.iter().enumerate() {
        if hidden.get(i) == Some(&true) {
            m.extend_from_slice(&[0.0; 6]);
        } else {
            let l = lum(p);
            m.extend_from_slice(&[p[0], p[1], p[2], l, l * l, 1.0]);
        }
    }
    box_blur_n(&mut m, w, h, 6, h2);
    let o = h2 as isize;
    let get = |x: isize, y: isize| {
        let i = ((y.clamp(0, h as isize - 1) as usize) * w + x.clamp(0, w as isize - 1) as usize) * 6;
        &m[i..i + 6]
    };
    par_rows(&mut win.c, w, 1, |y, row| {
        let y = y as isize;
        for (x, p) in row.iter_mut().enumerate() {
            let x = x as isize;
            let mut best = f32::MAX;
            let mut col = *p;
            for (dx, dy) in [(-o, -o), (o, -o), (-o, o), (o, o)] {
                let q = get(x + dx, y + dy);
                if q[5] == 0.0 {
                    continue;
                }
                let scale = q[5].recip();
                let l = q[3] * scale;
                let var = q[4] * scale - l * l;
                if var < best {
                    best = var;
                    col = [q[0] * scale, q[1] * scale, q[2] * scale];
                }
            }
            *p = col;
        }
    });
}

fn kuwahara_reach(r: usize) -> i32 {
    2 * r.div_ceil(2).max(1) as i32 + 1
}

fn unsharp(win: &mut Win, sigma: f32, amount: f32) {
    if amount <= 0.0 {
        return;
    }
    let mut b = win.c.clone();
    blur3(&mut b, win.w, win.h, sigma);
    for (p, q) in win.c.iter_mut().zip(&b) {
        *p = [p[0] + (p[0] - q[0]) * amount, p[1] + (p[1] - q[1]) * amount, p[2] + (p[2] - q[2]) * amount];
    }
}

/// Smooth value noise (0–1) on a unit lattice.
fn vnoise(x: f32, y: f32, seed: u32) -> f32 {
    let (ix, iy) = (x.floor() as i32, y.floor() as i32);
    let (tx, ty) = (x - ix as f32, y - iy as f32);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let h = |a: i32, b: i32| hash01(a, b, 0, seed);
    // There is a lattice behind the last coordinate as well.
    let (nx, ny) = (ix.wrapping_add(1), iy.wrapping_add(1));
    let top = h(ix, iy) + (h(nx, iy) - h(ix, iy)) * sx;
    let bot = h(ix, ny) + (h(nx, ny) - h(ix, ny)) * sx;
    top + (bot - top) * sy
}

/// Three-octave value noise (0–1).
fn fbm(x: f32, y: f32, seed: u32) -> f32 {
    (vnoise(x, y, seed) * 0.57 + vnoise(x * 2.03, y * 2.03, seed ^ 0x51) * 0.29 + vnoise(x * 4.1, y * 4.1, seed ^ 0xa3) * 0.14) / 1.0
}

/// Stroke texture: value noise stretched `len` px along the direction `d` and `wid` px across.
fn strokes(x: i32, y: i32, d: (i32, i32), len: f32, wid: f32, seed: u32) -> f32 {
    let (dx, dy) = (d.0 as f32, d.1 as f32);
    let l = (dx * dx + dy * dy).sqrt().max(1e-6);
    let (ux, uy) = (dx / l, dy / l);
    let (x, y) = (x as f32, y as f32);
    let u = x * ux + y * uy;
    let v = -x * uy + y * ux;
    vnoise(u / len.max(0.5), v / wid.max(0.3), seed)
}

/// Repaints in discrete strokes `len` px long and `wid` px wide along `d`: every stroke takes the
/// colour of `src` at its middle, and neighbouring strokes start at staggered points, so the
/// image reads as separate strokes rather than a smear. Also returns where the pixel lies along
/// its stroke (0 at the start, 1 at the end). Reads up to `len / 2 + 1` px away.
fn paint_stroke(src: &Win, x: i32, y: i32, d: (i32, i32), len: f32, wid: f32, seed: u32) -> (Px, f32) {
    let (dx, dy) = (d.0 as f32, d.1 as f32);
    let l = (dx * dx + dy * dy).sqrt().max(1e-6);
    let (ux, uy) = (dx / l, dy / l);
    let (len, wid) = (len.max(1.0), wid.max(0.5));
    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
    let u = fx * ux + fy * uy;
    let v = -fx * uy + fy * ux;
    let lane = (v / wid).floor() as i32;
    let off = hash01(lane, 0, 0, seed) * len;
    let t = ((u + off) / len).rem_euclid(1.0);
    // Back to the stroke's middle along the direction.
    let du = (0.5 - t) * len;
    (src.sample(fx + du * ux, fy + du * uy), t)
}

/// Unit vector toward the light in image coordinates (y down).
fn light_dir(name: &str) -> (f32, f32) {
    let s = std::f32::consts::FRAC_1_SQRT_2;
    match name {
        "bottom" => (0.0, 1.0),
        "bottomLeft" => (-s, s),
        "left" => (-1.0, 0.0),
        "topLeft" => (-s, -s),
        "topRight" => (s, -s),
        "right" => (1.0, 0.0),
        "bottomRight" => (s, s),
        _ => (0.0, -1.0),
    }
}

/// Lambert shading factor (1 = flat) of a height field with gradient `(gx, gy)`.
#[inline]
fn shade(gx: f32, gy: f32, light: (f32, f32), k: f32) -> f32 {
    let (nx, ny, nz) = (-k * gx, -k * gy, 1.0);
    let nl = (nx * nx + ny * ny + nz * nz).sqrt();
    let (lx, ly, lz) = (light.0, light.1, 1.0);
    let ll = (lx * lx + ly * ly + lz * lz).sqrt();
    let d = (nx * lx + ny * ly + nz * lz) / (nl * ll);
    d / (lz / ll)
}

/// Procedural textures (0–1 heights) at document coordinates; `s` scales them (1 = 100 %).
fn texture(kind: &str, x: f32, y: f32, s: f32) -> f32 {
    let (x, y) = (x / s, y / s);
    match kind {
        "brick" => {
            let (bw, bh) = (24.0, 12.0);
            let row = (y / bh).floor();
            let xo = x + if row as i32 % 2 == 0 { 0.0 } else { bw / 2.0 };
            let (u, v) = (xo.rem_euclid(bw), y.rem_euclid(bh));
            let d = u.min(bw - u).min(v.min(bh - v));
            smoothstep(0.6, 2.2, d) * (0.85 + 0.15 * vnoise(x / 3.0, y / 3.0, 91))
        }
        "burlap" => weave(x, y, 7.0, 0.35),
        "canvas" => weave(x, y, 3.5, 0.18),
        "sandstone" => fbm(x / 7.0, y / 7.0, 93) * 0.7 + hash01(x as i32, y as i32, 0, 94) * 0.3,
        "blocks" => {
            // Each join runs straight across the pane. Vary its position within
            // the row or column so the blocks are not all the same size.
            let bevel = |v: f32, seed| {
                let index = (v / 48.0).round();
                let centre = 48.0 * index + 18.0 * (hash01(index as i32, 0, 0, seed) - 0.5);
                smoothstep(0.0, 6.5, (v - centre).abs())
            };
            let pane = bevel(x, 111).min(bevel(y, 112));
            0.72 * pane + 0.28 * vnoise(x / 5.5, y / 5.5, 113)
        }
        "frosted" => vnoise(x, y, 95),
        "tinyLens" => {
            let p = 22.0;
            let (u, v) = ((x.rem_euclid(p) / p - 0.5) * 2.0, (y.rem_euclid(p) / p - 0.5) * 2.0);
            (1.0 - (u * u + v * v)).max(0.0).sqrt()
        }
        _ => 0.5,
    }
}

/// Basket weave of threads `p` px wide with `noise` irregularity.
fn weave(x: f32, y: f32, p: f32, noise: f32) -> f32 {
    let (cx, cy) = ((x / p).floor() as i32, (y / p).floor() as i32);
    let over_h = (cx + cy).rem_euclid(2) == 0;
    let (u, v) = (x.rem_euclid(p) / p, y.rem_euclid(p) / p);
    // A thread is a rounded ridge across its cell.
    let ridge = if over_h { (v * PI).sin() } else { (u * PI).sin() };
    let n = vnoise(x / (p * 0.7), y / (p * 2.0), 97);
    ridge * (1.0 - noise) + n * noise
}

/// Texturizer core: relief-shades the window with a procedural texture.
fn texturize(win: &mut Win, kind: &str, scaling: f32, relief: f32, light: &str, invert: bool) {
    texturize_by(win, kind, scaling, relief, light, invert, |_| 1.0);
}

/// [`texturize`] with the relief scaled per pixel by `weight` of its colour (0–1).
fn texturize_by(win: &mut Win, kind: &str, scaling: f32, relief: f32, light: &str, invert: bool, weight: impl Fn(&Px) -> f32) {
    if relief <= 0.0 {
        return;
    }
    let s = (scaling / 100.0).clamp(0.5, 2.0);
    let l = light_dir(light);
    let k = relief / 50.0 * 3.0;
    let sign = if invert { -1.0 } else { 1.0 };
    for i in 0..win.c.len() {
        let (x, y) = win.xy(i);
        let (fx, fy) = (x as f32, y as f32);
        let gx = (texture(kind, fx + 1.0, fy, s) - texture(kind, fx - 1.0, fy, s)) * 0.5 * sign;
        let gy = (texture(kind, fx, fy + 1.0, s) - texture(kind, fx, fy - 1.0, s)) * 0.5 * sign;
        let f = 1.0 + (shade(gx, gy, l, k).clamp(0.0, 2.0) - 1.0) * weight(&win.c[i]);
        win.c[i] = map(win.c[i], |v| v * f);
    }
}

const MATERIAL_WIDTH: usize = 128;
const MATERIAL_HEIGHT: usize = 120;

/// Heights for Texturizer only. Each material repeats across a 128 by 120 patch
/// at native scale. Whole courses and wave cycles meet across opposite sides.
fn texturizer_tile(kind: &str) -> &'static [f32] {
    use std::sync::OnceLock;
    static CANVAS: OnceLock<Vec<f32>> = OnceLock::new();
    static BURLAP: OnceLock<Vec<f32>> = OnceLock::new();
    static BRICK: OnceLock<Vec<f32>> = OnceLock::new();
    static SAND: OnceLock<Vec<f32>> = OnceLock::new();
    let tile = match kind {
        "brick" => &BRICK,
        "burlap" => &BURLAP,
        "sandstone" => &SAND,
        _ => &CANVAS,
    };
    tile.get_or_init(|| {
        (0..MATERIAL_WIDTH * MATERIAL_HEIGHT)
            .map(|i| {
                let (x, y) = ((i % MATERIAL_WIDTH) as i32, (i / MATERIAL_WIDTH) as i32);
                let grain = hash01(x, y, 0, 180) - 0.5;
                let (u, v) = (2.0 * PI * x as f32 / MATERIAL_WIDTH as f32, 2.0 * PI * y as f32 / MATERIAL_HEIGHT as f32);
                match kind {
                    "brick" => {
                        let offset = 16 * ((y / 10) % 2);
                        let (a, b) = ((x + offset) % 32, y % 10);
                        let d = a.min(32 - a).min(b.min(10 - b));
                        smoothstep(0.0, 2.0, d as f32) * 0.95 + 0.20 * grain
                    }
                    "sandstone" => {
                        let rough = (9.0 * u + 7.0 * v).sin() + (11.0 * v - 5.0 * u).sin();
                        0.55 * grain + 0.12 * rough
                    }
                    _ => {
                        // Bow the threads along their length. The alternating over and
                        // under strands give different slopes to light from each side.
                        let (count, amp) = if kind == "burlap" { (12.0, 0.47) } else { (20.0, 0.30) };
                        let warp = count * u + 0.9 * (3.0 * v + u).sin() + 0.4 * (7.0 * v - 2.0 * u).cos();
                        let weft = count * v + 0.9 * (2.0 * u + v).cos() + 0.4 * (5.0 * u - 3.0 * v).sin();
                        let over = 0.25 * (0.5 * warp).cos() * (0.5 * weft).cos();
                        amp * ((1.0 + over) * warp.sin() + (1.0 - over) * weft.sin()) + 0.12 * grain
                    }
                }
            })
            .collect()
    })
}

/// Texturizer filter: adds the lit slope of the texture to all three channels alike, so dark and
/// light colours get the same relief. The added amount averages zero and grows with `relief`.
fn texturize_added(win: &mut Win, kind: &str, scaling: f32, relief: f32, light: &str, invert: bool) {
    /// Levels (0–1) added per unit of relief and of texture slope.
    const GAIN: f32 = 0.145;
    if relief <= 0.0 {
        return;
    }
    let s = (scaling / 100.0).clamp(0.5, 2.0);
    let (lx, ly) = light_dir(light);
    let k = relief * GAIN * if invert { -1.0 } else { 1.0 };
    let tile = texturizer_tile(kind);
    // Reduce relief on finer grains and compensate for the shallower
    // slopes of enlarged threads (#28880).
    let gain = s.min(s.sqrt());
    // Interpolate across the same boundary as between adjacent pixels.
    let height = |x: f64, y: f64| {
        let (x, y) = (x.rem_euclid(MATERIAL_WIDTH as f64) as f32, y.rem_euclid(MATERIAL_HEIGHT as f64) as f32);
        let (u, v) = (x as usize, y as usize);
        let at = |xx: usize, yy: usize| tile[(yy % MATERIAL_HEIGHT) * MATERIAL_WIDTH + xx % MATERIAL_WIDTH];
        let row = |yy| at(u, yy) + (at(u + 1, yy) - at(u, yy)) * x.fract();
        (row(v) + (row(v + 1) - row(v)) * y.fract()) * gain
    };
    // Keep individual pixels distinct even far from the origin.
    let step = 1.0 / f64::from(s);
    for i in 0..win.c.len() {
        let (x, y) = win.xy(i);
        let (fx, fy) = (f64::from(x) * step, f64::from(y) * step);
        let gx = (height(fx + step, fy) - height(fx - step, fy)) * 0.5;
        let gy = (height(fx, fy + step) - height(fx, fy - step)) * 0.5;
        let add = -(gx * lx + gy * ly) * k;
        win.c[i] = map(win.c[i], |v| clamp01(v + add));
    }
}

/// Closest and second-closest jittered cell points (distances and the closest point).
fn voronoi(x: f32, y: f32, cell: f32, seed: u32) -> (f32, f32, (f32, f32)) {
    let (cx, cy) = ((x / cell).floor() as i32, (y / cell).floor() as i32);
    let (mut d1, mut d2, mut p1) = (f32::MAX, f32::MAX, (x, y));
    for j in -1..=1 {
        for i in -1..=1 {
            let p = cell_point(cx + i, cy + j, cell, seed, (0.0, 0.0));
            let d = ((p.0 - x).powi(2) + (p.1 - y).powi(2)).sqrt();
            if d < d1 {
                d2 = d1;
                d1 = d;
                p1 = p;
            } else if d < d2 {
                d2 = d;
            }
        }
    }
    (d1, d2, p1)
}

/// The strongest channel.
fn brightness(p: &Px) -> f32 {
    p[0].max(p[1]).max(p[2])
}

/// `p` with `to` as its strongest channel and the proportions between the channels kept. Black has none and turns gray.
/// A `to` of 0 is black: a negative channel far below a tiny strongest one overflows the division, and times 0 is NaN.
fn with_brightness(p: Px, to: f32) -> Px {
    let from = brightness(&p);
    if from > 0.0 && to != 0.0 { map(p, |v| v / from * to) } else { grey(to) }
}

/// Lifts the light tones of `p`. `before` is its brightness without Film Grain's grain or the darker tones of Smudge Stick
/// (for a step to darker tones, the darker tone; a gradient keeps the pixel's own).
/// Highlight Area 0 to 20 moves the start of the lift from 201 down to 0 and the tone lifted all the way to white from 255
/// down to 145, both measured (#28520). Intensity is how much of the lift is added.
fn highlights(p: Px, before: f32, area: f32, intensity: f32) -> Px {
    let area = area / 20.0;
    let (start, full) = (0.787 * (1.0 - area), 1.0 - 0.432 * area);
    let lift = clamp01((before - start) / (full - start)) * intensity / 10.0;
    let own = brightness(&p);
    // Brighter than white, as in a 32-bit picture, there is nothing left to lift.
    with_brightness(p, own.max(clamp01(own + lift)))
}

// The default pencil reaches two pixels. Broad tips cover much more of the picture.
fn pencil_radius(e: &GalleryEffect) -> usize {
    (e.get("pencilWidth").powi(2) / 8.0).round().max(1.0) as usize
}

fn neon_glow_black_on_white(e: &GalleryEffect) -> bool {
    rgb(e.foreground) == [0.0; 3] && rgb(e.background) == [1.0; 3]
}

/// The blur used by both the tile halo and the Neon Glow renderer.
fn neon_glow_sigma(size: f32, black_on_white: bool) -> f32 {
    let size = size.abs();
    if !black_on_white {
        size * 0.6 + 0.5
    } else if size < 0.5 {
        0.0
    } else {
        size * 1.15 + 2.0
    }
}

/// Pixels an effect reads around an output pixel.
pub(crate) fn effect_reach(e: &GalleryEffect) -> i32 {
    // Stored values come from a project file unclamped; keep the arithmetic below inside i32.
    let e = &e.clamped();
    let g = |k: &str| e.get(k);
    match e.filter {
        F::ColoredPencil if g("strokePressure") == 0.0 => 0,
        F::ColoredPencil => pencil_radius(e) as i32,
        F::MosaicTiles => 2,
        // Traced over the whole image before tiling (see [`Prepared`]).
        F::Cutout => 0,
        F::DryBrush => kuwahara_reach(1 + g("brushSize") as usize) + gs(1.0) + 2,
        F::Fresco => gs(fresco_sigma(e)) + 2,
        F::Grain if grain_streaks(e) => gs(STREAK_SIGMA),
        F::Grain if e.choice("grainType") == "speckle" => 2,
        F::RoughPastels if g("relief") == 0.0 => 0,
        // Half a diagonal stroke, its stagger and the bilinear tap.
        F::RoughPastels => (g("strokeLength") * 0.5).round() as i32 + (1.0 + g("strokeDetail") * 0.5).ceil() as i32 + 1,
        F::FilmGrain | F::Grain | F::Texturizer => 0,
        F::ChalkCharcoal => 5,
        // Twice: the blur reads hidden pixels within its radius, which take their colour from up to that far further.
        F::Reticulation => 2 * gs(1.3) + 2,
        // Black on white at Glow Brightness 0 is solid Foreground and reads no neighbour.
        F::NeonGlow if neon_glow_black_on_white(e) && g("glowBrightness") <= 0.0 => 0,
        F::NeonGlow => gs(neon_glow_sigma(g("glowSize"), neon_glow_black_on_white(e))),
        F::DiffuseGlow => gs(GLOW_SOFTNESS) + gs(glow_spread(g("glowAmount"))),
        F::PaintDaubs => kuwahara_reach(daubs_radius(e)) + gs(1.5) + 1,
        F::PaletteKnife => kuwahara_reach((g("strokeSize") / 3.0).max(1.0) as usize) + gs(g("softness") * 0.5),
        F::PlasticWrap if g("highlightStrength") == 0.0 => 0,
        F::PlasticWrap => gs(plastic_spread(e)).max(gs(plastic_sigma(e))) + 1,
        F::PosterEdges => gs(0.6 + g("edgeThickness") * 0.6) + 2,
        // Twice: hidden pixels within one spread take their colour from up to one spread further.
        F::SmudgeStick => 2 * smudge_stick_spread(e),
        F::Sponge => kuwahara_reach(1 + g("brushSize") as usize),
        F::Underpainting => gs(underpainting_spread(e)),
        F::Watercolor => kuwahara_reach(watercolor_radius(e)) + 2,
        F::AccentedEdges => {
            let (radius, width) = accented_window(e);
            (radius + width.div_ceil(2)) as i32
        }
        F::AngledStrokes => gs(0.8) + (g("strokeLength").max(3.0) / 2.0) as i32 + gs(1.0) + 3,
        // The soft base and the diagonal strokes read the same source. Sharpening reads their result.
        F::Crosshatch => ((g("strokeLength") / 2.0) as i32 + 1).max(gs(HATCH_SIGMA)) + gs(HATCH_SIGMA),
        F::DarkStrokes => 9,
        F::InkOutlines => (g("strokeLength") / 2.0) as i32 + 3,
        F::Spatter => (g("sprayRadius") * 1.5).ceil() as i32 + 2,
        F::SprayedStrokes => sprayed_strokes_amp(g("sprayRadius"), g("strokeLength")).ceil() as i32 + 1,
        // Twice: the strokes read hidden pixels that took their colour from up to one reach further.
        F::SumiE => 2 * sumi_e_reach(g("strokeWidth")),
        F::Glass => glass_limit(e).ceil() as i32 + 2,
        F::OceanRipple => {
            let (amplitude, drift) = ocean_ripple_shift(g("rippleMagnitude"));
            (amplitude + drift).ceil() as i32 + 2
        }
        F::BasRelief => gs(basrelief_sigma(e)) + 2,
        // Twice: hidden pixels within the reach take their colour from up to that far further.
        F::Charcoal => 2 * charcoal_radius(e).max(CHARCOAL_DETAIL) as i32,
        F::Chrome => gs(1.0 + g("smoothness") * 0.4) + 2,
        F::ConteCrayon => 0,
        F::GraphicPen => (g("strokeLength") / 2.0) as i32 + 2,
        F::HalftonePattern => gs(halftone_cell(e) * 0.15),
        F::NotePaper => 3,
        F::Photocopy => gs(photocopy_sigma(g("detail"))),
        F::Plaster => gs(0.5 + g("smoothness") * 0.8) + gs(1.5) + 2,
        // The blurs can read a hidden pixel whose colour came from another full spread away.
        F::Stamp => 2 * stamp_spread(stamp_smoothing_sigma(g("smoothness"))),
        F::TornEdges => gs(torn_edges_sigma(g("smoothness"))),
        F::WaterPaper => 2 * (fiber_length(e) / 6.0) as i32 + 2,
        // Twice: hidden pixels within one spread take their colour from up to one spread further.
        F::GlowingEdges => 2 * glowing_edges_spread(e),
        F::Craquelure => 2,
        F::Patchwork => patch_size(e).ceil() as i32 + 2,
        // The nearest cell point is at most 0.9 * sqrt(2) of the spacing away.
        F::StainedGlass => (glass_cell(e) * 1.3).ceil() as i32 + 2,
    }
}

/// How far Smudge Stick reads around a pixel: the full tip and the longest possible extension.
fn smudge_stick_spread(e: &GalleryEffect) -> i32 {
    (0.8 * e.get("strokeLength").sqrt()).round() as i32 + 2
}

const STAMP_EDGE_SIGMA: f32 = 3.8;

fn stamp_smoothing_sigma(smoothness: f32) -> f32 {
    2.15 + (smoothness - 1.0).max(0.0) * 0.075
}

/// How far Stamp carries tone through both blurs.
fn stamp_spread(smoothing_sigma: f32) -> i32 {
    gs(STAMP_EDGE_SIGMA) + gs(smoothing_sigma)
}

/// How far Glowing Edges carries one pixel into another: the blur and the edge window.
fn glowing_edges_spread(e: &GalleryEffect) -> i32 {
    gs(0.3 + e.get("smoothness") * 0.25) + (e.get("edgeWidth") / 2.0).ceil() as i32 + 2
}

/// Maps smeared Chalk & Charcoal edge/tone intensity and diagonal stroke noise under `strokePressure` (0..=5).
fn chalk_stroke(sig: f32, n: f32, pr: f32) -> f32 {
    if sig <= 1e-4 {
        return 0.0;
    }
    let val = sig.powf(0.75) * 0.92 + (n - 0.5) * 0.42;
    if pr < 1.0 {
        let soft = clamp01(sig * (0.28 + 0.54 * n)).min(0.86);
        let one = smoothstep(0.10, 0.72, val) * sig.powf(0.35);
        soft * (1.0 - pr) + one * pr
    } else {
        let u = (pr - 1.0) / 4.0;
        let aa = 0.31 * (1.0 - u) + 0.015 * u;
        smoothstep(0.41 - aa, 0.41 + aa, val) * sig.powf(0.35 * (1.0 - u))
    }
}

/// Pixels Sumi-e's blurs read: the diagonal stroke and the wider average Width sets, which reads the stroke averages.
/// It is also the ring count of the bleed into hidden pixels, which the blurs then read.
fn sumi_e_reach(width: f32) -> i32 {
    5 + gs(0.36 * width)
}

/// Gaussian blur sigma controlling Torn Edges outline roughness from Smoothness (1..=15).
fn torn_edges_sigma(smoothness: f32) -> f32 {
    let t = ((15.0 - smoothness) / 14.0).clamp(0.0, 1.0);
    0.5 + 5.1 * t.powf(0.85)
}

/// Which pixels of `r` (inside `src`) are fully transparent; empty without an alpha channel.
fn hidden_mask(src: &Image, r: Rect, ctx: &Ctx) -> Vec<bool> {
    if !ctx.alpha {
        return Vec::new();
    }
    (r.y0..r.y1).flat_map(|y| (r.x0..r.x1).map(move |x| src.get(x, y, src.ch - 1) <= 0.0)).collect()
}

/// Gives each hidden pixel within `rings` of a visible one the mean colour of its already known
/// neighbours, ring by ring, so the colour stored under transparency never reads as an edge.
fn bleed_into_hidden(c: &mut [Px], hidden: &[bool], w: usize, h: usize, rings: i32) {
    if !hidden.contains(&true) {
        return;
    }
    let mut known: Vec<bool> = hidden.iter().map(|&v| !v).collect();
    for (p, _) in c.iter_mut().zip(&known).filter(|(_, k)| !**k) {
        *p = [0.0; 3];
    }
    let neighbours = |i: usize| {
        let (x, y) = (i % w, i / w);
        (y.saturating_sub(1)..(y + 2).min(h)).flat_map(move |ny| (x.saturating_sub(1)..(x + 2).min(w)).map(move |nx| ny * w + nx))
    };
    // The pixels that may take a colour in the next ring: the hidden neighbours of the last
    // ring's pixels (all visible pixels for the first), each once.
    let mut queued = vec![false; known.len()];
    let mut frontier = Vec::new();
    for i in (0..known.len()).filter(|&i| !known[i]) {
        if neighbours(i).any(|j| known[j]) {
            queued[i] = true;
            frontier.push(i);
        }
    }
    for _ in 0..rings {
        if frontier.is_empty() {
            break;
        }
        // Every pixel of a ring averages only colours known before the ring.
        let ring: Vec<(usize, Px)> = frontier
            .iter()
            .map(|&i| {
                let (mut sum, mut n) = ([0.0f32; 3], 0.0f32);
                for j in neighbours(i).filter(|&j| known[j]) {
                    sum = [sum[0] + c[j][0], sum[1] + c[j][1], sum[2] + c[j][2]];
                    n += 1.0;
                }
                (i, map(sum, |v| v / n))
            })
            .collect();
        for &(i, v) in &ring {
            c[i] = v;
            known[i] = true;
        }
        frontier.clear();
        for &(i, _) in &ring {
            for j in neighbours(i) {
                if !known[j] && !queued[j] {
                    queued[j] = true;
                    frontier.push(j);
                }
            }
        }
    }
}

fn cutout_settings(e: &GalleryEffect) -> cutout::Settings {
    cutout::Settings::new(e.get("numberOfLevels").round() as usize, e.get("edgeSimplicity"), e.get("edgeFidelity"))
}

/// `r` as the Cutout's own rectangle.
fn cutout_rect(r: Rect) -> cutout::Rect {
    cutout::Rect::new(r.x0, r.y0, r.x1, r.y1)
}
/// Halftone Pattern's screen spacing in pixels (about 3.5 at Size 1, 25.5 at 12).
fn halftone_cell(e: &GalleryEffect) -> f32 {
    1.5 + 2.0 * e.get("size").clamp(1.0, 12.0)
}
/// The round-dot spot function `(cos 2πu + cos 2πv) / 2` sampled over a cell and sorted: a
/// value's rank among them is the share of the cell below it, which makes the thresholds even.
fn halftone_dot_ranks() -> &'static [f32] {
    static RANKS: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
    RANKS.get_or_init(|| {
        const N: usize = 128;
        let mut v: Vec<f32> = (0..N * N)
            .map(|i| {
                let (u, w) = (((i % N) as f32 + 0.5) / N as f32, ((i / N) as f32 + 0.5) / N as f32);
                ((2.0 * PI * u).cos() + (2.0 * PI * w).cos()) / 2.0
            })
            .collect();
        v.sort_by(f32::total_cmp);
        v
    })
}
/// For each tone (0 = paper … 1 = solid ink, 256 steps), the level `τ` at which the soft
/// threshold `clamp(0.5 + (τ − s) · gain)` over evenly spread thresholds `s` inks exactly that
/// share of a cell on average.
fn halftone_offsets(gain: f32) -> Vec<f32> {
    let half = 0.5 / gain.max(1e-3);
    // Average ink over s in [0, 1] for level τ: 1 below τ − half, a ramp to 0 at τ + half.
    let cover = |tau: f32| {
        let (a, z) = (tau - half, tau + half);
        let solid = a.clamp(0.0, 1.0);
        let (r0, r1) = (a.clamp(0.0, 1.0), z.clamp(0.0, 1.0));
        let ramp = if r1 > r0 { (0.5 + tau * gain) * (r1 - r0) - 0.5 * gain * (r1 * r1 - r0 * r0) } else { 0.0 };
        solid + ramp
    };
    (0..256)
        .map(|i| {
            let target = i as f32 / 255.0;
            let (mut lo, mut hi) = (-half - 1.0, 1.0 + half + 1.0);
            for _ in 0..40 {
                let mid = (lo + hi) / 2.0;
                if cover(mid) < target { lo = mid } else { hi = mid }
            }
            match i {
                0 => -half - 1.0,
                255 => 1.0 + half + 1.0,
                _ => (lo + hi) / 2.0,
            }
        })
        .collect()
}
fn underpainting_spread(e: &GalleryEffect) -> f32 {
    1.65 + 0.21 * e.get("textureCoverage")
}

fn daubs_radius(e: &GalleryEffect) -> usize {
    let wide = matches!(e.choice("brushType"), "wideSharp" | "wideBlurry");
    let r = e.get("brushSize") / 2.0 * if wide { 1.5 } else { 1.0 };
    r.max(1.0) as usize
}
fn plastic_sigma(e: &GalleryEffect) -> f32 {
    0.4 + (15.0 - e.get("detail")) * 0.3 + e.get("smoothness") * 0.12
}

/// The sheen's blur at Smoothness 1, the narrowest.
const PLASTIC_SPREAD_MIN: f32 = 13.6;

fn plastic_spread(e: &GalleryEffect) -> f32 {
    12.0 + e.get("smoothness") * 1.6
}

fn watercolor_radius(e: &GalleryEffect) -> usize {
    // Half-width of the pigment rim, from one pixel at Detail 14 to five at 1.
    let radius = 2.0 + (9.0 - e.get("brushDetail")) * 0.375;
    (radius.max(1.0) + (e.get("texture") - 1.0) * 0.5).round() as usize
}
fn fresco_sigma(e: &GalleryEffect) -> f32 {
    0.55 + e.get("brushSize").clamp(0.0, 10.0) * 0.25 + (10.0 - e.get("brushDetail").clamp(0.0, 10.0)) * 0.045
}
/// Water Paper's fiber length within its parameter range (3..=50): raw gallery values bypass the
/// setter's clamp, and the reach estimate and the blur radius must agree on one bounded value.
fn fiber_length(e: &GalleryEffect) -> f32 {
    e.get("fiberLength").clamp(3.0, 50.0)
}

fn basrelief_sigma(e: &GalleryEffect) -> f32 {
    0.3 + e.get("smoothness") * 0.5 + (15.0 - e.get("detail")) * 0.12
}
/// Patchwork's square size in whole pixels, grid line included.
fn patch_size(e: &GalleryEffect) -> f32 {
    e.get("squareSize").round() + 5.0
}
/// What preparing a stack with a Cutout or Dark Strokes holds beyond the source read: the table of
/// square averages of its largest Patchwork before the last global effect, and the whole-image
/// working-buffer peak of Dark Strokes (`win.c`, luminance plane `l`, and RGB clone `a` held
/// together) when any Dark Strokes runs during preparation. Patchwork reads the source alpha in
/// place, so it adds no plane.
pub(crate) fn preparation_bytes(effects: &[GalleryEffect], w: u64, h: u64) -> u64 {
    let Some(last) = effects.iter().rposition(|e| matches!(e.filter, F::Cutout | F::DarkStrokes)) else { return 0 };
    let before = effects.get(..last).unwrap_or_default();
    // A window starts and ends inside a square, so it touches up to two more squares than it spans.
    let table = |e: &GalleryEffect| {
        let size = patch_size(&e.clamped()) as u64;
        (w / size + 2).saturating_mul(h / size + 2).saturating_mul(std::mem::size_of::<Px>() as u64)
    };
    let patchwork = before.iter().filter(|e| e.filter == F::Patchwork).map(table).max().unwrap_or(0);
    let dark_strokes = if effects.get(..=last).unwrap_or_default().iter().any(|e| e.filter == F::DarkStrokes) {
        w.saturating_mul(h).saturating_mul((2 * std::mem::size_of::<Px>() + std::mem::size_of::<f32>()) as u64)
    } else {
        0
    };
    patchwork.max(dark_strokes)
}
/// The average colour of each Patchwork square that touches the window, row by row, with the
/// column and row of the first square and the number of columns. A square cut by the edge of
/// `bounds` averages only the part inside it. Pixels count by the alpha of `alpha` (the source,
/// when it has an alpha channel), so the hidden colour of transparent ones stays out, unless the
/// whole square is transparent.
fn patch_averages(win: &Win, alpha: Option<&Image>, bounds: Rect, size: i32) -> (Vec<Px>, i32, i32, usize) {
    let (bx0, by0) = (win.r.x0.div_euclid(size), win.r.y0.div_euclid(size));
    let (bx1, by1) = ((win.r.x1 - 1).div_euclid(size), (win.r.y1 - 1).div_euclid(size));
    // The edges of square `b` along an axis, held to the window's `lo..hi`; a window near the end of
    // the `i32` range has squares whose far edge does not fit, so the arithmetic is widened.
    let span = |b: i32, lo: i32, hi: i32| {
        let s = i64::from(size);
        let (a, z) = ((i64::from(b) * s).max(i64::from(lo)), ((i64::from(b) + 1) * s).min(i64::from(hi)));
        (a as i32, z as i32)
    };
    let mut avg = Vec::new();
    for by in by0..=by1 {
        for bx in bx0..=bx1 {
            let ((x0, x1), (y0, y1)) = (span(bx, win.r.x0, win.r.x1), span(by, win.r.y0, win.r.y1));
            let cell = Rect::new(x0, y0, x1, y1);
            let inside = cell.intersect(&bounds);
            let area = if inside.width() > 0 && inside.height() > 0 { inside } else { cell };
            let (mut sum, mut plain, mut weight) = ([0.0f32; 3], [0.0f32; 3], 0.0f32);
            for y in area.y0..area.y1 {
                for x in area.x0..area.x1 {
                    let p = win.at(x, y);
                    let a = alpha.map_or(1.0, |src| clamp01(src.get(x, y, src.ch - 1)));
                    plain = [plain[0] + p[0], plain[1] + p[1], plain[2] + p[2]];
                    // A transparent pixel holds no visible colour, and whatever it stores (even NaN or
                    // infinity) must not reach the sum: zero times either is not zero.
                    if a > 0.0 {
                        sum = [sum[0] + p[0] * a, sum[1] + p[1] * a, sum[2] + p[2] * a];
                        weight += a;
                    }
                }
            }
            let n = (area.width() as f32 * area.height() as f32).max(1.0);
            avg.push(if weight > 0.0 { map(sum, |v| v / weight) } else { map(plain, |v| v / n) });
        }
    }
    (avg, bx0, by0, (bx1 - bx0 + 1) as usize)
}
/// Patchwork's brightening: a smooth lift of the largest channel that all three channels
/// follow, so the hue stays. Black is slightly lifted and white stays nearly white.
fn patch_lift(p: Px) -> Px {
    let top = clamp01(p[0].max(p[1]).max(p[2]));
    let lifted = 0.05 + 0.94 * (1.0 - (1.0 - top).powf(1.8));
    if top > 0.0 { map(p, |v| v * lifted / top) } else { grey(lifted) }
}
/// Stained Glass's spacing between cell points: about 26 px at Cell Size 10, then growing much
/// faster above 32 so that a small picture is down to a cell or two at 50.
fn glass_cell(e: &GalleryEffect) -> f32 {
    let s = e.get("cellSize");
    3.0 + 2.3 * s + 0.9 * (s - 32.0).max(0.0).powi(2)
}
/// Half the width of the border between two cells, which is also the width of the frame.
fn glass_border(thickness: f32) -> f32 {
    thickness * (0.3 + 0.01 * thickness)
}
/// A cell's colour: the largest channel is moved 1.25 times as far from middle gray, and the
/// other channels are scaled with it, so the hue stays.
fn glass_colour(p: Px) -> Px {
    let m = p[0].max(p[1]).max(p[2]);
    if m <= 0.0 {
        return p;
    }
    let mid = 128.0 / 255.0;
    let k = clamp01(mid + 1.25 * (m - mid)) / m;
    map(p, |v| v * k)
}
/// The cell under `(x, y)`, in [`voronoi`]'s form: `d2 - d1` is twice the distance to the nearest
/// border between cells or edge of `frame`, and the point is the cell's.
fn glass_at(x: f32, y: f32, cell: f32, seed: u32, frame: Rect) -> (f32, f32, (f32, f32)) {
    let (d1, _, p) = voronoi(x, y, cell, seed);
    let (cx, cy) = ((p.0 / cell).floor() as i32, (p.1 / cell).floor() as i32);
    let mut edge = frame_distance(x, y, frame);
    for j in -2..=2 {
        for i in -2..=2 {
            if i == 0 && j == 0 {
                continue;
            }
            let q = cell_point(cx + i, cy + j, cell, seed, (0.0, 0.0));
            let apart = ((q.0 - p.0).powi(2) + (q.1 - p.1).powi(2)).sqrt().max(1e-3);
            // Distance to the line halfway between the two cell points.
            let d = ((q.0 - x).powi(2) + (q.1 - y).powi(2) - d1 * d1) / (2.0 * apart);
            edge = edge.min(d.max(0.0));
        }
    }
    (0.0, 2.0 * edge, p)
}
/// Distance from a point inside `r` to the nearest side of `r`; infinite outside it.
fn frame_distance(x: f32, y: f32, r: Rect) -> f32 {
    let d = (x - r.x0 as f32).min(r.x1 as f32 - x).min(y - r.y0 as f32).min(r.y1 as f32 - y);
    if d > 0.0 { d } else { f32::INFINITY }
}

/// Total reach of a stack of effects.
pub(crate) fn reach(effects: &[GalleryEffect]) -> i32 {
    effects.iter().map(effect_reach).fold(0, i32::saturating_add)
}

/// Whether the effect leaves every pixel as it is (Rough Pastels without Relief).
fn changes_nothing(e: &GalleryEffect) -> bool {
    e.filter == F::RoughPastels && e.get("relief") == 0.0
}

/// Runs a stack of effects over `out` (the source covers `out` grown by [`reach`]).
pub(crate) fn run(effects: &[GalleryEffect], src: &Image, out: Rect, ctx: &Ctx) -> Vec<f32> {
    let n = src.ch;
    let r = src.rect;
    let (w, h) = (r.width() as usize, r.height() as usize);
    // The reach that sized `src` comes from the clamped values, so the pixels must use them too.
    // An effect that changes nothing is left out, so a stack of them returns the source as it is
    // (`finish` would clamp the colour of a float document).
    let effects: Vec<GalleryEffect> = effects.iter().map(GalleryEffect::clamped).filter(|e| !changes_nothing(e)).collect();
    if effects.is_empty() || w == 0 || h == 0 {
        return src.crop(out);
    }
    let mut win = Win { r, w, h, c: src.data.chunks_exact(n).map(|px| rgb(rgba(ctx, px))).collect() };
    let alpha = ctx.alpha.then_some(src);
    let hidden = hidden_mask(src, r, ctx);
    let cover = glow_cover(&effects, src, r, ctx);
    for e in &effects {
        apply(e, &mut win, &hidden, ctx, alpha, cover.as_deref());
    }
    finish(&win, src, out, ctx)
}

/// Whether a stack needs the whole image at once (Cutout traces it; Dark Strokes reads its tone
/// shares from the whole layer).
pub(crate) fn is_global(effects: &[GalleryEffect]) -> bool {
    effects.iter().any(|e| matches!(e.filter, F::Cutout | F::DarkStrokes))
}

/// A stack with a Cutout or Dark Strokes, prepared once for all tiles over the whole image: up to
/// the last global effect it computes any Cutout trace and each Dark Strokes' `(black, white)` tone
/// points. When the last global effect is a Dark Strokes, the whole-image pixels after it are kept and
/// each tile only crops them and runs the effects after it. When it is a Cutout, each tile fills in from
/// that Cutout's trace and runs the rest.
pub(crate) struct Prepared {
    traced: Option<cutout::Traced>,
    /// The whole image after the last global effect, when that is a Dark Strokes.
    whole: Option<Vec<Px>>,
    rest: Vec<GalleryEffect>,
    dark_points: Vec<Option<(f32, f32)>>,
}

impl Prepared {
    /// `None` for a stack with no global effect (it runs tile by tile as usual).
    pub(crate) fn new(effects: &[GalleryEffect], src: &Image, ctx: &Ctx) -> Option<Prepared> {
        // Held to the declared ranges once here (see `run`), so prepared values and tiles agree.
        let effects: Vec<GalleryEffect> = effects.iter().map(GalleryEffect::clamped).collect();
        let last_global = effects.iter().rposition(|e| matches!(e.filter, F::Cutout | F::DarkStrokes))?;
        let last_cutout = effects.iter().rposition(|e| e.filter == F::Cutout);
        let r = src.rect;
        let (w, h) = (r.width() as usize, r.height() as usize);
        let mut win = Win { r, w, h, c: src.data.chunks_exact(src.ch).map(|px| rgb(rgba(ctx, px))).collect() };
        let alpha = ctx.alpha.then_some(src);
        let hidden = hidden_mask(src, r, ctx);
        let prefix = effects.get(..=last_global).unwrap_or_default();
        let cover = glow_cover(prefix, src, r, ctx);
        let mut traced = None;
        let mut all_dark_points = vec![None; effects.len()];
        for (i, e) in prefix.iter().enumerate() {
            match e.filter {
                F::Cutout => {
                    let t = cutout::trace(&win.c, cutout_rect(r), &cutout_settings(e));
                    if i < last_global {
                        win.c = t.render(cutout_rect(r));
                    }
                    traced = Some(t);
                }
                F::DarkStrokes => {
                    dark_strokes_strokes(e, &mut win);
                    let pts = dark_strokes_points(&win.c, &hidden, e);
                    all_dark_points[i] = Some(pts);
                    // The last one stretches the kept plane too, so the tiles start after it.
                    dark_strokes_stretch(&mut win.c, pts);
                }
                _ => apply(e, &mut win, &hidden, ctx, alpha, cover.as_deref()),
            }
        }
        if effects.get(last_global).is_some_and(|e| e.filter == F::DarkStrokes) {
            // No global effect follows, so the tiles need no tone points.
            let rest = effects.get(last_global + 1..).unwrap_or_default().to_vec();
            let dark_points = vec![None; rest.len()];
            return Some(Prepared { traced: None, whole: Some(win.c), rest, dark_points });
        }
        let start = last_cutout.map_or(0, |c| c + 1);
        Some(Prepared {
            traced,
            whole: None,
            rest: effects.get(start..).unwrap_or_default().to_vec(),
            dark_points: all_dark_points.get(start..).unwrap_or_default().to_vec(),
        })
    }

    /// The stack's result over `out` (`src` is the image it was prepared from).
    pub(crate) fn run(&self, src: &Image, out: Rect, ctx: &Ctx) -> Vec<f32> {
        let r = out.inflate(reach(&self.rest)).intersect(&src.rect);
        let (w, h) = (r.width() as usize, r.height() as usize);
        if w == 0 || h == 0 {
            return src.crop(out);
        }
        let pixels = match (&self.whole, &self.traced) {
            (Some(whole), _) => {
                // The kept plane covers `src.rect`, row by row.
                let sw = src.rect.width() as usize;
                let (x0, x1) = ((r.x0 - src.rect.x0) as usize, (r.x1 - src.rect.x0) as usize);
                (r.y0..r.y1)
                    .flat_map(|y| {
                        let row = (y - src.rect.y0) as usize * sw;
                        whole.get(row + x0..row + x1).unwrap_or_default().iter().copied()
                    })
                    .collect()
            }
            (None, Some(traced)) => traced.render(cutout_rect(r)),
            (None, None) => src.crop(r).chunks_exact(src.ch).map(|px| rgb(rgba(ctx, px))).collect(),
        };
        let mut win = Win { r, w, h, c: pixels };
        let alpha = ctx.alpha.then_some(src);
        let hidden = hidden_mask(src, r, ctx);
        let cover = glow_cover(&self.rest, src, r, ctx);
        for (e, pts) in self.rest.iter().zip(&self.dark_points) {
            if e.filter == F::DarkStrokes {
                apply_dark_strokes(e, &mut win, &hidden, *pts);
            } else {
                apply(e, &mut win, &hidden, ctx, alpha, cover.as_deref());
            }
        }
        finish(&win, src, out, ctx)
    }
}

/// `out` of the source with its colour from `win` (alpha kept).
fn finish(win: &Win, src: &Image, out: Rect, ctx: &Ctx) -> Vec<f32> {
    let n = src.ch;
    let mut res = src.crop(out);
    let ow = out.width() as usize;
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = (out.x0 + (i % ow) as i32, out.y0 + (i / ow) as i32);
        let a = if ctx.alpha { px[n - 1] } else { 1.0 };
        let c = win.at(x, y);
        set_rgba(ctx, px, [clamp01(c[0]), clamp01(c[1]), clamp01(c[2]), a]);
        if ctx.alpha {
            px[n - 1] = a;
        }
    }
    res
}

/// The alpha of the pixels in `r`, which Diffuse Glow and the black-on-white Neon Glow need: the colour stored in a transparent
/// pixel must not glow into the others. `None` if there is no such effect or everything is opaque.
fn glow_cover(effects: &[GalleryEffect], src: &Image, r: Rect, ctx: &Ctx) -> Option<Vec<f32>> {
    let needs_cover = |e: &GalleryEffect| e.filter == F::DiffuseGlow || (e.filter == F::NeonGlow && neon_glow_black_on_white(e));
    if !ctx.alpha || !effects.iter().any(needs_cover) {
        return None;
    }
    // An alpha that is no number counts as transparent: the running sums of the blur would carry it on.
    let alpha = |a: f32| if a > 0.0 { a.min(1.0) } else { 0.0 };
    let cover: Vec<f32> = (r.y0..r.y1).flat_map(|y| (r.x0..r.x1).map(move |x| alpha(src.get(x, y, src.ch - 1)))).collect();
    cover.iter().any(|a| *a < 1.0).then_some(cover)
}

/// Applies one gallery effect to the working window in place, whose alpha is `cover` (see [`glow_cover`]). Each category
/// handles its own filters and reports whether the effect was one of them. Watercolor alone
/// needs `hidden` (fully transparent pixels), so it is applied here.
fn apply(e: &GalleryEffect, win: &mut Win, hidden: &[bool], ctx: &Ctx, alpha: Option<&Image>, cover: Option<&[f32]>) {
    if e.filter == F::Watercolor {
        apply_watercolor(e, win, hidden);
        return;
    }
    let handled = apply_artistic(e, win, hidden, cover)
        || apply_brush_strokes(e, win, hidden)
        || apply_distort(e, win, cover)
        || apply_sketch(e, win, hidden, ctx)
        || apply_stylize_texture(e, win, hidden, ctx, alpha);
    debug_assert!(handled, "every gallery filter belongs to a category");
}

/// The tones Neon Glow compares stay between black and 1000, as Diffuse Glow's do: a 32-bit pixel can hold any finite value,
/// and beside an extreme one the running sums of the blur would lose the small values, so the edge would depend on the tile.
const NEON_GLOW_TONE_MAX: f32 = 1e3;

fn apply_neon_glow(e: &GalleryEffect, win: &mut Win, cover: Option<&[f32]>) {
    let (w, h) = (win.w, win.h);
    let (fg, bg) = (rgb(e.foreground), rgb(e.background));
    let size = e.get("glowSize");
    let br = e.get("glowBrightness") / 50.0;
    let glow = rgb(e.color);
    let black_on_white = neon_glow_black_on_white(e);
    let sigma = neon_glow_sigma(size, black_on_white);
    if !black_on_white {
        // Other foreground/background pairs keep the original luminance mix and screen blend.
        let l = win.lum();
        let mut m: Vec<f32> = if size >= 0.0 { l.clone() } else { l.iter().map(|v| 1.0 - v).collect() };
        blur1(&mut m, w, h, sigma);
        for i in 0..win.c.len() {
            let base = mix(fg, bg, l[i]);
            let k = clamp01(m[i] * 1.2) * br * 2.0;
            win.c[i] = [0, 1, 2].map(|c| 1.0 - (1.0 - base[c]) * (1.0 - clamp01(glow[c] * k)));
        }
    } else if br <= 0.0 {
        win.c.fill(fg);
    } else {
        // A plain mean treats every hue alike. Sum in f64 so finite F32 channels cannot overflow.
        let avg: Vec<f32> = win
            .c
            .iter()
            .map(|p| {
                let v = ((f64::from(p[0]) + f64::from(p[1]) + f64::from(p[2])) / 3.0) as f32;
                if v.is_finite() { v.clamp(0.0, NEON_GLOW_TONE_MAX) } else { 0.0 }
            })
            .collect();
        let blurred = if sigma > 0.0 {
            // Each pixel counts as much as its alpha, so the colour hidden in a transparent one is no edge.
            let mut m = avg.clone();
            blur_covered(&mut m, cover, (w, h), sigma);
            Some(m)
        } else {
            None
        };
        let cut = 0.22 + 0.56 * br;
        let fade_span = (1.0 - cut).max(0.05);
        let flat_amp = (br / 0.20).clamp(0.0, 1.0);
        let edge_gain = 1.0 + 2.85 * br;
        for i in 0..win.c.len() {
            let v = avg[i];
            let edge = match &blurred {
                Some(m) if size > 0.0 => (v - m[i]).max(0.0),
                Some(m) => (m[i] - v).max(0.0),
                None => 0.0,
            };
            let t_fade = ((v - cut) / fade_span).clamp(0.0, 1.0);
            let neut_w = v * (1.0 - t_fade) * flat_amp;
            let flat_tint = 0.31 * (1.0 - br) * (((v - 0.25) / 0.75).clamp(0.0, 1.0) * PI).sin().max(0.0).powf(1.1) * flat_amp;
            let edge_h = edge * edge_gain;
            let e_glow = clamp01(edge_h);
            let e_white = clamp01((edge_h - 0.32) / 0.68).powf(1.25);

            let base = mix(fg, bg, neut_w);
            let out = [0, 1, 2].map(|c| clamp01(base[c] + glow[c] * flat_tint));
            let edge_col = mix([glow[0] * e_glow, glow[1] * e_glow, glow[2] * e_glow], bg, e_white);
            win.c[i] = [0, 1, 2].map(|c| clamp01(1.0 - (1.0 - out[c]) * (1.0 - edge_col[c])));
        }
    }
}

/// Artistic filters: the painterly looks of the gallery.
fn apply_artistic(e: &GalleryEffect, win: &mut Win, hidden: &[bool], cover: Option<&[f32]>) -> bool {
    let g = |k: &str| e.get(k);
    let (w, h) = (win.w, win.h);
    let bg = rgb(e.background);
    match e.filter {
        F::ColoredPencil => {
            let width = g("pencilWidth");
            let pressure = 1.0 - (1.0 - g("strokePressure") / 15.0).powi(4);
            // White paper spans black to white. A tinted Background keeps the earlier 70% to 100% range.
            // A Background that rounds to 8-bit white counts as white, as a sampled Lab white is a hair below 1.0.
            let brightness = g("paperBrightness") / 50.0;
            let white = bg.iter().all(|v| (v * 255.0).round() == 255.0);
            let paper = if white { grey(brightness) } else { map(bg, |v| v * (0.7 + 0.3 * brightness)) };
            if pressure == 0.0 {
                win.c.fill(paper);
                return true;
            }
            // Compare each colour with the area under the pencil so even equal-luma colours can differ.
            // Bound the samples and replace non-finite ones before they reach the blur's running sums.
            // Fully transparent pixels stay out of the average: their stored colour is invisible, so the
            // blur weighs each colour by whether its pixel is visible and divides that weight out again.
            let bound = |v: f32| v.clamp(-1e3, 1e3);
            let is_hidden = |i: usize| hidden.get(i) == Some(&true);
            let sample = |v: f32| if v.is_finite() { bound(v) } else { 0.0 };
            let mut average: Vec<[f32; 4]> =
                win.c.iter().enumerate().map(|(i, p)| if is_hidden(i) { [0.0; 4] } else { [sample(p[0]), sample(p[1]), sample(p[2]), 1.0] }).collect();
            box_blur_n(average.as_flattened_mut(), w, h, 4, pencil_radius(e));
            let ink = pressure * (width / 4.0).min(1.0).powi(3);
            let length = 5.0 + width.sqrt() * 6.0;
            let weight = 0.5 + width.sqrt() * 0.5;
            for (i, seen) in average.into_iter().enumerate() {
                if is_hidden(i) {
                    win.c[i] = paper;
                    continue;
                }
                let colour = win.c[i];
                // A visible pixel always sees itself, so the weight is above zero.
                let near = if seen[3] > 0.0 { [seen[0] / seen[3], seen[1] / seen[3], seen[2] / seen[3]] } else { [0.0; 3] };
                // Compare in the same range so capping the average leaves flat HDR areas flat.
                let delta = (0..3).map(|k| (bound(colour[k]) - near[k]).abs()).fold(0.0, f32::max);
                let edge = smoothstep(0.008, 0.12, delta);
                if edge == 0.0 {
                    win.c[i] = paper;
                    continue;
                }
                let (x, y) = win.xy(i);
                let down = strokes(x, y, (1, 1), length, weight, 11);
                let up = strokes(x, y, (1, -1), length, weight, 12);
                let hatch = smoothstep(0.29, 0.68, down.max(up));
                win.c[i] = mix(paper, colour, ink * edge * hatch);
            }
        }
        F::Cutout => win.c = cutout::trace(&win.c, cutout_rect(win.r), &cutout_settings(e)).render(cutout_rect(win.r)),
        F::DryBrush => {
            kuwahara(win, 1 + g("brushSize") as usize);
            unsharp(win, 1.0, 0.5);
            let levels = 3.0 + g("brushDetail");
            let amp = 0.02 + (g("texture") - 1.0) * 0.05;
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                let n = (hash01(x, y, 0, 21) - 0.5) * amp;
                win.c[i] = map(win.c[i], |v| posterize(v, levels) * 0.6 + v * 0.4 + n);
            }
        }
        F::Fresco => {
            // Fresco lays dark contour strokes along brightness edges while leaving flat areas
            // and gentle gradients untouched (#28465).
            let size = g("brushSize").clamp(0.0, 10.0);
            let detail = g("brushDetail").clamp(0.0, 10.0);
            let tex = ((g("texture").clamp(1.0, 3.0) - 1.0) * 0.5).clamp(0.0, 1.0);
            let unit = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
            let b: Vec<f32> = win.c.iter().map(|p| unit(p[0]).max(unit(p[1])).max(unit(p[2]))).collect();
            let mut edge = grad_mag(&b, w, h);
            // The colour stored under full transparency is not part of the picture: an edge whose
            // Sobel window touches such a pixel is no contour, so two layers that look alike render alike.
            if hidden.contains(&true) {
                let touches_hidden = |i: usize| {
                    let (x, y) = (i % w, i / w);
                    (y.saturating_sub(1)..(y + 2).min(h)).any(|ny| (x.saturating_sub(1)..(x + 2).min(w)).any(|nx| hidden.get(ny * w + nx) == Some(&true)))
                };
                for (i, v) in edge.iter_mut().enumerate() {
                    if touches_hidden(i) {
                        *v = 0.0;
                    }
                }
            }
            let thresh = 0.025 + detail * 0.004;
            let mut spread: Vec<f32> = edge.iter().map(|&v| smoothstep(thresh, thresh + 0.06, v)).collect();
            blur1(&mut spread, w, h, fresco_sigma(e));
            let gain = 1.0 + size * 0.16 + (10.0 - detail) * 0.045;
            let lo = 0.04 + tex * 0.42;
            let hi = 1.08 - tex * 0.48;
            for i in 0..win.c.len() {
                let s = spread[i] * gain;
                if s <= 0.0 {
                    continue;
                }
                let (x, y) = win.xy(i);
                let orn = fbm(x as f32 / 3.0, y as f32 / 3.0, 23) - 0.5;
                let ink = smoothstep(lo, hi, s * (1.0 + orn * (0.15 + 1.05 * tex)));
                let dark = 1.0 - ink * 0.9;
                win.c[i] = map(win.c[i], |v| v * dark);
            }
        }
        F::FilmGrain => {
            let grain = g("grain") / 20.0;
            let (area, inten) = (g("highlightArea"), g("intensity"));
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                // Grain 20 leaves only noise, and at 4 a fifth of every tone is noise, as strong on black as on gray (#28464).
                let v = brightness(&win.c[i]);
                let grainy = with_brightness(win.c[i], v + (hash01(x, y, 0, 31) - v) * grain);
                win.c[i] = highlights(grainy, v, area, inten);
            }
        }
        F::NeonGlow => apply_neon_glow(e, win, cover),
        F::PaintDaubs => {
            let ty = e.choice("brushType");
            kuwahara(win, daubs_radius(e));
            let sharp = g("sharpness") / 40.0;
            match ty {
                "wideBlurry" => blur3(&mut win.c, w, h, 1.5),
                "wideSharp" => unsharp(win, 1.5, sharp * 4.0),
                _ => unsharp(win, 1.2, sharp * 2.5),
            }
            if matches!(ty, "lightRough" | "darkRough" | "sparkle") {
                let edges = if ty == "sparkle" { grad_mag(&win.lum(), w, h) } else { Vec::new() };
                for i in 0..win.c.len() {
                    let (x, y) = win.xy(i);
                    let n = fbm(x as f32 / 2.0, y as f32 / 2.0, 41) - 0.5;
                    win.c[i] = match ty {
                        "lightRough" => map(win.c[i], |v| v + n.max(0.0) * 0.35),
                        "darkRough" => map(win.c[i], |v| v * (1.0 - n.max(0.0) * 0.7)),
                        _ => map(win.c[i], |v| v + clamp01(edges[i] * 4.0) * smoothstep(0.75, 0.95, hash01(x, y, 0, 42)) * 0.8),
                    };
                }
            }
        }
        F::PaletteKnife => {
            kuwahara(win, (g("strokeSize") / 3.0).max(1.0) as usize);
            let levels = 2.0 + g("strokeDetail") * 3.0;
            for p in &mut win.c {
                *p = map(*p, |v| posterize(v, levels) * 0.5 + v * 0.5);
            }
            blur3(&mut win.c, w, h, g("softness") * 0.5);
        }
        F::PlasticWrap => {
            let strength = g("highlightStrength") / 20.0;
            if strength == 0.0 {
                return true;
            }
            // Spread edge strength into flat areas. A gentle gradient on its own
            // should not light the entire surface.
            let mut height = win.lum();
            let mut edges = grad_mag(&height, w, h);
            for v in &mut edges {
                *v = (*v - 0.006).max(0.0);
            }
            blur1(&mut edges, w, h, plastic_spread(e));
            let broaden = plastic_spread(e) / PLASTIC_SPREAD_MIN;

            // The smaller relief supplies the sharp, directional rim.
            let sigma = plastic_sigma(e);
            blur1(&mut height, w, h, sigma);
            let (gx, gy) = sobel(&height, w, h);
            let hv = normalize3([-0.25, -0.35, 1.0]);
            let detail = g("detail") / 16.0;
            let smooth = (g("smoothness") - 1.0) / 14.0;
            // Closely spaced edges reflect together most at intermediate Detail.
            // At either extreme the individual highlights are too narrow or too broad.
            let reflection = (1.0 - (1.0 - smooth).powi(3)) * detail * (1.0 - detail) * 4.5;
            for (i, p) in win.c.iter_mut().enumerate() {
                let n = normalize3([-12.0 * gx[i], -12.0 * gy[i], 1.0]);
                let ndh = (n[0] * hv[0] + n[1] * hv[1] + n[2] * hv[2]).max(0.0);
                let rim = smoothstep(0.01, 0.3, 1.0 - n[2]) * (ndh.powi(24) - 0.3);

                // Let the rim take over from the broad sheen on a slope.
                let slope = (gx[i] * gx[i] + gy[i] * gy[i]).sqrt();
                // A wider blur lowers the peak of a long edge in proportion to its width and
                // of a small patch, whose strength spreads over both axes, with the square of
                // it. Compare the blurred strength scaled back to the narrowest blur's width.
                let spread = smoothstep(0.0006, 0.005, edges[i] * broaden * broaden) * (1.0 - 0.75 * smoothstep(0.002, 0.004, slope));
                let dense = smoothstep(0.025, 0.12, edges[i]);
                let weight = spread * (1.0 - dense) + reflection * dense;
                let [r, g, b] = *p;
                // Reflect a neutral light so the brightest channel can dim as the others rise.
                let mid = 0.5 * (r.max(g).max(b) + r.min(g).min(b));
                let light = 0.38 + 0.44 * clamp01(mid);
                let light = light + dense * (0.63 + 0.24 * smooth - light);
                *p = map(*p, |v| v + strength * (0.6 * weight * (light - v) + rim * (1.0 - 0.8 * dense)));
            }
        }
        F::PosterEdges => {
            let thickness = g("edgeThickness");
            let gain = (5.4 + 2.4 * g("edgeIntensity")) / (1.0 + 0.1 * thickness);
            let step = 128.0 / g("posterization").exp2();
            let mut local: Vec<_> = win.c.iter().map(brightness).collect();
            let mut wide = local.clone();
            // Quantise the strongest channel in steps of 128, 64, ... 2
            // levels, keeping the other channels in proportion. The rounded
            // tone map is softened by one pixel, so band interiors stay on one
            // level and only the transitions between bands blend.
            let mut band: Vec<_> = local.iter().map(|&v| clamp01((v * 255.0 / step).round() * step / 255.0)).collect();
            box_blur_n(&mut band, w, h, 1, 1);
            // Only pixels darker than their wider surroundings get ink, so a
            // ramp stays clean.
            box_blur_n(&mut local, w, h, 1, 1);
            blur1(&mut wide, w, h, 0.6 + thickness * 0.6);
            box_blur_n(&mut wide, w, h, 1, 2);
            for (i, p) in win.c.iter_mut().enumerate() {
                let ink = clamp01((wide[i] - local[i] - 0.007) * gain);
                *p = with_brightness(*p, band[i] * (1.0 - ink));
            }
        }
        F::RoughPastels => rough_pastels(e, win),
        F::SmudgeStick => {
            let length = g("strokeLength");
            let (area, inten) = (g("highlightArea"), g("intensity"));
            // The colour stored under transparency must not darken the visible edge.
            bleed_into_hidden(&mut win.c, hidden, w, h, smudge_stick_spread(e));
            let tones: Vec<_> = win.c.iter().map(brightness).collect();
            let origin = win.r;
            let extra = 0.8 * length.sqrt();
            par_rows(&mut win.c, w, 1, |y, row| {
                for (x, p) in row.iter_mut().enumerate() {
                    let (px, py) = (origin.x0 + x as i32, origin.y0 + y as i32);
                    // Far from the origin the noise lattice saturates and leaves its 0–1 range,
                    // so keep the streak inside it: the tip length stays within the tile margin.
                    let streak = clamp01(if length == 0.0 { hash01(px, py, 0, 59) } else { strokes(px, py, (1, 1), 1.5 * length, 0.7, 59) });
                    // Spread the darkest tone under the tip, retaining the hue
                    // at this pixel so neighbouring colours keep a crisp border.
                    let at = |x: usize, y: usize| tones[y * w + x];
                    let mut m = at(x, y).min(at((x + 1).min(w - 1), y)).min(at(x, (y + 1).min(h - 1)));
                    for d in 1..=2 {
                        m = m.min(at(x.saturating_sub(d), y)).min(at(x, y.saturating_sub(d)));
                    }
                    // Longer strokes pick up more of the dark tone above and
                    // to the left. Vary their tips along the same fine streaks.
                    let end = 2 + (extra * (1.0 - streak)).round() as usize;
                    for d in 1..=end {
                        m = m.min(at(x.saturating_sub(d), y.saturating_sub(d)));
                    }
                    let grain = 0.12 * streak.powi(3) * (1.0 - clamp01(m));
                    // The lift is steep, so on a gradient the few levels the tip reaches over must not
                    // lower it: the pixel's own tone counts where the tip found almost the same, and the
                    // spread tone where it found a real step, so a white pixel by black stays unlifted.
                    let own = at(x, y);
                    let same = smoothstep(24.0 / 255.0, 8.0 / 255.0, own - m);
                    let before = m + (own - m) * same;
                    *p = highlights(with_brightness(*p, m * 0.8275 + grain), before, area, inten);
                }
            });
        }
        F::Sponge => {
            kuwahara(win, 1 + g("brushSize") as usize);
            let def = g("definition") / 25.0;
            let sc = 1.5 + g("smoothness") * 0.5;
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                let s = fbm(x as f32 / sc, y as f32 / sc, 61);
                let hole = smoothstep(0.58, 0.75, s);
                win.c[i] = map(win.c[i], |v| clamp01((v - 0.5) * (1.0 + def * 0.6) + 0.5) * (1.0 - hole * def * 0.4));
            }
        }
        F::Underpainting => {
            // Coverage widens the soft border. Keep a narrower stroke at its centre
            // so that a large brush can carry light colours across dark detail.
            let spread = underpainting_spread(e);
            let size = g("brushSize") / 40.0;
            let mut stroke = win.c.clone();
            let mut wide = win.c.clone();
            blur3(&mut stroke, w, h, (2.15 - 1.5 * size).min(spread));
            blur3(&mut wide, w, h, spread);

            let kind = e.choice("texture");
            let stretch = if kind == "canvas" { 0.3 } else { 1.0 };
            let scale = g("scaling") / 100.0;
            let (lx, ly) = light_dir(e.choice("light"));
            let relief = g("relief") * (g("textureCoverage") / 16.0).min(1.0) * if e.flag("invert") { -1.0 } else { 1.0 };
            for i in 0..win.c.len() {
                let colour = win.c[i];
                let edge = (0..3).map(|k| (colour[k] - wide[i][k]).abs()).fold(0.0, f32::max);
                let mut paint = mix(stroke[i], wide[i], 0.4 - 0.16 * size * size);
                if size > 0.0 {
                    for (channel, &source) in paint.iter_mut().zip(&colour) {
                        *channel = clamp01(*channel + size * size * 0.42 * (source - *channel).abs());
                    }
                }
                // Sample along the light direction in document coordinates. On Canvas,
                // stretch the weave horizontally to give the streaks their length.
                if relief != 0.0 && edge > 0.0 {
                    let (x, y) = win.xy(i);
                    let at = |t: f32| texture(kind, (x as f32 + t * lx) * stretch, y as f32 + t * ly, scale);
                    let shade = (at(-1.0) - at(1.0)) * relief * edge * 0.11;
                    paint = map(paint, |v| clamp01(v + shade));
                }
                win.c[i] = paint;
            }
        }
        _ => return false,
    }
    true
}

/// Smoothness rounds the corners with a median, then Edge Width gives the width of
/// the rim on the smoothed outline. Both windows contribute to the tile reach.
fn accented_window(e: &GalleryEffect) -> (usize, usize) {
    let radius = ((e.get("smoothness") - 1.0) * 0.5).round() as usize;
    (radius, e.get("edgeWidth").round() as usize)
}

fn rough_pastels(e: &GalleryEffect, win: &mut Win) {
    let g = |k: &str| e.get(k);
    let (w, h) = (win.w, win.h);
    let relief = g("relief");
    if relief == 0.0 {
        return;
    }
    let len = g("strokeLength");
    let detail = g("strokeDetail");
    let kind = e.choice("texture");
    let scale = g("scaling") / 100.0;
    let (lx, ly) = light_dir(e.choice("light"));
    let gain = relief * 8.0 / (50.0 - relief).max(0.001);
    let sign = if e.flag("invert") { -1.0 } else { 1.0 };
    // The stroke source has a local origin: sampling by window-relative integers keeps the
    // colour independent of the tile position, even at huge document coordinates.
    let mut src = Win { r: Rect { x0: 0, y0: 0, x1: w as i32, y1: h as i32 }, w, h, c: win.c.clone() };
    line_blur3(&mut src.c, w, h, (1, -1), (len * 0.5).round() as usize);
    let gradients = grad_mag(&win.lum(), w, h);
    for (i, &gradient) in gradients.iter().enumerate() {
        let (x, y) = win.xy(i);
        // Only the side of a thread facing the light catches chalk. Relief
        // fills in the partly covered pixels without changing the pigment.
        let at = |d: f32| {
            let sample = |side: f32| texture(kind, x as f32 + d * lx - side * ly, y as f32 + d * ly + side * lx, scale);
            if kind == "canvas" {
                // Average over the two alternating strands of the weave.
                let half = 1.75 * scale;
                (sample(-half) + sample(half)) * 0.5
            } else {
                sample(0.0)
            }
        };
        let slope = sign * (at(-1.0) - at(1.0));
        if slope <= 0.0 {
            continue;
        }
        let mask = clamp01(slope * gain);
        // Stagger the strokes across the border even at zero length.
        let offset = (strokes(x, y, (1, -1), len + 1.0, 1.0, 51) - 0.5) * (2.0 + detail);
        let (lx0, ly0) = ((x - win.r.x0) as f32, (y - win.r.y0) as f32);
        let paint = src.sample(lx0 + 0.5 + offset, ly0 + 0.5 - offset);
        let colour = mix(win.c[i], paint, 0.44);
        // Detail deepens gradual transitions, leaving flat colours and hard steps alone.
        let shade = 0.021 * detail * gradient / (gradient + 0.001) * (1.0 - smoothstep(0.005, 0.12, gradient));
        let chalk = map(colour, |v| clamp01(v * 1.44 - 0.2 - shade));
        win.c[i] = mix(win.c[i], chalk, mask);
    }
}

/// Watercolor: a narrow wash plus darker pigment pooled at the borders between colours.
fn apply_watercolor(e: &GalleryEffect, win: &mut Win, hidden: &[bool]) {
    let g = |k: &str| e.get(k);
    let (w, h) = (win.w, win.h);
    // Keep the wash narrow enough to retain fine detail. Brush Detail and
    // Texture control how far the surrounding pigment can spread into it.
    let r = watercolor_radius(e);
    watercolor_wash(win, r.min(2), hidden);
    let wash = win.c.clone();
    let black = (g("shadowIntensity") - 1.0).max(0.0) / 9.0 * 0.99;
    par_rows(&mut win.c, w, 1, |y, row| {
        for (x, p) in row.iter_mut().enumerate() {
            let mut across = *p;
            let mut down = *p;
            let mut paint = *p;
            let centre = *p;
            let at = |i| {
                if hidden.get(i) == Some(&true) {
                    return centre;
                }
                let sample = wash[i];
                // At radius one, put the rim on the lighter side. Compare RGB
                // when luminance ties so either orientation makes the same choice.
                if r == 1 && (lum(&sample), sample) >= (lum(&centre), centre) { centre } else { sample }
            };
            for d in 1..=r {
                let left = at(y * w + x.saturating_sub(d));
                let right = at(y * w + (x + d).min(w - 1));
                let top = at(y.saturating_sub(d) * w + x);
                let bottom = at((y + d).min(h - 1) * w + x);
                for k in 0..3 {
                    across[k] = across[k].min(left[k]).min(right[k]);
                    down[k] = down[k].min(top[k]).min(bottom[k]);
                    // Cut back light corners where pigment comes from both axes.
                    if d == r.min(2) {
                        paint[k] = across[k].max(down[k]);
                    }
                }
            }
            // Overlapping dyes take the darker channel. Keep a plain black
            // and white boundary crisp instead of shrinking every highlight.
            let ink = [0, 1, 2].map(|k| across[k].min(down[k]));
            let loss = [0, 1, 2].map(|k| paint[k] - ink[k]);
            let colour = loss[0].max(loss[1]).max(loss[2]) - loss[0].min(loss[1]).min(loss[2]);
            let rim = smoothstep(0.0, 0.2, colour);
            paint = mix(paint, saturate(ink, 0.8), rim);
            // Set the black point by the brightest channel to preserve hue.
            let peak = paint[0].max(paint[1]).max(paint[2]);
            let gain = if peak > black { (peak - black) / ((1.0 - black) * peak) } else { 0.0 };
            *p = map(paint, |v| v * gain);
        }
    });
}

/// Brush Strokes filters.
fn apply_brush_strokes(e: &GalleryEffect, win: &mut Win, hidden: &[bool]) -> bool {
    let g = |k: &str| e.get(k);
    let (w, h) = (win.w, win.h);
    match e.filter {
        F::AccentedEdges => {
            let (radius, width) = accented_window(e);
            // Equal peaks make no edge, even where the hue changes. A median rounds
            // corners without spreading out a straight step or flattening a ramp.
            // The median reads `radius` pixels past every pixel of the window. A tile's
            // window already holds that margin as pixels no one outputs, but the window
            // may also end at the canvas edge (after a Cutout), so the edge pixels are
            // repeated into the margin and every pixel of the window gets its median.
            if w == 0 || h == 0 {
                return true;
            }
            // The padded image is in local coordinates, so that a window at the last
            // document coordinates (where `Rect::inflate` saturates) keeps its full margin.
            let (pw, ph) = (w + 2 * radius, h + 2 * radius);
            let padded = Rect::new(0, 0, pw as i32, ph as i32);
            let mut data = Vec::with_capacity(pw * ph);
            for y in 0..ph {
                let row = y.saturating_sub(radius).min(h - 1) * w;
                data.extend((0..pw).map(|x| brightness(&win.c[row + x.saturating_sub(radius).min(w - 1)])));
            }
            let peaks = Image { rect: padded, ch: 1, data };
            let inner = Rect::new(radius as i32, radius as i32, (radius + w) as i32, (radius + h) as i32);
            let smoothed = crate::noise::median(&peaks, inner, radius as f32, None);
            let ranges = window_range(smoothed.as_chunks::<1>().0, w, h, width);
            // A ramp rising one level per pixel gains about 7 levels at the default
            // width and brightness, 13 at full brightness (#28528).
            let gain = (g("edgeBrightness") - 25.0) * 0.25;
            for (p, [range]) in win.c.iter_mut().zip(ranges) {
                if range > 0.0 && gain != 0.0 {
                    // Brighter than white, as in a 32-bit picture, a rim never pulls the pixel down to white.
                    let own = brightness(p);
                    *p = with_brightness(*p, (own + gain * range).clamp(0.0, own.max(1.0)));
                }
            }
        }
        F::AngledStrokes => {
            // Light areas are painted in strokes going one way, dark areas the other way;
            // Direction Balance moves the split (0: all down-right, 100: all up-right).
            let len = g("strokeLength").max(3.0);
            let bal = g("directionBalance") / 100.0;
            let mut soft = win.c.clone();
            blur3(&mut soft, w, h, 0.8);
            let l: Vec<f32> = soft.iter().map(lum).collect();
            let src = Win { r: win.r, w, h, c: soft };
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                let k = smoothstep(1.0 - bal - 0.05, 1.0 - bal + 0.05, l[i]);
                let (down, _) = paint_stroke(&src, x, y, (1, 1), len, 2.0, 83);
                let (up, _) = paint_stroke(&src, x, y, (1, -1), len, 2.0, 84);
                let n = (strokes(x, y, (1, 1), len * 0.5, 0.7, 85) - 0.5) * (1.0 - k) + (strokes(x, y, (1, -1), len * 0.5, 0.7, 86) - 0.5) * k;
                win.c[i] = map(mix(down, up, k), |v| v + n * 0.1);
            }
            unsharp(win, 1.0, 0.2 + g("sharpness") / 10.0 * 2.3);
        }
        F::Crosshatch => {
            let r = (g("strokeLength") / 2.0) as usize;
            let extra = g("strength") - 1.0;
            let ink = 0.12 + 0.18 * extra;
            let src = win.c.clone();
            // The soft base stays local even when the hatch lines are long.
            blur3(&mut win.c, w, h, HATCH_SIGMA);
            let mut down = vec![[0.0; 3]; src.len()];
            par_rows2(&mut win.c, &mut down, w, |y, base, corners| {
                let (top, bottom) = (y.saturating_sub(1), (y + 1).min(h - 1));
                for x in 0..w {
                    let (left, right) = (x.saturating_sub(1), (x + 1).min(w - 1));
                    for c in 0..3 {
                        let at = |x: usize, y: usize| src[y * w + x][c];
                        let (a, b, d, e) = (at(left, y), at(right, y), at(x, top), at(x, bottom));
                        base[x][c] -= ink * (a.max(b).max(d).max(e) - a.min(b).min(d).min(e));
                        // A change in the horizontal gradient from top to bottom
                        // picks up corners but vanishes on a straight ramp.
                        let above = at(right, top) - at(left, top);
                        let below = at(right, bottom) - at(left, bottom);
                        corners[x][c] = 0.5 * (below - above);
                    }
                }
            });
            drop(src);
            let mut up = down.clone();
            // The corner signal is zero outside the image, so pad with zero: repeating
            // the edge pixel would let the gain amplify a band along the borders.
            line_blur_zero3(&mut down, w, h, (1, 1), r);
            line_blur_zero3(&mut up, w, h, (1, -1), r);
            // Extend opposite sides of the corner in opposite diagonals. Offset
            // the loss of contrast from averaging over a longer line.
            let gain = (0.55 + 0.1 * extra) * ((2 * r + 1) as f32).sqrt();
            for ((p, a), b) in win.c.iter_mut().zip(down).zip(up) {
                *p = std::array::from_fn(|c| clamp01(p[c] + gain * (b[c] - a[c])));
            }
            unsharp(win, HATCH_SIGMA, g("sharpness") * 0.3);
        }
        F::DarkStrokes => apply_dark_strokes(e, win, hidden, None),
        F::InkOutlines => {
            let (di, li) = (g("darkIntensity") / 50.0, g("lightIntensity") / 50.0);
            let l = win.lum();
            let edge = grad_mag(&l, w, h);
            line_blur3(&mut win.c, w, h, (1, 1), (g("strokeLength") / 2.0) as usize);
            for i in 0..win.c.len() {
                let ink = clamp01(edge[i] * 5.0) * di * 1.5;
                let (lt, dk) = (smoothstep(0.5, 1.0, l[i]) * li, smoothstep(0.5, 0.0, l[i]) * di * 0.8);
                win.c[i] = map(win.c[i], |v| (v + (1.0 - v) * lt) * (1.0 - dk) * (1.0 - clamp01(ink)));
            }
        }
        F::Spatter => {
            // Smoothness smooths the random displacement: a larger feature size and, as with any
            // averaged noise, a smaller reach. Low smoothness sprays specks out to the full
            // radius; high smoothness leaves a torn but attached, hard edge (what Photoshop
            // shows at Smoothness 15).
            let rad = g("sprayRadius");
            let feature = 1.0 + g("smoothness") * 0.35;
            let reach = (rad * 1.2 / feature).min(rad);
            let src = Win { r: win.r, w, h, c: win.c.clone() };
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                let (fx, fy) = (x as f32 / feature, y as f32 / feature);
                let dx = (fbm(fx, fy, 91) - 0.5) * 3.0 * reach;
                let dy = (fbm(fx, fy, 92) - 0.5) * 3.0 * reach;
                // Pick one neighbour with the bilinear weights. Fractional shifts still move
                // some pixels at radius one, and document coordinates keep the choice tile-independent.
                let offset = |delta: f32, axis| (delta + hash01(x, y, axis, 93)).floor() as i32;
                win.c[i] = src.at(x.saturating_add(offset(dx, 0)), y.saturating_add(offset(dy, 1)));
            }
        }
        F::SprayedStrokes => {
            let (rad, sl) = (g("sprayRadius"), g("strokeLength"));
            let d = direction(e.choice("strokeDirection"));
            let (len_s, wid_s) = (1.0 + sl * 1.15, 1.05);
            let amp = sprayed_strokes_amp(rad, sl);
            let src = Win { r: win.r, w, h, c: win.c.clone() };
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                let nx = ((strokes(x, y, d, len_s, wid_s, 91) - 0.5) * 2.6).clamp(-1.0, 1.0);
                let ny = ((strokes(x, y, d, len_s, wid_s, 92) - 0.5) * 2.6).clamp(-1.0, 1.0);
                let dx = (nx.abs().powf(2.1) * amp).copysign(nx).round() as i32;
                let dy = (ny.abs().powf(2.1) * amp).copysign(ny).round() as i32;
                win.c[i] = src.at(x.saturating_add(dx), y.saturating_add(dy));
            }
        }
        F::SumiE => {
            let width = g("strokeWidth");
            let pressure = g("strokePressure");
            let con = g("contrast") / 40.0;
            // The colour stored under fully transparent pixels is no edge: they take their neighbours' colour.
            // The peaks bleed as their own plane: the mix of two equally bright colours
            // can have a lower peak, which would read as a dip between them.
            let mut peaks: Vec<Px> = win.c.iter().map(|p| [brightness(p); 3]).collect();
            bleed_into_hidden(&mut peaks, hidden, w, h, sumi_e_reach(width));
            bleed_into_hidden(&mut win.c, hidden, w, h, sumi_e_reach(width));
            // Average the peaks separately: mixing two equally bright colours
            // can lower the peak of the mix, but should not draw a rim.
            let mut tone: Vec<_> = peaks.iter().map(|p| p[0]).collect();
            line_blur(&mut tone, 1, w, h, (1, -1), 5);
            line_blur3(&mut win.c, w, h, (1, -1), 5);
            // Width spreads the ink alone. Pressure deepens it without
            // widening the neighbourhood or darkening the rest of the picture.
            let mut surround = tone.clone();
            blur1(&mut surround, w, h, 0.36 * width);
            let density = pressure.sqrt() * (5.0 + 1.4 * width);
            for (i, p) in win.c.iter_mut().enumerate() {
                let edge = (surround[i] - tone[i] - 0.004).max(0.0);
                let rim = clamp01(edge * density);
                let ink = smoothstep(0.65, 0.15, lum(p));
                *p = map(*p, |v| clamp01((v - 0.5) * (1.0 + con) + 0.5) * (1.0 - ink * 0.9 * (0.5 + con)) * (1.0 - rim));
            }
        }
        _ => return false,
    }
    true
}

/// Blur of the tones whose glow spreads, in pixels. Finer patterns glow as their average.
const GLOW_SOFTNESS: f32 = 4.2;

/// Blur of the glow that spreads out of light areas, in pixels.
fn glow_spread(amount: f32) -> f32 {
    (0.8 * amount).max(0.3)
}

/// Diffuse Glow's share of the background colour in an area of one tone, the average of the three channels. The numbers fit
/// the measurements in #28598: at the defaults the glow starts at 91 of 255 and is full at 182. A higher Clear Amount moves
/// both up. Up to Glow Amount 10 the whole glow gets stronger, above it darker tones glow too.
fn glow_share(tone: f32, amount: f32, clear: f32) -> f32 {
    let (amount, below) = (amount / 10.0, 1.0 - clear / 20.0);
    let (full, width) = (0.758 * (1.0 - below * below), 0.256 + 0.394 * below);
    clamp01((tone * amount.max(1.0).powf(1.46) - full) / width + 1.0) * amount.min(1.0)
}

/// Blurs `plane` with each pixel counted as much as its `cover`, if there is one.
fn blur_covered(plane: &mut [f32], cover: Option<&[f32]>, (w, h): (usize, usize), sigma: f32) {
    let Some(cover) = cover else { return blur1(plane, w, h, sigma) };
    // A hidden colour can be anything, and infinity times 0 is no number.
    plane.iter_mut().zip(cover).for_each(|(v, a)| *v = if *a > 0.0 { *v * a } else { 0.0 });
    blur1(plane, w, h, sigma);
    let mut weight = cover.to_vec();
    blur1(&mut weight, w, h, sigma);
    // Any weight counts, however small: a layer that is faint all over glows as an opaque one does.
    plane.iter_mut().zip(weight).for_each(|(v, a)| *v = if a > 0.0 { *v / a } else { 0.0 });
}

fn dark_strokes_strokes(e: &GalleryEffect, win: &mut Win) {
    let bal = e.get("balance") / 10.0;
    let (w, h) = (win.w, win.h);
    let l = win.lum();
    let mut a = win.c.clone();
    line_blur3(&mut a, w, h, (1, 1), 3);
    line_blur3(&mut win.c, w, h, (1, -1), 8);
    let t = 0.25 + bal * 0.5;
    for i in 0..win.c.len() {
        win.c[i] = mix(a[i], win.c[i], smoothstep(t - 0.1, t + 0.1, l[i]));
    }
}

fn dark_strokes_points(c: &[Px], hidden: &[bool], e: &GalleryEffect) -> (f32, f32) {
    let mut maxs: Vec<f32> = c.iter().enumerate().filter(|&(i, _)| hidden.get(i) != Some(&true)).map(|(_, p)| clamp01(p[0].max(p[1]).max(p[2]))).collect();
    if maxs.is_empty() {
        return (0.0, 1.0);
    }
    let n = maxs.len();
    let last = n - 1;
    let bi = e.get("blackIntensity").clamp(0.0, 10.0);
    let wi = e.get("whiteIntensity").clamp(0.0, 10.0);
    let bp = if bi <= 0.0 {
        0.0
    } else {
        let share = f64::from(bi) / 20.0;
        let idx = ((share * n as f64 - 1e-9).ceil() as usize).saturating_sub(1).min(last);
        *maxs.select_nth_unstable_by(idx, f32::total_cmp).1
    };
    let wp = if wi <= 0.0 {
        1.0
    } else {
        let share = f64::from(wi) / 20.0;
        let from_top = ((share * n as f64 - 1e-9).ceil() as usize).saturating_sub(1);
        let idx = last.saturating_sub(from_top);
        *maxs.select_nth_unstable_by(idx, f32::total_cmp).1
    };
    (bp, wp)
}

fn dark_strokes_stretch(c: &mut [Px], (bp, wp): (f32, f32)) {
    let span = wp - bp;
    for p in c {
        let m = p[0].max(p[1]).max(p[2]);
        if m <= 0.0 {
            *p = [0.0; 3];
            continue;
        }
        if m >= 1.0 {
            continue;
        }
        // With no span left, the tone both points sit on is the one most of the layer shares: it stays as it
        // is, and only the tones below it go black and the ones above it white.
        let new_m = if span > 0.0 {
            clamp01((m - bp) / span)
        } else if m < bp.min(wp) {
            0.0
        } else if m > bp.max(wp) {
            1.0
        } else {
            continue;
        };
        // Each channel is at most `m`, so dividing by it first stays finite even for a tiny `m`. A negative
        // channel would divide to infinity there, and infinity times a `new_m` of 0 is no number: it ends black.
        let scale = |v: f32| clamp01(v.max(0.0) / m * new_m);
        *p = [scale(p[0]), scale(p[1]), scale(p[2])];
    }
}

fn apply_dark_strokes(e: &GalleryEffect, win: &mut Win, hidden: &[bool], points: Option<(f32, f32)>) {
    dark_strokes_strokes(e, win);
    let pts = points.unwrap_or_else(|| dark_strokes_points(&win.c, hidden, e));
    dark_strokes_stretch(&mut win.c, pts);
}

/// Maximum displacement amplitude for Sprayed Strokes in pixels.
fn sprayed_strokes_amp(rad: f32, sl: f32) -> f32 {
    let base = 1.8 + rad * 0.55 + rad * rad * 0.14;
    let sl_k = 1.35 / (1.0 + sl * 0.075);
    base * sl_k
}

/// Ocean Ripple's noise amplitude and its drift, in pixels per axis. Both grow much faster than
/// Ripple Magnitude: low values only bend the picture, high values tear it apart.
fn ocean_ripple_shift(magnitude: f32) -> (f32, f32) {
    let amplitude = 1.9 * magnitude / (1.0 + 0.07 * magnitude) + magnitude.powi(4) / 2500.0;
    (amplitude, magnitude.powi(3) / 400.0)
}

/// The furthest Glass moves a pixel along each axis.
fn glass_limit(e: &GalleryEffect) -> f32 {
    e.get("distortion")
        * match e.choice("texture") {
            "frosted" => 8.6,
            "canvas" => 3.0,
            _ => 5.4,
        }
}

/// The distance to either side that Glass takes the slope of its texture over, and the blur of the texture.
fn glass_step_and_blur(e: &GalleryEffect) -> (usize, f32) {
    let smoothness = e.get("smoothness");
    if e.choice("texture") == "frosted" { (1, 0.3 * smoothness.max(3.0)) } else { (2, 0.3 * (smoothness - 3.0)) }
}

/// Bytes Glass holds beside a window of `w` x `h` pixels: the window's colours and their copy, its two texture grids (a margin
/// wider than the window on every side, see [`glass_shifts`]) and the shift of every pixel. The widest Glass of `effects` counts; none gives 0.
fn glass_scratch_bytes(effects: &[GalleryEffect], w: u64, h: u64) -> u64 {
    let margin = effects
        .iter()
        .map(GalleryEffect::clamped)
        .filter(|e| e.filter == F::Glass)
        .map(|e| {
            let (step, blur) = glass_step_and_blur(&e);
            gs(blur) as u64 + step as u64
        })
        .max();
    let Some(margin) = margin else { return 0 };
    let grids = w.saturating_add(2 * margin).saturating_mul(h.saturating_add(2 * margin)).saturating_mul(2 * std::mem::size_of::<f32>() as u64);
    let pixel = 2 * std::mem::size_of::<Px>() + std::mem::size_of::<(f32, f32)>();
    grids.saturating_add(w.saturating_mul(h).saturating_mul(pixel as u64))
}

/// What the Glass effects of a stack hold at once, for the admission of a run with `workers` tiles in flight. A stack without a
/// global effect runs Glass on each worker's `side` x `side` source window. Otherwise, effects up to the last global effect run
/// over the whole `w` x `h` image once during preparation, and effects after the last global effect (a Dark Strokes keeps the
/// whole-image pixels, a Cutout keeps its trace) replay on each worker's window grown by their reach.
pub(crate) fn glass_bytes(effects: &[GalleryEffect], global: Option<(u64, u64)>, side: u64, workers: u64) -> u64 {
    let Some(((w, h), last_global)) = global.zip(effects.iter().rposition(|e| matches!(e.filter, F::Cutout | F::DarkStrokes))) else {
        return glass_scratch_bytes(effects, side, side).saturating_mul(workers);
    };
    let rest = effects.get(last_global + 1..).unwrap_or_default();
    let window = side.saturating_add(2 * reach(rest).max(0) as u64);
    glass_scratch_bytes(effects.get(..last_global).unwrap_or_default(), w, h).max(glass_scratch_bytes(rest, window, window).saturating_mul(workers))
}

/// How far Glass moves every pixel of `r` along x and y: the slope of its texture times a gain. The numbers for Frosted fit the
/// measurements in #28680 (Distortion, Scaling) and #28688 (Smoothness). The other heights and slopes fit the shapes and shifts at
/// the default settings in #28702. They still scale linearly with Distortion.
fn glass_shifts(e: &GalleryEffect, r: Rect) -> Vec<(f32, f32)> {
    let (distortion, smoothness, scale) = (e.get("distortion"), e.get("smoothness"), (e.get("scaling") / 100.0).clamp(0.5, 2.0));
    let kind = e.choice("texture");
    let (step, blur) = glass_step_and_blur(e);
    let (gain, scale) = if kind == "frosted" {
        // Frost is no finer than a pixel, so below 100 % only the shift shrinks.
        let strength = 0.84 * distortion + 0.0017 * distortion.powi(3);
        (11.3 * strength * scale.sqrt().min(1.0), scale.max(1.0))
    } else {
        let slope = match kind {
            "tinyLens" => 8.8,
            "blocks" => 7.2,
            _ => 3.65,
        };
        (slope * distortion, scale)
    };
    let gain = if e.flag("invert") { -gain } else { gain };
    let limit = glass_limit(e);
    // Below Smoothness 3 the finest detail comes back, and at 1 neighbouring grains move independently. Up to Scaling 100 a
    // grain is a pixel, and above it grows with the texture (the two together were not measured).
    let fine = ((3.0 - smoothness) / 2.0).max(0.0);

    // The grid goes `margin` pixels beyond `r` on every side, also where the coordinates of a document end.
    let margin = gs(blur) as usize + step;
    let (w, h) = (r.width() as usize + 2 * margin, r.height() as usize + 2 * margin);
    let place = |start: i32, i: usize| (i64::from(start) - margin as i64 + i as i64) as f32;
    let height = |x: f32, y: f32| {
        if kind == "canvas" {
            // Irregular threads in the two directions, separate from the
            // repeating Canvas weave of the paper and paint filters.
            let (u, v) = (x / scale, y / scale);
            0.5 * (vnoise(u, v / 3.5, 114) + vnoise(u / 3.5, v, 115))
        } else {
            texture(kind, x, y, scale)
        }
    };
    let raw: Vec<f32> = (0..w * h).map(|i| height(place(r.x0, i % w), place(r.y0, i / w))).collect();
    let mut soft = raw.clone();
    if blur >= 0.3 {
        blur1(&mut soft, w, h, blur);
    }
    let shift = |i: usize, stride: usize| {
        let far = soft[i + step * stride] - soft[i - step * stride];
        let near = (raw[i + stride] - raw[i - stride]) * step as f32;
        ((far + (near - far) * fine) * gain).clamp(-limit, limit)
    };
    let inside = (margin..h - margin).flat_map(|row| (margin..w - margin).map(move |column| row * w + column));
    // The iterator does not know its length, and a vector that grows takes up to twice the memory.
    let mut shifts = Vec::with_capacity(r.width() as usize * r.height() as usize);
    shifts.extend(inside.map(|i| (shift(i, 1), shift(i, w))));
    shifts
}

/// Distort filters.
fn apply_distort(e: &GalleryEffect, win: &mut Win, cover: Option<&[f32]>) -> bool {
    let g = |k: &str| e.get(k);
    let (w, h) = (win.w, win.h);
    // Glass and Ocean Ripple move one source colour. Round the shift before adding it so
    // large document coordinates keep their low bits even at zero displacement.
    let displaced = |src: &Win, x: i32, y: i32, dx: f32, dy: f32| src.at(x.saturating_add(dx.round() as i32), y.saturating_add(dy.round() as i32));
    let bg = rgb(e.background);
    match e.filter {
        F::DiffuseGlow => {
            let (amount, clear) = (g("glowAmount"), g("clearAmount"));
            // The mean is taken in f64: three finite channels near f32::MAX must not sum to infinity.
            let mut tone: Vec<f32> = win.c.iter().map(|p| ((f64::from(p[0]) + f64::from(p[1]) + f64::from(p[2])) / 3.0) as f32).collect();
            // A 32-bit pixel can hold anything, and the running sums of the blur would carry it on. A tone that is no
            // number or infinite is left out of both blurs like a transparent pixel; the others stay between black and 1000.
            let finite = (!tone.iter().all(|v| v.is_finite())).then(|| {
                let at = |i: usize| cover.and_then(|c| c.get(i)).copied().unwrap_or(1.0);
                tone.iter().enumerate().map(|(i, v)| if v.is_finite() { at(i) } else { 0.0 }).collect::<Vec<f32>>()
            });
            let cover = finite.as_deref().or(cover);
            for v in &mut tone {
                *v = if v.is_finite() { v.clamp(0.0, 1e3) } else { 0.0 };
            }
            // The glow around light areas (#28660).
            let mut spread = tone.clone();
            blur_covered(&mut spread, cover, (w, h), GLOW_SOFTNESS);
            for v in &mut spread {
                *v = glow_share(*v, amount, clear);
            }
            blur_covered(&mut spread, cover, (w, h), glow_spread(amount));
            // The grain is even noise on the share, one pixel fine (#28679).
            let grain = g("graininess") / 40.0;
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                let share = glow_share(tone[i], amount, clear).max(spread[i]);
                win.c[i] = mix(win.c[i], bg, clamp01(share + (hash01(x, y, 0, 101) * 2.0 - 1.0) * grain));
            }
        }
        F::Glass => {
            let src = Win { r: win.r, w, h, c: win.c.clone() };
            for (i, (dx, dy)) in glass_shifts(e, win.r).into_iter().enumerate() {
                let (x, y) = win.xy(i);
                win.c[i] = displaced(&src, x, y, dx, dy);
            }
        }
        F::OceanRipple => {
            let s = 2.0 + g("rippleSize") * 1.2;
            // Reading from below and to the right moves the content up and to the left.
            let (amplitude, drift) = ocean_ripple_shift(g("rippleMagnitude"));
            let shift = |noise: f32| {
                let v = (noise - 0.5) * 2.0;
                // Damp the middle of the noise range: the measured peaks lie further above the
                // mean than plain noise gives. The extremes, and so the halo, stay as they are.
                v * (0.7 + 0.3 * v.abs()) * amplitude + drift
            };
            let src = Win { r: win.r, w, h, c: win.c.clone() };
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                let (fx, fy) = (x as f32 / s, y as f32 / s);
                let dx = shift(vnoise(fx, fy, 111));
                let dy = shift(vnoise(fx, fy, 112));
                win.c[i] = displaced(&src, x, y, dx, dy);
            }
        }
        _ => return false,
    }
    true
}

/// The gray value most Sketch filters start from: the plain average of red, green and blue.
#[inline]
fn channel_mean(p: &Px) -> f32 {
    (p[0] + p[1] + p[2]) / 3.0
}

/// How far Photocopy looks around a pixel: Detail sets the width of its bands.
fn photocopy_sigma(detail: f32) -> f32 {
    detail * 0.6
}
/// Photocopy's gray: the plain average, so colors of equal average make no edge.
fn photocopy_tone(p: &Px) -> f32 {
    channel_mean(p)
}

/// Emboss grain, lift dark paper tone, and shade edges below light regions for Note Paper.
fn sketch_note_paper(e: &GalleryEffect, win: &mut Win, hidden: &[bool], fg: Px, bg: Px) {
    let g = |k: &str| e.get(k);
    let w = win.w;
    let (bal, gr, rel) = (g("imageBalance"), g("graininess") / 20.0, g("relief") / 25.0);
    let thr = if bal <= 0.0 {
        // Earlier effects can leave negative channel values in the working window.
        f32::NEG_INFINITY
    } else if bal <= 25.0 {
        (126.0 / 255.0) * (bal / 25.0)
    } else {
        (126.0 + (253.0 - 126.0) * ((bal - 25.0) / 25.0)) / 255.0
    };
    let dark_mask: Vec<bool> = win.c.iter().map(|p| channel_mean(p) < thr).collect();
    let is_visible_light = |i: usize| !dark_mask[i] && hidden.get(i) != Some(&true);
    let fg_darker = match lum(&fg).total_cmp(&lum(&bg)) {
        std::cmp::Ordering::Less => true,
        std::cmp::Ordering::Greater => false,
        std::cmp::Ordering::Equal => fg
            .iter()
            .zip(bg)
            .find_map(|(a, b)| match a.total_cmp(&b) {
                std::cmp::Ordering::Equal => None,
                ord => Some(ord.is_lt()),
            })
            .unwrap_or(true),
    };
    let (darker, lighter) = if fg_darker { (fg, bg) } else { (bg, fg) };
    let lift = (179.0 / 255.0) * lum(&lighter).clamp(0.0, 1.0);
    let dark_max = darker[0].max(darker[1]).max(darker[2]);
    let dark_paper = if dark_max < 1e-4 {
        [lift, lift, lift]
    } else if dark_max < lift {
        // Blend the neutral lift (gray) into the hue-keeping scaled
        // colour `v * lift / dark_max` by how close the dark colour
        // already is to the lift target (`t`), so near-black colours
        // stay gray and the lift is continuous. The blend reduces to
        // `v + lift * (1 - t)`; its brightest channel is exactly `lift`.
        let t = dark_max / lift;
        map(darker, |v| v + lift * (1.0 - t))
    } else {
        darker
    };
    for i in 0..win.c.len() {
        let is_dark = dark_mask[i];
        let yi = i / w;
        let edge_shade = if is_dark && rel > 0.0 {
            if yi >= 1 && is_visible_light(i - w) {
                1.0 - 0.85 * rel
            } else if yi >= 2 && is_visible_light(i - 2 * w) {
                1.0 - 0.50 * rel
            } else {
                1.0
            }
        } else {
            1.0
        };
        let (x, y) = win.xy(i);
        // Keep the lattice coordinates distinct even far from the document origin.
        let fx = f64::from(x) / 3.5;
        let ix = fx.floor() as i32;
        let sx = smoothstep(0.0, 1.0, (fx - f64::from(ix)) as f32);
        let row_noise = |row| {
            let left = hash01(ix, row, 0, e.noise(162));
            let right = hash01(ix + 1, row, 0, e.noise(162));
            left + (right - left) * sx
        };
        let fine = (hash01(x, y, 0, e.noise(161)) - 0.5) * 3.464;
        let emboss = (row_noise(y) - row_noise(y.wrapping_sub(1))) * 3.0;
        let delta = gr * (-0.035 + 0.060 * fine + 1.15 * rel * rel * emboss);
        let base = if is_dark { dark_paper } else { lighter };
        win.c[i] = map(base, |v| ((v + delta) * edge_shade).clamp(0.0, 1.0));
    }
}

/// The thin stick picks up detail up to an eight-pixel check. At maximum
/// thickness the dark side of a step carries an outline about 11 pixels wide in every
/// direction (#28781).
const CHARCOAL_DETAIL: usize = 8;

fn charcoal_radius(e: &GalleryEffect) -> usize {
    (e.get("charcoalThickness") * 1.5).round() as usize
}

/// How far the tone at `p` stands out from the two samples `r` away on one axis, a line of `len`
/// window pixels that starts at `origin` and is read by `tone`: positive only when both samples are
/// lighter or both are darker. Beside the edge of `frame` (start, end) a sample that would leave it
/// is reflected about the border, so a band that touches the border counts as twice its width and a
/// feature there still has contrasting neighbours. The result is `(contrast, lone)`. The inside
/// sample counts only if the border pixel is not across the pixel's tone from it, and only as far as
/// the change towards it is not a steady slope, so a gradient that runs into the border has no detail
/// there. When the reflected sample does not contrast (a plain step, or a band wider than `r`), that
/// value is not contrast but `lone`, signed by the direction of the sample: the caller counts it only
/// when the other axis has a lone sample in the same direction, as in the corner cell of a checker.
/// A frame too small for either side gives zero.
fn charcoal_contrast(p: usize, r: usize, origin: i64, len: usize, frame: (i64, i64), tone: impl Fn(usize) -> f32) -> (f32, f32) {
    let at = origin + p as i64;
    let r = r as i64;
    let inside = |v: i64| v >= frame.0 && v < frame.1;
    let read = |v: i64| tone((v - origin).clamp(0, len as i64 - 1) as usize);
    let t = tone(p);
    let (below, above) = (inside(at - r), inside(at + r));
    if !inside(at) || (below && above) {
        let (a, b) = (read(at - r), read(at + r));
        return ((a.min(b) - t).max(t - a.max(b)), 0.0);
    }
    if !(below || above) {
        return (0.0, 0.0);
    }
    let (toward, border) = if above { (1, frame.0) } else { (-1, frame.1 - 1) };
    // In f64 no difference of two finite tones overflows.
    let t = f64::from(t);
    let sample = f64::from(read(at + toward * r));
    if (f64::from(read(border)) - t) * (sample - t) < 0.0 {
        return (0.0, 0.0);
    }
    // The missing sample, reflected about the border.
    let missing = at - toward * r;
    let reflected = f64::from(read(2 * if above { frame.0 } else { frame.1 } - 1 - missing));
    // The border pixel itself has nothing behind it to show a slope, so compare the two halves of
    // the way to the sample (for the nearest sample, the two steps inwards): equal on a ramp.
    let middle = f64::from(read(at + toward * (r / 2).max(1)));
    let far = f64::from(read((at + toward * r.max(2)).clamp(frame.0, frame.1 - 1)));
    let steady = (sample - t).abs().min((far - 2.0 * middle + t).abs());
    if (reflected - t) * (sample - t) > 0.0 { (steady.min((reflected - t).abs()) as f32, 0.0) } else { (0.0, (steady * (sample - t).signum()) as f32) }
}

/// Sketch filters (foreground is ink, background is paper).
fn apply_sketch(e: &GalleryEffect, win: &mut Win, hidden: &[bool], ctx: &Ctx) -> bool {
    let g = |k: &str| e.get(k);
    let (w, h) = (win.w, win.h);
    let (fg, bg) = (rgb(e.foreground), rgb(e.background));
    match e.filter {
        F::BasRelief => {
            let mut l = win.lum();
            let orig = l.clone();
            blur1(&mut l, w, h, basrelief_sigma(e));
            let (gx, gy) = sobel(&l, w, h);
            let lt = light_dir(e.choice("light"));
            let k = 3.0 + g("detail") * 0.4;
            for i in 0..win.c.len() {
                let t = clamp01(orig[i] * 0.5 + 0.25 + k * -(gx[i] * lt.0 + gy[i] * lt.1));
                win.c[i] = mix(fg, bg, t);
            }
        }
        F::ChalkCharcoal => {
            let (ca, ch, pr) = (g("charcoalArea"), g("chalkArea"), g("strokePressure"));
            let dark_cut = if ca <= 6.0 { 0.04 + (ca / 6.0) * 0.345 } else { 0.385 + ((ca - 6.0) / 14.0) * 0.40 };
            let light_cut = if ch <= 6.0 { 0.96 - (ch / 6.0) * 0.44 } else { 0.52 - ((ch - 6.0) / 14.0) * 0.42 };
            let l: Vec<f32> = win.c.iter().map(channel_mean).collect();
            // A 32-bit pixel can hold anything, and the running sums of the blur would carry it on, so both
            // signals stay between 0 and 1; one that is no number counts as 0.
            let signal = |s: f32| if s > 0.0 { s.min(1.0) } else { 0.0 };
            let mut dark_sig: Vec<f32> = l.iter().map(|&v| signal((dark_cut - v) / dark_cut.max(1e-4))).collect();
            let mut light_sig: Vec<f32> = l.iter().map(|&v| signal((v - light_cut) / (1.0 - light_cut).max(1e-4))).collect();
            // Smear along each stroke's diagonal so strokes run across shape borders (#28780),
            // ignoring RGB stored under fully transparent pixels.
            line_blur_visible(&mut dark_sig, hidden, w, h, (1, 1), 4);
            line_blur_visible(&mut light_sig, hidden, w, h, (1, -1), 3);
            let mid = [0.5, 0.5, 0.5];
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                let cn = strokes(x, y, (1, 1), 9.0, 0.9, e.noise(121));
                let kn = strokes(x, y, (1, -1), 9.0, 0.9, e.noise(122));
                let cc = chalk_stroke(dark_sig[i], cn, pr);
                let kc = chalk_stroke(light_sig[i], kn, pr);
                win.c[i] = mix(mix(mid, fg, cc), bg, kc * (1.0 - cc));
            }
        }
        F::Charcoal => {
            let radius = charcoal_radius(e);
            let thick = (g("charcoalThickness") - 1.0) / 6.0;
            // Fit the share of the checker covered by strokes at Detail 0 and 5,
            // keeping peak ink strength roughly constant as the marks grow.
            let amount = g("detail") / 5.0;
            let threshold = 0.77 - 0.08 * amount;
            let strength = (1.0 - thick) * 0.84 / (1.0 - threshold);
            let pressure = 0.5 + g("lightDarkBalance") / 100.0;
            // The colour stored under transparency must not read as detail or an edge, and every
            // pixel read below is within the reach of a visible one.
            bleed_into_hidden(&mut win.c, hidden, w, h, radius.max(CHARCOAL_DETAIL) as i32);
            let tone: Vec<_> = win
                .c
                .iter()
                .map(|&p| {
                    // Sum in a fixed order in f64 so channel swaps and finite HDR values cannot create false edges.
                    let mut channels = p;
                    channels.sort_unstable_by(f32::total_cmp);
                    let [low, middle, high] = channels.map(f64::from);
                    // Add the extremes first so large opposite values can cancel before adding the middle.
                    let t = ((low + high + middle) / 3.0) as f32;
                    // Keep every tone finite so no difference of two tones can be NaN: infinity
                    // counts as the largest value, and no number as black.
                    if t.is_nan() { 0.0 } else { t.clamp(f32::MIN, f32::MAX) }
                })
                .collect();
            let (frame_x, frame_y) = ((ctx.bounds.x0 as i64, ctx.bounds.x1 as i64), (ctx.bounds.y0 as i64, ctx.bounds.y1 as i64));
            let origin = (win.r.x0 as i64, win.r.y0 as i64);
            for i in 0..win.c.len() {
                let (x, y) = (i % w, i / w);
                // A light or dark feature has contrasting neighbours on both sides.
                // Flats, ramps and isolated steps have no such fine detail.
                let mut detail = 0.0_f32;
                for r in [1, 2, 4, CHARCOAL_DETAIL] {
                    let (row, row_lone) = charcoal_contrast(x, r, origin.0, w, frame_x, |x| tone[y * w + x]);
                    let (column, column_lone) = charcoal_contrast(y, r, origin.1, h, frame_y, |y| tone[y * w + x]);
                    detail = detail.max(row).max(column);
                    // Only in a corner, where both axes lack a side, is one sample enough.
                    if row_lone * column_lone > 0.0 {
                        detail = detail.max(row_lone.abs().min(column_lone.abs()));
                    }
                }
                let fine = smoothstep(0.01, 0.2, detail);
                let mut ink = 0.0;
                if fine > 0.0 && strength > 0.0 {
                    let (x, y) = win.xy(i);
                    let grain = strokes(x, y, (1, -1), 8.0, 1.0 + thick, 131);
                    ink = fine * (grain - threshold).max(0.0) * strength;
                }
                // The brightest tone within a disc, so the outline is as wide on a diagonal edge as on
                // a straight one and a small highlight gets a round halo. Every row of the disc is
                // scanned whole, so the outline touches the dark side of even a narrow highlight.
                if thick > 0.0 {
                    let mut light = tone[i];
                    for dy in 0..=2 * radius {
                        let Some(ny) = (y + dy).checked_sub(radius).filter(|&ny| ny < h) else { continue };
                        let half = (radius * radius - dy.abs_diff(radius).pow(2)).isqrt();
                        let row = &tone[ny * w + x.saturating_sub(half)..=ny * w + (x + half).min(w - 1)];
                        light = row.iter().fold(light, |m, &t| m.max(t));
                    }
                    // Only a real step inks, so a gentle ramp, whose brighter side grows with the
                    // reach, stays paper at every Thickness.
                    let rise = light - tone[i];
                    ink += thick * (rise * smoothstep(0.2, 0.4, rise) + fine * 0.05 * amount);
                }
                win.c[i] = mix(bg, fg, clamp01(pressure * ink));
            }
        }
        F::Chrome => {
            let (det, sm) = (g("detail") / 10.0, g("smoothness") / 10.0);
            let mut l = win.lum();
            blur1(&mut l, w, h, 1.0 + sm * 4.0);
            let edge = grad_mag(&l, w, h);
            for i in 0..win.c.len() {
                let v = 0.5 + 0.5 * ((l[i] * (2.5 + det * 3.0) + edge[i] * 6.0) * 2.0 * PI).sin();
                win.c[i] = grey(smoothstep(0.05, 0.95, v));
            }
        }
        F::ConteCrayon => {
            let (fl, bl) = (g("foregroundLevel") / 15.0, g("backgroundLevel") / 15.0);
            let mid = mix(fg, bg, 0.5);
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                let l = channel_mean(&win.c[i]);
                let sn = strokes(x, y, (1, -1), 7.0, 1.0, 141) - 0.5;
                let cf = clamp01((0.6 - l) * 2.0 * fl * 1.4 + sn * 0.5);
                let cb = clamp01((l - 0.4) * 2.0 * bl * 1.4 - sn * 0.5);
                win.c[i] = mix(mix(mid, fg, cf), bg, cb * (1.0 - cf));
            }
            texturize(win, e.choice("texture"), g("scaling"), g("relief"), e.choice("light"), e.flag("invert"));
        }
        F::GraphicPen => {
            let r = (g("strokeLength") / 2.0) as usize;
            let bal = g("lightDarkBalance") / 100.0;
            let l = win.c.iter().map(channel_mean).collect::<Vec<f32>>();
            let mut n: Vec<f32> = (0..win.c.len())
                .map(|i| {
                    let (x, y) = win.xy(i);
                    hash01(x, y, 0, e.noise(151))
                })
                .collect();
            line_blur(&mut n, 1, w, h, direction(e.choice("strokeDirection")), r);
            let sd = 0.2887 / ((2 * r + 1) as f32).sqrt();
            // The tone where ink starts: below everything at Balance 0, mid grey from 50 up. Above
            // 50 the mid tones are darkened instead, so that white stays paper and black stays ink.
            let start = (2.0 * bal - 0.5).min(0.5);
            let darken = (bal - 0.5).max(0.0) * 0.6;
            for i in 0..win.c.len() {
                // Unblurred dots keep their even spread, so their ink follows the tone.
                let noise = if r == 0 { n[i] - 0.5 } else { ((n[i] - 0.5) / sd).clamp(-2.5, 2.5) * 0.16 };
                let v = clamp01(l[i]);
                let t = v - darken * v * (1.0 - v) + noise;
                win.c[i] = if t < start { fg } else { bg };
            }
        }
        F::HalftonePattern => {
            // A halftone screen that keeps a continuous range of tones: each pixel compares its
            // ink (the darkness of the image) with the screen's threshold there, and Contrast is
            // how steeply: at 0 the image keeps its tones with the screen faintly through it, at
            // 50 it is crisp dots, lines or rings. The thresholds are spread evenly over each cell,
            // and each tone is offset so a cell's average ink is exactly that tone: black stays
            // solid and white stays paper at any Contrast.
            let cell = halftone_cell(e);
            let gain = 0.5 + g("contrast") * 0.6;
            let offsets = halftone_offsets(gain);
            let mut l = win.c.iter().map(channel_mean).collect::<Vec<f32>>();
            blur1(&mut l, w, h, cell * 0.15);
            let b = ctx.bounds;
            let (cx, cy) = ((b.x0 + b.x1) as f32 / 2.0, (b.y0 + b.y1) as f32 / 2.0);
            let ty = e.choice("patternType");
            let dots = halftone_dot_ranks();
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let band = |t: f32| ((t / cell).rem_euclid(1.0) - 0.5).abs() * 2.0;
                let spot = match ty {
                    // Rings round the middle of the image, inked from the middle of each ring.
                    "circle" => band(((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt()),
                    // Horizontal lines, inked from the middle of each.
                    "line" => band(fy),
                    // Round dots on a screen at 45° (as a black halftone screen is), that grow
                    // from each cell's centre, meet at 50% as a checkerboard of squares square to
                    // the image, and fill the cell at 100%.
                    _ => {
                        let (rx, ry) = ((fx + fy) * std::f32::consts::FRAC_1_SQRT_2, (fy - fx) * std::f32::consts::FRAC_1_SQRT_2);
                        let (u, v) = ((rx / cell).rem_euclid(1.0), (ry / cell).rem_euclid(1.0));
                        let f = ((2.0 * PI * u).cos() + (2.0 * PI * v).cos()) / 2.0;
                        let k = dots.partition_point(|&r| r < f);
                        k as f32 / dots.len().max(1) as f32
                    }
                };
                let tone = clamp01(1.0 - l[i]) * (offsets.len() - 1) as f32;
                let (k, f) = (tone.floor() as usize, tone.fract());
                let at = |j: usize| offsets.get(j.min(offsets.len() - 1)).copied().unwrap_or(0.5);
                let level = at(k) + (at(k + 1) - at(k)) * f;
                let ink = clamp01(0.5 + (level - spot) * gain);
                win.c[i] = mix(bg, fg, ink);
            }
        }
        F::NotePaper => sketch_note_paper(e, win, hidden, fg, bg),
        F::Photocopy => {
            // Ink only along edges, on their darker side: how far a pixel lies below its blurred
            // surroundings. Flat areas stay paper whatever their tone.
            let dk = g("darkness");
            let (gain, most) = (1.0 + dk * 0.4, (0.66 + dk * 0.05).min(1.0));
            let tone: Vec<f32> = win.c.iter().map(photocopy_tone).collect();
            let mut blurred = tone.clone();
            blur1(&mut blurred, w, h, photocopy_sigma(g("detail")));
            for i in 0..win.c.len() {
                // The small floor drops the blur's rounding noise.
                let edge = (blurred[i] - tone[i] - 0.002).max(0.0);
                win.c[i] = mix(bg, fg, (edge * gain).min(most));
            }
        }
        F::Plaster => {
            let bal = g("imageBalance") / 50.0;
            let mut l = win.c.iter().map(channel_mean).collect::<Vec<f32>>();
            blur1(&mut l, w, h, 0.5 + g("smoothness") * 0.8);
            let mut m: Vec<f32> = l.iter().map(|&v| smoothstep(bal + 0.1, bal - 0.1, v)).collect();
            blur1(&mut m, w, h, 1.5);
            let (gx, gy) = sobel(&m, w, h);
            let lt = light_dir(e.choice("light"));
            for i in 0..win.c.len() {
                let f = shade(gx[i], gy[i], lt, 6.0).clamp(0.0, 2.0);
                win.c[i] = map(mix(bg, fg, m[i] * 0.6), |v| v * f);
            }
        }
        F::Reticulation => {
            let (den, fl, bl) = (g("density") / 50.0, g("foregroundLevel") / 50.0, g("backgroundLevel") / 50.0);
            let l: Vec<f32> = win.c.iter().map(channel_mean).collect();
            // The colour stored under transparency must not read as an edge: the blur gets a copy in
            // which each hidden pixel near a visible one takes its neighbours' colour.
            let mut seen = win.c.clone();
            bleed_into_hidden(&mut seen, hidden, w, h, gs(1.3));
            // Non-finite samples become 0 and extreme finite ones are bounded: in the blur's running
            // sum either would leave an error along the line that depends on where a tile starts.
            let mut l_edge: Vec<f32> = seen.iter().map(channel_mean).map(|v| if v.is_finite() { v.clamp(-1000.0, 1000.0) } else { 0.0 }).collect();
            blur1(&mut l_edge, w, h, 1.3);
            let lo = fl * 0.45;
            let hi = 1.0 - bl * 0.60;
            let span = (hi - lo).max(0.01);
            let lift = den.powf(1.15);
            let amp = if den <= 0.0 { 0.0 } else { (0.04 + 0.96 * (1.0 - den).powf(1.7)) * (den / 0.16).min(1.0) };
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                let v_tone = l[i] * 0.7 + l_edge[i] * 0.3;
                let u = ((v_tone - lo) / span).clamp(0.0, 1.0);
                let base = lift * 0.36 + u * (0.725 + lift * 0.765);
                let n = vnoise(x as f32 / 1.7, y as f32 / 1.7, e.noise(172));
                let blob = ((n - 0.5) * 1.8 + 0.5).clamp(0.0, 1.0);
                let g_val = if blob > 0.5 { (blob - 0.5) * 1.6 } else { (blob - 0.5) * 2.1 } * 0.85;
                let edge = l[i] - l_edge[i];
                let edge_term = if edge > 0.02 {
                    (edge * 1.8).min(0.45)
                } else if edge < -0.02 {
                    edge * 0.9
                } else {
                    0.0
                };
                let out = (base - 0.14 * u * amp + amp * g_val + edge_term).clamp(0.0, 1.0);
                win.c[i] = mix(fg, bg, out);
            }
        }
        F::Stamp => {
            let sm = g("smoothness").max(1.0);
            let t = ((sm - 1.0) / 49.0).clamp(0.0, 1.0);
            let s_sm = stamp_smoothing_sigma(sm);
            let k = 2.15 - 1.45 * t.powf(0.7);
            let fl = -1.20;
            let thr_mid = (79.5 - 9.5 * t) / 255.0;
            let b = (g("lightDarkBalance") / 50.0).clamp(0.0, 1.0);
            // Only Balance 0 sits below the score floor (all Background); any higher setting keeps
            // the threshold just above 0 so flat black stays Foreground.
            let thr = if b <= 0.0 {
                fl - 0.05
            } else if b <= 0.05 {
                0.01
            } else if b <= 0.5 {
                0.01 + (thr_mid - 0.01) * ((b - 0.05) / 0.45)
            } else {
                thr_mid + (0.996 - thr_mid) * ((b - 0.5) / 0.5)
            };
            let l: Vec<f32> = if hidden.contains(&true) {
                let mut src_c = win.c.clone();
                bleed_into_hidden(&mut src_c, hidden, w, h, stamp_spread(s_sm));
                src_c.iter().map(channel_mean).collect()
            } else {
                win.c.iter().map(channel_mean).collect()
            };
            let mut wide = l.clone();
            blur1(&mut wide, w, h, STAMP_EDGE_SIGMA);
            // Pull darker sides down along lighter neighbours so edges outline without shifting flat light areas.
            let mut score: Vec<f32> = l.iter().zip(&wide).map(|(&v, &bw)| (v - k * (bw - v).max(0.0).sqrt()).max(fl)).collect();
            blur1(&mut score, w, h, s_sm);
            for i in 0..win.c.len() {
                // Smooth the shapes without introducing colors between the ink and paper.
                win.c[i] = if score[i] < thr { fg } else { bg };
            }
        }
        F::TornEdges => {
            let (bal, sm, con) = (g("imageBalance") / 50.0, g("smoothness"), g("contrast"));
            // Split before blurring/tearing so flat regions stay solid regardless of tone (#28817),
            // reading channel average per #28778.
            let thresh = bal * 0.988;
            let mut m: Vec<f32> = win.c.iter().map(|p| if channel_mean(p) < thresh { 1.0 } else { 0.0 }).collect();
            blur1(&mut m, w, h, torn_edges_sigma(sm));
            let (amp, lo, hi) = if con <= 17.0 {
                let u = (con - 1.0) / 16.0;
                (0.34 + 0.10 * u, 0.12 + 0.392 * u, 0.992 - 0.444 * u)
            } else {
                let u = (con - 17.0) / 8.0;
                let aa = 0.018 - 0.012 * u;
                (0.44 + 0.50 * u, 0.53 - aa, 0.53 + aa)
            };
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                let raw_n = 0.65 * fbm(x as f32 * 0.45, y as f32 * 0.45, e.noise(181)) + 0.35 * hash01(x, y, 0, e.noise(182));
                let n = clamp01((raw_n - 0.5) * 1.65 + 0.5);
                win.c[i] = mix(bg, fg, smoothstep(lo, hi, m[i] - n * amp));
            }
        }
        F::WaterPaper => {
            let fl = fiber_length(e);
            let (br, co) = (g("brightness") / 100.0, g("contrast") / 100.0);
            let r = (fl / 6.0) as usize;
            line_blur3(&mut win.c, w, h, (1, 0), r);
            line_blur3(&mut win.c, w, h, (0, 1), r);
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                let fib = strokes(x, y, (1, 0), fl, 1.0, e.noise(191)).max(strokes(x, y, (0, 1), fl, 1.0, e.noise(192)));
                win.c[i] = map(win.c[i], |v| (v * (0.85 + 0.25 * fib) - 0.5) * (co * 1.6 + 0.2) + 0.5 + (br - 0.5) * 0.8);
            }
        }
        _ => return false,
    }
    true
}

/// Patchwork's relief, lit from the top: a dark groove along every horizontal grid line, a bright
/// rim just below it and a faint fall-off down the rest of the square. `rel` is Relief in 0..=1,
/// `seed` the random differences between squares.
fn patch_relief(col: Px, (x, y): (i32, i32), size: f32, rel: f32, seed: u32) -> Px {
    if rel <= 0.0 {
        return col;
    }
    // Half the groove's width; the rim below is as wide as the whole groove.
    let half = (size * 0.11).max(0.6);
    // The square and the row inside it come from the integer pixel, as the squares themselves do.
    let v = y.rem_euclid(size as i32) as f32 + 0.5;
    let strength = rel * (0.8 + 0.4 * hash01(x.div_euclid(size as i32), y.div_euclid(size as i32), 0, seed));
    let (shading, lit) = if v.min(size - v) < half {
        (-1.25 * strength, false)
    } else if v < 3.0 * half {
        (0.8 * strength, true)
    } else {
        (-0.15 * strength * v / size, false)
    };
    // Scaling cannot light up black, so dark rims also get a grainy lift. It fades out quickly
    // with the brightest channel and the color's saturation (its channel spread relative to its
    // brightest channel), which keeps colors' hue and saturation: black and greys get all of it,
    // saturated colors, however dark, almost none.
    // A non-finite channel (32-bit float) is brought into the finite range first, so that scaling
    // it by exactly 0 in a groove gives 0 and not NaN.
    let col = map(col, |ch| if ch.is_nan() { 0.0 } else { ch.clamp(f32::MIN, f32::MAX) });
    let peak = col[0].max(col[1]).max(col[2]);
    // The small constant keeps the fade continuous at black, where the saturation is 0 / 0.
    let sat = clamp01((peak - col[0].min(col[1]).min(col[2])) / (peak.max(0.0) + 0.002));
    let lift = if lit { 0.5 * rel * hash01(x, y, 1, seed) * (1.0 - clamp01(peak)).powi(3) * (1.0 - sat) } else { 0.0 };
    // A color already over 1 (32-bit float) is never scaled up: its brightest channel stays within
    // its own value, so huge values cannot overflow.
    let scale = (1.0 + shading).clamp(0.0, if peak > 1.0 { 1.0 } else { f32::MAX });
    let lit_col = map(col, |ch| ch * scale + lift);
    // A bright rim can push a channel over 1: scale all channels down together instead of
    // clipping them one by one, which would shift the hue.
    let top = lit_col[0].max(lit_col[1]).max(lit_col[2]);
    if peak <= 1.0 && top > 1.0 { map(lit_col, |ch| ch / top) } else { lit_col }
}

/// Per channel, the largest minus the smallest value of the window around each pixel that reaches
/// `ceil(width / 2)` pixels left and up and `floor(width / 2)` right and down, cut off at the
/// border. A straight step comes out as a line exactly `width` pixels wide.
fn window_range<const N: usize>(c: &[[f32; N]], w: usize, h: usize, width: usize) -> Vec<[f32; N]> {
    let (before, after) = (width.div_ceil(2), width / 2);
    type Bounds<const N: usize> = ([f32; N], [f32; N]);
    let join = |(lo, hi): Bounds<N>, (l, m): Bounds<N>| (std::array::from_fn(|i| lo[i].min(l[i])), std::array::from_fn(|i| hi[i].max(m[i])));
    let none = ([f32::INFINITY; N], [f32::NEG_INFINITY; N]);
    let mut rows = vec![none; c.len()];
    par_rows(&mut rows, w, 1, |y, row| {
        for (x, o) in row.iter_mut().enumerate() {
            let (a, z) = (x.saturating_sub(before), (x + after).min(w - 1));
            *o = c[y * w + a..=y * w + z].iter().fold(none, |acc, &p| join(acc, (p, p)));
        }
    });
    let mut out = vec![[0.0; N]; c.len()];
    par_rows(&mut out, w, 1, |y, row| {
        let (a, z) = (y.saturating_sub(before), (y + after).min(h - 1));
        for (x, o) in row.iter_mut().enumerate() {
            let (lo, hi) = (a..=z).fold(none, |acc, yy| join(acc, rows[yy * w + x]));
            *o = std::array::from_fn(|i| hi[i] - lo[i]);
        }
    });
    out
}

const STREAK_SIGMA: f32 = 3.0;

fn grain_streaks(e: &GalleryEffect) -> bool {
    e.get("intensity") > 0.0 && matches!(e.choice("grainType"), "horizontal" | "vertical")
}

/// Approximate the patch tones and correlations in #28849. Only the hue comes from
/// the blurred image, so even small black and white checks keep their sharp edges.
fn streak_grain(p: Px, tint: Px, x: i32, y: i32, vertical: bool, intensity: f32, seed: u32) -> Px {
    // Infinite and invalid 32-bit channels would turn the tone or the blend below into NaN.
    let finite = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(-f32::MAX, f32::MAX) };
    let (p, tint) = (map(p, finite), map(tint, finite));
    let (along, across) = if vertical { (y, x) } else { (x, y) };
    // A common value along each line plus a two-pixel average for fine grain.
    // Share some of each with adjacent lines to give the streaks their width.
    let line = |row: i32| {
        let base = hash01(row, 0, 0, seed) - 0.5;
        let grain = hash01(row, along, 1, seed) + hash01(row, along.wrapping_sub(1), 1, seed) - 1.0;
        base + 0.6 * grain
    };
    let noise = line(across) + 0.4 * (line(across.wrapping_sub(1)) + line(across.wrapping_add(1)));

    // Equal weights keep the three primaries equally dark. Steepen the ramp and
    // taper the noise at both ends. Vertical has darker midtones than Horizontal.
    // The sum is in f64: three near-maximum F32 channels overflow f32 and the mean turns to NaN.
    let mean = ((f64::from(p[0]) + f64::from(p[1]) + f64::from(p[2])) / 3.0) as f32;
    let u = clamp01(mean + 0.11 * (brightness(&p) - mean));
    let tone = u * u / (u * u + (1.0 - u) * (1.0 - u));
    let middle = 4.0 * tone * (1.0 - tone);
    let center = if vertical { tone - 0.1 * middle * middle * middle } else { tone };
    let target = clamp01(center + middle * noise * intensity * 0.92);
    // Fade in the tone curve up to the measured default, then increase the noise.
    let replacement = with_brightness(tint, target);
    let share = (intensity / 0.4).min(1.0);
    // Interpolating to a full share can lose the end value to rounding with huge channels.
    if share >= 1.0 { replacement } else { mix(p, replacement, share) }
}

/// The colour of `c` blurred with `sigma`, counting only the visible pixels with finite colours, so
/// the hidden colour of an erased pixel (or an invalid sample) never reaches its neighbours. A
/// pixel with nothing visible in reach keeps its own colour.
fn visible_blur(c: &[Px], hidden: &[bool], (w, h): (usize, usize), sigma: f32) -> Vec<Px> {
    let seen = |i: usize, p: &Px| hidden.get(i) != Some(&true) && p.iter().all(|v| v.is_finite());
    let mut weight: Vec<f32> = c.iter().enumerate().map(|(i, p)| if seen(i, p) { 1.0 } else { 0.0 }).collect();
    let mut colors: Vec<Px> = c.iter().zip(&weight).map(|(p, &v)| if v > 0.0 { *p } else { [0.0; 3] }).collect();
    blur3(&mut colors, w, h, sigma);
    blur1(&mut weight, w, h, sigma);
    // The running sums leave a rounding residue where no visible pixel is in reach.
    // The colour and weight planes are rounded on their own, so for near-maximum colours their f32
    // quotient can pass the f32 range: divide in f64 and keep the result finite.
    let finite = f64::from(f32::MAX);
    for ((q, &v), p) in colors.iter_mut().zip(&weight).zip(c) {
        *q = if v > 1e-6 { map(*q, |t| (f64::from(t) / f64::from(v)).clamp(-finite, finite) as f32) } else { *p };
    }
    colors
}

/// Grain's Contrast, `co` in 0..=1. It moves the largest channel of the noisy pixel and scales the
/// other two with it, so the hue stays. 0.5 is neutral, 0 squeezes everything into a narrow band
/// near middle gray, and 1 is a hard split at middle gray; the line steepens steadily in between.
fn grain_contrast(p: Px, co: f32) -> Px {
    let p = map(p, clamp01);
    let m = p[0].max(p[1]).max(p[2]);
    let target = if co <= 0.5 {
        let flat = (118.0 + 20.0 * m) / 255.0;
        flat + (m - flat) * (co * 2.0)
    } else if co < 1.0 {
        clamp01(0.5 + (m - 0.5) / (2.0 - co * 2.0))
    } else if m < 0.5 {
        0.0
    } else {
        1.0
    };
    // Black has no hue to keep.
    if m <= 0.0 { grey(target) } else { map(p, |v| v / m * target) }
}

/// Stylize and Texture filters.
fn apply_stylize_texture(e: &GalleryEffect, win: &mut Win, hidden: &[bool], ctx: &Ctx, alpha: Option<&Image>) -> bool {
    let g = |k: &str| e.get(k);
    let (w, h) = (win.w, win.h);
    let (fg, bg) = (rgb(e.foreground), rgb(e.background));
    match e.filter {
        F::GlowingEdges => {
            bleed_into_hidden(&mut win.c, hidden, w, h, glowing_edges_spread(e));
            // Smoothness 1 leaves the picture as it is, so edges are exactly Edge Width wide.
            if g("smoothness") > 1.0 {
                blur3(&mut win.c, w, h, 0.3 + g("smoothness") * 0.25);
            }
            let e3 = window_range(&win.c, w, h, g("edgeWidth").round().max(1.0) as usize);
            // Half the range is what a gradient reads on a sharp step: Edge Brightness keeps its strength.
            let k = 2.0 + g("edgeBrightness") * 1.2;
            for (i, (p, q)) in win.c.iter_mut().zip(&e3).enumerate() {
                *p = if hidden.get(i) == Some(&true) { [0.0; 3] } else { map(*q, |v| clamp01(v * 0.5 * k)) };
            }
        }
        F::Craquelure => {
            let spacing = g("crackSpacing");
            let depth = g("crackDepth") / 10.0;
            let light = g("crackBrightness") / 10.0;
            let floor_light = light.sqrt();
            let bend = (spacing * 0.6).clamp(5.0, 14.0);
            let coverage = (depth * 2.0).min(1.0);
            // Values above white shade like white, so a highlight cannot turn the rim into a shadow.
            let tones: Vec<_> = win.c.iter().map(|p| brightness(p).min(1.0)).collect();
            // At spacing two even the centre of a cell lies on the crack floor.
            let mut cracks = vec![1.0; win.c.len()];
            if depth > 0.0 && spacing > 2.0 {
                par_rows(&mut cracks, w, 1, |y, row| {
                    for (x, groove) in row.iter_mut().enumerate() {
                        let (px, py) = win.xy(y * w + x);
                        let (u, v) = (px as f32 / bend, py as f32 / bend);
                        // Bend horizontal and vertical cracks independently.
                        let distance = |p: i32, seed: u32, fine_seed: u32| {
                            let shift = (vnoise(u, v, seed) - 0.5) * bend * 0.65 + (vnoise(u * 3.0, v * 3.0, fine_seed) - 0.5) * 1.5;
                            ((p as f32 + shift).rem_euclid(spacing) - spacing * 0.5).abs()
                        };
                        let d = distance(px, e.noise(201), e.noise(203)).min(distance(py, e.noise(202), e.noise(204)));
                        *groove = smoothstep(1.35, 1.0, d);
                    }
                });
            }
            par_rows(&mut win.c, w, 1, |y, row| {
                for (x, p) in row.iter_mut().enumerate() {
                    let i = y * w + x;
                    let above = y.saturating_sub(2) * w + x;
                    let m = tones[i];
                    let above_white = brightness(p) > 1.0;
                    let base = floor_light * (0.4 + 0.6 * m);
                    let floor = m * (1.0 - coverage * cracks[i] * (1.0 - base));
                    // Entering a groove casts a shadow and leaving it catches
                    // light. Picture edges contribute even at zero Crack Depth.
                    let rim = (cracks[above] - cracks[i]) * depth * 3.4 * m * (1.0 - light * m);
                    // The colour stored under a fully transparent pixel is no picture edge.
                    let edge = if hidden.get(above) == Some(&true) { 0.0 } else { m - tones[above] };
                    let shaded = clamp01(floor + edge + rim);
                    // Above white, the channels keep their values where nothing shades and scale with the shading elsewhere.
                    let to = if above_white { brightness(p) * shaded } else { shaded };
                    *p = with_brightness(*p, to);
                }
            });
        }
        F::Grain => {
            let (it, co) = (g("intensity") / 100.0, g("contrast") / 100.0);
            let ty = e.choice("grainType");
            // Only the measured settings, Intensity 40 and Contrast 50, get the contrast boost and edge
            // lines. Every other setting keeps the random foreground dots.
            let speckle_measured = ty == "speckle" && g("intensity") == 40.0 && g("contrast") == 50.0;
            let speckle_src = speckle_measured.then(|| win.c.clone());
            let tint = grain_streaks(e).then(|| visible_blur(&win.c, hidden, (w, h), STREAK_SIGMA));
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                let hc = |c: u32| hash01(x, y, c, e.noise(211)) - 0.5;
                let p = win.c[i];
                let q = match ty {
                    "soft" => {
                        // Bell-shaped noise (Box-Muller): most pixels stay close, a few move far.
                        let bell = |c: u32| {
                            let radius = (-2.0 * (1.0 - hash01(x, y, c, e.noise(218))).ln()).sqrt();
                            radius * (2.0 * PI * hash01(x, y, c, e.noise(219))).cos()
                        };
                        let sd = it * 0.1875;
                        [p[0] + bell(0) * sd, p[1] + bell(1) * sd, p[2] + bell(2) * sd]
                    }
                    "sprinkles" => {
                        if hash01(x, y, 3, e.noise(211)) < it {
                            bg
                        } else {
                            p
                        }
                    }
                    "clumped" => map(p, |v| v + (vnoise(x as f32 / 2.0, y as f32 / 2.0, e.noise(212)) - 0.5) * it * 1.2),
                    "contrasty" => map(p, |v| (v - 0.5) * (1.0 + it * 2.0) + 0.5 + hc(4) * it * 0.5),
                    "enlarged" => {
                        let (fx, fy) = (x as f32 / 3.0, y as f32 / 3.0);
                        [
                            p[0] + (vnoise(fx, fy, e.noise(213)) - 0.5) * it,
                            p[1] + (vnoise(fx, fy, e.noise(214)) - 0.5) * it,
                            p[2] + (vnoise(fx, fy, e.noise(215)) - 0.5) * it,
                        ]
                    }
                    "stippled" => {
                        // Two colours only. The share of background dots follows the middle of the
                        // largest and smallest channel: a few even in black, all from 3/4 up.
                        let mid = (p[0].max(p[1]).max(p[2]) + p[0].min(p[1]).min(p[2])) / 2.0;
                        let share = 0.08 + 0.92 * clamp01((mid - 0.25) * 2.0);
                        if hash01(x, y, 5, e.noise(211)) < share { bg } else { fg }
                    }
                    "horizontal" | "vertical" => {
                        let seed = e.noise(if ty == "vertical" { 217 } else { 216 });
                        tint.as_ref().map_or(p, |colors| streak_grain(p, colors[i], x, y, ty == "vertical", it, seed))
                    }
                    "speckle" if !speckle_measured => {
                        // The one type that stays the same on every run (#28862).
                        if hash01(x, y, 6, 211) < it * 0.1 { mix(p, fg, 0.85) } else { p }
                    }
                    "speckle" => {
                        let src = speckle_src.as_deref().unwrap_or(&[]);
                        let p = map(p, clamp01);
                        let m = brightness(&p);
                        let (xi, yi) = (i % w, i / w);
                        let nb_diff = [(xi.saturating_sub(1), yi), ((xi + 1).min(w - 1), yi), (xi, yi.saturating_sub(1)), (xi, (yi + 1).min(h - 1))]
                            .into_iter()
                            .map(|(nx, ny)| ny * w + nx)
                            .filter(|&j| hidden.get(j) != Some(&true))
                            .map(|j| (clamp01(brightness(&src[j])) - m).abs())
                            .fold(0.0f32, f32::max);
                        // Leave gradients of up to four levels per pixel clean. A 55-level step
                        // (blue/white) still drops the brightest channel by 185 levels.
                        let edge = (nb_diff - 4.0 / 255.0).max(0.0);
                        let boosted = clamp01(m * 2.0 - 2.0 / 255.0);
                        let target = clamp01(boosted - (185.0 / 51.0) * edge);
                        if m <= 0.0 {
                            grey(target)
                        } else {
                            // The weaker channels follow the strongest one in proportion. Measured, three
                            // of them rise a little more: the red of a green-led colour, the green of a
                            // blue- or red-led one. Each takes a share of how far the strongest rose,
                            // weighted by how far below it the channel lies. Which channel leads is a
                            // blend: a channel counts fully at the top, not at all from half the
                            // strongest down, and linearly between, so two nearly tied channels share
                            // the correction and one level of input never makes a colour contour.
                            let rise = (target - m).max(0.0);
                            let lead_w = map(p, |v| clamp01((v / m - 0.5) * 2.0));
                            let total = lead_w[0] + lead_w[1] + lead_w[2];
                            let mut q = map(p, |v| v / m * target);
                            for (k, v) in q.iter_mut().enumerate() {
                                let share = |lead: usize| match (lead, k) {
                                    (0, 1) => 0.03,
                                    (1, 0) => 0.08,
                                    (2, 1) => 0.2,
                                    _ => 0.0,
                                };
                                let share: f32 = (0..3).map(|lead| lead_w[lead] * share(lead)).sum::<f32>() / total;
                                *v += share * rise * (1.0 - p[k] / m);
                            }
                            q
                        }
                    }
                    _ => [p[0] + hc(0) * it, p[1] + hc(1) * it, p[2] + hc(2) * it],
                };
                win.c[i] = grain_contrast(q, co);
            }
        }
        F::MosaicTiles => {
            let (ts, gw, lg) = (g("tileSize"), g("groutWidth"), g("lightenGrout") / 10.0);
            let cell = ts * 1.32;
            let wob = (ts * 0.16).min(4.0);
            let wfreq = (ts * 0.45).max(2.0);
            let half = gw * 0.38;
            let tile_h = |x: f32, y: f32| {
                let wx = x + (vnoise(x / wfreq, y / wfreq, e.noise(223)) - 0.5) * wob;
                let wy = y + (vnoise(x / wfreq, y / wfreq, e.noise(224)) - 0.5) * wob;
                let (d1, d2, _) = voronoi(wx, wy, cell, e.noise(221));
                smoothstep(half - 0.4, half + 0.8, (d2 - d1) * 0.5)
            };
            let src_l = win.lum();
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let grout = 1.0 - tile_h(fx, fy);
                let dy_t = tile_h(fx, fy + 1.0) - tile_h(fx, fy - 1.0);
                let col = win.c[i];
                let v = brightness(&col);
                let k_grout = clamp01(lg * (0.35 + 0.72 * v));
                let relief_k = clamp01((1.0 - k_grout) * 3.0);
                let base = 1.0 - grout * (1.0 - k_grout);
                let mut mul_t = (1.0 + dy_t * 1.15 * relief_k).max(0.0);
                // A bright rim lifts all channels by one gain, capped so the strongest channel stops at
                // white: clipping channels one by one would shift the hue of saturated colours.
                let top = col[0].max(col[1]).max(col[2]) * base;
                if mul_t > 1.0 && top > 0.0 {
                    mul_t = mul_t.min((1.0 / top).max(1.0));
                }
                let mut out = map(col, |c| clamp01(c * base * mul_t));

                // Emboss horizontal picture boundaries lit from above (#28850), ignoring RGB under zero alpha.
                let xi = (x - win.r.x0) as usize;
                let ym = (y - win.r.y0 - 1).clamp(0, h as i32 - 1) as usize;
                let yp = (y - win.r.y0 + 1).clamp(0, h as i32 - 1) as usize;
                let lum_at = |idx: usize| if hidden.get(idx) == Some(&true) { src_l[i] } else { src_l[idx] };
                let dy_img = lum_at(yp * w + xi) - lum_at(ym * w + xi);
                if dy_img < -0.02 {
                    let k = clamp01((-dy_img - 0.02) * 2.0);
                    out = map(out, |c| c * (1.0 - k));
                } else if dy_img > 0.02 {
                    let k = clamp01((dy_img - 0.02) * 2.0);
                    out = map(out, |c| c + (1.0 - c) * k);
                }
                win.c[i] = out;
            }
        }
        F::Patchwork => {
            let size = patch_size(e);
            let rel = g("relief") / 25.0;
            let (avg, bx0, by0, cols) = patch_averages(win, alpha, ctx.bounds, size as i32);
            // The line between squares gets wider and darker as they grow.
            let (line, depth) = (size / 6.0, size * 0.012);
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                // The square comes from the integer pixel, as `patch_averages` cuts the window: a float
                // centre cannot hold `x + 0.5` far from the origin and could land in the next square.
                let (bx, by) = (x.div_euclid(size as i32), y.div_euclid(size as i32));
                let c = avg[(by - by0) as usize * cols + (bx - bx0) as usize];
                // The distance to the grid line comes from the integer pixel as well: its centre is
                // half a pixel into it, however far the window lies from the origin.
                let (u, v) = (x.rem_euclid(size as i32) as f32 + 0.5, y.rem_euclid(size as i32) as f32 + 0.5);
                let near = u.min(size - u).min(v.min(size - v));
                // Squares of one colour still differ by a few levels.
                let jitter = (hash01(bx, by, 1, e.noise(231)) - 0.5) * 0.02;
                let k = (1.0 + jitter) * (1.0 - depth * (1.0 - near / line).max(0.0));
                win.c[i] = patch_relief(map(patch_lift(c), |v| v * k), (x, y), size, rel, e.noise(231));
            }
        }
        F::StainedGlass => {
            let cell = glass_cell(e);
            let bt = g("borderThickness");
            let li = g("lightIntensity") * 25.0 / 255.0;
            let b = ctx.bounds;
            let (cx, cy) = ((b.x0 + b.x1) as f32 / 2.0, (b.y0 + b.y1) as f32 / 2.0);
            let reach = (b.width().max(b.height()) as f32 * 0.45).max(1.0);
            let src = Win { r: win.r, w, h, c: win.c.clone() };
            // The line below takes a threshold around `bt / 2 + 0.1`.
            let bt = 2.0 * (glass_border(bt) - 0.1);
            for i in 0..win.c.len() {
                let (x, y) = win.xy(i);
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let (d1, d2, p) = glass_at(fx, fy, cell, e.noise(241), b);
                let border = smoothstep(bt * 0.5 + 0.6, bt * 0.5 - 0.4, (d2 - d1) * 0.5);
                // Light added to the plain picture colour from the middle of the picture, fading in a
                // straight line. It stops at white and leaves values already above white (32-bit) as
                // they are. The cell colour's stretch comes after the light: stretching first would
                // make dark areas glow too brightly.
                let glow = li * (1.0 - ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt() / reach).max(0.0);
                let lit = map(src.at(p.0 as i32, p.1 as i32), |v| (v + glow).min(v.max(1.0)));
                let col = glass_colour(lit);
                win.c[i] = mix(col, fg, border);
            }
        }
        F::Texturizer => texturize_added(win, e.choice("texture"), g("scaling"), g("relief"), e.choice("light"), e.flag("invert")),
        _ => return false,
    }
    true
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-9);
    [v[0] / l, v[1] / l, v[2] / l]
}

#[cfg(test)]
#[path = "filter_gallery_glowing_edges_width_tests.rs"]
mod filter_gallery_glowing_edges_width_tests;

#[cfg(test)]
mod tests {
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    use photocraft_raster::Surface;

    use super::*;
    use crate::{FilterParams, apply_tiled};

    fn pattern(st: SampleType) -> Surface {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, st, true));
        for y in 0..40 {
            for x in 0..56 {
                let v = ((x * 7 + y * 3) % 23) as f32 / 22.0;
                let px = if (x / 9 + y / 7) % 2 == 0 { [v, 0.3, 1.0 - v, 1.0] } else { [0.9, v * 0.5, 0.2, 1.0] };
                s.write_pixel(x, y, &px);
            }
        }
        s
    }

    #[test]
    fn underpainting_leaves_the_window_in_range_when_the_relief_is_skipped() {
        // A later effect in a stack reads this window unclamped (only `finish` clamps).
        let (w, h) = (24, 8);
        let mut e = GalleryEffect::new(crate::GalleryFilter::Underpainting);
        e.set("brushSize", 40.0);
        for (coverage, relief) in [(16.0, 0.0), (0.0, 50.0)] {
            e.set("textureCoverage", coverage);
            e.set("relief", relief);
            let mut c = vec![[1.0; 3]; w * h];
            c[4 * w + 12] = [0.0; 3];
            let mut win = Win { r: Rect::new(0, 0, w as i32, h as i32), w, h, c };
            assert!(apply_artistic(&e, &mut win, &vec![false; w * h], None));
            assert!(win.c.iter().flatten().all(|v| (0.0..=1.0).contains(v)), "{coverage} {relief}");
        }
    }

    #[test]
    fn gallery_window_budget_counts_working_temporaries() {
        // A 6300 px square RGBA window is 159 M samples for the source read alone, 476 M with the old
        // 3x factor, and over the 512 Mi-sample budget once the working window and temporaries count.
        // The check runs before any window is read, so nothing that large is allocated.
        let s = pattern(SampleType::F32);
        let big = Rect::new(0, 0, 6300, 6300);
        let fp = FilterParams::FilterGallery { effects: vec![GalleryEffect::new(crate::GalleryFilter::ALL[0])] };
        assert!(crate::apply_tiled_with(&s, &fp, big, big, None, 6300, None, &photocraft_raster::Interrupt::NONE).is_none());
    }

    #[test]
    fn every_effect_changes_pixels_and_is_tile_independent() {
        let b = Rect::new(0, 0, 56, 40);
        for st in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let s = pattern(st);
            let before = s.read_region(b);
            for f in crate::GalleryFilter::ALL {
                let fp = FilterParams::FilterGallery { effects: vec![GalleryEffect::new(*f)] };
                let a = apply_tiled(&s, &fp, b, b, None, 256, Some(b)).read_region(b);
                assert_ne!(a, before, "{} @{st:?} changed nothing", f.key());
                assert!(a.iter().all(|v| v.is_finite()), "{}", f.key());
                if st == SampleType::F32 {
                    let t = apply_tiled(&s, &fp, b, b, None, 16, Some(b)).read_region(b);
                    let worst = a.iter().zip(&t).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
                    assert!(worst < 1e-3, "{} differs across tilings by {worst}", f.key());
                }
            }
        }
    }

    #[test]
    fn rough_pastels_and_angled_strokes_respond_to_every_slider() {
        // #879: these smeared or drowned the image in texture, and some sliders did nothing.
        use crate::GalleryFilter as G;
        let b = Rect::new(0, 0, 56, 40);
        let s = pattern(SampleType::F32);
        let run = |e: &GalleryEffect, tile: i32| {
            let fp = FilterParams::FilterGallery { effects: vec![e.clone()] };
            apply_tiled(&s, &fp, b, b, None, tile, Some(b)).read_region(b)
        };
        // Cutout has its own test below: its tone bands are of the channel mean, which this
        // pattern keeps nearly constant.
        for f in [G::RoughPastels, G::AngledStrokes] {
            let base = run(&GalleryEffect::new(f), 256);
            for prm in f.params() {
                let crate::GalleryParamKind::Range { min, max, .. } = prm.kind else { continue };
                for v in [min, max] {
                    let mut e = GalleryEffect::new(f);
                    e.set(prm.key, v);
                    let a = run(&e, 256);
                    assert_ne!(a, base, "{} {} = {v} changed nothing", f.key(), prm.key);
                    let t = run(&e, 16);
                    let worst = a.iter().zip(&t).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
                    assert!(worst < 1e-3, "{} {} = {v} differs across tilings by {worst}", f.key(), prm.key);
                }
            }
        }
    }

    #[test]
    fn cutout_responds_to_every_slider() {
        // A radial gradient (curved band edges, tones to quantize) with a 10 px square in it.
        let rows: Vec<Vec<f32>> = (0..96)
            .map(|y| {
                (0..96)
                    .map(|x| {
                        if (70..80).contains(&x) && (14..24).contains(&y) {
                            return 0.05;
                        }
                        let d = (((x as f32 - 40.0).powi(2) + (y as f32 - 52.0).powi(2)).sqrt() / 60.0).min(1.0);
                        1.0 - d
                    })
                    .collect()
            })
            .collect();
        let base = cutout_on(&rows, &[]);
        for (key, v) in
            [("numberOfLevels", 2.0), ("numberOfLevels", 8.0), ("edgeSimplicity", 0.0), ("edgeSimplicity", 10.0), ("edgeFidelity", 1.0), ("edgeFidelity", 3.0)]
        {
            assert_ne!(cutout_on(&rows, &[(key, v)]), base, "cutout {key} = {v} changed nothing");
        }
    }

    /// Runs one Cutout over a grey image given as rows of values; returns the red channel.
    fn cutout_on(rows: &[Vec<f32>], set: &[(&str, f32)]) -> Vec<Vec<f32>> {
        let (w, h) = (rows[0].len() as i32, rows.len() as i32);
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
        for (y, row) in rows.iter().enumerate() {
            for (x, v) in row.iter().enumerate() {
                s.write_pixel(x as i32, y as i32, &[*v, *v, *v, 1.0]);
            }
        }
        let mut e = GalleryEffect::new(crate::GalleryFilter::Cutout);
        for (k, v) in set {
            e.set(k, *v);
        }
        let b = Rect::new(0, 0, w, h);
        let out = apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, b, b, None, 256, Some(b)).read_region(b);
        out.chunks(4 * w as usize).map(|r| r.chunks(4).map(|p| p[0]).collect()).collect()
    }

    #[test]
    fn cutout_makes_flat_shapes_with_clean_edges() {
        // It used to posterize every pixel after a blur: noise survived as speckle, edges were
        // ragged and smooth gradients banded instead of becoming flat paper.
        let noisy: Vec<Vec<f32>> = (0..32).map(|y| (0..64).map(|x| if x < 32 { 0.2 } else { 0.8 } + (hash01(x, y, 0, 7) - 0.5) * 0.16).collect()).collect();
        let out = cutout_on(&noisy, &[]);
        for (x0, x1) in [(2, 28), (36, 62)] {
            let vals: Vec<f32> = (2..30).flat_map(|y| out[y][x0..x1].to_vec()).collect();
            let spread = vals.iter().fold(f32::MIN, |a, &v| a.max(v)) - vals.iter().fold(f32::MAX, |a, &v| a.min(v));
            assert!(spread < 1e-4, "a noisy area should be one flat tone, spread {spread}");
        }
        // The cut is an anti-aliased pixel or two, not a blur.
        for y in 0..32 {
            let (lo, hi) = (out[y][16], out[y][48]);
            let soft = out[y].iter().filter(|&&v| (v - lo).abs() > 0.01 && (v - hi).abs() > 0.01).count();
            assert!(soft <= 2, "row {y}: {soft} edge pixels");
        }
        // A grey ramp becomes `numberOfLevels` equal-width bands, each its own mean tone, as in the
        // reference application (0–255 over 256 px at 4 levels: steps at 64, 128 and 192, the
        // upper bands 96, 160 and 224).
        let ramp: Vec<Vec<f32>> = (0..64).map(|_| (0..256).map(|x| x as f32 / 255.0).collect()).collect();
        let row = &cutout_on(&ramp, &[("numberOfLevels", 4.0), ("edgeSimplicity", 0.0), ("edgeFidelity", 3.0)])[32];
        for (x, want) in [(100, 95.5), (160, 159.5), (230, 223.5)] {
            assert!((row[x] * 255.0 - want).abs() < 0.6, "band at {x}: {} vs {want}", row[x] * 255.0);
        }
        for step in [64usize, 128, 192] {
            assert!(row[step - 2] < row[step + 1] - 0.2, "a step at {step}: {} / {}", row[step - 2], row[step + 1]);
        }
        // Edge Simplicity drops small shapes by their size alone (measured in the reference
        // application: 6 px squares stay at 0–2 and 4 px go; 12 px stay at 4 and 8 px go).
        let square = |n: usize| -> Vec<Vec<f32>> {
            (0..48).map(|y| (0..48).map(|x| if (20..20 + n).contains(&x) && (20..20 + n).contains(&y) { 0.9 } else { 0.2 }).collect()).collect()
        };
        for (n, simplicity, kept) in [(6, 0.0, true), (4, 0.0, false), (6, 2.0, true), (12, 4.0, true), (8, 4.0, false), (12, 10.0, false)] {
            let out = cutout_on(&square(n), &[("edgeSimplicity", simplicity)]);
            let c = 20 + n / 2;
            assert_eq!(out[c][c] - out[2][2] > 0.5, kept, "{n} px square at simplicity {simplicity}");
        }
    }

    #[test]
    fn cutout_keeps_the_tone_of_surviving_islands_at_low_fidelity() {
        for (size, simplicity) in [(6, 0.0), (6, 2.0), (8, 0.0), (12, 4.0)] {
            let rows: Vec<Vec<f32>> =
                (0..32).map(|y| (0..32).map(|x| if (12..12 + size).contains(&x) && (12..12 + size).contains(&y) { 0.9 } else { 0.2 }).collect()).collect();
            let reference = cutout_on(&rows, &[("edgeSimplicity", simplicity), ("edgeFidelity", 2.0)]);
            let centre = 12 + size / 2;
            for fidelity in [1.0, 1.5, 2.0] {
                let out = cutout_on(&rows, &[("edgeSimplicity", simplicity), ("edgeFidelity", fidelity)]);
                assert!(
                    (out[centre][centre] - reference[centre][centre]).abs() < 0.02,
                    "{size}x{size}, simplicity {simplicity}, fidelity {fidelity}: {} vs {}",
                    out[centre][centre],
                    reference[centre][centre]
                );
                assert!(out[centre][centre] - out[2][2] > 0.5, "the island keeps its contrast");
            }
        }
    }

    #[test]
    fn a_stack_around_a_cutout_is_tile_independent() {
        // Effects before a Cutout are traced with it over the whole image; effects after it run
        // per tile on the filled-in shapes.
        use crate::GalleryFilter as G;
        let b = Rect::new(0, 0, 56, 40);
        let s = pattern(SampleType::F32);
        let fp =
            FilterParams::FilterGallery { effects: vec![GalleryEffect::new(G::Spatter), GalleryEffect::new(G::Cutout), GalleryEffect::new(G::GlowingEdges)] };
        let a = apply_tiled(&s, &fp, b, b, None, 256, Some(b)).read_region(b);
        let t = apply_tiled(&s, &fp, b, b, None, 16, Some(b)).read_region(b);
        let worst = a.iter().zip(&t).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
        assert!(worst < 1e-3, "differs across tilings by {worst}");
    }

    /// A Cutout below another one draws as it does alone, on an area that doesn't start at 0,0.
    #[test]
    fn two_cutouts_in_a_stack_match_one_after_the_other() {
        use crate::GalleryFilter as G;
        let b = Rect::new(8, 5, 56, 40);
        let cutout = |levels: f32, simplicity: f32| {
            let mut e = GalleryEffect::new(G::Cutout);
            e.set("numberOfLevels", levels);
            e.set("edgeSimplicity", simplicity);
            e
        };
        let run = |s: &Surface, effects: &[GalleryEffect], tile| {
            apply_tiled(s, &FilterParams::FilterGallery { effects: effects.to_vec() }, b, b, None, tile, Some(b))
        };
        let worst = |x: &Surface, y: &Surface| x.read_region(b).iter().zip(&y.read_region(b)).map(|(x, y)| (x - y).abs()).max_by(f32::total_cmp).unwrap_or(0.0);
        let (first, second) = (cutout(2.0, 0.0), cutout(8.0, 5.0));
        // Four wide grey bands, which only the first Cutout joins in pairs, and a small dark square,
        // which only the second one merges away.
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
        for (x, v) in [(8, 0.1), (20, 0.35), (32, 0.6), (44, 0.85)] {
            s.fill_rect(Rect::new(x, 5, x + 12, 40), &[v, v, v, 1.0]);
        }
        s.fill_rect(Rect::new(40, 18, 48, 26), &[0.0, 0.0, 0.0, 1.0]);
        let apart = run(&run(&s, std::slice::from_ref(&first), 256), std::slice::from_ref(&second), 256);
        let stack = [first.clone(), second.clone()];
        for tile in [256, 16] {
            let d = worst(&run(&s, &stack, tile), &apart);
            assert!(d < 1e-3, "tile {tile}: the stack differs by {d}");
        }
        for (name, one) in [("first", second), ("second", first)] {
            let d = worst(&run(&s, &[one], 256), &apart);
            assert!(d > 0.01, "leaving out the {name} Cutout changes the drawing by only {d}");
        }
    }

    /// Flat greys keep their tone through every pattern and Contrast, black and white stay
    /// solid, and Contrast makes the screen crisper.
    #[test]
    fn halftone_keeps_tones_and_contrast_sets_how_hard() {
        // It used to be all ink or paper at any Contrast, with white crosses in the shadows
        // (dots could never fill their cell) and mid-greys that came out the wrong darkness.
        use crate::GalleryFilter as G;
        let b = Rect::new(0, 0, 60, 60);
        let run = |grey: f32, pattern: &str, contrast: f32| {
            let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
            s.fill_rect(b, &[grey, grey, grey, 1.0]);
            let mut e = GalleryEffect::new(G::HalftonePattern);
            assert!(e.set_choice("patternType", pattern));
            e.set("size", 4.0);
            e.set("contrast", contrast);
            let out = apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, b, b, None, 256, Some(b)).read_region(b);
            // Ink (1 = foreground black) of every pixel away from the canvas edge.
            out.chunks(4).enumerate().filter(|(i, _)| (6..54).contains(&(i % 60)) && (6..54).contains(&(i / 60))).map(|(_, p)| 1.0 - p[0]).collect::<Vec<f32>>()
        };
        for pattern in ["dot", "circle", "line"] {
            for contrast in [0.0, 5.0, 50.0] {
                for grey in [0.2, 0.5, 0.8] {
                    let ink = run(grey, pattern, contrast);
                    let mean = ink.iter().sum::<f32>() / ink.len() as f32;
                    assert!((mean - (1.0 - grey)).abs() < 0.06, "{pattern} contrast {contrast}: grey {grey} inks {mean}");
                }
                let solid = run(0.0, pattern, contrast);
                assert!(solid.iter().all(|&v| v > 0.99), "{pattern} contrast {contrast}: black isn't solid");
                let paper = run(1.0, pattern, contrast);
                assert!(paper.iter().all(|&v| v < 0.01), "{pattern} contrast {contrast}: white isn't paper");
            }
            let soft = run(0.5, pattern, 0.0).iter().filter(|&&v| v > 0.05 && v < 0.95).count();
            let hard = run(0.5, pattern, 50.0).iter().filter(|&&v| v > 0.05 && v < 0.95).count();
            assert!(hard * 4 < soft, "{pattern}: contrast 50 should be much crisper ({hard} vs {soft} grey pixels)");
        }
    }

    #[test]
    fn params_parse_and_clamp() {
        for f in crate::GalleryFilter::ALL {
            assert!(!f.params().is_empty(), "{}", f.key());
            assert_eq!(crate::GalleryFilter::from_key(f.key()), Some(*f));
            assert_eq!(crate::GalleryFilter::from_key(f.command_id()), Some(*f));
        }
        assert_eq!(crate::GalleryFilter::ALL.len(), 47);
        let mut e = GalleryEffect::new(crate::GalleryFilter::Texturizer);
        assert_eq!(e.choice("texture"), "canvas");
        assert_eq!(e.choice("light"), "top");
        assert!(e.set_choice("texture", "brick"));
        assert_eq!(e.choice("texture"), "brick");
        e.set("relief", 500.0);
        assert_eq!(e.get("relief"), 50.0);
    }

    /// Release timing on 24 MP: `cargo test -p photocraft-algo --release bench_gallery -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_gallery() {
        let (w, h) = (6000, 4000);
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
        let b = Rect::new(0, 0, w, h);
        s.fill_rect(b, &[0.5, 0.4, 0.3, 1.0]);
        for y in (0..h).step_by(9) {
            s.fill_rect(Rect::new(0, y, w, y + 3), &[0.9, 0.8, 0.2, 1.0]);
        }
        let t = std::time::Instant::now();
        std::hint::black_box(crate::apply_in(
            &s,
            &FilterParams::AddNoise { amount: 10.0, distribution: crate::Distribution::Uniform, monochromatic: true, seed: 1 },
            b,
            b,
            None,
            b,
        ));
        println!("{:>18}: {:>7.0} ms", "(addNoise baseline)", t.elapsed().as_secs_f64() * 1000.0);
        let mut total = 0.0;
        for f in crate::GalleryFilter::ALL {
            let fp = FilterParams::FilterGallery { effects: vec![GalleryEffect::new(*f)] };
            let t = std::time::Instant::now();
            std::hint::black_box(crate::apply_in(&s, &fp, b, b, None, b));
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            total += ms;
            println!("{:>18}: {ms:>7.0} ms", f.key());
        }
        println!("{:>18}: {total:>7.0} ms", "total");
    }

    /// Visual check: `GALLERY_RAW=src.raw GALLERY_W=480 GALLERY_H=322 cargo test -p photocraft-algo --release gallery_sheet -- --ignored`
    /// writes `<key>.raw` (RGB8) beside the input for every filter (or one, see `GALLERY_ONLY`).
    #[test]
    #[ignore]
    fn gallery_sheet() {
        let Ok(path) = std::env::var("GALLERY_RAW") else { return };
        let w: i32 = std::env::var("GALLERY_W").unwrap().parse().unwrap();
        let h: i32 = std::env::var("GALLERY_H").unwrap().parse().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
        let data: Vec<f32> = bytes.chunks(3).flat_map(|c| [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, 1.0]).collect();
        let b = Rect::new(0, 0, w, h);
        s.write_region(b, &data);
        let dir = std::path::Path::new(&path).parent().unwrap().to_path_buf();
        // Optional: GALLERY_ONLY=<key> renders one filter; GALLERY_SET="key=value,key=name" sets its
        // sliders (numbers) or choices (names); GALLERY_TAG is appended to the file name.
        let only = std::env::var("GALLERY_ONLY").ok();
        let set = std::env::var("GALLERY_SET").unwrap_or_default();
        let tag = std::env::var("GALLERY_TAG").unwrap_or_default();
        if let Some(k) = &only {
            assert!(crate::GalleryFilter::ALL.iter().any(|f| f.key() == k), "GALLERY_ONLY={k} is not a gallery filter");
        }
        for f in crate::GalleryFilter::ALL.iter().filter(|f| only.as_deref().is_none_or(|k| k == f.key())) {
            let mut e = GalleryEffect::new(*f);
            for kv in set.split(',').filter(|kv| !kv.is_empty()) {
                let (k, v) = kv.split_once('=').unwrap();
                // `set` ignores unknown keys; a misspelt one would render the default unnoticed.
                assert!(f.params().iter().any(|p| p.key == k), "{k} is not a parameter of {}", f.key());
                match v.parse::<f32>() {
                    Ok(n) => e.set(k, n),
                    Err(_) => assert!(e.set_choice(k, v), "{k} has no choice {v}"),
                }
            }
            let fp = FilterParams::FilterGallery { effects: vec![e] };
            let out = crate::apply_in(&s, &fp, b, b, None, b).read_region(b);
            let raw: Vec<u8> = out.chunks(4).flat_map(|p| [p[0], p[1], p[2]].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)).collect();
            std::fs::write(dir.join(format!("{}{tag}.raw", f.key())), raw).unwrap();
        }
    }
}
