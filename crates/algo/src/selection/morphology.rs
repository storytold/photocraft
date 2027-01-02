//! Radius-limited selection morphology. Only the nonzero bounds plus a halo need distances;
//! the flat public API still requires a canvas-sized output. Canvas edges are not implicit
//! seeds: the engine supplies padding when Apply effect at canvas bounds is requested.

use super::distance::{EMPTY_DISTANCE, edt, edt_bounded};

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Expand,
    Contract,
    Border,
}

#[derive(Debug, PartialEq)]
struct Window {
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
}

fn window(m: &[f32], w: usize, h: usize, r: f32) -> Option<Window> {
    let mut b = Window { x0: w, x1: 0, y0: h, y1: 0 };
    for (y, row) in m.chunks_exact(w).enumerate() {
        if let Some(x) = row.iter().position(|v| *v != 0.0) {
            b.x0 = b.x0.min(x);
            b.y0 = b.y0.min(y);
            b.y1 = y + 1;
            b.x1 = b.x1.max(row.iter().rposition(|v| *v != 0.0).unwrap_or(x) + 1);
        }
    }
    if b.x1 == 0 {
        // Preserve the general EDT's finite no-seed sentinel even for library callers
        // passing radii far beyond the command's 500 px limit.
        return (r >= EMPTY_DISTANCE).then_some(Window { x0: 0, x1: w, y0: 0, y1: h });
    }
    // Coverage reaches r + 1 centres; the extra pixel also supplies real outside seeds
    // for erosion. Saturating arithmetic handles radii larger than the canvas.
    let halo = (r.ceil() as usize).saturating_add(1);
    Some(Window { x0: b.x0.saturating_sub(halo), x1: b.x1.saturating_add(halo).min(w), y0: b.y0.saturating_sub(halo), y1: b.y1.saturating_add(halo).min(h) })
}

/// The lowest value in the octagon `|dx| <= r`, `|dy| <= r`, `|dx| + |dy| <= r + ⌊r/2⌋` around each pixel.
/// [`crate::matting::morph`] reaches `r + ⌈r/2⌉`, the same for even `r`. An odd `r` takes the octagon one
/// pixel smaller and then the four direct neighbours. Pixels outside the buffer do not count.
pub(super) fn contract_octagon(m: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let even = crate::matting::morph(m, w, h, r - r % 2, false);
    if r.is_multiple_of(2) {
        return even;
    }
    let mut out = even.clone();
    crate::photo_util::par_rows(&mut out, w, 1, |y, row| {
        let line = |y: Option<usize>| y.and_then(|y| even.get(y * w..(y + 1) * w)).unwrap_or_default();
        let here = line(Some(y));
        for other in [line(y.checked_sub(1)), line(y.checked_add(1)), here.get(1..).unwrap_or_default()] {
            for (o, v) in row.iter_mut().zip(other) {
                *o = o.min(*v);
            }
        }
        for (o, v) in row.iter_mut().skip(1).zip(here) {
            *o = o.min(*v);
        }
    });
    out
}

pub(super) fn modify(m: &[f32], w: usize, h: usize, r: f32, kind: Kind) -> Vec<f32> {
    if w == 0 || h == 0 || w.checked_mul(h) != Some(m.len()) || m.len() > isize::MAX as usize / 4 || !r.is_finite() || r < 0.0 {
        return Vec::new();
    }
    // The window includes every nonzero sample, including fractional coverage, so all
    // pixels beyond it are zero for every operation. No canvas-sized copy is needed.
    let mut out = vec![0.0; m.len()];
    if matches!(kind, Kind::Border) && r == 0.0 {
        return out;
    }
    let Some(b) = window(m, w, h, r) else { return out };
    let (cw, ch) = (b.x1 - b.x0, b.y1 - b.y0);
    let mut seeds = Vec::with_capacity(cw * ch);
    for row in m.chunks_exact(w).skip(b.y0).take(ch) {
        if let Some(span) = row.get(b.x0..b.x1) {
            seeds.extend(span.iter().map(|v| match kind {
                // Do not replace this with v < 0.5: the old complement includes ties,
                // including values that round to 0.5 after subtraction.
                Kind::Contract => 1.0 - v >= 0.5,
                _ => *v >= 0.5,
            }));
        }
    }
    // A uniform binary mask has no edge inside the supplied canvas. Preserve the
    // finite no-seed sentinel behavior for enormous library radii, but skip both
    // distance planes and coverage passes at normal radii (including Select All).
    if matches!(kind, Kind::Border) && r < EMPTY_DISTANCE && seeds.first().is_some_and(|first| seeds.iter().all(|seed| seed == first)) {
        return out;
    }
    // Other shapes, wider bands and fractional ones were not measured: they keep the linear ramp (#26935).
    let mut outer = if matches!(kind, Kind::Border) && r <= 20.0 && r.fract() == 0.0 { rectangle_distances(&seeds, cw) } else { None };
    let measured = outer.is_some();
    let distance = |seeds: &[bool]| {
        if r <= 5.0 { edt_bounded(seeds, cw, ch, r + 1.0) } else { edt(seeds, cw, ch) }
    };
    let passes = if matches!(kind, Kind::Border) { 2 } else { 1 };
    for pass in 0..passes {
        // Drop each distance plane before the next pass. Border never keeps two float
        // distance planes or two seed masks alive together.
        // Only the outside pass uses the sum of the two offsets. The inside keeps its square corners.
        let d = outer.take().unwrap_or_else(|| distance(&seeds));
        for (y, (src, dst)) in m.chunks_exact(w).zip(out.chunks_exact_mut(w)).skip(b.y0).take(ch).enumerate() {
            let (Some(src), Some(dst), Some(dist)) = (src.get(b.x0..b.x1), dst.get_mut(b.x0..b.x1), d.get(y * cw..(y + 1) * cw)) else { continue };
            for ((v, out), d) in src.iter().zip(dst).zip(dist) {
                *out = match kind {
                    Kind::Expand => v.max((r + 1.0 - d).clamp(0.0, 1.0)),
                    Kind::Contract => 1.0 - (1.0 - v).max((r + 1.0 - d).clamp(0.0, 1.0)),
                    Kind::Border if (*v >= 0.5) == (pass == 1) && measured => measured_border(*d, r, pass == 1),
                    Kind::Border if (*v >= 0.5) == (pass == 1) => (1.0 - (d - 1.0) / r).clamp(0.0, 1.0),
                    Kind::Border => *out,
                };
            }
        }
        if pass + 1 < passes {
            for seed in &mut seeds {
                *seed = !*seed;
            }
        }
    }
    out
}

/// Outside one filled rectangle the band cuts corners at 45 degrees (#26936). Use the
/// thresholded seeds for the bounds, since the cropped window can also include faint pixels.
fn rectangle_distances(seeds: &[bool], w: usize) -> Option<Vec<f32>> {
    let top = seeds.iter().position(|v| *v)? / w;
    let bottom = seeds.iter().rposition(|v| *v)? / w;
    let mut rows = seeds.chunks_exact(w).skip(top).take(bottom - top + 1);
    let first = rows.next()?;
    let left = first.iter().position(|v| *v)?;
    let right = first.iter().rposition(|v| *v)?;
    if first[left..=right].contains(&false) || !rows.all(|row| row == first) {
        return None;
    }
    let mut distances = Vec::with_capacity(seeds.len());
    for y in 0..seeds.len() / w {
        let dy = y.abs_diff(y.clamp(top, bottom));
        distances.extend((0..w).map(|x| (dy + x.abs_diff(x.clamp(left, right))) as f32));
    }
    Some(distances)
}

/// Border's strength `d` px from the other side of a rectangle's edge, for whole widths up to 20 px: it falls by a whole
/// number of levels per pixel, and odd widths have a single full pixel, the first inside the edge (#26935).
fn measured_border(d: f32, r: f32, inside: bool) -> f32 {
    let odd = r % 2.0 == 1.0;
    let steps = if odd && !inside { d } else { d - 1.0 };
    let width = if odd { r + 1.0 } else { r };
    // The rounded step can leave a few levels at the end of the band.
    if steps >= width {
        return 0.0;
    }
    ((255.0 - steps * (255.0 / width).round()) / 255.0).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests;
