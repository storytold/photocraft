//! Minimum, Maximum, Offset.

use photocraft_geom::Rect;

use crate::image::{Edge, Image};
use crate::{Ctx, UndefinedAreas};

/// The neighbours that Minimum and Maximum look at.
#[derive(Clone, Copy)]
pub(crate) enum Reach {
    Square,
    /// A disc of whole pixels.
    WholeDisc,
    /// A disc with a soft rim.
    SoftDisc,
}

/// Minimum or Maximum over the neighbours in `reach`.
pub(crate) fn min_max_preserve(src: &Image, out: Rect, radius: f32, max: bool, reach: Reach) -> Vec<f32> {
    match reach {
        Reach::Square => min_max(src, out, radius, max),
        Reach::WholeDisc => min_max_round(src, out, radius, max),
        Reach::SoftDisc => min_max_soft(src, out, radius, max),
    }
}

/// A disc about the centre of a pixel, by the pixels it touches.
struct Disc {
    /// How far it reaches along an axis.
    reach: i32,
    /// The rows `dy` in which it covers pixels whole, with how far these go to either side.
    whole: Vec<(i32, i32)>,
    /// The pixels `(dx, dy)` on its rim, each with the share that it covers.
    rim: Vec<(i32, i32, f32)>,
}

impl Disc {
    fn new(radius: f64) -> Disc {
        let reach = (radius + 0.5).ceil() as i32 - 1;
        let (mut whole, mut rim) = (Vec::new(), Vec::new());
        for dy in -reach..=reach {
            let edge = f64::from(dy.abs()) + 0.5;
            let half = ((radius * radius - edge * edge).max(0.0).sqrt() - 0.5).floor() as i32;
            // The pixel itself counts whole, however small the disc is.
            let half = if dy == 0 { half.max(0) } else { half };
            if half >= 0 {
                whole.push((dy, half));
            }
            for dx in half + 1..=reach {
                let share = Self::share(dx, dy.abs(), radius);
                if share <= 0.0 {
                    // Nor does it cover the pixels further out.
                    break;
                }
                rim.push((dx, dy, share));
                if dx > 0 {
                    rim.push((-dx, dy, share));
                }
            }
        }
        Disc { reach, whole, rim }
    }

    /// The share of the pixel `(dx, dy)`, neither of them negative, that a disc of this radius covers.
    fn share(dx: i32, dy: i32, radius: f64) -> f32 {
        const STEPS: i32 = 64;
        // Slices across the shorter distance, in which the rim is flat.
        let (near, far) = (f64::from(dx.min(dy)), f64::from(dx.max(dy)));
        let covered = |step: i32| {
            let x = near - 0.5 + (f64::from(step) + 0.5) / f64::from(STEPS);
            let half = (radius * radius - x * x).max(0.0).sqrt();
            (half.min(far + 0.5) - (far - 0.5).max(-half)).max(0.0)
        };
        ((0..STEPS).map(covered).sum::<f64>() / f64::from(STEPS)) as f32
    }
}

/// Minimum or Maximum over a disc of radius `radius + 0.5` with a soft rim (Preserve: Roundness in 8 and 16 bits), fitted to
/// the values measured for #30770 and #30888. A neighbour counts by the share of its pixel that the disc covers. At each
/// level the shares of the neighbours that reach it add up, to 1 at most. So the pixels covered whole give the extreme among
/// them, as the disc of whole pixels does, and the rim adds to it where its pixels go further.
fn min_max_soft(src: &Image, out: Rect, radius: f32, max: bool) -> Vec<f32> {
    /// The rim is compared with the extreme so far this many pixels at a time. Most of them don't go further.
    const RUN: usize = 16;
    let n = src.ch;
    let disc = Disc::new(f64::from(radius.max(0.0)) + 0.5);
    let (w, h) = (out.width() as usize, out.height() as usize);
    let win = out.inflate(disc.reach);
    let stride = win.width() as usize;
    // Minimum is Maximum of the negated samples.
    let sign = if max { 1.0 } else { -1.0 };
    let mut res = vec![0.0f32; w * h * n];
    let (mut plane, mut ext) = (Vec::with_capacity(stride * win.height() as usize), Vec::new());
    let mut further: Vec<Vec<(f32, f32)>> = vec![Vec::new(); w];
    for c in 0..n {
        plane.clear();
        plane.extend((win.y0..win.y1).flat_map(|y| (win.x0..win.x1).map(move |x| sign * src.get(x, y, c))));
        let row_at = |y: usize, dy: i32| (y as i32 + disc.reach + dy) as usize * stride;
        for y in 0..h {
            let mut line = vec![f32::MIN; w];
            for &(dy, half) in &disc.whole {
                let (at, skip) = (row_at(y, dy), (disc.reach - half) as usize);
                running_extreme(&plane[at + skip..at + stride - skip], (2 * half + 1) as usize, true, &mut ext);
                line.iter_mut().zip(&ext).for_each(|(m, v)| *m = m.max(*v));
            }
            for &(dx, dy, share) in &disc.rim {
                let at = row_at(y, dy) + (disc.reach + dx) as usize;
                for (run, (values, line)) in plane[at..at + w].chunks(RUN).zip(line.chunks(RUN)).enumerate() {
                    if values.iter().zip(line).fold(false, |any, (v, m)| any | (v > m)) {
                        for (i, (v, m)) in values.iter().zip(line).enumerate() {
                            if v > m {
                                further[run * RUN + i].push((*v, share));
                            }
                        }
                    }
                }
            }
            for (x, (m, further)) in line.iter().zip(&mut further).enumerate() {
                res[(y * w + x) * n + c] = sign * with_rim(*m, further);
            }
        }
    }
    res
}

/// The extreme `whole` of the pixels that the disc covers whole, with the `(value, share)` pairs of the rim that go `further`
/// than it. Leaves `further` empty.
fn with_rim(whole: f32, further: &mut Vec<(f32, f32)>) -> f32 {
    // From the furthest value down: `sum` is what the levels above `level` give, and `share` is how much of the disc reaches it.
    let (mut sum, mut share, mut level) = (0.0f32, 0.0f32, whole);
    while share < 1.0 {
        let Some(i) = (0..further.len()).max_by(|&a, &b| further[a].0.total_cmp(&further[b].0)) else {
            return sum + share * (level - whole) + whole;
        };
        let (value, part) = further.swap_remove(i);
        sum += share * (level - value);
        share += part;
        level = value;
    }
    further.clear();
    sum + level
}

/// Minimum or Maximum over a disc of whole pixels (Preserve: Roundness in 32 bits): the whole-pixel radius `r` reaches `r`
/// pixels along each axis, and the disc has radius `r + 0.5` like the reference application's
/// (every offset with `dx² + dy² ≤ r² + r`; radius 5 gives half-widths 5, 5, 5, 4, 3, 2), so
/// corners and straight edges move by the same distance. Each row of the disc is a horizontal
/// window, taken with the van Herk / Gil-Werman running extreme (constant work per pixel whatever
/// the window), so the cost is O(radius) per pixel.
pub(crate) fn min_max_round(src: &Image, out: Rect, radius: f32, max: bool) -> Vec<f32> {
    let n = src.ch;
    let ri = radius.max(0.0).floor() as i32;
    if ri == 0 {
        return src.crop(out);
    }
    let w = out.width() as usize;
    let pick = |a: f32, b: f32| if max { a.max(b) } else { a.min(b) };
    let mut res = vec![if max { f32::MIN } else { f32::MAX }; w * out.height() as usize * n];
    let (mut row, mut ext) = (Vec::new(), Vec::new());
    for dy in -ri..=ri {
        let hw = (ri * ri + ri - dy * dy).isqrt();
        for y in out.y0..out.y1 {
            let o = (y - out.y0) as usize * w * n;
            for c in 0..n {
                row.clear();
                row.extend((out.x0 - hw..out.x1 + hw).map(|x| src.get(x, y + dy, c)));
                running_extreme(&row, (2 * hw + 1) as usize, max, &mut ext);
                for (x, v) in ext.iter().enumerate() {
                    let i = o + x * n + c;
                    res[i] = pick(res[i], *v);
                }
            }
        }
    }
    res
}

/// `out[i]` = extreme of `v[i..i + k]` for every full window (van Herk / Gil-Werman: prefix
/// extremes within blocks of `k` plus suffix extremes within blocks, one lookup of each).
pub(crate) fn running_extreme(v: &[f32], k: usize, max: bool, out: &mut Vec<f32>) {
    out.clear();
    let n = v.len();
    if k <= 1 {
        out.extend_from_slice(v);
        return;
    }
    if n < k {
        return;
    }
    let pick = |a: f32, b: f32| if max { a.max(b) } else { a.min(b) };
    let mut pre = v.to_vec();
    let mut suf = v.to_vec();
    for i in 1..n {
        if i % k != 0 {
            pre[i] = pick(pre[i - 1], v[i]);
        }
    }
    for i in (0..n - 1).rev() {
        if (i + 1) % k != 0 {
            suf[i] = pick(suf[i + 1], v[i]);
        }
    }
    out.extend((0..=n - k).map(|i| pick(suf[i], pre[i + k - 1])));
}

/// Minimum (spreads dark/transparent areas) or Maximum over a square. Separable (rows, then
/// columns), each pass a [`running_extreme`], so the cost per pixel does not grow with the radius.
pub(crate) fn min_max(src: &Image, out: Rect, radius: f32, max: bool) -> Vec<f32> {
    let n = src.ch;
    let r = radius.max(0.0).round() as i32;
    if r == 0 {
        return src.crop(out);
    }
    let k = (2 * r + 1) as usize;
    // Rows: the extreme over x - r..=x + r, for every row the column pass needs.
    let win = Rect::new(out.x0, out.y0 - r, out.x1, out.y1 + r);
    let (ww, wh) = (win.width() as usize, win.height() as usize);
    let mut tmp = vec![0.0f32; ww * wh * n];
    let (mut line, mut ext) = (Vec::new(), Vec::new());
    for y in win.y0..win.y1 {
        let o = (y - win.y0) as usize * ww * n;
        for c in 0..n {
            line.clear();
            line.extend((win.x0 - r..win.x1 + r).map(|x| src.get(x, y, c)));
            running_extreme(&line, k, max, &mut ext);
            for (x, v) in ext.iter().enumerate() {
                tmp[o + x * n + c] = *v;
            }
        }
    }
    // Columns: the extreme over y - r..=y + r of the row results.
    let (ow, oh) = (out.width() as usize, out.height() as usize);
    let mut res = vec![0.0f32; ow * oh * n];
    for x in 0..ow {
        for c in 0..n {
            line.clear();
            line.extend((0..wh).map(|y| tmp[(y * ww + x) * n + c]));
            running_extreme(&line, k, max, &mut ext);
            for (y, v) in ext.iter().enumerate() {
                res[(y * ow + x) * n + c] = *v;
            }
        }
    }
    res
}

pub(crate) fn edge_of(u: UndefinedAreas) -> Edge {
    match u {
        UndefinedAreas::Wrap => Edge::Wrap,
        UndefinedAreas::Repeat => Edge::Repeat,
        UndefinedAreas::Transparent => Edge::Transparent,
    }
}

/// Shifts the bounds' content by whole pixels.
pub(crate) fn offset(src: &Image, out: Rect, ctx: &Ctx, dx: i32, dy: i32, undefined: UndefinedAreas) -> Vec<f32> {
    let n = src.ch;
    // Subtraction can leave i32 even for valid command parameters. Apply the edge
    // policy before narrowing: saturating first would change the wrapped pixel.
    let coordinate = |position: i32, distance: i32, start: i32, end: i32| -> Option<i32> {
        if start >= end {
            return None;
        }
        let p = i64::from(position) - i64::from(distance);
        let (start, end) = (i64::from(start), i64::from(end));
        let mapped = match undefined {
            UndefinedAreas::Wrap => start + (p - start).rem_euclid(end - start),
            UndefinedAreas::Repeat => p.clamp(start, end - 1),
            UndefinedAreas::Transparent if p >= start && p < end => p,
            UndefinedAreas::Transparent => return None,
        };
        i32::try_from(mapped).ok()
    };
    let mut res = Vec::with_capacity(out.width() as usize * out.height() as usize * n);
    for y in out.y0..out.y1 {
        let sy = coordinate(y, dy, ctx.bounds.y0, ctx.bounds.y1);
        for x in out.x0..out.x1 {
            let sx = coordinate(x, dx, ctx.bounds.x0, ctx.bounds.x1);
            for c in 0..n {
                res.push(match (sx, sy) {
                    (Some(sx), Some(sy)) => src.get(sx, sy, c),
                    _ => 0.0,
                });
            }
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The square window scanned directly, the reference for [`min_max`].
    fn min_max_direct(src: &Image, out: Rect, r: i32, max: bool) -> Vec<f32> {
        let mut res = Vec::new();
        for y in out.y0..out.y1 {
            for x in out.x0..out.x1 {
                for c in 0..src.ch {
                    let mut m = if max { f32::MIN } else { f32::MAX };
                    for yy in y - r..=y + r {
                        for xx in x - r..=x + r {
                            let v = src.get(xx, yy, c);
                            m = if max { m.max(v) } else { m.min(v) };
                        }
                    }
                    res.push(m);
                }
            }
        }
        res
    }

    #[test]
    fn square_min_max_matches_the_direct_window_exactly() {
        let src_rect = Rect::new(-12, -9, 37, 30);
        let mut img = Image::new(src_rect, 4);
        let mut s = 0x2545_f491u32;
        for v in img.data.iter_mut() {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            *v = (s % 1000) as f32 / 999.0;
        }
        // Includes windows wider than the output and output reaching past the source.
        for out in [Rect::new(0, 0, 25, 21), Rect::new(-14, -3, 3, 40)] {
            for r in [1, 2, 3, 7, 20] {
                for max in [false, true] {
                    let fast = min_max(&img, out, r as f32, max);
                    assert_eq!(fast, min_max_direct(&img, out, r, max), "r {r} max {max} out {out:?}");
                }
            }
        }
    }
}

#[cfg(test)]
mod offset_overflow_tests {
    use super::*;

    #[test]
    fn offset_limits_match_equivalent_small_offsets_for_every_edge_policy() {
        for bounds in [Rect::new(0, 0, 3, 5), Rect::new(-7, 11, -4, 16)] {
            let mut src = Image::new(bounds, 4);
            // Include signed/HDR values and varying alpha; offset must only move samples.
            for (i, sample) in src.data.iter_mut().enumerate() {
                *sample = i as f32 * 0.125 - 2.0;
            }
            let ctx = Ctx { bounds, mode: photocraft_color::ColorMode::Rgb, alpha: true };
            for policy in [UndefinedAreas::Wrap, UndefinedAreas::Repeat, UndefinedAreas::Transparent] {
                for dx in [i32::MIN, i32::MAX, -8, 0, 7] {
                    for dy in [i32::MIN, i32::MAX, -9, 0, 6] {
                        let reduce = |d: i32, size: i32| match policy {
                            UndefinedAreas::Wrap => d.rem_euclid(size),
                            _ => d.clamp(-100, 100),
                        };
                        let (rx, ry) = (reduce(dx, 3), reduce(dy, 5));
                        let mut expected = Vec::new();
                        for y in bounds.y0..bounds.y1 {
                            for x in bounds.x0..bounds.x1 {
                                for c in 0..4 {
                                    expected.push(src.get_edge(x - rx, y - ry, c, edge_of(policy), bounds));
                                }
                            }
                        }
                        assert_eq!(offset(&src, bounds, &ctx, dx, dy, policy), expected, "{bounds:?} {policy:?} {dx} {dy}");
                    }
                }
            }
        }
    }

    #[test]
    fn offset_wrap_handles_bounds_at_signed_coordinate_limits() {
        for start in [i32::MIN, i32::MAX - 3] {
            let bounds = Rect::new(start, start, start + 3, start + 3);
            let mut src = Image::new(bounds, 1);
            src.data = (0..9).map(|i| i as f32).collect();
            let ctx = Ctx { bounds, mode: photocraft_color::ColorMode::Grayscale, alpha: false };
            assert_eq!(offset(&src, bounds, &ctx, i32::MIN, i32::MIN, UndefinedAreas::Wrap), vec![8.0, 6.0, 7.0, 2.0, 0.0, 1.0, 5.0, 3.0, 4.0]);
        }
    }

    #[test]
    fn offset_wrap_accepts_minimum_signed_distance() {
        let bounds = Rect::new(0, 0, 3, 1);
        let mut src = Image::new(bounds, 1);
        src.data = vec![0.1, 0.5, 0.9];
        let ctx = Ctx { bounds, mode: photocraft_color::ColorMode::Grayscale, alpha: false };
        let got = offset(&src, bounds, &ctx, i32::MIN, 0, UndefinedAreas::Wrap);
        assert_eq!(got, vec![0.9, 0.1, 0.5]);
    }
}
