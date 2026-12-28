//! Add Noise, Median, Dust & Scratches.

use photocraft_color::ColorMode;
use photocraft_geom::Rect;

use crate::image::Image;
use crate::{Ctx, Distribution};

/// Deterministic hash → `[0, 1)` from document coordinates, so results do not
/// depend on tiling.
#[inline]
pub(crate) fn hash01(x: i32, y: i32, c: u32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ c.wrapping_mul(0xcb1a_b31f) ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Amount is a share of the full range: Uniform spreads evenly over ±Amount, and Gaussian's
/// standard deviation is Amount (#27279).
#[allow(clippy::too_many_arguments)]
pub(crate) fn add(src: &Image, out: Rect, ctx: &Ctx, amount: f32, dist: Distribution, mono: bool, seed: u32) -> Vec<f32> {
    let n = src.ch;
    let cc = if ctx.alpha { n - 1 } else { n };
    let a = amount.max(0.0) / 100.0;
    let mut res = src.crop(out);
    let w = out.width() as usize;
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        if ctx.alpha && px[n - 1] <= 0.0 {
            continue;
        }
        let (x, y) = (out.x0 + (i % w) as i32, out.y0 + (i / w) as i32);
        let value = |ch| match dist {
            Distribution::Uniform => (hash01(x, y, ch, seed) - 0.5) * 2.0 * a,
            Distribution::Gaussian => {
                let u1 = hash01(x, y, ch * 2 + 101, seed).max(1e-7);
                let u2 = hash01(x, y, ch * 2 + 102, seed);
                (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos() * a
            }
        };
        // Integer storage clamps on write; float surfaces keep the value.
        if mono {
            let v = value(0);
            // In Lab it is the lightness that gets the noise: a and b hold the colour (#27284).
            let noisy = if ctx.mode == photocraft_color::ColorMode::Lab { cc.min(1) } else { cc };
            for pv in px.iter_mut().take(noisy) {
                *pv += v;
            }
        } else {
            for (c, pv) in px.iter_mut().enumerate().take(cc) {
                *pv += value(c as u32);
            }
        }
    }
    res
}

/// Median over a disc of `radius`. With `threshold` (Dust & Scratches) the window is instead the
/// square of `2 * radius + 1` pixels a side, and a pixel takes the median of every colour
/// channel when any of them differs from its median by more than `threshold` levels, and keeps
/// all of them otherwise. Each channel of a Multichannel image decides alone. Alpha is copied
/// through then, and fully transparent pixels stay as they are and don't count as neighbours (#29531).
pub(crate) fn median(src: &Image, out: Rect, radius: f32, threshold: Option<(f32, &Ctx)>) -> Vec<f32> {
    let r = radius.max(0.0).round() as i32;
    if r == 0 {
        return src.crop(out);
    }
    let square = threshold.is_some();
    let alpha = threshold.is_some_and(|(_, ctx)| ctx.alpha);
    let colours = src.ch - usize::from(alpha);
    let window = out.inflate(r);
    let holes = alpha && (window.y0..window.y1).any(|y| (window.x0..window.x1).any(|x| transparent(src.get(x, y, colours), false)));
    let mut res = match (r >= 2, holes) {
        (false, _) => median_direct(src, out, r, square, colours, holes, false),
        (true, false) => median_ranked::<false>(src, out, r, square, colours, false),
        (true, true) => median_ranked::<true>(src, out, r, square, colours, false),
    };
    if let Some((t, ctx)) = threshold {
        let joint = if ctx.mode == ColorMode::Multichannel { 0 } else { colours };
        // Samples and Threshold are rounded fractions, so an equal difference can come out a hair
        // larger. The slack is far below one 16-bit step. Threshold 0 takes none: it replaces every
        // differing value, however close (32-bit samples).
        let t = if t > 0.0 { t / 255.0 + 1e-6 } else { t };
        apply_threshold(&mut res, &src.crop(out), src.ch, joint, t);
    }
    res
}

/// Whether a pixel with this alpha is fully transparent. An alpha that is not a number (damaged 32-bit files) is not, so
/// such a pixel is filtered and is in its own window. On locked transparency (`locked`) it is transparent.
fn transparent(alpha: f32, locked: bool) -> bool {
    alpha <= 0.0 || (locked && alpha.is_nan())
}

/// On locked transparency, only visible samples vote and the original alpha stays in place.
pub(crate) fn median_locked(src: &Image, out: Rect, radius: f32, alpha: bool) -> Vec<f32> {
    let r = radius.max(0.0).round() as i32;
    if r == 0 {
        return src.crop(out);
    }
    let colours = src.ch - usize::from(alpha);
    median_ranked_or_direct(src, out, r, colours, alpha)
}

/// The window selection of [`median_locked`]: the sliding histogram from radius 2 on. With `holes` the channel after the
/// colours is alpha.
fn median_ranked_or_direct(src: &Image, out: Rect, r: i32, colours: usize, holes: bool) -> Vec<f32> {
    match (r >= 2, holes) {
        (false, _) => median_direct(src, out, r, false, colours, holes, true),
        (true, false) => median_ranked::<false>(src, out, r, false, colours, true),
        (true, true) => median_ranked::<true>(src, out, r, false, colours, true),
    }
}

/// Puts `original` values back over the medians in `res` (`n` channels per pixel) where they are
/// within `t`: the first `joint` channels of a pixel together, the others one by one.
fn apply_threshold(res: &mut [f32], original: &[f32], n: usize, joint: usize, t: f32) {
    let within = |o: f32, m: f32| (o - m).abs() <= t;
    for (px, old) in res.chunks_exact_mut(n).zip(original.chunks_exact(n)) {
        let keep_joint = px.iter().zip(old).take(joint).all(|(&m, &o)| within(o, m));
        for (c, (m, &o)) in px.iter_mut().zip(old).enumerate() {
            let keep = if c < joint { keep_joint } else { within(o, *m) };
            if keep {
                *m = o;
            }
        }
    }
}

/// Half-width of the median disc on each row `dy` in `-r..=r`: the largest `dx` with
/// `dx^2 + dy^2 <= r^2 + r`.
fn disc_rows(r: i32) -> Vec<i32> {
    (-r..=r)
        .map(|dy| {
            let lim = r * r + r - dy * dy;
            let mut hw = (lim as f64).sqrt() as i32;
            while hw * hw > lim {
                hw -= 1;
            }
            while (hw + 1) * (hw + 1) <= lim {
                hw += 1;
            }
            hw
        })
        .collect()
}

/// [`median`] with a sliding histogram, at any depth: every sample of a channel's window is
/// replaced by its rank among the window's distinct values (its level for 8-bit samples), so the
/// histogram of the window (a disc, or a square) slides from pixel to pixel, removing one end and
/// adding the other end of each window row (or column) per step, and the median rank is tracked as
/// it moves (Huang). Ranks are counted
/// in fine bins and in blocks of bins, so the median crosses empty stretches of a large rank range
/// a block at a time. A pixel costs O(radius) instead of a selection over O(radius^2) samples, and
/// the value picked is the sample the selection picks (ranks follow `total_cmp`), so the output is
/// identical.
///
/// Filters the first `colours` channels and copies the others. With `HOLES` the channel after them
/// is alpha, and only samples that are not [`transparent`] are in the histogram, so the middle rank
/// follows their number. `locked` (locked transparency) takes the upper middle of an even number
/// of samples and counts an alpha that is not a number as transparent.
fn median_ranked<const HOLES: bool>(src: &Image, out: Rect, r: i32, square: bool, colours: usize, locked: bool) -> Vec<f32> {
    let n = src.ch;
    let win = out.inflate(r);
    let (ww, wh) = (win.width() as usize, win.height() as usize);
    // Half-width of the window on each row; both shapes are symmetric in x and y.
    let rows = if square { vec![r; 2 * r as usize + 1] } else { disc_rows(r) };
    let whole: usize = rows.iter().map(|&hw| (2 * hw + 1) as usize).sum();
    let (ow, oh) = (out.width() as usize, out.height() as usize);
    let ru = r as usize;
    let mut res = if colours < n { src.crop(out) } else { vec![0.0f32; ow * oh * n] };
    let visible: Vec<bool> = if HOLES {
        (win.y0..win.y1).flat_map(|y| (win.x0..win.x1).map(move |x| (x, y))).map(|(x, y)| !transparent(src.get(x, y, colours), locked)).collect()
    } else {
        Vec::new()
    };
    let counts = |i: usize| !HOLES || visible[i];
    let mut plane = vec![0u32; ww * wh];
    let mut values = Vec::new();
    let (mut hist, mut blocks) = (Vec::new(), Vec::new());
    for c in 0..colours {
        // Window samples of this channel; outside the source reads as 0, as `Image::get` does.
        values.clear();
        values.extend((win.y0..win.y1).flat_map(|y| (win.x0..win.x1).map(move |x| (x, y))).map(|(x, y)| src.get(x, y, c)));
        let eight_bit = values.iter().all(|&v| {
            let k = (v * 255.0).round();
            (0.0..=255.0).contains(&k) && (k / 255.0).to_bits() == v.to_bits()
        });
        let levels: Vec<f32> = if eight_bit {
            for (p, &v) in plane.iter_mut().zip(&values) {
                *p = (v * 255.0).round() as u32;
            }
            (0..256).map(|k| k as f32 / 255.0).collect()
        } else {
            let mut sorted = values.clone();
            sorted.sort_unstable_by(|a, b| a.total_cmp(b));
            sorted.dedup_by(|a, b| a.to_bits() == b.to_bits());
            for (p, v) in plane.iter_mut().zip(&values) {
                *p = sorted.partition_point(|s| s.total_cmp(v).is_lt()) as u32;
            }
            sorted
        };
        let k = levels.len();
        // Block size: about sqrt(k) bins, a power of two.
        let shift = (usize::BITS - k.isqrt().max(1).leading_zeros()) as usize;
        let bs = 1usize << shift;
        hist.clear();
        hist.resize(k, 0u32);
        blocks.clear();
        blocks.resize(k.div_ceil(bs), 0u32);
        hist.fill(0);
        blocks.fill(0);
        // Window of output pixel (0, 0), centred on plane pixel (r, r).
        let mut count = if HOLES { 0 } else { whole };
        for (j, &hw) in rows.iter().enumerate() {
            let row = j * ww + ru - hw as usize..=j * ww + ru + hw as usize;
            for (i, &q) in row.clone().zip(&plane[row]) {
                if counts(i) {
                    let q = q as usize;
                    hist[q] += 1;
                    blocks[q >> shift] += 1;
                    count += usize::from(HOLES);
                }
            }
        }
        // `m` is the median rank and `below` the number of samples ranked under it.
        let (mut m, mut below) = (0usize, 0usize);
        // The window visits the rows in a serpentine (left to right, down one, right to left, ...),
        // so every move swaps one end of each window row or column and the histogram is never
        // rebuilt. The window is symmetric, so a column's half-height is the row's half-width.
        for oy in 0..oh {
            for step in 0..ow {
                let ox = if oy % 2 == 0 { step } else { ow - 1 - step };
                // Plane pixel at the window's centre, and the two ends of each row or column.
                let (cx, cy) = (ox + ru, oy + ru);
                let moves = rows.iter().enumerate().map(|(j, &hw)| {
                    let hw = hw as usize;
                    if step == 0 {
                        // Down from (cx, cy - 1): column cx - r + j loses its top, gains a bottom.
                        let x = cx + j - ru;
                        ((cy - 1 - hw) * ww + x, (cy + hw) * ww + x)
                    } else if oy % 2 == 0 {
                        // Right from (cx - 1, cy).
                        let y = (cy + j - ru) * ww;
                        (y + cx - 1 - hw, y + cx + hw)
                    } else {
                        // Left from (cx + 1, cy).
                        let y = (cy + j - ru) * ww;
                        (y + cx + 1 + hw, y + cx - hw)
                    }
                });
                if oy > 0 || step > 0 {
                    for (gone, new) in moves {
                        if counts(gone) {
                            let gone = plane[gone] as usize;
                            hist[gone] -= 1;
                            blocks[gone >> shift] -= 1;
                            below -= usize::from(gone < m);
                            count -= usize::from(HOLES);
                        }
                        if counts(new) {
                            let new = plane[new] as usize;
                            hist[new] += 1;
                            blocks[new >> shift] += 1;
                            below += usize::from(new < m);
                            count += usize::from(HOLES);
                        }
                    }
                }
                // A transparent pixel keeps its samples; any other one is in its own window.
                if !counts(cy * ww + cx) {
                    continue;
                }
                // The lower middle: the middle itself for the odd number of samples in a whole window.
                // On locked transparency it is the upper middle.
                let mid = if locked { count / 2 } else { (count - 1) / 2 };
                while below > mid {
                    if m & (bs - 1) == 0 && below - blocks[(m >> shift) - 1] as usize > mid {
                        below -= blocks[(m >> shift) - 1] as usize;
                        m -= bs;
                    } else {
                        m -= 1;
                        below -= hist[m] as usize;
                    }
                }
                loop {
                    if m & (bs - 1) == 0 && below + blocks[m >> shift] as usize <= mid {
                        below += blocks[m >> shift] as usize;
                        m += bs;
                    } else if below + hist[m] as usize <= mid {
                        below += hist[m] as usize;
                        m += 1;
                    } else {
                        break;
                    }
                }
                let o = src.get(out.x0 + ox as i32, out.y0 + oy as i32, c);
                let mv = if HOLES && !locked && count.is_multiple_of(2) && below + hist[m] as usize == mid + 1 {
                    // The upper middle is the next value present.
                    let mut u = m + 1;
                    while hist[u] == 0 {
                        u = if u & (bs - 1) == 0 && blocks[u >> shift] == 0 { u + bs } else { u + 1 };
                    }
                    nearer_middle(o, levels[m], levels[u])
                } else {
                    levels[m]
                };
                res[(oy * ow + ox) * n + c] = mv;
            }
        }
    }
    res
}

/// The median of an even number of samples, whose middle two are `low` and `high`: the one on the
/// pixel's own side, so a pixel with a single neighbour keeps its colour.
fn nearer_middle(original: f32, low: f32, high: f32) -> f32 {
    if original.total_cmp(&low).is_gt() { high } else { low }
}

/// [`median`] by selecting the middle of every window's samples. `colours` and `holes` are as in
/// [`median_ranked`], with `locked` too.
fn median_direct(src: &Image, out: Rect, r: i32, square: bool, colours: usize, holes: bool, locked: bool) -> Vec<f32> {
    let n = src.ch;
    let offs: Vec<(i32, i32)> = (-r..=r).flat_map(|dy| (-r..=r).map(move |dx| (dx, dy))).filter(|(dx, dy)| square || dx * dx + dy * dy <= r * r + r).collect();
    let mut vals = Vec::with_capacity(offs.len());
    let mut res = Vec::with_capacity(out.width() as usize * out.height() as usize * n);
    for y in out.y0..out.y1 {
        for x in out.x0..out.x1 {
            let keep = holes && transparent(src.get(x, y, colours), locked);
            for c in 0..n {
                let o = src.get(x, y, c);
                if keep || c >= colours {
                    res.push(o);
                    continue;
                }
                vals.clear();
                vals.extend(
                    offs.iter().filter(|(dx, dy)| !holes || !transparent(src.get(x + dx, y + dy, colours), locked)).map(|(dx, dy)| src.get(x + dx, y + dy, c)),
                );
                let mid = vals.len() / 2;
                let even = vals.len().is_multiple_of(2);
                let (below, m, _) = vals.select_nth_unstable_by(mid, |a, b| a.total_cmp(b));
                let m = match below.iter().copied().max_by(|a, b| a.total_cmp(b)) {
                    Some(low) if even && !locked => nearer_middle(o, low, *m),
                    _ => *m,
                };
                res.push(m);
            }
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Random samples: 8-bit levels, 16-bit levels, or floats with ties, signed zeros, values
    /// outside 0..1 and a NaN.
    fn noisy(rect: Rect, kind: u32) -> Image {
        let mut img = Image::new(rect, 4);
        let mut s = 0x2545_f491u32 ^ kind;
        for (i, v) in img.data.iter_mut().enumerate() {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            *v = match kind {
                // Full range in one half, a few levels (many ties) in the other.
                0 if i % 2 == 0 => (s % 256) as f32 / 255.0,
                0 => (s % 4 * 85) as f32 / 255.0,
                1 => (s % 65536) as f32 / 65535.0,
                _ => [0.0, -0.0, 0.25, 1.5, -2.0, (s % 1000) as f32 / 997.0][(s % 6) as usize],
            };
        }
        if kind == 2 {
            img.data[100] = f32::NAN;
        }
        img
    }

    /// The sliding histogram leaves out the same transparent samples as the direct selection, on
    /// every depth and in both shapes, with empty windows along the way (#29531).
    #[test]
    fn histogram_with_transparent_holes_matches_the_direct_selection() {
        let out = Rect::new(-14, -3, 30, 34);
        for kind in 0..3 {
            let mut img = noisy(Rect::new(-10, -8, 36, 30), kind);
            for (i, px) in img.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                // Sparse on the left, dense on the right.
                let (x, y) = (i % 46, i / 46);
                px[3] = f32::from(u8::from((x * 7 + y * 13) % 46 < x));
            }
            for (r, square) in [2, 3, 7].into_iter().flat_map(|r| [(r, false), (r, true)]) {
                let bits = |v: Vec<f32>| v.into_iter().map(f32::to_bits).collect::<Vec<_>>();
                let (fast, direct) = (median_ranked::<true>(&img, out, r, square, 3, false), median_direct(&img, out, r, square, 3, true, false));
                assert_eq!(bits(fast), bits(direct), "kind {kind} r {r} square {square}");
            }
        }
    }

    #[test]
    fn median_histogram_matches_the_direct_selection() {
        let src_rect = Rect::new(-10, -8, 36, 30);
        // The output reaches past the source edge, where samples read as 0.
        let out = Rect::new(-14, -3, 30, 34);
        for kind in 0..3 {
            let img = noisy(src_rect, kind);
            // A small, a medium and a large window; 9 is the first whose square and disc both hold more than 256 samples.
            // Locked transparency keeps the last channel as it is and lets only visible pixels vote.
            for (r, square, locked) in [2, 3, 9].into_iter().flat_map(|r| [(r, false, false), (r, true, false), (r, false, true), (r, true, true)]) {
                let (expected, fast) = if locked {
                    (median_direct(&img, out, r, square, 3, true, true), median_ranked::<true>(&img, out, r, square, 3, true))
                } else {
                    (median_direct(&img, out, r, square, 4, false, false), median_ranked::<false>(&img, out, r, square, 4, false))
                };
                let (expected, fast): (Vec<_>, Vec<_>) = (expected.into_iter().map(f32::to_bits).collect(), fast.into_iter().map(f32::to_bits).collect());
                assert_eq!(fast, expected, "kind {kind} r {r} square {square} locked {locked}");
            }
        }
    }
}
