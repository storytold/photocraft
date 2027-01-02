//! The even disc a blur of the Blur Gallery spreads each point into (#29869). Its radius is the blur amount. The edge falls
//! off over about two pixels, which makes a small disc softer than a hard-edged one.
//!
//! Only the pixels inside the image count: each average is divided by the part of the disc that lies there, so no dark or
//! bright band appears along the image edge (#29871).
//!
//! The work for a pixel grows with the radius, so a large disc is taken over cells of 2, 4, 8 … pixels and read between them.
//! Its edge is as many cells wide, so it grows with the disc.

use std::ops::Range;

use photocraft_geom::Rect;
use photocraft_raster::Interrupt;

use crate::photo_util::par_rows;

/// How far inside and outside the radius the edge falls from full to nothing, in cells, which are pixels up to a radius of
/// [`MAX_CELLS`]. With these two numbers the disc meets every value measured for 1 to 50 px within 2 of 255 levels (#29869).
const EDGE_INSIDE: f32 = 1.5;
const EDGE_OUTSIDE: f32 = 0.4;

/// A disc of this radius covers its own pixel alone.
const OWN_PIXEL: f32 = 1.0 - EDGE_OUTSIDE;

/// The largest radius in cells: a larger one takes larger cells.
const MAX_CELLS: f32 = 24.0;

/// Whether a blur of this amount changes nothing.
pub(super) fn is_sharp(radius: f32) -> bool {
    radius.is_nan() || radius <= OWN_PIXEL
}

/// The disc in cells.
struct Disc {
    /// Pixels along each side of a cell.
    cell: i32,
    /// Cells read beyond a cell on each side.
    margin: i32,
    /// Its rows from the middle one down; the upper half is the same.
    rows: Vec<DiscRow>,
    /// One divided by the weight of the whole disc in cells. With it, and an eighth of each cell's average, no sum on the
    /// way to an average is larger than the samples themselves: huge 32-bit values stay finite.
    share: f32,
}

struct DiscRow {
    /// The cells on each side of the middle one that count fully, with the middle one, if any do.
    full: Option<usize>,
    /// The other cells on each side: how far they are from the middle one, and their weight.
    edge: Vec<(usize, f32)>,
}

impl Disc {
    fn new(radius: f32) -> Self {
        let radius = radius.clamp(0.0, 500.0);
        let mut cell = 1;
        while radius / cell as f32 > MAX_CELLS {
            cell *= 2;
        }
        // The middle of the edge stays as far inside the radius as it is for cells of one pixel.
        let scale = 1.0 / cell as f32;
        let radius = radius * scale + (EDGE_INSIDE - EDGE_OUTSIDE) / 2.0 * (1.0 - scale);
        let margin = (radius + EDGE_OUTSIDE).ceil() as usize;
        let weight = |x: usize, y: usize| ((radius + EDGE_OUTSIDE - (x as f32).hypot(y as f32)) / (EDGE_INSIDE + EDGE_OUTSIDE)).clamp(0.0, 1.0);
        let rows = (0..=margin)
            .map(|y| {
                let full = (0..=margin).take_while(|&x| weight(x, y) >= 1.0).last();
                // Both sides are added at once, so the middle cell comes twice.
                let edge = full.map_or(0, |x| x + 1)..=margin;
                let edge = edge.map(|x| (x, if x == 0 { weight(x, y) / 2.0 } else { weight(x, y) })).filter(|(_, w)| *w > 0.0).collect();
                DiscRow { full, edge }
            })
            .collect::<Vec<DiscRow>>();
        let half = |row: &DiscRow| row.full.map_or(0.0, |x| x as f32 + 0.5) + row.edge.iter().map(|(_, w)| w).sum::<f32>();
        let whole: f32 = rows.iter().enumerate().map(|(y, row)| half(row) * if y == 0 { 2.0 } else { 4.0 }).sum();
        let mut rows = rows;
        let share = 1.0 / whole;
        rows.iter_mut().flat_map(|row| &mut row.edge).for_each(|(_, w)| *w *= share);
        Self { cell, margin: margin as i32, rows, share }
    }

    /// Cells beside the ones an area lies in that are read to get the values between them.
    fn between(&self) -> i32 {
        i32::from(self.cell > 1)
    }
}

/// Pixels read beyond an output pixel for a blur of this amount.
pub(crate) fn reach(radius: f32) -> f32 {
    if is_sharp(radius) {
        return 0.0;
    }
    let disc = Disc::new(radius);
    ((disc.margin + 2 * disc.between()) * disc.cell) as f32
}

/// The cells the pixels `from..to` lie in, with `beyond` more on each side. In 64 bits: the disc reaches past the first and the
/// last pixel number there is.
fn cells_of(from: i32, to: i32, cell: i32, beyond: i32) -> Range<i64> {
    let (cell, beyond) = (i64::from(cell), i64::from(beyond));
    i64::from(from).div_euclid(cell) - beyond..(i64::from(to) - 1).div_euclid(cell) + 1 + beyond
}

/// The average of the disc of this radius around every pixel of `out`. `source` holds the premultiplied pixels of `window`
/// with `n` channels, and nothing outside of `window` counts. `None` when `ctl` cancelled it.
pub(super) fn blur(source: &[f32], window: Rect, n: usize, out: Rect, radius: f32, ctl: &Interrupt) -> Option<Vec<f32>> {
    let (width, height) = (out.width() as usize, out.height() as usize);
    let source_row = window.width() as usize * n;
    if width == 0 || height == 0 || source_row == 0 {
        return Some(vec![0.0; width * height * n]);
    }
    let disc = Disc::new(radius);
    let cells_along = |beyond: i32| (cells_of(out.x0, out.x1, disc.cell, beyond), cells_of(out.y0, out.y1, disc.cell, beyond));
    let count = |cells: &Range<i64>| (cells.end - cells.start) as usize;
    let (average_xs, average_ys) = cells_along(disc.between());
    let (read_xs, read_ys) = cells_along(disc.between() + disc.margin);

    // An eighth of the sum of the pixels in each cell, and of how many they are, both divided by the cell's size.
    let part = 0.125 / (disc.cell * disc.cell) as f32;
    let (columns, stride) = (count(&read_xs), n + 1);
    // Where a cell starts, within `from..=to`.
    let start = |cell: i64, from: i32, to: i32| (cell * i64::from(disc.cell)).clamp(from.into(), to.into()) as i32;
    let mut cells = vec![0.0f32; columns * count(&read_ys) * stride];
    par_rows(&mut cells, columns, stride, |row, cells| {
        let cell = read_ys.start + row as i64;
        for y in start(cell, window.y0, window.y1)..start(cell + 1, window.y0, window.y1) {
            let line = &source[(y - window.y0) as usize * source_row..][..source_row];
            let (x0, x1) = (start(read_xs.start, window.x0, window.x1), start(read_xs.end, window.x0, window.x1));
            for x in x0..x1 {
                let from = &line[(x - window.x0) as usize * n..][..n];
                let to = &mut cells[(i64::from(x.div_euclid(disc.cell)) - read_xs.start) as usize * stride..][..stride];
                for (to, from) in to.iter_mut().zip(from) {
                    *to += from * part;
                }
                to[n] += part;
            }
        }
    });

    // The average of the disc around each cell.
    let across = count(&average_xs);
    let mut result = vec![0.0f32; across * count(&average_ys) * n];
    par_rows(&mut result, across, n, |row, result| {
        if ctl.cancelled() {
            return;
        }
        let mut sums = vec![0.0f32; across * stride];
        let mut line = vec![0.0f32; columns * stride];
        for (distance, part) in disc.rows.iter().enumerate() {
            let at = |row: usize| &cells[row * columns * stride..][..columns * stride];
            let middle = row + disc.margin as usize;
            line.copy_from_slice(at(middle - distance));
            if distance > 0 {
                line.iter_mut().zip(at(middle + distance)).for_each(|(sum, v)| *sum += v);
            }
            add_row(&mut sums, &line, part, &disc, stride);
        }
        for (result, sum) in result.chunks_exact_mut(n).zip(sums.chunks_exact(stride)) {
            // Far outside the image no pixel counts.
            let count = if sum[n] > 0.0 { sum[n] } else { 1.0 };
            // An average is no larger than the largest sample, but its rounding can be.
            result.iter_mut().zip(sum).for_each(|(v, sum)| *v = (sum / count).clamp(f32::MIN, f32::MAX));
        }
    });
    if ctl.cancelled() {
        return None;
    }
    if disc.cell == 1 {
        return Some(result);
    }

    // The values between the middles of the cells.
    let place = |v: i32, first: i64| {
        // From the first cell on in whole numbers: far from the origin a float has no half pixels.
        let from_first = i64::from(v) - first * i64::from(disc.cell);
        let at = (from_first as f32 + 0.5) / disc.cell as f32 - 0.5;
        (at.floor().max(0.0) as usize, at - at.floor())
    };
    // In 64 bits, where the difference of two samples always fits.
    let mix = |a: f64, b: f64, part: f32| a + (b - a) * f64::from(part);
    let xs: Vec<(usize, f32)> = (out.x0..out.x1).map(|x| place(x, average_xs.start)).collect();
    let mut pixels = vec![0.0f32; width * height * n];
    par_rows(&mut pixels, width, n, |row, pixels| {
        let (y, down) = place(out.y0 + row as i32, average_ys.start);
        let (upper, lower) = (&result[y * across * n..][..across * n], &result[(y + 1) * across * n..][..across * n]);
        for (pixel, &(x, right)) in pixels.chunks_exact_mut(n).zip(&xs) {
            let (upper, lower) = (&upper[x * n..][..2 * n], &lower[x * n..][..2 * n]);
            for (c, v) in pixel.iter_mut().enumerate() {
                *v = mix(mix(upper[c].into(), upper[c + n].into(), right), mix(lower[c].into(), lower[c + n].into(), right), down) as f32;
            }
        }
    });
    Some(pixels)
}

/// Adds one row of the disc to the sums. `line` starts the disc's margin before them.
fn add_row(sums: &mut [f32], line: &[f32], part: &DiscRow, disc: &Disc, stride: usize) {
    let (margin, share) = (disc.margin as usize, f64::from(disc.share));
    if let Some(full) = part.full {
        // The sum of the cells that count fully, moved on from cell to cell.
        let mut sum = [0.0f64; crate::fxutil::MAXC + 1];
        let sum = &mut sum[..stride];
        for cell in line[(margin - full) * stride..].chunks_exact(stride).take(2 * full + 1) {
            sum.iter_mut().zip(cell).for_each(|(sum, v)| *sum += f64::from(*v));
        }
        // The margin is wider than the cells that count fully, so there is an entering cell at every step.
        let (leaving, entering) = (line[(margin - full) * stride..].chunks_exact(stride), line[(margin + full + 1) * stride..].chunks_exact(stride));
        for ((sums, leaving), entering) in sums.chunks_exact_mut(stride).zip(leaving).zip(entering) {
            sums.iter_mut().zip(&*sum).for_each(|(to, sum)| *to += (*sum * share) as f32);
            for ((sum, leaving), entering) in sum.iter_mut().zip(leaving).zip(entering) {
                *sum += f64::from(*entering) - f64::from(*leaving);
            }
        }
    }
    for &(distance, weight) in &part.edge {
        let (left, right) = (&line[(margin - distance) * stride..], &line[(margin + distance) * stride..]);
        for ((sum, a), b) in sums.iter_mut().zip(left).zip(right) {
            *sum += (a + b) * weight;
        }
    }
}
