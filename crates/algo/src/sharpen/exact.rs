//! Exact separable convolution for sharpening: stream one source row and reuse
//! the blurred output for the final arithmetic. Each sample retains its tap order.
use crate::image::premultiply;
use crate::{Ctx, Image};
use photocraft_geom::Rect;
use photocraft_raster::Interrupt;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod stripe;

const MAX_SAMPLES: usize = 128 * 1024 * 1024;
// The filter dialog caps radius at 1000. Preserve Details resampling can ask
// for more; permit that while the unchanged kernel's i32 square is safe.
const MAX_RADIUS: f32 = 15_446.0;

pub(crate) fn valid_params(amount: f32, radius: f32, threshold: f32) -> bool {
    amount.is_finite() && threshold.is_finite() && radius.is_finite() && (0.0..=MAX_RADIUS).contains(&radius)
}

pub(crate) fn halo(radius: f32) -> i32 {
    if radius.is_finite() && (0.0..=MAX_RADIUS).contains(&radius) { (radius * 3.0).ceil() as i32 + 1 } else { 0 }
}

pub(crate) fn valid_area(r: Rect) -> bool {
    r.x0 <= r.x1
        && r.y0 <= r.y1
        && r.width() <= 300_000
        && r.height() <= 300_000
        && [r.x0, r.x1, r.y0, r.y1].iter().all(|v| (-1_000_000..=1_000_000).contains(v))
}

pub(super) fn zeros(len: usize) -> Option<Vec<f32>> {
    if len > MAX_SAMPLES {
        return None;
    }
    let mut data = Vec::new();
    data.try_reserve_exact(len).ok()?;
    data.resize(len, 0.0);
    Some(data)
}

/// Checked contiguous row copy, with the same zero extension as Image::get.
fn read_row(src: &Image, x0: i32, x1: i32, y: i32, dst: &mut [f32]) -> Option<()> {
    if !src.rect.contains_rect(&Rect::new(x0, y, x1, y + 1)) {
        dst.fill(0.0);
    }
    if y < src.rect.y0 || y >= src.rect.y1 {
        return Some(());
    }
    let (lo, hi) = (x0.max(src.rect.x0), x1.min(src.rect.x1));
    if lo >= hi {
        return Some(());
    }
    let n = src.ch;
    let count = usize::try_from(i64::from(hi) - i64::from(lo)).ok()?.checked_mul(n)?;
    let offset = usize::try_from(i64::from(lo) - i64::from(x0)).ok()?.checked_mul(n)?;
    let row = usize::try_from(i64::from(y) - i64::from(src.rect.y0)).ok()?;
    let col = usize::try_from(i64::from(lo) - i64::from(src.rect.x0)).ok()?;
    let start = row.checked_mul(src.rect.width() as usize)?.checked_add(col)?.checked_mul(n)?;
    dst.get_mut(offset..offset.checked_add(count)?)?.copy_from_slice(src.data.get(start..start.checked_add(count)?)?);
    Some(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run(src: &Image, out: Rect, ctx: &Ctx, amount: f32, radius: f32, threshold: f32, ctl: &Interrupt) -> Option<Vec<f32>> {
    run_unsharp(src, out, ctx, (amount, radius, threshold), crate::blur::unsharp_kernel, ctl)
}

pub(crate) fn run_gaussian(src: &Image, out: Rect, ctx: &Ctx, (amount, radius, threshold): (f32, f32, f32), ctl: &Interrupt) -> Option<Vec<f32>> {
    run_unsharp(src, out, ctx, (amount, radius, threshold), super::gaussian_kernel, ctl)
}

fn run_unsharp(
    src: &Image,
    out: Rect,
    ctx: &Ctx,
    (amount, radius, threshold): (f32, f32, f32),
    kernel: fn(f32) -> Vec<f32>,
    ctl: &Interrupt,
) -> Option<Vec<f32>> {
    if !valid_params(amount, radius, threshold) {
        return None;
    }
    let (amount, threshold) = (amount / 100.0, threshold / 255.0);
    let combine = |original: f32, blurred: f32| {
        let difference = original - blurred;
        if difference.abs() + 1e-6 >= threshold { original + amount * difference } else { original }
    };
    run_with_kernel(src, out, ctx, radius, (kernel, false), ctl, Some(combine))
}

/// Smart Sharpen applies its colour rule to coverage too. Unsharp Mask keeps the source coverage.
pub(super) fn run_with(src: &Image, out: Rect, ctx: &Ctx, radius: f32, ctl: &Interrupt, combine: Option<impl Fn(f32, f32) -> f32>) -> Option<Vec<f32>> {
    run_with_kernel(src, out, ctx, radius, (super::gaussian_kernel, true), ctl, combine)
}

/// `(kernel, sharpen_alpha)`: the kernel of the blur, and whether the coverage is sharpened too.
fn run_with_kernel(
    src: &Image,
    out: Rect,
    ctx: &Ctx,
    radius: f32,
    (kernel, sharpen_alpha): (fn(f32) -> Vec<f32>, bool),
    ctl: &Interrupt,
    combine: Option<impl Fn(f32, f32) -> f32>,
) -> Option<Vec<f32>> {
    if ctl.cancelled() || radius.is_nan() || radius > MAX_RADIUS || !valid_area(out) || !valid_area(src.rect) {
        return None;
    }
    let n = src.ch;
    if n == 0 || n > crate::fxutil::MAXC {
        return None;
    }
    if src.data.len() != (src.rect.width() as usize).checked_mul(src.rect.height() as usize)?.checked_mul(n)? {
        return None;
    }
    if out.is_empty() {
        return Some(Vec::new());
    }
    let (ow, oh) = (out.width() as usize, out.height() as usize);
    let row_len = ow.checked_mul(n)?;
    let Some(combine) = combine else {
        let mut result = zeros(row_len.checked_mul(oh)?)?;
        for (y, row) in (out.y0..out.y1).zip(result.chunks_exact_mut(row_len)) {
            if ctl.cancelled() {
                return None;
            }
            read_row(src, out.x0, out.x1, y, row)?;
        }
        return Some(result);
    };
    let kernel = kernel(radius);
    let r = kernel.len() / 2;
    let th = oh.checked_add(2 * r)?;
    let ww = ow.checked_add(2 * r)?;
    let pass = Pass { src, out, ctx, kernel: &kernel, ctl, n, row_len, sharpen_alpha };
    let mut row = zeros(ww.checked_mul(n)?)?;
    let mut tmp = zeros(row_len.checked_mul(th)?)?;
    let mut result = zeros(row_len.checked_mul(oh)?)?;
    pass.horizontal(&mut row, &mut tmp)?;
    pass.vertical(&tmp, &mut row, &mut result, combine)?;
    Some(result)
}

/// Consecutive taps for independent output samples. Keep their original f32
/// order while reusing a loaded accumulator across eight products.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn convolve_row(dst: &mut [f32], mut src: &[f32], stride: usize, kernel: &[f32]) -> Option<()> {
    let (groups, tail) = kernel.as_chunks::<8>();
    let len = dst.len();
    let advance = stride.checked_mul(8)?;
    let needed = stride.checked_mul(7)?.checked_add(len)?;
    for weights in groups {
        let block = src.get(..needed)?;
        let samples: [&[f32]; 8] = std::array::from_fn(|tap| &block[tap * stride..][..len]);
        for (i, sum) in dst.iter_mut().enumerate() {
            let mut acc = *sum;
            for tap in 0..8 {
                acc += samples[tap][i] * weights[tap];
            }
            *sum = acc;
        }
        src = src.get(advance..).unwrap_or_default();
    }
    for &weight in tail {
        for (sum, sample) in dst.iter_mut().zip(src.get(..len)?) {
            *sum += sample * weight;
        }
        src = src.get(stride..).unwrap_or_default();
    }
    Some(())
}

/// Adjacent samples have independent accumulators. Keep one strip in registers
/// through all taps, in precisely the order used by the scalar convolution.
fn filter_row(src: &[f32], dst: &mut [f32], stride: usize, kernel: &[f32]) {
    for (i, block) in dst.chunks_mut(32).enumerate() {
        let src = &src[i * 32..];
        if let Ok(full) = <&mut [f32; 32]>::try_from(&mut *block) {
            let mut acc = [0.0; 32];
            for (tap, &weight) in kernel.iter().enumerate() {
                let samples = &src[tap * stride..][..32];
                for j in 0..32 {
                    acc[j] += samples[j] * weight;
                }
            }
            *full = acc;
        } else {
            block.fill(0.0);
            for (tap, &weight) in kernel.iter().enumerate() {
                for (d, s) in block.iter_mut().zip(&src[tap * stride..]) {
                    *d += s * weight;
                }
            }
        }
    }
}

pub(crate) mod rgba8;

/// The shared inputs of the two separable blur passes.
struct Pass<'a> {
    src: &'a Image,
    out: Rect,
    ctx: &'a Ctx,
    kernel: &'a [f32],
    ctl: &'a Interrupt<'a>,
    n: usize,
    row_len: usize,
    sharpen_alpha: bool,
}

impl Pass<'_> {
    /// Blur horizontally every source row the output (plus kernel halo) needs.
    fn horizontal(&self, row: &mut [f32], tmp: &mut [f32]) -> Option<()> {
        let n = self.n;
        let r = self.kernel.len() / 2;
        let (x0, x1, y0) = (self.out.x0.checked_sub(r as i32)?, self.out.x1.checked_add(r as i32)?, self.out.y0.checked_sub(r as i32)?);
        for (y, dst) in tmp.chunks_exact_mut(self.row_len).enumerate() {
            if self.ctl.cancelled() {
                return None;
            }
            let y = y0.checked_add(y as i32)?;
            let span = Rect::new(x0, y, x1, y + 1);
            if self.src.rect.contains_rect(&span) {
                let samples = self.src.row(span);
                if !self.ctx.alpha || samples.chunks_exact(n).all(|px| px[n - 1] == 1.0 && px[..n - 1].iter().all(|v| v.is_finite())) {
                    filter_row(samples, dst, n, self.kernel);
                    continue;
                }
                row.copy_from_slice(samples);
            } else {
                read_row(self.src, x0, x1, y, row)?;
            }
            premultiply(row, n, self.ctx.alpha);
            filter_row(row, dst, n, self.kernel);
        }
        Some(())
    }

    /// Blur vertically and blend each output row against its original pixels.
    /// `originals` is scratch space reused for the source row being compared.
    fn vertical(&self, tmp: &[f32], originals: &mut [f32], result: &mut [f32], combine: impl Fn(f32, f32) -> f32) -> Option<()> {
        let row_len = self.row_len;
        for (y, dst) in result.chunks_exact_mut(row_len).enumerate() {
            if self.ctl.cancelled() {
                return None;
            }
            filter_row(&tmp[y * row_len..], dst, row_len, self.kernel);
            let y = self.out.y0.checked_add(y as i32)?;
            let span = Rect::new(self.out.x0, y, self.out.x1, y + 1);
            let originals = if self.src.rect.contains_rect(&span) {
                self.src.row(span)
            } else {
                let row = originals.get_mut(..row_len)?;
                read_row(self.src, span.x0, span.x1, y, row)?;
                row
            };
            self.sharpen_row(dst, originals, &combine)?;
        }
        Some(())
    }

    /// Divides the colours by the blurred coverage, then sharpens them. The coverage is sharpened too only when `sharpen_alpha`
    /// is set (Smart Sharpen), and is copied from the source otherwise (Unsharp Mask). The blurred coverage is capped at 1,
    /// as a sum above it is only rounding and would leave a fully opaque pixel just under 1.
    fn sharpen_row(&self, blurred_row: &mut [f32], originals: &[f32], combine: impl Fn(f32, f32) -> f32) -> Option<()> {
        let (n, alpha) = (self.n, self.ctx.alpha);
        let cc = n - usize::from(alpha);
        for (blurred, original) in blurred_row.chunks_exact_mut(n).zip(originals.chunks_exact(n)) {
            if alpha && *original.last()? <= 0.0 {
                blurred.copy_from_slice(original);
                continue;
            }
            let a = if alpha { *blurred.last()? } else { 1.0 };
            for (b, o) in blurred.iter_mut().zip(original).take(cc) {
                // Keep the same cutoff and division as the separate unpremultiply pass.
                let blurred = if !alpha || (a == 1.0 && b.is_finite()) {
                    *b
                } else if a > 1e-7 {
                    *b / a
                } else {
                    0.0
                };
                *b = combine(*o, blurred);
            }
            if alpha {
                let opacity = *original.last()?;
                *blurred.last_mut()? = if self.sharpen_alpha { combine(opacity, a.min(1.0)).clamp(0.0, 1.0) } else { opacity };
            }
        }
        Some(())
    }
}
