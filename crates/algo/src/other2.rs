//! Filter › Other: Custom (5×5 convolution) and HSB/HSL, and the fixed kernels of Filter › Blur › Blur and Blur More.

use photocraft_color::{ColorMode, SampleType};
use photocraft_geom::Rect;

use crate::fxutil::{ncol, rgba, set_rgba, xy};
use crate::image::Image;
use crate::{Ctx, HsbModel};

/// Custom: `Σ kernel·pixel / scale + offset/255` per colour channel (alpha
/// kept). Kernels shorter than 25 entries are zero-padded. A fully transparent
/// neighbour has no colour, so the centre pixel's colour stands in for it. CMYK samples are
/// ink, so there it runs on `1 - ink` and a positive offset brightens.
pub(crate) fn custom(src: &Image, out: Rect, ctx: &Ctx, kernel: &[f32], scale: f32, offset: f32) -> Vec<f32> {
    let n = src.ch;
    let cc = ncol(ctx, n);
    let k: Vec<(i32, i32, f32)> =
        (0..25).filter_map(|i| kernel.get(i).copied().filter(|v| *v != 0.0).map(|v| (i as i32 % 5 - 2, i as i32 / 5 - 2, v))).collect();
    let s = if scale == 0.0 { 1.0 } else { scale };
    let off = offset / 255.0;
    let sub = crate::fxutil::subtractive(ctx);
    let mut res = src.crop(out);
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        for (c, v) in px.iter_mut().enumerate().take(cc) {
            // CMYK: convolve brightness (1 - ink), then back to ink.
            let lum = |v: f32| if sub { 1.0 - v } else { v };
            let sum: f32 = k
                .iter()
                .map(|&(dx, dy, w)| {
                    let (nx, ny) = (x + dx, y + dy);
                    let empty = ctx.alpha && src.get(nx, ny, cc) <= 0.0;
                    let (sx, sy) = if empty { (x, y) } else { (nx, ny) };
                    lum(src.get(sx, sy, c)) * w
                })
                .sum();
            *v = lum(sum / s + off);
        }
    }
    res
}

/// The pixels the Blur kernel `[0 1 0; 1 4 1; 0 1 0] / 8` reads, with their weights in eighths.
const BLUR_KERNEL: [(i32, i32, u8); 5] = [(0, 0, 4), (-1, 0, 1), (1, 0, 1), (0, -1, 1), (0, 1, 1)];

/// The pixels the Blur More kernel `[1 2 1; 2 2 2; 1 2 1] / 14` reads, with their weights in fourteenths.
const BLUR_MORE_KERNEL: [(i32, i32, u8); 9] = [(-1, -1, 1), (0, -1, 2), (1, -1, 1), (-1, 0, 2), (0, 0, 2), (1, 0, 2), (-1, 1, 1), (0, 1, 2), (1, 1, 1)];

/// Whether Blur weights the colour of a layer by its alpha, blurs it alone, or leaves the pixel.
enum BlurColor {
    Weighted,
    Plain,
    Skip,
}

impl BlurColor {
    fn of(ctx: &Ctx, locked: bool, alpha: f32) -> Self {
        match (ctx.alpha, locked) {
            (false, _) => Self::Plain,
            (true, false) => Self::Weighted,
            (true, true) if alpha > 0.0 => Self::Plain,
            (true, true) => Self::Skip,
        }
    }
}

/// Channel `c` of the neighbour at `dx, dy`. With transparency `locked`, an empty neighbour has no
/// colour of its own and counts as the pixel itself.
fn blur_sample(src: &Image, (x, y): (i32, i32), (dx, dy): (i32, i32), c: usize, locked: bool) -> f32 {
    if locked && src.get(x + dx, y + dy, src.ch - 1) <= 0.0 { src.get(x, y, c) } else { src.get(x + dx, y + dy, c) }
}

/// Blur: the fixed [`BLUR_KERNEL`]. Colour is weighted by alpha, or with transparency `locked`
/// blurred alone, keeping alpha.
pub(crate) fn blur_kernel(src: &Image, out: Rect, ctx: &Ctx, locked: bool) -> Vec<f32> {
    blur_with(&BLUR_KERNEL, 8, false, src, out, ctx, locked)
}

/// Blur More: the fixed [`BLUR_MORE_KERNEL`]. Shares [`blur_kernel`]'s alpha weighting and lock handling.
/// `apply` runs Blur More this way only where it was measured, as [`blur_more_kernel_u8`] ([`unmeasured_blur_more`] otherwise).
pub(crate) fn blur_more_kernel(src: &Image, out: Rect, ctx: &Ctx, locked: bool) -> Vec<f32> {
    blur_with(&BLUR_MORE_KERNEL, 14, true, src, out, ctx, locked)
}

/// The float blur of `taps` over `denom`. Blur keeps its f32 weights (`exact` false). With `exact`
/// (Blur More) the whole-number weighted samples add up in f64 and are divided once, so that samples
/// which cancel do cancel, and a fully transparent neighbour is skipped, not multiplied by zero, so a
/// NaN or infinite colour hidden in it cannot reach a visible pixel.
fn blur_with(taps: &[(i32, i32, u8)], denom: u8, exact: bool, src: &Image, out: Rect, ctx: &Ctx, locked: bool) -> Vec<f32> {
    let n = src.ch;
    let cc = ncol(ctx, n);
    let locked = locked && ctx.alpha;
    // Weights that add up to 1, so a large 32-bit value cannot overflow the sum.
    let k: Vec<(i32, i32, f32)> = taps.iter().map(|&(dx, dy, w)| (dx, dy, f32::from(w) / f32::from(denom))).collect();
    let mut res = src.crop(out);
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        let sum = |c: usize| -> f32 {
            if exact {
                let total: f64 = taps.iter().map(|&(dx, dy, w)| f64::from(w) * f64::from(blur_sample(src, (x, y), (dx, dy), c, locked))).sum();
                (total / f64::from(denom)) as f32
            } else {
                k.iter().map(|&(dx, dy, w)| w * blur_sample(src, (x, y), (dx, dy), c, locked)).sum()
            }
        };
        match BlurColor::of(ctx, locked, px[n - 1]) {
            BlurColor::Skip => {}
            BlurColor::Plain => {
                for (c, v) in px.iter_mut().enumerate().take(cc) {
                    *v = sum(c);
                }
            }
            BlurColor::Weighted => {
                // In f64: rounded f32 sums can divide to just above the largest f32.
                let at = |dx: i32, dy: i32, c: usize| f64::from(src.get(x + dx, y + dy, c));
                let weight = |w: u8| f64::from(w) / f64::from(denom);
                let alpha: f64 = taps.iter().map(|&(dx, dy, w)| weight(w) * at(dx, dy, cc)).sum();
                for (c, v) in px.iter_mut().enumerate().take(cc) {
                    let weighted: f64 = taps
                        .iter()
                        .map(|&(dx, dy, w)| {
                            let a = at(dx, dy, cc);
                            if exact && a == 0.0 { 0.0 } else { weight(w) * a * at(dx, dy, c) }
                        })
                        .sum();
                    *v = if alpha > 0.0 { (weighted / alpha) as f32 } else { 0.0 };
                }
                px[cc] = alpha as f32;
            }
        }
    }
    res
}

/// [`blur_kernel`] in 8-bit whole numbers, rounded as the reference application does: every sum is
/// `(sum + 4) / 8`, and colour is multiplied by alpha, and divided by it again, in 8-bit steps.
/// CMYK rounds on `255 - ink`; Lab's a and b are weighted by their distance from neutral (128).
pub(crate) fn blur_kernel_u8(src: &Image, out: Rect, ctx: &Ctx, locked: bool) -> Vec<f32> {
    blur_u8_with(&BLUR_KERNEL, 8, src, out, ctx, locked)
}

/// What Blur More runs as where its alpha weighting was not measured: `Some` Custom convolution for
/// a locked layer, one with no alpha, or any mode or depth but 8-bit RGB; `None` for the measured case
/// and for every other filter. `rgb_document` tells the document's mode apart from the layer's:
/// Multichannel documents keep their layers in RGB too ([`crate::paint::in_document_mode`]).
pub(crate) fn unmeasured_blur_more(params: &crate::FilterParams, format: photocraft_color::PixelFormat, rgb_document: bool) -> Option<crate::FilterParams> {
    let crate::FilterParams::BlurMore { transparency_locked } = params else { return None };
    let measured = !transparency_locked && format.alpha && rgb_document && format.mode == ColorMode::Rgb && format.sample == photocraft_color::SampleType::U8;
    (!measured).then(blur_more_custom)
}

/// Blur More's kernel as halves, over [`BLUR_MORE_SCALE`].
const BLUR_MORE_HALVES: [f32; 25] = [
    0.0, 0.0, 0.0, 0.0, 0.0, //
    0.0, 0.5, 1.0, 0.5, 0.0, //
    0.0, 1.0, 1.0, 1.0, 0.0, //
    0.0, 0.5, 1.0, 0.5, 0.0, //
    0.0, 0.0, 0.0, 0.0, 0.0,
];
const BLUR_MORE_SCALE: f32 = 7.0;

/// Blur More as [`custom`] runs it (the same kernel as halves over 7, whose whole-number rounding
/// was not measured, #27886).
fn blur_more_custom() -> crate::FilterParams {
    crate::FilterParams::Custom { kernel: BLUR_MORE_HALVES.to_vec(), scale: BLUR_MORE_SCALE, offset: 0.0 }
}

/// [`blur_more_kernel`] in 8-bit whole numbers, rounding sums with `(sum + 7) / 14`. A pixel whose
/// 3×3 neighbourhood is fully opaque has no alpha to weight: it keeps the Custom convolution's result,
/// which can round a tie the other way.
pub(crate) fn blur_more_kernel_u8(src: &Image, out: Rect, ctx: &Ctx, locked: bool) -> Vec<f32> {
    let mut res = blur_u8_with(&BLUR_MORE_KERNEL, 14, src, out, ctx, locked);
    let opaque = custom(src, out, ctx, &BLUR_MORE_HALVES, BLUR_MORE_SCALE, 0.0);
    let n = src.ch;
    for (i, (px, custom_px)) in res.chunks_exact_mut(n).zip(opaque.chunks_exact(n)).enumerate() {
        let (x, y) = xy(out, i);
        if BLUR_MORE_KERNEL.iter().all(|&(dx, dy, _)| src.get(x + dx, y + dy, n - 1) >= 1.0) {
            px.copy_from_slice(custom_px);
        }
    }
    res
}

fn blur_u8_with(taps: &[(i32, i32, u8)], denom: i32, src: &Image, out: Rect, ctx: &Ctx, locked: bool) -> Vec<f32> {
    let n = src.ch;
    let cc = ncol(ctx, n);
    let locked = locked && ctx.alpha;
    let sub = crate::fxutil::subtractive(ctx);
    let q8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as i32;
    let light = |v: i32| if sub { 255 - v } else { v };
    let neutral = |c: usize| if ctx.mode == ColorMode::Lab && (1..3).contains(&c) { 128 } else { 0 };
    let half = denom / 2;
    let ratio = |f: &dyn Fn(i32, i32) -> i32| (taps.iter().map(|&(dx, dy, w)| i32::from(w) * f(dx, dy)).sum::<i32>() + half).div_euclid(denom);
    let mut res = src.crop(out);
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        let color = |dx: i32, dy: i32, c: usize| light(q8(blur_sample(src, (x, y), (dx, dy), c, locked)));
        match BlurColor::of(ctx, locked, px[n - 1]) {
            BlurColor::Skip => {}
            BlurColor::Plain => {
                for (c, v) in px.iter_mut().enumerate().take(cc) {
                    *v = light(ratio(&|dx, dy| color(dx, dy, c))) as f32 / 255.0;
                }
            }
            BlurColor::Weighted => {
                let alpha_at = |dx: i32, dy: i32| q8(src.get(x + dx, y + dy, cc));
                let alpha = ratio(&alpha_at);
                for (c, v) in px.iter_mut().enumerate().take(cc) {
                    let zero = neutral(c);
                    let weighted = ratio(&|dx, dy| ((color(dx, dy, c) - zero) * alpha_at(dx, dy) + 127).div_euclid(255));
                    // Rounds half away from the neutral value.
                    let level = (weighted.abs() * 255 + alpha / 2).checked_div(alpha).map(|v| (zero + v * weighted.signum()).clamp(0, 255));
                    *v = level.map_or(0.0, |v| light(v) as f32 / 255.0);
                }
                px[cc] = alpha as f32 / 255.0;
            }
        }
    }
    res
}

/// [`custom`] on 8-bit samples. In RGB the reference application divides in whole numbers (#27886).
pub(crate) fn custom_8bit(src: &Image, out: Rect, ctx: &Ctx, kernel: &[f32], scale: f32, offset: f32) -> Vec<f32> {
    custom_rgb8(src, out, ctx, kernel, scale, offset).unwrap_or_else(|| custom(src, out, ctx, kernel, scale, offset))
}

/// The measured rule: multiply by `2^bits / scale`, rounded down, and shift the product back.
/// `bits` shrinks as the weights grow, so that the product fits in 32 bits; that is why large
/// weights lose precision. `None` for what was not measured: another mode, a value that is not a
/// whole number or is out of the dialog's range, and a matrix of zeros.
fn custom_rgb8(src: &Image, out: Rect, ctx: &Ctx, kernel: &[f32], scale: f32, offset: f32) -> Option<Vec<f32>> {
    let whole = |v: f32| (v.fract() == 0.0 && v.abs() <= 9999.0).then_some(v as i64);
    let (scale, offset) = (whole(scale).filter(|s| *s > 0)?, whole(offset)?);
    let mut cells = Vec::with_capacity(25);
    for (i, &weight) in (0..25).zip(kernel) {
        let weight = whole(weight)?;
        if weight != 0 {
            cells.push((i % 5 - 2, i / 5 - 2, weight));
        }
    }
    if ctx.mode != ColorMode::Rgb || cells.is_empty() {
        return None;
    }
    let positive: i64 = cells.iter().map(|c| c.2.max(0)).sum();
    let negative: i64 = cells.iter().map(|c| c.2.min(0)).sum();
    let largest = 255 * positive.max(-negative);
    let bits = 31_u32.saturating_sub(i64::BITS - largest.leading_zeros()).min(16);
    let factor = (1_i64 << bits) / scale;
    let mut res = src.crop(out);
    for (i, px) in res.chunks_exact_mut(src.ch).enumerate() {
        let (x, y) = xy(out, i);
        for (c, v) in px.iter_mut().enumerate().take(ncol(ctx, src.ch)) {
            let level = |dx: i32, dy: i32| {
                let empty = ctx.alpha && src.get(x + dx, y + dy, src.ch - 1) <= 0.0;
                let (sx, sy) = if empty { (x, y) } else { (x + dx, y + dy) };
                (src.get(sx, sy, c) * 255.0).round() as i64
            };
            let sum: i64 = cells.iter().map(|&(dx, dy, weight)| weight * level(dx, dy)).sum();
            let divided = ((sum + scale / 2) * factor) >> bits;
            *v = (divided + offset).clamp(0, 255) as f32 / 255.0;
        }
    }
    Some(res)
}

/// RGB → HSB (hue, saturation, brightness), all 0–1.
pub(crate) fn rgb_to_hsb(c: [f32; 3]) -> [f32; 3] {
    let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let d = mx - mn;
    let h = hue(c, mx, d);
    [h, if mx > 0.0 { d / mx } else { 0.0 }, mx]
}

/// RGB → HSL, all 0–1.
pub(crate) fn rgb_to_hsl(c: [f32; 3]) -> [f32; 3] {
    let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let d = mx - mn;
    let l = (mx + mn) / 2.0;
    // Reconstructing the range from rounded lightness can make a fully saturated colour
    // fall just below 1, which the Replace Color picker amplifies to a full slider change.
    let range = if l <= 0.5 { mx + mn } else { (1.0 - mx) + (1.0 - mn) };
    let s = if d <= 0.0 { 0.0 } else { d / range.max(1e-7) };
    [hue(c, mx, d), s.clamp(0.0, 1.0), l]
}

fn hue(c: [f32; 3], mx: f32, d: f32) -> f32 {
    if d <= 0.0 {
        return 0.0;
    }
    let h = if mx == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if mx == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    h / 6.0
}

/// Chroma/min helper: RGB from hue, chroma and the value to add.
fn from_hcm(h: f32, chroma: f32, m: f32) -> [f32; 3] {
    let hp = h.rem_euclid(1.0) * 6.0;
    let x = chroma * (1.0 - (hp.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match hp as i32 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    [r + m, g + m, b + m]
}

pub(crate) fn hsb_to_rgb(c: [f32; 3]) -> [f32; 3] {
    let chroma = c[2] * c[1];
    from_hcm(c[0], chroma, c[2] - chroma)
}

pub(crate) fn hsl_to_rgb(c: [f32; 3]) -> [f32; 3] {
    let chroma = (1.0 - (2.0 * c[2] - 1.0).abs()) * c[1];
    from_hcm(c[0], chroma, c[2] - chroma / 2.0)
}

/// The channel between the full and the empty one of a pure colour in 8 bit, from red (0) to yellow (42), as measured:
/// slightly S-shaped (#30239).
const HUE_RAMP: [u8; 43] = [
    0, 7, 14, 21, 28, 34, 40, 47, 53, 59, 65, 71, 76, 82, 88, 93, 99, 104, 110, 115, 121, 126, 132, 137, 142, 148, 153, 159, 165, 170, 176, 182, 187, 193, 199,
    205, 211, 218, 224, 231, 237, 244, 255,
];

/// The fully saturated colour of an 8-bit hue, of which 256 make a full turn. Yellow, green, blue and magenta each take
/// two hues.
fn pure_colour(hue: i32) -> [i32; 3] {
    let ramp = |i: i32| HUE_RAMP.get(i as usize).map_or(255, |v| i32::from(*v));
    match hue {
        ..=42 => [255, ramp(hue), 0],
        43..=85 => [ramp(85 - hue), 255, 0],
        86..=128 => [0, 255, ramp(hue - 86)],
        129..=170 => [0, ramp(170 - hue), 255],
        171..=213 => [ramp(hue - 171), 0, 255],
        _ => [255, 0, ramp(256 - hue)],
    }
}

/// The 8-bit RGB of an 8-bit HSB or HSL colour: its pure colour with every channel moved between the lowest and the
/// highest value that saturation and brightness or lightness leave.
fn decode_8bit([hue, saturation, last]: [i32; 3], model: HsbModel) -> [i32; 3] {
    pure_colour(hue).map(|c| {
        let (sum, parts) = if model == HsbModel::Hsb {
            (last * (255 * (255 - saturation) + saturation * c), 255 * 255)
        } else if (saturation, last) == (255, 128) {
            // The middle lightness keeps the pure colour itself.
            (c, 1)
        } else {
            (last * 255 * 510 + (255 - (2 * last - 255).abs()) * saturation * (2 * c - 255), 255 * 510)
        };
        ((2 * sum + parts) / (2 * parts)).clamp(0, 255)
    })
}

/// HSB/HSL: reinterprets the three colour channels — encodes RGB as
/// H, S, B/L in the R, G, B channels, or decodes such channels back to RGB.
pub(crate) fn hsb_hsl(src: &Image, out: Rect, ctx: &Ctx, input: HsbModel, output: HsbModel, sample: SampleType) -> Vec<f32> {
    let n = src.ch;
    let mut res = src.crop(out);
    if input == output {
        return res;
    }
    let native = ctx.mode == ColorMode::Rgb;
    if native && input != HsbModel::Rgb && sample == SampleType::U8 {
        for px in res.chunks_exact_mut(n) {
            let levels = std::array::from_fn(|c| (px[c].clamp(0.0, 1.0) * 255.0).round() as i32);
            let rgb = decode_8bit(levels, input);
            px.iter_mut().zip(rgb).for_each(|(v, level)| *v = level as f32 / 255.0);
        }
        // HSB to HSL and back go through 8-bit RGB, then on as any 8-bit RGB does (#30239).
        return hsb_hsl(&Image { rect: out, ch: n, data: res }, out, ctx, HsbModel::Rgb, output, sample);
    }
    let byte_hue = native && input == HsbModel::Rgb && sample == SampleType::U8;
    for px in res.chunks_exact_mut(n) {
        let c4 = if native { [px[0], px[1], px[2], 1.0] } else { rgba(ctx, px) };
        let c = [c4[0].clamp(0.0, 1.0), c4[1].clamp(0.0, 1.0), c4[2].clamp(0.0, 1.0)];
        let rgb = match input {
            HsbModel::Rgb => c,
            HsbModel::Hsb => hsb_to_rgb(c),
            HsbModel::Hsl => hsl_to_rgb(c),
        };
        let mut o = match output {
            HsbModel::Rgb => rgb,
            HsbModel::Hsb => rgb_to_hsb(rgb),
            HsbModel::Hsl => rgb_to_hsl(rgb),
        };
        if byte_hue {
            // Hue is cyclic: a full turn is 256 steps and wraps to red (#30236).
            o[0] = (o[0] * 256.0).round().rem_euclid(256.0) / 255.0;
        }
        if native {
            px[..3].copy_from_slice(&o);
        } else {
            set_rgba(ctx, px, [o[0], o[1], o[2], c4[3]]);
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::{PixelFormat, SampleType};
    use photocraft_raster::Surface;

    const DEPTHS: [SampleType; 3] = [SampleType::U8, SampleType::U16, SampleType::F32];

    fn custom_fixture(depth: SampleType, mode: ColorMode, alpha: bool) -> (Surface, Rect) {
        let b = Rect::new(-2, -1, 3, 4);
        let format = PixelFormat::new(mode, depth, alpha);
        let mut src = Surface::new(format);
        let mut pixels = Vec::new();
        for y in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                for c in 0..format.channels() {
                    pixels.push(((x - b.x0) + 5 * (y - b.y0) + 3 * c as i32) as f32 / 40.0);
                }
            }
        }
        src.write_region(b, &pixels);
        (src, b)
    }

    fn assert_sample(actual: f32, expected: f32, depth: SampleType) {
        let (expected, tolerance) = match depth {
            SampleType::U8 => (expected.clamp(0.0, 1.0), 1.0 / 255.0),
            SampleType::U16 => (expected.clamp(0.0, 1.0), 1.0 / 65535.0),
            SampleType::F32 => (expected, 1e-6),
        };
        assert!((actual - expected).abs() <= tolerance, "{depth:?}: {actual} != {expected}");
    }

    fn run_custom(src: &Surface, b: Rect, kernel: Vec<f32>, scale: f32, offset: f32) -> Surface {
        crate::apply_in(src, &crate::FilterParams::Custom { kernel, scale, offset }, b, b, None, b)
    }

    #[test]
    fn custom_all_25_taps_use_row_major_offsets_and_repeat_canvas_edges() {
        for depth in DEPTHS {
            let (src, b) = custom_fixture(depth, ColorMode::Rgb, true);
            for tap in 0..25 {
                let mut kernel = vec![0.0; 25];
                kernel[tap] = 1.0;
                let out = run_custom(&src, b, kernel, 1.0, 0.0);
                let (dx, dy) = (tap as i32 % 5 - 2, tap as i32 / 5 - 2);
                for y in b.y0..b.y1 {
                    for x in b.x0..b.x1 {
                        let expected = src.pixel((x + dx).clamp(b.x0, b.x1 - 1), (y + dy).clamp(b.y0, b.y1 - 1));
                        let actual = out.pixel(x, y);
                        for c in 0..3 {
                            assert_sample(actual[c], expected[c], depth);
                        }
                        assert_eq!(actual[3], src.pixel(x, y)[3], "tap={tap}, alpha must not shift");
                    }
                }
            }
        }
    }

    #[test]
    fn custom_short_kernel_zero_pads_and_ignores_entries_after_25() {
        for depth in DEPTHS {
            let (src, b) = custom_fixture(depth, ColorMode::Rgb, true);
            let mut short = vec![0.0; 13];
            short[0] = 0.25;
            short[12] = 0.75;
            let mut padded = short.clone();
            padded.resize(25, 0.0);
            let mut long = padded.clone();
            long.extend([1e6, -1e6, f32::NAN]);
            let out = run_custom(&src, b, short, 1.0, 0.0);
            assert_eq!(out.read_region(b), run_custom(&src, b, padded, 1.0, 0.0).read_region(b));
            assert_eq!(out.read_region(b), run_custom(&src, b, long, 1.0, 0.0).read_region(b));
            for y in b.y0..b.y1 {
                for x in b.x0..b.x1 {
                    let corner = src.pixel((x - 2).max(b.x0), (y - 2).max(b.y0));
                    let centre = src.pixel(x, y);
                    let actual = out.pixel(x, y);
                    for c in 0..3 {
                        assert_sample(actual[c], 0.25 * corner[c] + 0.75 * centre[c], depth);
                    }
                }
            }
        }
    }

    #[test]
    fn custom_scale_zero_is_one_and_offset_is_in_255ths() {
        for depth in DEPTHS {
            let (src, b) = custom_fixture(depth, ColorMode::Rgb, true);
            let before = src.read_region(b);
            let mut kernel = vec![0.0; 25];
            kernel[12] = 2.0;
            let out = run_custom(&src, b, kernel.clone(), 0.0, -51.0);
            assert_eq!(out.read_region(b), run_custom(&src, b, kernel, 1.0, -51.0).read_region(b));
            for y in b.y0..b.y1 {
                for x in b.x0..b.x1 {
                    let original = src.pixel(x, y);
                    let actual = out.pixel(x, y);
                    for c in 0..3 {
                        assert_sample(actual[c], 2.0 * original[c] - 0.2, depth);
                    }
                    assert_eq!(actual[3], original[3]);
                }
            }
            assert_eq!(src.read_region(b), before);
        }
    }

    #[test]
    fn custom_neighbourhood_convolution_preserves_each_pixels_alpha() {
        for depth in DEPTHS {
            for mode in [ColorMode::Rgb, ColorMode::Cmyk] {
                let (src, b) = custom_fixture(depth, mode, true);
                let out = run_custom(&src, b, vec![1.0; 25], 25.0, 0.0);
                let alpha = src.channels() - 1;
                assert_ne!(out.pixel(b.x0, b.y0)[0], src.pixel(b.x0, b.y0)[0], "fixture must change colour");
                for y in b.y0..b.y1 {
                    for x in b.x0..b.x1 {
                        assert_eq!(out.pixel(x, y)[alpha], src.pixel(x, y)[alpha], "{depth:?}, {mode:?}, {x},{y}");
                    }
                }
            }
        }
    }

    #[test]
    fn custom_cmyk_convolves_brightness_including_black_with_or_without_alpha() {
        for depth in DEPTHS {
            for alpha in [false, true] {
                let (src, b) = custom_fixture(depth, ColorMode::Cmyk, alpha);
                for offset in [-51.0, 51.0] {
                    let mut kernel = vec![0.0; 25];
                    kernel[12] = 2.0;
                    let out = run_custom(&src, b, kernel, 1.0, offset);
                    for y in b.y0..b.y1 {
                        for x in b.x0..b.x1 {
                            let original = src.pixel(x, y);
                            let actual = out.pixel(x, y);
                            for c in 0..4 {
                                // Twice the reflected brightness, plus offset, then back to ink.
                                assert_sample(actual[c], 2.0 * original[c] - 1.0 - offset / 255.0, depth);
                            }
                            if alpha {
                                assert_eq!(actual[4], original[4]);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn custom_float_retains_hdr_while_integer_storage_clamps() {
        let b = Rect::new(0, 0, 1, 1);
        for depth in DEPTHS {
            let mut src = Surface::new(PixelFormat::new(ColorMode::Rgb, depth, true));
            src.fill_rect(b, &[0.0, 0.5, 1.0, 0.4]);
            let mut kernel = vec![0.0; 25];
            kernel[12] = 2.0;
            let out = run_custom(&src, b, kernel, 1.0, -51.0);
            let actual = out.pixel(0, 0);
            let original = src.pixel(0, 0);
            for c in 0..3 {
                assert_sample(actual[c], 2.0 * original[c] - 0.2, depth);
            }
            assert_eq!(actual[3], original[3]);
            if depth == SampleType::F32 {
                assert!(actual[0] < 0.0 && actual[2] > 1.0);
            } else {
                assert_eq!((actual[0], actual[2]), (0.0, 1.0));
            }
        }
    }

    /// A 3×3 RGBA float image with every pixel opaque black; Blur More's centre output is `(1, 1)`.
    fn blur_more_fixture() -> (Image, Rect, Ctx) {
        let b = Rect::new(0, 0, 3, 3);
        let mut src = Image::new(b, 4);
        for px in src.data.as_chunks_mut::<4>().0.iter_mut() {
            px[3] = 1.0;
        }
        (src, Rect::new(1, 1, 2, 2), Ctx { bounds: b, mode: ColorMode::Rgb, alpha: true })
    }

    #[test]
    fn blur_more_ignores_the_colour_of_a_transparent_neighbour() {
        let (mut src, out, ctx) = blur_more_fixture();
        for px in src.data.as_chunks_mut::<4>().0.iter_mut() {
            px[0] = 0.5;
        }
        // The top left neighbour is empty and holds NaN and infinity.
        src.data[..4].copy_from_slice(&[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0]);
        let got = blur_more_kernel(&src, out, &ctx, false);
        assert!(got.iter().all(|v| v.is_finite()), "{got:?}");
        assert!((got[0] - 0.5).abs() < 1e-6 && (got[3] - 13.0 / 14.0).abs() < 1e-6, "{got:?}");
    }

    #[test]
    fn a_feathered_selection_does_not_bring_back_a_hidden_non_finite_colour() {
        let b = Rect::new(0, 0, 1, 1);
        let mut orig = Image::new(b, 4);
        orig.data.copy_from_slice(&[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0]);
        let mut data = vec![0.2, 0.4, 0.6, 1.0];
        let mut sel = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
        sel.fill_rect(b, &[0.5]);
        crate::mix_selection(&mut data, b, &sel, &orig, true);
        assert!(data.iter().all(|v| v.is_finite()), "{data:?}");
        assert_eq!(&data[..3], &[0.2, 0.4, 0.6], "{data:?}");
        assert_eq!(data[3], 0.5);
    }

    #[test]
    fn hsb_hsl_round_trip() {
        for c in [[0.2, 0.7, 0.4], [1.0, 0.0, 0.0], [0.5, 0.5, 0.5], [0.1, 0.2, 0.9], [0.9, 0.8, 0.05]] {
            let a = hsb_to_rgb(rgb_to_hsb(c));
            let b = hsl_to_rgb(rgb_to_hsl(c));
            for k in 0..3 {
                assert!((a[k] - c[k]).abs() < 1e-5 && (b[k] - c[k]).abs() < 1e-5, "{c:?} {a:?} {b:?}");
            }
        }
        assert_eq!(rgb_to_hsb([1.0, 0.0, 0.0]), [0.0, 1.0, 1.0]);
        let l = rgb_to_hsl([0.0, 0.0, 1.0]);
        assert!((l[0] - 2.0 / 3.0).abs() < 1e-6 && (l[2] - 0.5).abs() < 1e-6);
    }
}
