//! The box median behind Select › Modify › Smooth on soft selections (#32005), in 8-bit levels, the
//! depth selections are stored in.
//!
//! Each column keeps a histogram of its `2r + 1` rows, which moves down a row at a time; the box's
//! histogram moves right by adding one column and taking one away. Levels are counted singly and in
//! blocks of 16, and the box follows the single levels only of the block its median falls in, so a
//! pixel costs about the same whatever the radius.

use super::{STRIP, Win, grow};
use crate::photo_util::{par_map, par_rows};

/// The median of the box of radius `r` around each pixel of the mask `m` (edges replicated). `b`
/// bounds the non-zero samples: outside it more than half of every box is 0, so the median is 0.
pub(super) fn box_median(m: &[f32], w: usize, h: usize, r: usize, b: Win) -> Vec<f32> {
    // Grown one past the radius, so a window edge inside the canvas sits on zeros and edge
    // replication there equals the zeros beyond it.
    let win = grow(b, r.saturating_add(1), w, h);
    let (gw, gh) = (win.w(), win.h());
    let mut levels = vec![0u8; gw * gh];
    par_rows(&mut levels, gw, 1, |y, row| {
        let o = (win.y0 + y) * w + win.x0;
        for (q, v) in row.iter_mut().zip(m.get(o..o + gw).unwrap_or_default()) {
            *q = (*v * 255.0).round() as u8;
        }
    });
    // A strip also counts the `r` columns on either side of it, so wide boxes take wide strips.
    let sw = STRIP.max(2 * r + 1);
    let (left, top) = (b.x0 - win.x0, b.y0 - win.y0);
    let strips = par_map(b.w().div_ceil(sw), |s| {
        let x0 = left + s * sw;
        let part = Win { x0, x1: (x0 + sw).min(left + b.w()), y0: top, y1: top + b.h() };
        Columns::new(&levels, gw, gh, r, part).medians(part)
    });
    let mut out = vec![0.0f32; w * h];
    par_rows(&mut out, w, 1, |y, row| {
        let Some(yy) = y.checked_sub(b.y0).filter(|_| y < b.y1) else { return };
        let Some(row) = row.get_mut(b.x0..b.x1) else { return };
        for (dst, strip) in row.chunks_mut(sw).zip(&strips) {
            let n = dst.len();
            for (d, q) in dst.iter_mut().zip(strip.get(yy * n..).unwrap_or_default()) {
                *d = f32::from(*q) / 255.0;
            }
        }
    });
    out
}

/// The column histograms of one strip of the `gw × gh` mask `levels`.
struct Columns<'a> {
    levels: &'a [u8],
    gw: usize,
    gh: usize,
    r: usize,
    /// The first column held, and how many are.
    first: usize,
    held: usize,
    /// 256 counts a column, and 16 (one per block of 16 levels).
    singles: Vec<u32>,
    blocks: Vec<u32>,
}

impl<'a> Columns<'a> {
    fn new(levels: &'a [u8], gw: usize, gh: usize, r: usize, part: Win) -> Self {
        let first = part.x0.saturating_sub(r);
        let held = (part.x1 + r).min(gw) - first;
        Self { levels, gw, gh, r, first, held, singles: vec![0; held * 256], blocks: vec![0; held * 16] }
    }

    /// Counts row `y` `times` more often in every column, or less often with `remove`.
    fn count(&mut self, y: usize, times: usize, remove: bool) {
        let times = times as u32;
        let row = &self.levels[y * self.gw + self.first..][..self.held];
        for ((v, singles), blocks) in row.iter().zip(self.singles.as_chunks_mut::<256>().0).zip(self.blocks.as_chunks_mut::<16>().0) {
            for n in [&mut singles[usize::from(*v)], &mut blocks[usize::from(*v >> 4)]] {
                *n = if remove { *n - times } else { *n + times };
            }
        }
    }

    /// The medians of the pixels of `part`, row-major.
    fn medians(mut self, part: Win) -> Vec<u8> {
        let (r, last) = (self.r, self.gh - 1);
        let mut out = Vec::with_capacity(part.w() * part.h());
        for y in part.y0..part.y1 {
            if y == part.y0 {
                for row in y.saturating_sub(r)..=(y + r).min(last) {
                    self.count(row, 1, false);
                }
                self.count(0, r.saturating_sub(y), false);
                self.count(last, (y + r).saturating_sub(last), false);
            } else {
                self.count((y + r).min(last), 1, false);
                self.count((y - 1).saturating_sub(r), 1, true);
            }
            self.row(part, &mut out);
        }
        out
    }

    /// Appends the medians of the row the columns stand on.
    fn row(&self, part: Win, out: &mut Vec<u8>) {
        let side = 2 * self.r as u64 + 1;
        let mut blocks = self.around(&self.blocks, 16, 0, part.x0);
        // Per block, its single levels and the pixel they were last counted for.
        let mut singles: [Option<(usize, [u64; 16])>; 16] = [None; 16];
        for x in part.x0..part.x1 {
            if x > part.x0 {
                self.step(&self.blocks, 16, 0, x, &mut blocks);
            }
            // How many samples lie below the median.
            let mut below = side * side / 2;
            let block = pick(&blocks, &mut below);
            let levels = match singles[block] {
                // Catching up takes two columns a pixel, counting anew all of the box's.
                Some((at, mut levels)) if x - at <= self.r => {
                    for x in at + 1..=x {
                        self.step(&self.singles, 256, block * 16, x, &mut levels);
                    }
                    levels
                }
                _ => self.around(&self.singles, 256, block * 16, x),
            };
            singles[block] = Some((x, levels));
            out.push((block * 16 + pick(&levels, &mut below)) as u8);
        }
    }

    /// The 16 counts at `offset` of each column's `stride` counts, summed over the box around `x`.
    fn around(&self, counts: &[u32], stride: usize, offset: usize, x: usize) -> [u64; 16] {
        let (lo, hi) = (x.saturating_sub(self.r), (x + self.r).min(self.gw - 1));
        let mut sum = [0u64; 16];
        let mut add = |column: usize, times: usize| {
            for (s, n) in sum.iter_mut().zip(self.column(counts, stride, offset, column)) {
                *s += u64::from(*n) * times as u64;
            }
        };
        (lo..=hi).for_each(|column| add(column, 1));
        add(lo, self.r.saturating_sub(x));
        add(hi, (x + self.r).saturating_sub(self.gw - 1));
        sum
    }

    /// Moves [`Self::around`]'s `sum` from the box around `x - 1` to the one around `x`.
    fn step(&self, counts: &[u32], stride: usize, offset: usize, x: usize, sum: &mut [u64; 16]) {
        let new = self.column(counts, stride, offset, (x + self.r).min(self.gw - 1));
        let gone = self.column(counts, stride, offset, (x - 1).saturating_sub(self.r));
        for ((s, new), gone) in sum.iter_mut().zip(new).zip(gone) {
            *s = *s + u64::from(*new) - u64::from(*gone);
        }
    }

    fn column<'c>(&self, counts: &'c [u32], stride: usize, offset: usize, column: usize) -> &'c [u32] {
        &counts[(column - self.first) * stride + offset..][..16]
    }
}

/// The first of `counts` that reaches past `below` samples; takes those before it off `below`.
fn pick(counts: &[u64; 16], below: &mut u64) -> usize {
    for (i, n) in counts.iter().enumerate() {
        if *below < *n {
            return i;
        }
        *below -= n;
    }
    counts.len() - 1
}
