//! Dense Smart Blur in normal mode. Accumulate a block of adjacent output pixels together
//! so the compiler can compare and add their neighbours in parallel. Each pixel visits the
//! original disc in order, preserving the rounding of the scalar sums.

use super::{Image, Rect, unpremul_px};
use fearless_simd::{Level, dispatch, f32x8, prelude::*};

const BLOCK: usize = 8;
const BAND_ROWS: usize = 32;

pub(super) fn eligible(src: &Image, inner: Rect) -> bool {
    let (pixels, rest) = src.data.as_chunks::<4>();
    inner.width() >= BLOCK as u32 && rest.is_empty() && pixels.len() as u64 == src.rect.size().area()
}

pub(super) fn blur(src: &Image, out: Rect, inner: Rect, lin: &[isize], threshold: f32, dst: &mut [f32]) {
    let pixels = src.data.as_chunks::<4>().0;
    // Opaque windows need no alpha plane. A tile touching transparent padding
    // still benefits from the same block traversal with a fourth plane.
    if pixels.iter().all(|p| p[3] == 1.0) {
        dispatch!(Level::new(), simd => blur_planes::<3>(simd, src, out, inner, lin, threshold, dst));
    } else {
        dispatch!(Level::new(), simd => blur_planes::<4>(simd, src, out, inner, lin, threshold, dst));
    }
}

#[inline(always)]
fn blur_planes<const C: usize>(simd: impl Simd, src: &Image, out: Rect, inner: Rect, lin: &[isize], threshold: f32, dst: &mut [f32]) {
    let pixels = src.data.as_chunks::<4>().0;
    let offsets: Vec<isize> = lin.iter().map(|d| d / 4).collect();
    // Offsets are in raster order. Each band copies only the rows it can sample,
    // including its halo, so scratch space does not grow with the window height.
    let width = src.rect.width() as usize;
    let len = inner.width() as usize;
    let start_x = (inner.x0 - src.rect.x0) as usize;
    let mut planes: [Vec<f32>; C] = std::array::from_fn(|_| Vec::new());
    for first_y in (inner.y0..inner.y1).step_by(BAND_ROWS) {
        let end_y = first_y.saturating_add(BAND_ROWS as i32).min(inner.y1);
        let first = (first_y - src.rect.y0) as usize * width + start_x;
        let end = first + (end_y - first_y - 1) as usize * width + len;
        let lo = first.wrapping_add_signed(offsets[0]);
        let hi = end.wrapping_add_signed(offsets[offsets.len() - 1]);
        let band = &pixels[lo..hi];
        for (c, plane) in planes.iter_mut().enumerate() {
            plane.clear();
            plane.extend(band.iter().map(|p| p[c]));
        }
        for y in first_y..end_y {
            let centre = first - lo + (y - first_y) as usize * width;
            let start = (y - out.y0) as usize * out.width() as usize + (inner.x0 - out.x0) as usize;
            let row = &mut dst.as_chunks_mut::<4>().0[start..start + len];
            let (blocks, tail) = row.as_chunks_mut::<BLOCK>();
            for (i, block) in blocks.iter_mut().enumerate() {
                blur_block(simd, &planes, centre + i * BLOCK, &offsets, threshold, block);
            }
            // Overlap the last full block. Repeated lanes read only immutable planes.
            if !tail.is_empty()
                && let Some(last) = row.last_chunk_mut::<BLOCK>()
            {
                blur_block(simd, &planes, centre + len - BLOCK, &offsets, threshold, last);
            }
        }
    }
}

#[inline(always)]
fn blur_block<const C: usize>(simd: impl Simd, planes: &[Vec<f32>; C], centre: usize, offsets: &[isize], threshold: f32, dst: &mut [[f32; 4]; BLOCK]) {
    let at = |channel: usize, i: usize| f32x8::from_slice(simd, &planes[channel][i..i + BLOCK]);
    let [red, green, blue] = std::array::from_fn(|c| at(c, centre));
    let zero = simd.splat_f32x8(0.0);
    let one = simd.splat_f32x8(1.0);
    let t = simd.splat_f32x8(threshold);
    let mut sums = [zero; C];
    let mut counts = zero;
    for &offset in offsets {
        let i = centre.wrapping_add_signed(offset);
        let [r, g, b] = std::array::from_fn(|c| at(c, i));
        // Test straight colours before weighting. A NaN difference is not over the threshold.
        let far = (r - red).abs().simd_gt(t) | (g - green).abs().simd_gt(t) | (b - blue).abs().simd_gt(t);
        let alpha = if C == 4 { at(3, i) } else { one };
        // Sums start at +0. Adding a rejected +0 cannot change their sign:
        // even a -0 contribution adds to +0, and exact cancellation gives +0.
        sums[0] += far.select(zero, r * alpha);
        sums[1] += far.select(zero, g * alpha);
        sums[2] += far.select(zero, b * alpha);
        if C == 4 {
            sums[3] += far.select(zero, alpha);
        }
        counts += far.select(zero, one);
    }
    let counts = simd.as_array_f32x8(counts);
    let sums = sums.map(|v| simd.as_array_f32x8(v));
    for (x, px) in dst.iter_mut().enumerate() {
        if counts[x] > 0.0 {
            for c in 0..C {
                px[c] = sums[c][x] / counts[x];
            }
            if C == 4 {
                unpremul_px(px, true);
            }
        }
    }
}
