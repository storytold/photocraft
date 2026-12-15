//! Dense Smart Blur in normal mode. Accumulate a block of adjacent output pixels together
//! so the compiler can compare and add their neighbours in parallel. Each pixel visits the
//! original disc in order, preserving the rounding of the scalar sums.

use super::{Image, Rect};

const BLOCK: usize = 8;
const BAND_ROWS: usize = 32;

pub(super) fn eligible(src: &Image) -> bool {
    let (pixels, rest) = src.data.as_chunks::<4>();
    rest.is_empty() && pixels.len() as u64 == src.rect.size().area() && pixels.iter().all(|p| p[3] == 1.0)
}

pub(super) fn blur(src: &Image, out: Rect, inner: Rect, lin: &[isize], threshold: f32, dst: &mut [f32]) {
    let pixels = src.data.as_chunks::<4>().0;
    let offsets: Vec<isize> = lin.iter().map(|d| d / 4).collect();
    // Offsets are in raster order. Each band copies only the rows it can sample,
    // including its halo, so scratch space does not grow with the window height.
    let width = src.rect.width() as usize;
    let len = inner.width() as usize;
    let start_x = (inner.x0 - src.rect.x0) as usize;
    let mut planes: [Vec<f32>; 3] = Default::default();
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
fn blur_block<const N: usize>(planes: &[Vec<f32>; 3], centre: usize, offsets: &[isize], threshold: f32, dst: &mut [[f32; 4]; N]) {
    let at = |channel: usize, i: usize| &planes[channel][i..i + N];
    let [red, green, blue] = std::array::from_fn(|c| at(c, centre));
    let mut sums = [[0.0f32; N]; 3];
    let mut counts = [0.0f32; N];
    // A NaN difference is accepted, and a rejected neighbour contributes an exact -0.0.
    for &offset in offsets {
        // The caller restricts centres to the interior, where every offset fits.
        let neighbour = centre.wrapping_add_signed(offset);
        let [r, g, b] = std::array::from_fn(|c| at(c, neighbour));
        for x in 0..N {
            let far = ((r[x] - red[x]).abs() > threshold) | ((g[x] - green[x]).abs() > threshold) | ((b[x] - blue[x]).abs() > threshold);
            sums[0][x] += if far { -0.0 } else { r[x] };
            sums[1][x] += if far { -0.0 } else { g[x] };
            sums[2][x] += if far { -0.0 } else { b[x] };
            counts[x] += if far { 0.0 } else { 1.0 };
        }
    }
    for (x, px) in dst.iter_mut().enumerate() {
        if counts[x] > 0.0 {
            for c in 0..3 {
                px[c] = sums[c][x] / counts[x];
            }
        }
    }
}
