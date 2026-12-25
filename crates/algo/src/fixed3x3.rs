//! The filters without a dialog that mix a pixel with its eight neighbours: Sharpen and Sharpen More (#30248), Sharpen
//! Edges (#30249) and Despeckle (#30193). Each channel changes by itself, and alpha changes like a colour (#30250).

use photocraft_geom::Rect;

use crate::fxutil::ncol;
use crate::image::Image;
use crate::{Ctx, FilterParams};

/// One channel of a pixel, in the middle, and of its neighbours, row by row.
type Window = [f32; 9];

const DIRECT: Window = [0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0];
const ALL: Window = [1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0];
/// The kernel of Blur More, which Despeckle moves a pixel towards.
const BLUR_MORE: Window = [1.0, 2.0, 1.0, 2.0, 2.0, 2.0, 1.0, 2.0, 1.0];

/// How far the neighbours are above the pixel in the middle, summed by weight.
fn above(near: &Window, weights: &Window) -> f32 {
    near.iter().zip(weights).map(|(v, weight)| (v - near[4]) * weight).sum()
}

fn sharpened(near: &Window) -> f32 {
    near[4] - above(near, &DIRECT) / 4.0
}

/// How much of an edge the pixel lies on: none up to a gradient of 80 levels, all of one from 256 on. Fitted to the
/// values measured for Sharpen Edges and Despeckle.
fn edge([a, b, c, d, _, e, f, g, h]: &Window) -> f32 {
    let (across, down) = (c + 2.0 * e + h - (a + 2.0 * d + f), f + 2.0 * g + h - (a + 2.0 * b + c));
    ((across.hypot(down) * 255.0 - 80.0) / 176.0).clamp(0.0, 1.0)
}

/// Runs the filter of `params` over `out`. `limit` keeps the result in the range of an integer file, as a soft selection
/// has to mix what the file can hold.
pub(crate) fn run(params: &FilterParams, src: &Image, out: Rect, ctx: &Ctx, limit: bool) -> Vec<f32> {
    match params {
        FilterParams::Sharpen => mix(src, out, ctx, limit, |near, _| sharpened(near)),
        FilterParams::SharpenMore => mix(src, out, ctx, limit, |near, _| near[4] - above(near, &ALL) / 4.0),
        FilterParams::SharpenEdges => mix(src, out, ctx, limit, |near, _| near[4] + (sharpened(near) - near[4]) * edge(near)),
        _ => mix(src, out, ctx, limit, |near, blurred| near[4] + (blurred - near[4]) * (1.0 - edge(near))),
    }
}

/// Writes `filter(window, average)` for every channel of every pixel, where the average is the one of Blur More.
fn mix(src: &Image, out: Rect, ctx: &Ctx, limit: bool, filter: impl Fn(&Window, f32) -> f32) -> Vec<f32> {
    let (n, cc) = (src.ch, ncol(ctx, src.ch));
    let (w, h) = (out.width() as usize, out.height() as usize);
    // One more pixel on every side.
    let source = src.crop(out.inflate(1));
    let row = (w + 2) * n;
    if source.len() < row * (h + 2) {
        // Coordinates end here, so there is no such pixel.
        return src.crop(out);
    }
    let total: f32 = BLUR_MORE.iter().sum();
    let limited = |v: f32| if limit { v.clamp(0.0, 1.0) } else { v };
    let mut res = Vec::with_capacity(w * h * n);
    for start in (0..h).flat_map(|y| (0..w).map(move |x| y * row + x * n)) {
        let window = |c: usize| -> Window { std::array::from_fn(|i| source[start + i / 3 * row + i % 3 * n + c]) };
        let alpha = ctx.alpha.then(|| window(cc));
        for c in 0..cc {
            let near = window(c);
            let own = near[4];
            let Some(alpha) = &alpha else {
                res.push(limited(filter(&near, own + above(&near, &BLUR_MORE) / total)));
                continue;
            };
            // A neighbour counts by its opacity, at most as much as the pixel itself, so an empty one changes no colour.
            let share = |i: usize| if alpha[4] > 0.0 { (alpha[i] / alpha[4]).min(1.0) } else { 0.0 };
            let seen: Window = std::array::from_fn(|i| own + (near[i] - own) * share(i));
            let weights: Window = std::array::from_fn(|i| BLUR_MORE[i] * alpha[i]);
            let weight: f32 = weights.iter().sum();
            let average = if weight > 0.0 { own + above(&near, &weights) / weight } else { own };
            res.push(limited(filter(&seen, average)));
        }
        if let Some(alpha) = &alpha {
            res.push(filter(alpha, alpha[4] + above(alpha, &BLUR_MORE) / total).clamp(0.0, 1.0));
        }
    }
    res
}
