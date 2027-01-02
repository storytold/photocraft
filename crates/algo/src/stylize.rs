//! Mosaic, Emboss, Find Edges, Solarize/Invert (per pixel), Desaturate.

use photocraft_color::{PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::{from_rgba, to_rgba};

use crate::Ctx;
use crate::fxutil::subtractive;
use crate::image::Image;

fn fmt(ctx: &Ctx) -> PixelFormat {
    PixelFormat::new(ctx.mode, SampleType::F32, ctx.alpha)
}

fn luma(ctx: &Ctx, px: &[f32]) -> f32 {
    let c = to_rgba(&fmt(ctx), px);
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

/// Replaces the colour with gray `g` in the pixel's own model (alpha kept).
fn set_gray(ctx: &Ctx, px: &mut [f32], g: f32) {
    let a = if ctx.alpha { px[px.len() - 1] } else { 1.0 };
    let v = from_rgba(&fmt(ctx), [g, g, g, a]);
    px.copy_from_slice(&v[..px.len()]);
}

/// Solarize: inverts the highlights. CMYK samples are ink, so there the
/// channels below 50% ink (the light ones) invert.
pub(crate) fn solarize(src: &Image, out: Rect, ctx: &Ctx) -> Vec<f32> {
    if subtractive(ctx) {
        per_pixel(src, out, ctx, |v| if v < 0.5 { 1.0 - v } else { v })
    } else {
        per_pixel(src, out, ctx, |v| if v > 0.5 { 1.0 - v } else { v })
    }
}

/// Colour channels through `f` (alpha untouched).
pub(crate) fn per_pixel(src: &Image, out: Rect, ctx: &Ctx, f: impl Fn(f32) -> f32) -> Vec<f32> {
    let n = src.ch;
    let cc = if ctx.alpha { n - 1 } else { n };
    let mut res = src.crop(out);
    for px in res.chunks_exact_mut(n) {
        for v in px.iter_mut().take(cc) {
            *v = f(*v);
        }
    }
    res
}

pub(crate) fn desaturate(src: &Image, out: Rect, ctx: &Ctx) -> Vec<f32> {
    let n = src.ch;
    let mut res = src.crop(out);
    for px in res.chunks_exact_mut(n) {
        let g = luma(ctx, px);
        set_gray(ctx, px, g);
    }
    res
}

/// Mosaic cells anchored at the bounds' origin; each cell becomes its
/// (premultiplied) average over the part inside the bounds.
pub(crate) fn mosaic(src: &Image, out: Rect, ctx: &Ctx, cell: f32) -> Vec<f32> {
    let n = src.ch;
    let width = out.width() as usize;
    let height = out.height() as usize;
    if width == 0 || height == 0 || n == 0 {
        return Vec::new();
    }
    let cs = cell.max(1.0).round() as i32;
    let b = ctx.bounds;
    let Some(row_stride) = width.checked_mul(n) else { return Vec::new() };
    let Some(len) = row_stride.checked_mul(height) else { return Vec::new() };
    let mut res = vec![0.0f32; len];
    let mut acc = vec![0.0f32; n];
    let cx0 = (out.x0 - b.x0).div_euclid(cs);
    let cx1 = (out.x1 - 1 - b.x0).div_euclid(cs);
    let cy0 = (out.y0 - b.y0).div_euclid(cs);
    let cy1 = (out.y1 - 1 - b.y0).div_euclid(cs);

    // Average each cell once per tile, rather than once per output scanline.
    for cy in cy0..=cy1 {
        for cx in cx0..=cx1 {
            let cell_rect = Rect::new(b.x0 + cx * cs, b.y0 + cy * cs, b.x0 + (cx + 1) * cs, b.y0 + (cy + 1) * cs);
            let r = cell_rect.intersect(&b);
            acc.fill(0.0);
            let mut count = 0.0;
            if n == 4
                && let Some((sum, samples)) = mosaic_sum4(src, r, ctx.alpha)
            {
                acc.copy_from_slice(&sum);
                count = samples;
            } else {
                for yy in r.y0..r.y1 {
                    for xx in r.x0..r.x1 {
                        let a = if ctx.alpha { src.get(xx, yy, n - 1) } else { 1.0 };
                        for (c, v) in acc.iter_mut().enumerate() {
                            let s = src.get(xx, yy, c);
                            *v += if ctx.alpha && c < n - 1 { s * a } else { s };
                        }
                        count += 1.0;
                    }
                }
            }
            if count > 0.0 {
                for v in acc.iter_mut() {
                    *v /= count;
                }
            }
            if ctx.alpha {
                let a = acc[n - 1];
                for v in acc.iter_mut().take(n - 1) {
                    *v = if a > 1e-7 { *v / a } else { 0.0 };
                }
            }

            // Use the full cell for output clipping, preserving partial cells
            // when the requested output extends beyond the averaging bounds.
            let write = cell_rect.intersect(&out);
            let first_row = write.y0.abs_diff(out.y0) as usize;
            let first_pixel = write.x0.abs_diff(out.x0) as usize;
            for row in res.chunks_exact_mut(row_stride).skip(first_row).take(write.height() as usize) {
                for px in row.chunks_exact_mut(n).skip(first_pixel).take(write.width() as usize) {
                    px.copy_from_slice(&acc);
                }
            }
        }
    }
    res
}

/// Read each four-channel pixel once, keeping independent channel sums in registers.
/// Preserve the original row/pixel addition order and alpha arithmetic.
fn mosaic_sum4(src: &Image, r: Rect, alpha: bool) -> Option<([f32; 4], f32)> {
    if r.intersect(&src.rect) != r {
        return None;
    }
    let stride = (src.rect.width() as usize).checked_mul(4)?;
    let offset = (r.x0.abs_diff(src.rect.x0) as usize).checked_mul(4)?;
    let width = (r.width() as usize).checked_mul(4)?;
    let mut sum = [0.0; 4];
    let mut count = 0.0;
    for y in r.y0..r.y1 {
        let start = (y.abs_diff(src.rect.y0) as usize).checked_mul(stride)?.checked_add(offset)?;
        let row = src.data.get(start..start.checked_add(width)?)?;
        for pixel in row.as_chunks::<4>().0 {
            let a = if alpha { pixel[3] } else { 1.0 };
            for c in 0..3 {
                sum[c] += if alpha { pixel[c] * a } else { pixel[c] };
            }
            sum[3] += pixel[3];
            count += 1.0;
        }
    }
    Some((sum, count))
}

/// The brightness of the gray that Emboss gives a flat area, as a layer of `sample` depth stores it: 128 of 255 in 8 bit.
/// A float layer stores it unrounded, but still through the layer's colour model (CMYK inks).
fn flat_relief_luma(ctx: &Ctx, sample: SampleType) -> f32 {
    let stored = from_rgba(&fmt(ctx), [0.5, 0.5, 0.5, 1.0]);
    let steps = match sample {
        SampleType::U8 => 255.0,
        SampleType::U16 => 65535.0,
        _ => return luma(ctx, &stored),
    };
    let stored: Vec<f32> = stored.iter().map(|v| (v * steps).round() / steps).collect();
    luma(ctx, &stored)
}

/// Emboss: gray relief from luminance differences along the light angle.
///
/// The two compared points lie half `height` away on each side, bilinearly sampled
/// (`(r * cos(angle), -r * sin(angle))` with `r = height.max(1.0) * 0.5`).
/// Flat areas stay at `0.5` (128 in 8-bit). In 8 bits non-zero differences are centered on
/// `128 / 255` with a tiny nudge toward 128 so exact 8-bit halves round toward 128; at other
/// depths (`sample` is 16-bit or 32-bit float) the result is `0.5 + difference`, continuous
/// through flat areas and keeping the sign of faint slopes.
///
/// A fully transparent pixel counts as the gray of a flat area (see [`flat_relief_luma`]), whatever
/// colour is stored under it (#29753).
pub(crate) fn emboss(src: &Image, out: Rect, ctx: &Ctx, angle: f32, height: f32, amount: f32, sample: SampleType) -> Vec<f32> {
    let n = src.ch;
    let empty = flat_relief_luma(ctx, sample) as f64;
    let w = out.width() as usize;
    if w == 0 || out.height() == 0 || n == 0 {
        return Vec::new();
    }
    let (s, c) = if !angle.is_finite() {
        (0.0f64, 1.0f64)
    } else {
        let a = angle.rem_euclid(360.0);
        if a == 0.0 || a == 360.0 {
            (0.0, 1.0)
        } else if a == 90.0 {
            (1.0, 0.0)
        } else if a == 180.0 {
            (0.0, -1.0)
        } else if a == 270.0 {
            (-1.0, 0.0)
        } else {
            (a as f64).to_radians().sin_cos()
        }
    };
    let r = (height.max(1.0) as f64) * 0.5;
    let dx = if c == 0.0 { 0.0 } else { c * r };
    let dy = if s == 0.0 { 0.0 } else { -s * r };
    let k = if amount.is_finite() { amount as f64 / 100.0 } else { 0.0 };
    let mut res = src.crop(out);
    let outside_lum = luma(ctx, &vec![0.0f32; n]) as f64;
    let min_x = src.rect.x0 as f64 - 1.0;
    let max_x = src.rect.x1 as f64;
    let min_y = src.rect.y0 as f64 - 1.0;
    let max_y = src.rect.y1 as f64;
    let lum_at = |ix: i64, iy: i64| -> f64 {
        if let (Ok(x), Ok(y)) = (i32::try_from(ix), i32::try_from(iy))
            && src.rect.contains(x, y)
        {
            let px = src.px(x, y);
            if ctx.alpha && px[n - 1] <= 0.0 { empty } else { luma(ctx, px) as f64 }
        } else {
            outside_lum
        }
    };
    let sample_lum = |sx: f64, sy: f64| -> f64 {
        if src.rect.is_empty() || !(sx > min_x && sx < max_x && sy > min_y && sy < max_y) {
            return outside_lum;
        }
        let fx0 = sx.floor();
        let fy0 = sy.floor();
        let x0 = fx0 as i64;
        let y0 = fy0 as i64;
        let fx = sx - fx0;
        let fy = sy - fy0;
        let row0 = if fx == 0.0 {
            lum_at(x0, y0)
        } else {
            let a = lum_at(x0, y0);
            a + fx * (lum_at(x0 + 1, y0) - a)
        };
        if fy == 0.0 {
            row0
        } else {
            let row1 = if fx == 0.0 {
                lum_at(x0, y0 + 1)
            } else {
                let a = lum_at(x0, y0 + 1);
                a + fx * (lum_at(x0 + 1, y0 + 1) - a)
            };
            row0 + fy * (row1 - row0)
        }
    };
    // Tiny bias (~0.000255 8-bit levels) toward 128 so exact halves round toward 128
    // under 8-bit quantization `(v * 255.0 + 0.5) as u8`, while remaining invisible
    // for non-half values and surviving f32 storage.
    const HALF_BIAS: f64 = 1e-6;
    const MID_8: f64 = 128.0 / 255.0;
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = (out.x0 as f64 + (i % w) as f64, out.y0 as f64 + (i / w) as f64);
        let delta = k * (sample_lum(x + dx, y + dy) - sample_lum(x - dx, y - dy));
        let g = if !delta.is_finite() {
            0.5
        } else if sample != SampleType::U8 {
            (0.5 + delta) as f32
        } else if delta.abs() < 1e-7 {
            0.5
        } else if delta > 0.0 {
            (MID_8 + delta - HALF_BIAS) as f32
        } else {
            (MID_8 + delta + HALF_BIAS) as f32
        };
        set_gray(ctx, px, g.clamp(0.0, 1.0));
    }
    res
}

/// Find Edges: Sobel magnitude per colour channel, dark edges on white (CMYK samples are ink, so
/// there the edge strength is the ink itself). At full strength, as Photoshop's: a 60-level step
/// darkens by 240 (Photoshop 27.11; a quarter of that was 4× too pale).
/// Empty neighbors supply the model's white, regardless of their hidden color.
pub(crate) fn find_edges(src: &Image, out: Rect, ctx: &Ctx) -> Vec<f32> {
    let n = src.ch;
    let cc = if ctx.alpha { n - 1 } else { n };
    let sub = subtractive(ctx);
    let white = if sub { vec![0.0; cc] } else { from_rgba(&fmt(ctx), [1.0; 4]) };
    let mut res = src.crop(out);
    let w = out.width() as usize;
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = (out.x0 + (i % w) as i32, out.y0 + (i / w) as i32);
        for (c, v) in px.iter_mut().enumerate().take(cc) {
            let g = |dx: i32, dy: i32| {
                if ctx.alpha && src.get(x + dx, y + dy, cc) == 0.0 { white[c] } else { src.get(x + dx, y + dy, c) }
            };
            let gx = (g(1, -1) + 2.0 * g(1, 0) + g(1, 1)) - (g(-1, -1) + 2.0 * g(-1, 0) + g(-1, 1));
            let gy = (g(-1, 1) + 2.0 * g(0, 1) + g(1, 1)) - (g(-1, -1) + 2.0 * g(0, -1) + g(1, -1));
            let e = (gx * gx + gy * gy).sqrt().clamp(0.0, 1.0);
            *v = if sub { e } else { 1.0 - e };
        }
    }
    res
}
