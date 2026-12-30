//! Smart Sharpen's Reduce Noise (#32021): it holds back the sharpening of weak edges and leaves the halo of a strong edge
//! whole. Whether an edge is strong is judged from its two sides, for every pixel the edge reaches.

use photocraft_geom::Rect;

use crate::Ctx;
use crate::image::Image;
use crate::matting::max_square;

/// Up to this value the slider changes nothing (measured at 10).
const IDLE: f32 = 10.0;

/// The difference of the two sides up to which an edge is weak, and from which on it is strong. Measured are 40 levels of 255,
/// a weak edge, and 128, a strong one.
const STRONG: (f32, f32) = (56.0 / 255.0, 100.0 / 255.0);

/// Each side of an edge is averaged over this many pixels across and `2 * SIDE + 1` along it, so that a single pixel, which is
/// noise, is no strong edge.
const SIDE: i32 = 2;

/// The planes of one value per pixel that [`hold_back`] holds at once: in [`strength`] the result, the colours, the coverage and
/// two sums of each.
pub(crate) const PLANES: u64 = 7;

/// Whether Reduce Noise at `noise` changes anything.
pub(crate) fn acts(noise: f32) -> bool {
    noise > IDLE
}

/// How far the kernel of `radius` carries an edge.
fn carry(radius: f32) -> i32 {
    (radius.max(0.0) * 3.0).ceil() as i32
}

/// Pixels read around an output pixel.
pub(crate) fn reach(radius: f32) -> i32 {
    carry(radius).saturating_add(SIDE)
}

/// Takes back a part of the sharpening in `sharp`, the result for `out`, at weak edges of `src`, which has to reach [`reach`]
/// pixels farther than `out`; beyond it, its nearest pixel counts.
pub(crate) fn hold_back(sharp: &mut [f32], src: &Image, out: Rect, ctx: &Ctx, amount: f32, radius: f32, noise: f32) {
    // Without a result there is nothing to take back: a radius that is too large to run gives none.
    if !acts(noise) || amount == 0.0 || sharp.is_empty() || out.is_empty() || src.rect.is_empty() {
        return;
    }
    let most = ((noise - IDLE) / (100.0 - IDLE)).min(1.0);
    let carry = carry(radius);
    let area = out.inflate(carry);
    let strongest = max_square(&strength(src, area, ctx.alpha), area.width() as usize, area.height() as usize, carry as usize, true);
    let (n, k) = (src.ch, amount / 100.0);
    let colour = n - usize::from(ctx.alpha);
    for (i, px) in sharp.chunks_exact_mut(n).enumerate() {
        let (x, y) = (i % out.width() as usize, i / out.width() as usize);
        let strong = strongest[(y + carry as usize) * area.width() as usize + x + carry as usize];
        let weak = 1.0 - ((strong - STRONG.0) / (STRONG.1 - STRONG.0)).clamp(0.0, 1.0);
        if weak <= 0.0 {
            continue;
        }
        let original = nearest(src, out.x0 + x as i32, out.y0 + y as i32);
        // A transparent pixel was not sharpened, and its colour can be anything.
        if ctx.alpha && original[colour] <= 0.0 {
            continue;
        }
        for (v, o) in px.iter_mut().zip(original).take(colour) {
            let added = *v - o;
            // The smaller the difference to the blur, the more of it counts as noise.
            *v = o + added * (1.0 - most * weak * (-(added / k).abs() * 40.0).exp());
        }
    }
}

fn nearest(src: &Image, x: i32, y: i32) -> &[f32] {
    src.px(x.clamp(src.rect.x0, src.rect.x1 - 1), y.clamp(src.rect.y0, src.rect.y1 - 1))
}

/// How much the two sides of the steepest edge through each pixel of `area` differ, in the channel where they differ most.
/// Transparent pixels have no colour and count for neither side.
fn strength(src: &Image, area: Rect, alpha: bool) -> Vec<f32> {
    let (w, h, side) = (area.width() as usize, area.height() as usize, SIDE as usize);
    let along = 2 * side + 1;
    let wide = area.inflate(SIDE);
    let (ww, wh) = (w + 2 * side, h + 2 * side);
    let colour = src.ch - usize::from(alpha);
    let mut strongest = vec![0.0f32; w * h];
    // Colours times coverage and the coverage, of the pixels and of the stretches along an edge that stands or lies.
    let (mut value, mut cover) = (vec![0.0f32; ww * wh], vec![1.0f32; ww * wh]);
    let across = |v: &[f32]| -> [Vec<f32>; 2] {
        let sum = |step: usize| (0..ww * wh).map(|i| (0..along).map(|j| v.get(i + j * step).copied().unwrap_or(0.0)).sum()).collect();
        [sum(ww), sum(1)]
    };
    if alpha {
        for (i, c) in cover.iter_mut().enumerate() {
            *c = nearest(src, wide.x0 + (i % ww) as i32, wide.y0 + (i / ww) as i32)[colour];
        }
    }
    let covers = across(&cover);
    for channel in 0..colour {
        for (i, v) in value.iter_mut().enumerate() {
            // The colour of a transparent pixel can be anything, also infinite.
            *v = if cover[i] > 0.0 { nearest(src, wide.x0 + (i % ww) as i32, wide.y0 + (i / ww) as i32)[channel] * cover[i] } else { 0.0 };
        }
        let sums = across(&value);
        for (i, strongest) in strongest.iter_mut().enumerate() {
            let at = (i / w) * ww + i % w;
            // The first pixel of each stretch, from the farthest on one side to the farthest on the other.
            let differ = |[sums, covers]: [&[f32]; 2], step: usize| {
                let mean = |from: usize| {
                    let add = |v: &[f32]| (from..from + side).map(|j| v[at + j * step]).sum::<f32>();
                    let covered = add(covers);
                    (covered > 0.0).then(|| add(sums) / covered)
                };
                mean(0).zip(mean(side + 1)).map_or(0.0, |(a, b)| (a - b).abs())
            };
            *strongest = strongest.max(differ([&sums[0], &covers[0]], 1).hypot(differ([&sums[1], &covers[1]], ww)));
        }
    }
    strongest
}
