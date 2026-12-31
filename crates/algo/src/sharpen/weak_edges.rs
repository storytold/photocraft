//! Smart Sharpen's Reduce Noise (#32021): it holds back the sharpening of weak edges and leaves the halo of a strong edge
//! whole. Whether an edge is strong is judged from its two sides, for every pixel the edge reaches.

use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};

use crate::Ctx;
use crate::image::Image;
use crate::matting::running_extreme;

/// Up to this value the slider changes nothing (measured at 10).
const IDLE: f32 = 10.0;

/// The difference of the two sides up to which an edge is weak, and from which on it is strong. Measured are 40 levels of 255,
/// a weak edge, and 128, a strong one.
const STRONG: (f32, f32) = (56.0 / 255.0, 100.0 / 255.0);

/// Each side of an edge is averaged over this many pixels across and `2 * SIDE + 1` along it, so that a single pixel, which is
/// noise, is no strong edge.
const SIDE: i32 = 2;

/// The lines around the output that [`hold_back`] looks at together. With a large radius these are thousands of lines, and
/// as wide.
const LINES: u32 = 64;

/// The planes of one value per pixel that [`strength`] holds: the result, the colours, the coverage and two sums of each.
const PLANES: u64 = 7;

/// The bytes [`hold_back`] holds at most for an output of `side` x `side` pixels with `channels`: the pixels and planes of the
/// lines looked at together, and one value for each output column in every line around the output.
pub(crate) fn bytes(side: u64, channels: u64, radius: f32) -> u64 {
    let around = side.saturating_add(u64::from(reach(radius).unsigned_abs()).saturating_mul(2));
    let lines = around.saturating_mul(u64::from(LINES) + 2 * SIDE as u64).saturating_mul(channels.saturating_add(PLANES));
    lines.saturating_add(around.saturating_mul(side)).saturating_mul(4)
}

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

/// Smart Sharpen's Amount, Radius and Reduce Noise.
#[derive(Clone, Copy)]
pub(crate) struct Settings {
    pub amount: f32,
    pub radius: f32,
    pub noise: f32,
}

/// Where [`hold_back`] reads the picture before the sharpening.
pub(crate) enum Pixels<'a> {
    /// A layer, whose pixels end at the extent, if there is one.
    Layer(&'a Surface, Option<Rect>),
    /// A window already read.
    Window(&'a Image),
}

impl Pixels<'_> {
    /// The pixels there are in `rect`.
    fn read(&self, rect: Rect) -> Image {
        match self {
            Self::Layer(surface, extent) => Image::read(surface, extent.map_or(rect, |extent| rect.intersect(&extent))),
            Self::Window(window) => {
                let mut part = Image::new(rect.intersect(&window.rect), window.ch);
                let (rect, line) = (part.rect, part.rect.width() as usize * window.ch);
                if line > 0 {
                    for (y, out) in (rect.y0..rect.y1).zip(part.data.chunks_exact_mut(line)) {
                        let from = (y - window.rect.y0) as usize * window.rect.width() as usize + (rect.x0 - window.rect.x0) as usize;
                        out.copy_from_slice(&window.data[from * window.ch..from * window.ch + line]);
                    }
                }
                part
            }
        }
    }
}

/// Takes back a part of the sharpening in `sharp`, the result for `out`, at weak edges of `pixels`, which should reach
/// [`reach`] pixels farther than `out`. What a picture has no pixels for makes no edge. A cancel leaves `sharp` half done.
pub(crate) fn hold_back(sharp: &mut [f32], pixels: &Pixels, out: Rect, ctx: &Ctx, settings: Settings, ctl: &Interrupt) {
    let Settings { amount, radius, noise } = settings;
    let k = amount / 100.0;
    // Without a result there is nothing to take back: a radius that is too large to run gives none. An amount too small to
    // sharpen gives none either, and could not be divided by.
    if !acts(noise) || k == 0.0 || sharp.is_empty() || out.is_empty() {
        return;
    }
    let src = pixels.read(out);
    if src.rect.is_empty() {
        return;
    }
    let most = ((noise - IDLE) / (100.0 - IDLE)).min(1.0);
    let Some(strongest) = strongest_near(pixels, out, carry(radius), ctx.alpha, ctl) else { return };
    let n = src.ch;
    let colour = n - usize::from(ctx.alpha);
    for ((i, px), strong) in sharp.chunks_exact_mut(n).enumerate().zip(strongest) {
        let weak = 1.0 - ((strong - STRONG.0) / (STRONG.1 - STRONG.0)).clamp(0.0, 1.0);
        if weak <= 0.0 {
            continue;
        }
        let (x, y) = (i % out.width() as usize, i / out.width() as usize);
        let original = nearest(&src, out.x0 + x as i32, out.y0 + y as i32);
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

/// The strongest edge within `carry` pixels of each pixel of `out`, across and along; `None` once cancelled. Of the lines
/// around `out` only [`LINES`] are looked at together, so a large `carry` takes time but little memory.
fn strongest_near(pixels: &Pixels, out: Rect, carry: i32, alpha: bool, ctl: &Interrupt) -> Option<Vec<f32>> {
    let area = out.inflate(carry);
    let (w, h, around_w, around_h) = (out.width() as usize, out.height() as usize, area.width() as usize, area.height() as usize);
    let (mut g, mut hb) = (Vec::new(), Vec::new());
    let first = carry as usize;
    // The strongest edge of each line around `out`, for each column of `out`.
    let mut lines = Vec::with_capacity(w * around_h);
    let mut near = vec![0.0f32; around_w];
    for y in (area.y0..area.y1).step_by(LINES as usize) {
        if ctl.cancelled() {
            return None;
        }
        let strip = Rect::new(area.x0, y, area.x1, y.saturating_add(LINES as i32).min(area.y1));
        for line in strength(pixels, strip, alpha).chunks_exact(around_w) {
            running_extreme(line, &mut near, first.min(around_w - 1), true, &mut g, &mut hb);
            lines.extend_from_slice(&near[first..first + w]);
        }
    }
    let mut strongest = vec![0.0f32; w * h];
    let (mut column, mut near) = (vec![0.0f32; around_h], vec![0.0f32; around_h]);
    for x in 0..w {
        for (value, line) in column.iter_mut().zip(lines.chunks_exact(w)) {
            *value = line[x];
        }
        running_extreme(&column, &mut near, first.min(around_h - 1), true, &mut g, &mut hb);
        for (line, value) in strongest.chunks_exact_mut(w).zip(&near[first..]) {
            line[x] = *value;
        }
    }
    Some(strongest)
}

/// How much the two sides of the steepest edge through each pixel of `area` differ, in the channel where they differ most.
/// Transparent pixels have no colour and count for neither side. Where a part of a side lies past the last pixels, the
/// difference counts less, so that a single pixel in a corner is no more of an edge than elsewhere.
fn strength(pixels: &Pixels, area: Rect, alpha: bool) -> Vec<f32> {
    let (w, h, side) = (area.width() as usize, area.height() as usize, SIDE as usize);
    let mut strongest = vec![0.0f32; w * h];
    let wide = area.inflate(SIDE);
    let src = pixels.read(wide);
    if src.rect.is_empty() {
        return strongest;
    }
    let along = 2 * side + 1;
    let (ww, wh) = (w + 2 * side, h + 2 * side);
    let colour = src.ch - usize::from(alpha);
    let there = |i: usize| {
        let (x, y) = (wide.x0 + (i % ww) as i32, wide.y0 + (i / ww) as i32);
        src.rect.contains(x, y).then(|| src.px(x, y))
    };
    // How much of the smaller side has pixels, for an edge through the pixel at `at` of `from..to`, counted across it and along.
    let had = |at: i32, (from, to): (i32, i32)| {
        let within = |a: i32, b: i32| (b.min(to) - a.max(from)).max(0) as f32;
        (within(at - SIDE, at).min(within(at + 1, at + 1 + SIDE)) / side as f32, within(at - SIDE, at + 1 + SIDE) / along as f32)
    };
    // Colours times coverage and the coverage, of the pixels and of the stretches along an edge that stands or lies.
    let (mut value, mut cover) = (vec![0.0f32; ww * wh], vec![0.0f32; ww * wh]);
    let across = |v: &[f32]| -> [Vec<f32>; 2] {
        let sum = |step: usize| (0..ww * wh).map(|i| (0..along).map(|j| v.get(i + j * step).copied().unwrap_or(0.0)).sum()).collect();
        [sum(ww), sum(1)]
    };
    for (i, c) in cover.iter_mut().enumerate() {
        *c = there(i).map_or(0.0, |px| if alpha { px[colour] } else { 1.0 });
    }
    let covers = across(&cover);
    for channel in 0..colour {
        for (i, v) in value.iter_mut().enumerate() {
            // The colour of a transparent pixel can be anything, also infinite.
            *v = there(i).filter(|_| cover[i] > 0.0).map_or(0.0, |px| px[channel] * cover[i]);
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
            let (stands, lies) = (differ([&sums[0], &covers[0]], 1), differ([&sums[1], &covers[1]], ww));
            let (x, y) = (area.x0 + (i % w) as i32, area.y0 + (i / w) as i32);
            let ((across_x, along_x), (across_y, along_y)) = (had(x, (src.rect.x0, src.rect.x1)), had(y, (src.rect.y0, src.rect.y1)));
            *strongest = strongest.max((stands * across_x * along_y).hypot(lies * across_y * along_x));
        }
    }
    strongest
}
