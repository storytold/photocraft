//! Smart Sharpen with Remove set to Lens Blur or Motion Blur (#32018, #4866).
//!
//! The blur to take away is a point spread: a filled disc for a lens out of focus, a line for motion. With `H` the blur
//! by that point spread and `D = I - H` what it takes out of a picture `y`, the result is `y + t D y + q D² y`: the
//! first two corrections of the Van Cittert series for the inverse of a blur (`H⁻¹ = I + D + D² + …`), weighted by
//! Amount. The first one is an unsharp mask with the point spread as its blur, the second one is what makes this a
//! deconvolution: it takes back the part of the first that the blur itself would have spread, which shows as a faint
//! ring of the opposite sign beside a strong edge.
//!
//! The weights, the sizes and the small offsets of the point spreads are fitted to the measured edges of #32018
//! (Lens Blur at 3 px and at 1 px, Motion Blur at 3 px and 0 degrees), which a centred point spread does not
//! reproduce: the reference sharpens the two sides of an edge by different amounts. Other radii and angles follow the
//! same rules and were not measured.
//!
//! The older variant of the filter (Use Legacy, #32024) has a point spread and weights of its own for Lens Blur
//! ([`legacy`]), and the Shadows and Highlights fades (#32022) hold the sharpening of every blur back by the tone of
//! the pixel ([`Fades`]); with them Gaussian Blur runs here too, through the Gaussian filter.
//!
//! Every sum is taken over whole pixels in a fixed order, the long rows of a point spread from exact running sums of
//! fixed-point samples, so a pixel gets the same value whichever tile computes it.

use std::collections::BTreeMap;

use photocraft_geom::Rect;

use super::legacy;
use super::tones::Fades;
use crate::image::Image;
use crate::{Ctx, SharpenBlur, SharpenOptions};

/// Smart Sharpen's radius range.
const RADIUS: (f32, f32) = (0.1, 64.0);
/// The weight of `D y` at Amount 100 %.
const FIRST: f64 = 0.7;
/// The weight of `D² y` at Amount 100 %; it grows with the square of Amount.
const SECOND: f64 = 0.2;
/// The share of the point spread that sits in a smaller copy of its shape at the same centre, and that copy's size.
const CORE: (f64, f64) = (0.15, 0.45);
/// Where a pixel reads the centre of the lens disc, in pixels right and down of itself.
const LENS_OFFSET: f64 = -0.12;
/// Where a pixel reads the middle of the motion line, in pixels along the line's direction.
const MOTION_OFFSET: f64 = 0.175;
/// Rows of a point spread this long or longer are read from the running sums.
const MIN_RUN: usize = 4;
/// Samples are kept as whole multiples of `1 / SCALE` up to `LIMIT` in size, so their sums are exact.
const SCALE: f64 = 4_294_967_296.0;
const LIMIT: f64 = 65_536.0;
/// The most samples one plane of a tile may hold.
const MAX_PLANE: usize = 1 << 26;

/// The disc's radius for the dialog's `radius`.
fn disc_radius(radius: f64) -> f64 {
    0.9 * radius + 0.2
}

/// The line's length for the dialog's `radius`.
fn line_length(radius: f64) -> f64 {
    radius + 0.45
}

fn usable_radius(radius: f32) -> Option<f64> {
    radius.is_finite().then(|| f64::from(radius.clamp(RADIUS.0, RADIUS.1)))
}

/// Pixels one blur by the point spread reads around a pixel, at most. `older` is the older variant's Lens Blur
/// ([`legacy`]).
fn reach(blur: SharpenBlur, radius: f32, older: bool) -> i32 {
    let Some(radius) = usable_radius(radius) else { return 0 };
    let far = match blur {
        SharpenBlur::Lens if older => legacy::disc_radius(radius),
        SharpenBlur::Lens => disc_radius(radius) + LENS_OFFSET.abs(),
        SharpenBlur::Motion => line_length(radius) / 2.0 + MOTION_OFFSET,
        // The Gaussian filter has its own halo.
        SharpenBlur::Gaussian => return 0,
    };
    // The pixel that holds the far end, or the second of the two pixels a line passes between.
    (far + 0.5).ceil() as i32
}

/// Pixels read outside an output tile: the picture is blurred twice.
pub(crate) fn halo(blur: SharpenBlur, radius: f32, options: &SharpenOptions) -> i32 {
    reach(blur, radius, legacy::has_own_recipe(blur, options)).saturating_mul(2)
}

/// Weights by `(row, column)` offset, so they are walked row by row from the left.
type Cells = BTreeMap<(i32, i32), f64>;

/// A point spread as the offsets a pixel reads: single pixels, and rows of pixels with one weight.
#[derive(Debug, Default)]
struct Kernel {
    /// `(dx, dy, weight)`.
    taps: Vec<(i32, i32, f64)>,
    /// `(dy, first dx, dx after the last, weight)`.
    runs: Vec<(i32, i32, i32, f64)>,
    /// The farthest offset on either axis.
    reach: i32,
}

impl Kernel {
    fn from_cells(mut cells: Cells) -> Option<Self> {
        cells.retain(|_, w| w.is_finite() && *w > 0.0);
        let total: f64 = cells.values().sum();
        if !(total.is_finite() && total > 0.0) {
            return None;
        }
        let mut kernel = Kernel::default();
        // The cells of one row with the same weight, side by side.
        let mut group: Option<(i32, i32, i32, f64)> = None;
        let flush = |kernel: &mut Kernel, group: Option<(i32, i32, i32, f64)>| {
            let Some((dy, first, end, w)) = group else { return };
            if usize::try_from(end - first).is_ok_and(|len| len >= MIN_RUN) {
                kernel.runs.push((dy, first, end, w));
            } else {
                kernel.taps.extend((first..end).map(|dx| (dx, dy, w)));
            }
        };
        for (&(dy, dx), &w) in &cells {
            let w = w / total;
            kernel.reach = kernel.reach.max(dx.saturating_abs()).max(dy.saturating_abs());
            match group {
                Some((gy, first, end, gw)) if gy == dy && end == dx && gw.to_bits() == w.to_bits() => group = Some((gy, first, dx + 1, gw)),
                _ => {
                    flush(&mut kernel, group);
                    group = Some((dy, dx, dx + 1, w));
                }
            }
        }
        flush(&mut kernel, group);
        Some(kernel)
    }

    /// The point spread of `blur`, the older variant's Lens Blur for `older`; `None` for a radius that is no number
    /// and for Gaussian Blur, which is not sharpened here.
    fn new(blur: SharpenBlur, radius: f32, angle: f32, older: bool) -> Option<Self> {
        let radius = usable_radius(radius)?;
        let mut cells = Cells::new();
        if older && blur == SharpenBlur::Lens {
            add_disc(&mut cells, legacy::disc_radius(radius), 1.0, 0.0);
            return Self::from_cells(cells);
        }
        for (share, size) in [(1.0 - CORE.0, 1.0), (CORE.0, CORE.1)] {
            match blur {
                SharpenBlur::Lens => add_disc(&mut cells, disc_radius(radius) * size, share, LENS_OFFSET),
                SharpenBlur::Motion => add_line(&mut cells, line_length(radius) * size, direction(angle), share),
                SharpenBlur::Gaussian => return None,
            }
        }
        Self::from_cells(cells)
    }
}

/// The line's direction for `angle` in degrees, counter-clockwise from three o'clock with y pointing down. The two
/// ends of a line mean the same angle, so it is taken between -90 (excluded) and 90.
fn direction(angle: f32) -> (f64, f64) {
    let angle = if angle.is_finite() { f64::from(angle) } else { 0.0 };
    let mut turn = angle.rem_euclid(180.0);
    if turn > 90.0 {
        turn -= 180.0;
    }
    let (sin, cos) = turn.to_radians().sin_cos();
    let snap = |v: f64| if v.abs() < 1e-9 { 0.0 } else { v };
    (snap(cos), snap(-sin))
}

/// Adds `share` of a filled disc of radius `r` around (`offset`, `offset`): each pixel by the part of it the disc
/// covers, taken on a few lines through every pixel row.
fn add_disc(cells: &mut Cells, r: f64, share: f64, offset: f64) {
    if !(r.is_finite() && r > 0.0) {
        return;
    }
    let lines = ((16.0 / r).ceil() as i32).clamp(1, 8);
    let edge = (r + offset.abs()).ceil() as i32 + 1;
    let mut own = Cells::new();
    let mut total = 0.0;
    for dy in -edge..=edge {
        for line in 0..lines {
            let y = f64::from(dy) + (f64::from(line) + 0.5) / f64::from(lines) - 0.5 - offset;
            if y.abs() >= r {
                continue;
            }
            let half = (r * r - y * y).sqrt();
            let (left, right) = (offset - half, offset + half);
            for dx in -edge..=edge {
                let covered = right.min(f64::from(dx) + 0.5) - left.max(f64::from(dx) - 0.5);
                if covered > 0.0 {
                    *own.entry((dy, dx)).or_default() += covered;
                    total += covered;
                }
            }
        }
    }
    if total > 0.0 {
        for (at, covered) in own {
            *cells.entry(at).or_default() += share * covered / total;
        }
    }
}

/// Adds `share` of a line `length` long around [`MOTION_OFFSET`] along `along`: each column (or row, for a steep
/// line) by the part of it the line spans, split between the two pixels the line passes between there.
fn add_line(cells: &mut Cells, length: f64, along: (f64, f64), share: f64) {
    if !(length.is_finite() && length > 0.0) {
        return;
    }
    let wide = along.0.abs() >= along.1.abs();
    let (major, minor) = if wide { along } else { (along.1, along.0) };
    if major == 0.0 {
        return;
    }
    let (mid_major, mid_minor) = (MOTION_OFFSET * major, MOTION_OFFSET * minor);
    let half = length / 2.0 * major.abs();
    let (from, to) = (mid_major - half, mid_major + half);
    let mut own = Vec::new();
    let mut total = 0.0;
    for step in (from - 1.0).floor() as i32..=(to + 1.0).ceil() as i32 {
        let (lo, hi) = (from.max(f64::from(step) - 0.5), to.min(f64::from(step) + 0.5));
        let spanned = hi - lo;
        if spanned <= 0.0 {
            continue;
        }
        let across = mid_minor + ((lo + hi) / 2.0 - mid_major) * (minor / major);
        let below = across.floor();
        let part = across - below;
        for (other, w) in [(below as i32, spanned * (1.0 - part)), (below as i32 + 1, spanned * part)] {
            if w > 0.0 {
                own.push((if wide { (other, step) } else { (step, other) }, w));
                total += w;
            }
        }
    }
    if total > 0.0 {
        for (at, w) in own {
            *cells.entry(at).or_default() += share * w / total;
        }
    }
}

/// One value per pixel of `rect` in fixed point, with each row's running sums.
struct Plane {
    rect: Rect,
    width: usize,
    values: Vec<i64>,
    /// `width + 1` per row: the sum of the row's values left of each column.
    sums: Vec<i64>,
}

fn zeroed<T: Clone + Default>(len: usize) -> Option<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).ok()?;
    v.resize(len, T::default());
    Some(v)
}

fn fixed(v: f64) -> i64 {
    // A sample that is no number counts as 0.
    (v.clamp(-LIMIT, LIMIT) * SCALE).round() as i64
}

impl Plane {
    /// `value(x, y)` for every pixel of `rect`; `None` when the plane is too large to hold.
    fn new(rect: Rect, mut value: impl FnMut(i32, i32) -> f64) -> Option<Self> {
        let (width, height) = (rect.width() as usize, rect.height() as usize);
        let len = width.checked_mul(height).filter(|len| *len <= MAX_PLANE)?;
        let mut values = zeroed::<i64>(len)?;
        let mut sums = zeroed::<i64>(len.checked_add(height)?)?;
        if width == 0 {
            return Some(Plane { rect, width, values, sums });
        }
        for ((row, sums), y) in values.chunks_exact_mut(width).zip(sums.chunks_exact_mut(width + 1)).zip(rect.y0..) {
            let mut sum = 0i64;
            for ((v, s), x) in row.iter_mut().zip(sums.iter_mut().skip(1)).zip(rect.x0..) {
                *v = fixed(value(x, y));
                // A running sum may wrap; the difference of two of them is still the exact sum of a row of the point spread.
                sum = sum.wrapping_add(*v);
                *s = sum;
            }
        }
        Some(Plane { rect, width, values, sums })
    }

    /// The plane blurred by `kernel`, for the pixels of `out`. `out` grown by the kernel's reach has to lie in the
    /// plane; a row that does not is left out of the sum.
    fn blur(&self, kernel: &Kernel, out: Rect) -> Option<Vec<f64>> {
        let (ow, oh) = (out.width() as usize, out.height() as usize);
        let mut result = zeroed::<f64>(ow.checked_mul(oh)?)?;
        if ow == 0 || self.width == 0 {
            return Some(result);
        }
        // The plane's row and first column a pixel row of `out` reads at an offset.
        let place = |y: i32, dy: i32, dx: i32| -> Option<(usize, usize)> {
            let row = usize::try_from(i64::from(y) + i64::from(dy) - i64::from(self.rect.y0)).ok()?;
            let column = usize::try_from(i64::from(out.x0) + i64::from(dx) - i64::from(self.rect.x0)).ok()?;
            Some((row, column))
        };
        for (acc, y) in result.chunks_exact_mut(ow).zip(out.y0..) {
            for &(dx, dy, w) in &kernel.taps {
                let Some((row, column)) = place(y, dy, dx) else { continue };
                let start = row.saturating_mul(self.width).saturating_add(column);
                let Some(values) = self.values.get(start..start.saturating_add(ow)).filter(|_| column + ow <= self.width) else { continue };
                for (a, v) in acc.iter_mut().zip(values) {
                    *a += w * *v as f64;
                }
            }
            for &(dy, first, end, w) in &kernel.runs {
                let (Some((row, lo)), Some((_, hi))) = (place(y, dy, first), place(y, dy, end)) else { continue };
                if hi + ow > self.width + 1 {
                    continue;
                }
                let base = row.saturating_mul(self.width + 1);
                let (Some(before), Some(after)) = (self.sums.get(base + lo..base + lo + ow), self.sums.get(base + hi..base + hi + ow)) else { continue };
                for ((a, b), e) in acc.iter_mut().zip(before).zip(after) {
                    *a += w * e.wrapping_sub(*b) as f64;
                }
            }
            for a in acc.iter_mut() {
                *a /= SCALE;
            }
        }
        Some(result)
    }
}

/// Smart Sharpen removing `blur` from the pixels of `out`. `src` covers `out` grown by [`halo`]; beyond it, its
/// nearest pixel counts. Colour is weighted by coverage, coverage itself stays, and a pixel without coverage stays as
/// it is. Reduce Noise holds back small corrections as it does for Gaussian Blur. `options` choose the older variant
/// ([`legacy`]) and hold the sharpening back in the shadows and the highlights ([`Fades`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn run(
    src: &Image,
    out: Rect,
    ctx: &Ctx,
    amount: f32,
    radius: f32,
    reduce_noise: f32,
    blur: SharpenBlur,
    angle: f32,
    options: &SharpenOptions,
) -> Vec<f32> {
    let original = src.crop(out);
    let fades = Fades::new(options);
    let reduce_noise = legacy::reduce_noise(reduce_noise, options);
    if blur == SharpenBlur::Gaussian {
        return gaussian(src, out, ctx, amount, radius, reduce_noise, fades.as_ref(), original);
    }
    let mut result = original.clone();
    let recipe = Recipe { older: legacy::has_own_recipe(blur, options), more_accurate: options.more_accurate, fades };
    // All channels or none: a tile that runs out of memory part-way stays as it was.
    if sharpen(&mut result, src, out, ctx, amount, radius, reduce_noise, blur, angle, &recipe).is_some() { result } else { original }
}

/// The Gaussian filter ([`super::smart`]) with `fades`: `original` when the settings are no numbers or the filter
/// gives no picture.
#[allow(clippy::too_many_arguments)]
fn gaussian(src: &Image, out: Rect, ctx: &Ctx, amount: f32, radius: f32, reduce_noise: f32, fades: Option<&Fades>, original: Vec<f32>) -> Vec<f32> {
    let Some(radius) = usable_radius(radius) else { return original };
    if !amount.is_finite() || amount <= 0.0 {
        return original;
    }
    let noise = if reduce_noise.is_finite() { reduce_noise.clamp(0.0, 100.0) } else { 0.0 };
    let mut result = super::smart(src, out, ctx, amount.min(500.0), radius as f32, noise);
    if result.len() != original.len() {
        return original;
    }
    if let Some(fades) = fades {
        fades.hold_back(&mut result, &original, ctx, src.ch);
    }
    result
}

/// What [`sharpen`] takes from the filter's settings beside its numbers.
struct Recipe {
    /// The older variant's Lens Blur.
    older: bool,
    /// The older variant's More Accurate.
    more_accurate: bool,
    /// The fades in the shadows and the highlights.
    fades: Option<Fades>,
}

/// [`run`] onto `result`, the pixels of `out` as they are; `None` when there is nothing to do or no memory for it,
/// and `result` may then hold only some of its channels sharpened.
#[allow(clippy::too_many_arguments)]
fn sharpen(
    result: &mut [f32],
    src: &Image,
    out: Rect,
    ctx: &Ctx,
    amount: f32,
    radius: f32,
    reduce_noise: f32,
    blur: SharpenBlur,
    angle: f32,
    recipe: &Recipe,
) -> Option<()> {
    let n = src.ch;
    let colours = n.checked_sub(usize::from(ctx.alpha)).filter(|c| *c > 0)?;
    let (sw, sh) = (src.rect.width() as usize, src.rect.height() as usize);
    if out.is_empty() || sw == 0 || sh == 0 || src.data.len() != sw.checked_mul(sh)?.checked_mul(n)? || !amount.is_finite() || amount <= 0.0 {
        return None;
    }
    let kernel = Kernel::new(blur, radius, angle, recipe.older)?;
    let amount = f64::from(amount.min(500.0)) / 100.0;
    let (first, second) = if recipe.older { legacy::weights(amount, recipe.more_accurate) } else { (FIRST * amount, SECOND * amount * amount) };
    // The share of its sharpening each pixel of `out` keeps, by its tone.
    let kept = recipe.fades.as_ref().map(|fades| fades.keep_all(ctx, result, n));
    let noise = if reduce_noise.is_finite() { f64::from(reduce_noise.clamp(0.0, 100.0)) / 100.0 } else { 0.0 };
    let near = out.inflate(kernel.reach);
    let far = near.inflate(kernel.reach);
    // The sample of `src` at a pixel, or of its nearest pixel.
    let at = |x: i32, y: i32, c: usize| -> f64 {
        let column = (i64::from(x) - i64::from(src.rect.x0)).clamp(0, sw as i64 - 1) as usize;
        let row = (i64::from(y) - i64::from(src.rect.y0)).clamp(0, sh as i64 - 1) as usize;
        f64::from(src.data.get((row * sw + column) * n + c).copied().unwrap_or(0.0))
    };
    let covered = |x: i32, y: i32| if ctx.alpha { at(x, y, n - 1).max(0.0) } else { 1.0 };
    // Blurred coverage, which a blurred colour is divided by.
    let (near_cover, out_cover) = if ctx.alpha {
        let cover = Plane::new(far, covered)?;
        (Some(cover.blur(&kernel, near)?), Some(cover.blur(&kernel, out)?))
    } else {
        (None, None)
    };
    let (near_width, out_width) = (near.width() as usize, out.width() as usize);
    for c in 0..colours {
        let weighted = Plane::new(far, |x, y| at(x, y, c) * covered(x, y))?;
        let mut once = weighted.blur(&kernel, near)?;
        drop(weighted);
        if let Some(cover) = &near_cover {
            for ((v, cover), i) in once.iter_mut().zip(cover).zip(0usize..) {
                let (x, y) = (near.x0 + (i % near_width) as i32, near.y0 + (i / near_width) as i32);
                *v = if *cover > 1e-9 { *v / *cover } else { at(x, y, c) };
            }
        }
        // Without a second step (the older variant without More Accurate) the second blur is not read.
        let twice = if second == 0.0 {
            zeroed::<f64>(result.len() / n)?
        } else {
            Plane::new(near, |x, y| {
                let i = (y - near.y0) as usize * near_width + (x - near.x0) as usize;
                once.get(i).copied().unwrap_or(0.0) * covered(x, y)
            })?
            .blur(&kernel, out)?
        };
        for ((px, twice), i) in result.chunks_exact_mut(n).zip(&twice).zip(0usize..) {
            let (x, y) = (out.x0 + (i % out_width) as i32, out.y0 + (i / out_width) as i32);
            if ctx.alpha && px.last().is_none_or(|a| *a <= 0.0) {
                continue;
            }
            let Some(once) = once.get((y - near.y0) as usize * near_width + (x - near.x0) as usize).copied() else { continue };
            let twice = match &out_cover {
                Some(cover) => match cover.get(i) {
                    Some(cover) if *cover > 1e-9 => *twice / *cover,
                    _ => once,
                },
                None => *twice,
            };
            let original = at(x, y, c);
            // The blurs are taken of samples held within the limit: one beyond it stays as it is.
            if original.is_nan() || original.abs() >= LIMIT {
                continue;
            }
            let detail = original - once;
            let correction = first * detail + second * (detail - (once - twice));
            // Reduce Noise: small (noise-level) corrections are held back.
            let keep = 1.0 - noise * (-(correction.abs() * 40.0)).exp();
            let faded = match &kept {
                Some(kept) => f64::from(kept.get(i).copied().unwrap_or(1.0)),
                None => 1.0,
            };
            if faded <= 0.0 {
                continue;
            }
            if let Some(v) = px.get_mut(c) {
                let sharpened = (original + correction * keep * faded) as f32;
                if sharpened.is_finite() {
                    *v = sharpened;
                }
            }
        }
    }
    Some(())
}

#[cfg(test)]
pub(crate) mod probe {
    //! What the tests read of the point spreads.
    use super::*;

    /// The weight a pixel gives each offset `(dx, dy)`, and the reach of the point spread.
    pub(crate) fn weights(blur: SharpenBlur, radius: f32, angle: f32) -> (Vec<(i32, i32, f64)>, i32) {
        let Some(kernel) = Kernel::new(blur, radius, angle, false) else { return (Vec::new(), 0) };
        let mut cells = kernel.taps.clone();
        for &(dy, first, end, w) in &kernel.runs {
            cells.extend((first..end).map(|dx| (dx, dy, w)));
        }
        (cells, kernel.reach)
    }

    pub(crate) fn reach(blur: SharpenBlur, radius: f32) -> i32 {
        super::reach(blur, radius, false)
    }
}
