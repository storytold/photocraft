//! Wind's Stagger, as measured on the reference application (#32458).
//!
//! A row is read downwind. Where a run of equal brightness is darker than the pixel before it, the
//! row from its upwind end to the end of that run turns downwind by 0.55 to 0.72 of the run's
//! length: what leaves the run's end comes back in at the row's start. Later runs turn the
//! already turned part again; a run that is brighter turns nothing.

use std::collections::VecDeque;

use photocraft_color::ColorMode;
use photocraft_geom::Rect;

use super::read_px;
use crate::Ctx;
use crate::fxutil::{MAXC, rgba};
use crate::image::Image;
use crate::noise::hash01;

/// What decides which pixel is darker: the channel sum blended towards white by the transparency,
/// plus alpha. A clear pixel is darker than opaque white and brighter than opaque mid-grey, and a
/// soft edge lies between its two sides. Lab goes by its lightness alone. In whole 16-bit steps,
/// so that colours with the same sum are equal in whatever order it was added up.
fn brightness(ctx: &Ctx, px: &[f32]) -> i64 {
    let alpha = if ctx.alpha { px.last().copied().unwrap_or(1.0).clamp(0.0, 1.0) } else { 1.0 };
    let colour: f64 = match ctx.mode {
        ColorMode::Grayscale | ColorMode::Bitmap | ColorMode::Duotone | ColorMode::Lab => 3.0 * f64::from(px[0]),
        ColorMode::Rgb => px[..3].iter().copied().map(f64::from).sum(),
        _ => rgba(ctx, px)[..3].iter().copied().map(f64::from).sum(),
    };
    let (colour, alpha) = ((colour * 65535.0).round(), f64::from(alpha));
    (colour * alpha + 65535.0 * (3.0 * (1.0 - alpha) + alpha)).round() as i64
}

/// Every row of `out` is worked out from its whole row in the bounds, so tiles agree.
pub(super) fn rows(src: &Image, out: Rect, ctx: &Ctx, from_right: bool, seed: u32) -> Vec<f32> {
    let n = src.ch;
    let b = ctx.bounds;
    let mut res = src.crop(out);
    let inside = out.intersect(&b);
    if inside.is_empty() || n == 0 || n > MAXC {
        return res;
    }
    let width = b.width() as usize;
    // Column `i` of a row counted downwind.
    let column = |i: usize| if from_right { b.x1 - 1 - i as i32 } else { b.x0 + i as i32 };
    let mut px = [0.0f32; MAXC];
    let mut light = Vec::with_capacity(width);
    // The source column of each place, counted downwind too.
    let mut order: VecDeque<usize> = VecDeque::with_capacity(width);
    for y in inside.y0..inside.y1 {
        light.clear();
        light.extend((0..width).map(|i| {
            read_px(src, column(i), y, &mut px[..n]);
            brightness(ctx, &px[..n])
        }));
        order.clear();
        let mut start = 0;
        for run in light.chunk_by(|a, b| a == b) {
            let end = start + run.len();
            order.extend(start..end);
            if start > 0 && light[start] < light[start - 1] {
                let at = start as i32;
                let share = 0.55 + 0.085 * (hash01(at, y, 41, seed) + hash01(at, y, 42, seed));
                // The fraction left over decides by chance: a run of one pixel turns by 0 or 1.
                let turn = (share * run.len() as f32 + hash01(at, y, 43, seed)) as usize;
                order.rotate_right(turn.min(run.len()));
            }
            start = end;
        }
        let row = (y - out.y0) as usize * out.width() as usize;
        for x in inside.x0..inside.x1 {
            let place = if from_right { b.x1 - 1 - x } else { x - b.x0 } as usize;
            let at = (row + (x - out.x0) as usize) * n;
            read_px(src, column(order[place]), y, &mut res[at..at + n]);
        }
    }
    res
}
