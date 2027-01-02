//! Dense Smart Blur in normal mode (1D separable pass). Accumulate a block of adjacent
//! output pixels together so the compiler can compare and add their neighbours in parallel.
//! Each pixel visits the 1D taps in order, preserving the rounding of the scalar sums.

use super::{Image, Rect, smart_range_weight};

const BLOCK: usize = 8;
const BAND_ROWS: usize = 32;

pub(super) fn eligible(src: &Image) -> bool {
    let (pixels, rest) = src.data.as_chunks::<4>();
    rest.is_empty() && pixels.len() as u64 == src.rect.size().area() && pixels.iter().all(|p| p[3] == 1.0)
}

pub(super) fn blur_1d(src: &Image, out: Rect, inner: Rect, taps: &[(i32, f32, f32)], step: isize, threshold: f32, dst: &mut [f32]) {
    let pixels = src.data.as_chunks::<4>().0;
    let offsets: Vec<(isize, f32, f32)> = taps.iter().map(|&(d, sw, mw)| (d as isize * step, sw, mw)).collect();
    if offsets.is_empty() || inner.is_empty() {
        return;
    }
    // Offsets are in ascending order. Each band copies only the rows it can sample,
    // including its halo, so scratch space does not grow with the window height.
    let width = src.rect.width() as usize;
    let len = inner.width() as usize;
    let start_x = (inner.x0 - src.rect.x0) as usize;
    let mut planes: [Vec<f32>; 3] = Default::default();
    for first_y in (inner.y0..inner.y1).step_by(BAND_ROWS) {
        let end_y = first_y.saturating_add(BAND_ROWS as i32).min(inner.y1);
        let first = (first_y - src.rect.y0) as usize * width + start_x;
        let end = first + (end_y - first_y - 1) as usize * width + len;
        let lo = first.wrapping_add_signed(offsets[0].0);
        let hi = end.wrapping_add_signed(offsets[offsets.len() - 1].0);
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
                blur_block(&planes, centre + i * BLOCK, &offsets, threshold, block);
            }
            // A few scalar samples cost less than repeating most of a block. For longer
            // tails, overlap the last block. It reads only the immutable source planes,
            // so repeated pixels get the same neighbours in the same order.
            if blocks.is_empty() || tail.len() < BLOCK / 2 {
                for (i, pixel) in tail.iter_mut().enumerate() {
                    blur_block(&planes, centre + blocks.len() * BLOCK + i, &offsets, threshold, std::array::from_mut(pixel));
                }
            } else if let Some(last) = row.last_chunk_mut::<BLOCK>() {
                blur_block(&planes, centre + len - BLOCK, &offsets, threshold, last);
            }
        }
    }
}

#[inline]
fn blur_block<const N: usize>(planes: &[Vec<f32>; 3], centre: usize, offsets: &[(isize, f32, f32)], threshold: f32, dst: &mut [[f32; 4]; N]) {
    let at = |channel: usize, i: usize| &planes[channel][i..i + N];
    let [red, green, blue] = std::array::from_fn(|c| at(c, centre));
    let pre_t = 1.5 * threshold;
    let lo = 0.53 * threshold;
    let hi = 0.60 * threshold;
    let inv_span = 1.0 / (hi - lo);

    // Stage 1: local mean excluding large jumps (> 1.5 * threshold).
    let mut m_acc = [[0.0f32; N]; 3];
    let mut m_w = [0.0f32; N];
    for &(offset, _sw, mw) in offsets {
        let neighbour = centre.wrapping_add_signed(offset);
        let [r, g, b] = std::array::from_fn(|c| at(c, neighbour));
        for x in 0..N {
            let far = ((r[x] - red[x]).abs() > pre_t) | ((g[x] - green[x]).abs() > pre_t) | ((b[x] - blue[x]).abs() > pre_t);
            m_acc[0][x] += if far { -0.0 } else { r[x] * mw };
            m_acc[1][x] += if far { -0.0 } else { g[x] * mw };
            m_acc[2][x] += if far { -0.0 } else { b[x] * mw };
            m_w[x] += if far { 0.0 } else { mw };
        }
    }
    let mut mean = [[0.0f32; N]; 3];
    for x in 0..N {
        if m_w[x] > 0.0 {
            mean[0][x] = m_acc[0][x] / m_w[x];
            mean[1][x] = m_acc[1][x] / m_w[x];
            mean[2][x] = m_acc[2][x] / m_w[x];
        } else {
            mean[0][x] = red[x];
            mean[1][x] = green[x];
            mean[2][x] = blue[x];
        }
    }

    // Stage 2: soft-thresholded weighted average around the local mean.
    let mut sums = [[0.0f32; N]; 3];
    let mut wsums = [0.0f32; N];
    for &(offset, sw, _mw) in offsets {
        let neighbour = centre.wrapping_add_signed(offset);
        let [r, g, b] = std::array::from_fn(|c| at(c, neighbour));
        for x in 0..N {
            let mut diff = 0.0f32;
            let d0 = (r[x] - mean[0][x]).abs();
            if d0 > diff {
                diff = d0;
            }
            let d1 = (g[x] - mean[1][x]).abs();
            if d1 > diff {
                diff = d1;
            }
            let d2 = (b[x] - mean[2][x]).abs();
            if d2 > diff {
                diff = d2;
            }
            let w = sw * smart_range_weight(diff, lo, hi, inv_span);
            let keep = w > 0.0;
            sums[0][x] += if keep { r[x] * w } else { -0.0 };
            sums[1][x] += if keep { g[x] * w } else { -0.0 };
            sums[2][x] += if keep { b[x] * w } else { -0.0 };
            wsums[x] += if keep { w } else { 0.0 };
        }
    }
    for (x, px) in dst.iter_mut().enumerate() {
        if wsums[x] > 0.0 {
            let mut diff_me = 0.0f32;
            let d0 = (red[x] - mean[0][x]).abs();
            if d0 > diff_me {
                diff_me = d0;
            }
            let d1 = (green[x] - mean[1][x]).abs();
            if d1 > diff_me {
                diff_me = d1;
            }
            let d2 = (blue[x] - mean[2][x]).abs();
            if d2 > diff_me {
                diff_me = d2;
            }
            let rw_me = smart_range_weight(diff_me, lo, hi, inv_span);
            if rw_me > 0.0 {
                let me = [red[x], green[x], blue[x]];
                for c in 0..3 {
                    let avg = sums[c][x] / wsums[x];
                    px[c] = if rw_me >= 1.0 { avg } else { me[c] + rw_me * (avg - me[c]) };
                }
            }
        }
    }
}
