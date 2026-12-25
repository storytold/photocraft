//! The band Edit › Stroke paints along a layer's own, partly transparent edge (#26654).

use rayon::prelude::*;

/// The stroke's weight per canvas pixel for the layer alpha `padded`: a canvas of `size` with `pad` empty
/// pixels on every side, `pad` larger than both reaches. The rule, measured in the reference application:
/// `min(largest alpha within out_px, 1 − smallest alpha within in_px)`. An edge gets a stroke of its own
/// strength, and a partly transparent area is painted all the way through with `min(a, 1 − a)`.
///
/// The reaches are the discs of a hard edge's stroke, so an opaque shape would get exactly that band.
pub(super) fn layer_edge_band(padded: &[f32], pad: usize, size: (usize, usize), out_px: usize, in_px: usize) -> Vec<f32> {
    // Closer than out_px + 1 outside and than in_px + ½ inside, as whole squared distances.
    let mut band = largest_within(padded.iter().map(|a| a.clamp(0.0, 1.0)).collect(), pad, size, out_px * (out_px + 2));
    let clear = largest_within(padded.iter().map(|a| 1.0 - a.clamp(0.0, 1.0)).collect(), pad, size, in_px * (in_px + 1));
    for (grown, clear) in band.iter_mut().zip(clear) {
        *grown = grown.min(clear);
    }
    band
}

/// The largest value of `m` with `dx² + dy² <= reach_sq` of each canvas pixel. The disc is a stack of
/// horizontal chords; a chord's maximum is that of the two power-of-two runs that cover it, so the work per
/// pixel grows with the radius, not with the disc's area.
fn largest_within(mut m: Vec<f32>, pad: usize, (w, h): (usize, usize), reach_sq: usize) -> Vec<f32> {
    let r = reach_sq.isqrt();
    let pw = w + 2 * pad;
    let mut out = vec![0.0f32; w * h];
    // `m[x]` is the largest of the `span` values from x on.
    let mut span = 1;
    while span <= 2 * r + 1 {
        let chords: Vec<(usize, usize)> =
            (0..=r).map(|dy| (dy, (reach_sq - dy * dy).isqrt())).filter(|(_, half)| (span..2 * span).contains(&(2 * half + 1))).collect();
        out.par_chunks_mut(w.max(1)).enumerate().for_each(|(y, out)| {
            for &(dy, half) in &chords {
                for row in [pad + y - dy, pad + y + dy] {
                    let first = row * pw + pad - half;
                    let last = row * pw + pad + half + 1 - span;
                    let (Some(first), Some(last)) = (m.get(first..first + w), m.get(last..last + w)) else { continue };
                    for ((o, a), b) in out.iter_mut().zip(first).zip(last) {
                        *o = o.max(a.max(*b));
                    }
                }
            }
        });
        m.par_chunks_mut(pw.max(1)).for_each(|row| {
            for x in 0..row.len().saturating_sub(span) {
                row[x] = row[x].max(row[x + span]);
            }
        });
        span *= 2;
    }
    out
}
