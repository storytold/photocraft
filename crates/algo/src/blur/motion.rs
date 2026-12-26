//! Motion Blur: the mean of the pixels along a straight line.
//!
//! The line goes a whole number of pixels to the side and a whole number up or down, and has one sample for each pixel of
//! its longer side. A slanted line is made straight first: every line of pixels across it (a column for a flat line, a row
//! for a steep one) moves by the slope, the mean is taken straight along the longer side, and every line of pixels moves
//! back. Both moves are the cubic convolution of R. G. Keys (IEEE Trans. ASSP 29, 1981) with a = -3/4. This gives the
//! values measured for #31147 and #31148 to within one level.
//!
//! The means are sums of whole blocks of lines from one end and from the other (as M. van Herk's running minimum, Pattern
//! Recognition Letters 13, 1992), so a pixel costs the same at every distance and nothing is subtracted again.

use std::ops::Range;

use photocraft_geom::Rect;
use photocraft_raster::scratch;

use crate::Ctx;
use crate::image::{Image, premultiply, unpremultiply};

/// The pixels the cubic reads on both sides of the line, in the two moves together.
const CUBIC_REACH: i32 = 4;

/// From here on a pixel counts as opaque, and its alpha as 1: the means of an opaque area are 1 up to rounding. That is
/// decided for the pixels that one result reads, never for a whole line, which is as long as the tile.
const OPAQUE: f32 = 1.0 - 1e-6;

fn opaque(pixels: &[f32], n: usize) -> bool {
    pixels.iter().skip(n - 1).step_by(n).all(|alpha| *alpha >= OPAQUE)
}

/// Gives the opaque pixels an alpha of exactly 1: all of them, or those among `clear` ones.
fn whole_alpha(pixels: &mut [f32], n: usize, clear: bool) {
    pixels.iter_mut().skip(n - 1).step_by(n).filter(|alpha| !clear || **alpha >= OPAQUE).for_each(|alpha| *alpha = 1.0);
}

/// The line a blur runs along, in whole pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Line {
    /// Whether it is at least as wide as it is high.
    flat: bool,
    /// The steps along the longer side: one less than the samples.
    steps: i32,
    /// How far each step goes along the shorter side, to the right or down.
    slope: f64,
}

impl Line {
    pub(crate) fn new(angle: f32, distance: f32) -> Self {
        // A line has no front and back: 135 degrees is the line at -45.
        let half_turns = ((angle.abs() - 90.0) / 180.0).ceil().max(0.0);
        let (sin, cos) = (angle - (180.0 * half_turns).copysign(angle)).to_radians().sin_cos();
        // `as` cuts towards zero, so a line that runs down from left to right is a pixel lower than one that runs up
        // is high. That is measured: -90 degrees blurs over one pixel less than 90.
        let [across, up] = [cos, sin].map(|part| (distance.abs() * part + 0.5) as i32);
        let flat = across.saturating_abs() >= up.saturating_abs();
        let (long, short) = if flat { (across, up) } else { (up, across) };
        Line { flat, steps: long.saturating_abs(), slope: if long == 0 { 0.0 } else { -f64::from(short) / f64::from(long) } }
    }

    /// The pixels the line has along its longer side.
    pub(crate) fn pixels(self) -> i32 {
        self.steps.saturating_add(1)
    }

    /// How far to each side of a pixel the blur reads.
    pub(crate) fn reach(self) -> i32 {
        let half = self.steps - self.steps / 2;
        if self.slope == 0.0 { half } else { half.max((f64::from(half) * self.slope.abs()).ceil() as i32 + CUBIC_REACH) }
    }
}

/// Where a value lies between whole positions.
#[derive(Clone, Copy)]
struct Position {
    whole: i32,
    fraction: f32,
}

impl Position {
    fn new(at: f64) -> Self {
        let whole = at.floor();
        Position { whole: whole as i32, fraction: (at - whole) as f32 }
    }
}

/// The blur of `out` from `src`. The moves are relative to the edge of the bounds, so the result does not depend on how an
/// image is split into tiles.
pub(crate) fn filter(src: &Image, out: Rect, ctx: &Ctx, line: Line) -> Vec<f32> {
    let n = src.ch;
    if line.steps == 0 || n == 0 || out.is_empty() {
        return src.crop(out);
    }
    // `along` counts the lines of pixels across the blur, `beside` the pixels of each.
    let (along, beside, origin) = if line.flat { (out.x0..out.x1, out.y0..out.y1, ctx.bounds.x0) } else { (out.y0..out.y1, out.x0..out.x1, ctx.bounds.y0) };
    let shift = |at: i32| -line.slope * (f64::from(at) - f64::from(origin) + 0.5);
    let (behind, ahead) = (line.steps / 2, line.steps - line.steps / 2);
    let count = i64::from(line.steps) + 1;
    let mean = 1.0 / count as f64;
    // Each output line needs the straightened pixels its cubic reads.
    let width = beside.len() + 3;
    let mut means = scratch::take(along.len() * width * n, 0.0f32);
    // The straightened pixels that the output lines `lines` need.
    let needed = |lines: &Range<i32>| {
        let [a, b] = [lines.start, lines.end - 1].map(|at| Position::new(shift(at)).whole);
        beside.start + a.min(b) - 1..beside.end + a.max(b) + 2
    };
    let mut reader = Reader { src, flat: line.flat, alpha: ctx.alpha, pixels: Vec::new(), straight: Vec::new() };
    let mut sums: Vec<f64> = Vec::new();
    // Adds up `lines` for the output lines `offset` further on.
    let mut sweep = |lines: &mut dyn Iterator<Item = i32>, output: Range<i32>, offset: i32| {
        if output.is_empty() {
            return;
        }
        let span = needed(&output);
        sums.clear();
        sums.resize(span.len() * n, 0.0);
        let place = |pixels: Range<i32>| (pixels.start - span.start) as usize * n..(pixels.end - span.start) as usize * n;
        for at in lines {
            // Only the output lines that hold this line in their mean read it.
            let used = needed(&(at.saturating_sub(ahead).max(output.start)..at.saturating_add(behind + 1).min(output.end)));
            for (sum, value) in sums[place(used.clone())].iter_mut().zip(reader.straight(at, used, Position::new(-shift(at)))) {
                *sum += f64::from(*value);
            }
            let to = at + offset;
            if output.contains(&to) {
                let row = (to - along.start) as usize * width * n;
                for (mean_of, sum) in means[row..row + width * n].iter_mut().zip(&sums[place(needed(&(to..to + 1)))]) {
                    *mean_of += (sum * mean) as f32;
                }
            }
        }
    };
    let block = |at: i32| (i64::from(at) - i64::from(origin)).div_euclid(count);
    let clip = |at: i64| at.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    for index in block(along.start.saturating_sub(behind))..=block((along.end - 1).saturating_add(ahead)) {
        let (start, end) = (i64::from(origin) + index * count, i64::from(origin) + (index + 1) * count);
        // The output lines whose samples begin in this block take the sums from its end backwards, down to their first
        // sample. Those whose samples end in it take the sums from its start, up to their last one. A line whose samples
        // are the whole block has them from the first sweep.
        let begin = clip(start + i64::from(behind)).max(along.start)..clip(end + i64::from(behind)).min(along.end);
        let finish = clip(start - i64::from(ahead)).max(along.start)..clip(end - 1 - i64::from(ahead)).min(along.end);
        sweep(&mut (begin.start.saturating_sub(behind)..clip(end)).rev(), begin.clone(), behind);
        sweep(&mut (clip(start)..finish.end.saturating_add(ahead)), finish.clone(), -ahead);
    }
    let mut result = scratch::take(out.width() as usize * out.height() as usize * n, 0.0f32);
    let mut moved = vec![0.0f32; beside.len() * n];
    for (row, at) in means.chunks_exact_mut(width * n).zip(along.clone()) {
        let clear = ctx.alpha && !opaque(row, n);
        if clear {
            row.chunks_exact_mut(n).filter(|pixel| !opaque(pixel, n)).for_each(|pixel| unpremultiply(pixel, n, true));
        }
        interpolate(row, n, Position::new(shift(at)).fraction, clear, &mut moved);
        if ctx.alpha {
            whole_alpha(&mut moved, n, clear);
        }
        let index = (at - along.start) as usize;
        if line.flat {
            for (to, pixel) in result.chunks_exact_mut(along.len() * n).zip(moved.chunks_exact(n)) {
                to[index * n..].iter_mut().zip(pixel).for_each(|(to, value)| *to = *value);
            }
        } else {
            result[index * moved.len()..(index + 1) * moved.len()].copy_from_slice(&moved);
        }
    }
    scratch::give(means);
    result
}

/// Reads the lines of pixels across the blur and makes them straight.
struct Reader<'a> {
    src: &'a Image,
    flat: bool,
    alpha: bool,
    pixels: Vec<f32>,
    straight: Vec<f32>,
}

impl Reader<'_> {
    /// The pixels `at + by` for each place in `places` of the straightened line `at`, with their colours multiplied by alpha.
    fn straight(&mut self, line: i32, places: Range<i32>, by: Position) -> &[f32] {
        let n = self.src.ch;
        self.pixels.resize((places.len() + 3) * n, 0.0);
        self.straight.resize(places.len() * n, 0.0);
        let clear = self.read(line, places.start + by.whole - 1);
        interpolate(&self.pixels, n, by.fraction, clear, &mut self.straight);
        if self.alpha {
            whole_alpha(&mut self.straight, n, clear);
        }
        premultiply(&mut self.straight, n, clear);
        &self.straight
    }

    /// Reads the pixels of line `at` from `first` on; those outside the image are clear. Returns whether some are not opaque.
    fn read(&mut self, at: i32, first: i32) -> bool {
        let (r, n) = (self.src.rect, self.src.ch);
        let len = (self.pixels.len() / n) as i32;
        let (lines, inside) = if self.flat { (r.x0..r.x1, r.y0..r.y1) } else { (r.y0..r.y1, r.x0..r.x1) };
        let (from, to) = (first.max(inside.start), first.saturating_add(len).min(inside.end));
        if !lines.contains(&at) || from >= to {
            self.pixels.fill(0.0);
            return self.alpha;
        }
        let (before, after) = ((from - first) as usize * n, (to - first) as usize * n);
        let beyond = before > 0 || after < self.pixels.len();
        self.pixels[..before].fill(0.0);
        self.pixels[after..].fill(0.0);
        let target = &mut self.pixels[before..after];
        if self.flat {
            let stride = r.width() as usize * n;
            let column = &self.src.data[(from - r.y0) as usize * stride + (at - r.x0) as usize * n..];
            for (to, row) in target.chunks_exact_mut(n).zip(column.chunks(stride)) {
                to.iter_mut().zip(row).for_each(|(to, value)| *to = *value);
            }
        } else {
            target.copy_from_slice(self.src.row(Rect::new(from, at, to, at + 1)));
        }
        self.alpha && (beyond || !opaque(target, n))
    }
}

/// The pixels `fraction` behind the second one of each four neighbours in `line`, which has three pixels more than `out`.
/// With `clear` pixels among them the colours are weighted by alpha, so the edge of a flat area keeps its colour. The cubic
/// overshoots at an edge; a value stays between 0 and 1, or where the four neighbours go beyond that, between theirs. It can
/// pass its neighbours inside that range: the measured line at 45 degrees and 4 px has 45 between two samples of 38.
fn interpolate(line: &[f32], n: usize, fraction: f32, clear: bool, out: &mut [f32]) {
    if fraction == 0.0 {
        out.copy_from_slice(&line[n..n + out.len()]);
        return;
    }
    const A: f32 = -0.75;
    let near = |t: f32| ((A + 2.0) * t - (A + 3.0)) * t * t + 1.0;
    let rest = 1.0 - fraction;
    let weights @ [a, b, c, d] = [A * fraction * rest * rest, near(fraction), near(rest), A * rest * fraction * fraction];
    let low = |a: f32, b: f32| if a < b { a } else { b };
    let high = |a: f32, b: f32| if a > b { a } else { b };
    let plain = |line: &[f32], out: &mut [f32]| {
        let neighbours = line.iter().zip(&line[n..]).zip(&line[2 * n..]).zip(&line[3 * n..]);
        for (out, (((&p, &q), &r), &s)) in out.iter_mut().zip(neighbours) {
            let value = a * p + b * q + c * r + d * s;
            *out = high(low(value, high(high(high(p, q), high(r, s)), 1.0)), low(low(low(p, q), low(r, s)), 0.0));
        }
    };
    if !clear {
        plain(line, out);
        return;
    }
    for (pixel, neighbours) in out.chunks_exact_mut(n).zip(line.windows(4 * n).step_by(n)) {
        if opaque(neighbours, n) {
            plain(neighbours, pixel);
            pixel[n - 1] = 1.0;
            continue;
        }
        let shares = [0, 1, 2, 3].map(|i| weights[i] * neighbours[(i + 1) * n - 1]);
        let coverage = shares.iter().sum::<f32>();
        if coverage <= 0.0 {
            pixel.fill(0.0);
            continue;
        }
        for (c, value) in pixel.iter_mut().take(n - 1).enumerate() {
            let (mut sum, mut lowest, mut highest) = (0.0, 0.0, 1.0);
            for (share, neighbour) in shares.iter().zip(neighbours.chunks_exact(n)).filter(|(share, _)| **share != 0.0) {
                sum += share * neighbour[c];
                lowest = low(lowest, neighbour[c]);
                highest = high(highest, neighbour[c]);
            }
            *value = high(low(sum / coverage, highest), lowest);
        }
        pixel[n - 1] = low(coverage, 1.0);
    }
}
