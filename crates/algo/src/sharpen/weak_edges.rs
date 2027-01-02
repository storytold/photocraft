//! Smart Sharpen's Reduce Noise (#32021): it holds back the sharpening of weak edges and leaves the halo of a strong edge
//! whole. Whether an edge is strong is judged from its two sides, for every pixel the edge reaches.

use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface, scratch};

use crate::Ctx;
use crate::image::Image;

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

/// The pixels of a strip read are held twice at most: as read, and as put together from a window and the bands around it.
const READS: u64 = 2;

/// The scratch of [`running_max`] for a line of `n` values: two buffers of at most `5 * n` values each.
const SCRATCH: u64 = 10;

/// The samples [`hold_back`] holds at most for an output of `w` x `h` pixels with `channels` and a `carry`: the pixels of the
/// output as read, the pixels and planes of the lines looked at together, one value for each output column in every line around
/// the output, and the scratch of the running maxima. Saturates.
fn samples(w: u64, h: u64, carry: u64, channels: u64) -> u64 {
    let (around_w, around_h) = (w.saturating_add(carry.saturating_mul(2)), h.saturating_add(carry.saturating_mul(2)));
    let strip = around_w.saturating_add(2 * SIDE as u64).saturating_mul(u64::from(LINES) + 2 * SIDE as u64);
    let planes = strip.saturating_mul(channels.saturating_mul(READS).saturating_add(PLANES));
    let scratch = around_w.max(around_h).saturating_mul(SCRATCH);
    let lines = w.saturating_mul(around_h).saturating_add(around_h.saturating_mul(2)).saturating_add(scratch);
    planes.saturating_add(lines).saturating_add(w.saturating_mul(h).saturating_mul(channels.saturating_add(1)))
}

/// The bytes [`hold_back`] holds at most for an output of `side` x `side` pixels with `channels`.
pub(crate) fn bytes(side: u64, channels: u64, radius: f32) -> u64 {
    samples(side, side, u64::from(carry(radius).unsigned_abs()), channels).saturating_mul(4)
}

/// The most samples [`hold_back`] holds at once, as many as the sharpening itself may ([`super::exact`]).
const MAX_SAMPLES: u64 = super::exact::MAX_SAMPLES as u64;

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
    /// A layer, whose pixels end at the extent, if there is one. If a window of it is read already, what the window has is not
    /// read again; the window may repeat the pixels at the extent past it, which are no pixels.
    Layer(&'a Surface, Option<Rect>, Option<&'a Image>),
    /// A window already read.
    Window(&'a Image),
}

/// Copies the pixels of `area` from `from` to `to`, which both have.
fn blit(to: &mut Image, from: &Image, area: Rect) {
    let line = area.width() as usize * to.ch;
    if line == 0 {
        return;
    }
    let at = |image: &Image, y: i32| ((y - image.rect.y0) as usize * image.rect.width() as usize + (area.x0 - image.rect.x0) as usize) * image.ch;
    for y in area.y0..area.y1 {
        let (source, target) = (at(from, y), at(to, y));
        to.data[target..target + line].copy_from_slice(&from.data[source..source + line]);
    }
}

/// [`Image::new`], or [`Stop::Memory`].
fn blank(rect: Rect, ch: usize) -> Result<Image, Stop> {
    let len = (rect.width() as usize).checked_mul(rect.height() as usize).and_then(|pixels| pixels.checked_mul(ch)).ok_or(Stop::Memory)?;
    let data = scratch::try_take(len, 0.0).ok_or(Stop::Memory)?;
    Ok(Image { rect, ch, data })
}

/// [`Image::read`], or [`Stop::Memory`].
fn read_surface(surface: &Surface, rect: Rect) -> Result<Image, Stop> {
    let mut image = blank(rect, surface.channels())?;
    surface.read_samples_into(rect, &mut image.data);
    Ok(image)
}

impl Pixels<'_> {
    /// The channels of a pixel.
    fn channels(&self) -> usize {
        match self {
            Self::Layer(surface, ..) => surface.channels(),
            Self::Window(window) => window.ch,
        }
    }

    /// The width and height of the picture, when it is known: the pixels past it are none.
    fn size(&self) -> Option<(i32, i32)> {
        let rect = match self {
            Self::Layer(_, extent, _) => (*extent)?,
            Self::Window(window) => window.rect,
        };
        Some((rect.width() as i32, rect.height() as i32))
    }

    /// The pixels there are in `rect`, or [`Stop::Memory`].
    fn read(&self, rect: Rect) -> Result<Image, Stop> {
        Ok(match self {
            Self::Layer(surface, extent, window) => {
                let rect = extent.map_or(rect, |extent| rect.intersect(&extent));
                let Some(window) = window.filter(|window| window.ch == surface.channels() && !rect.intersect(&window.rect).is_empty()) else {
                    return read_surface(surface, rect);
                };
                let have = rect.intersect(&window.rect);
                let mut part = blank(rect, window.ch)?;
                blit(&mut part, window, have);
                // The bands of `rect` around what the window had.
                let bands = [
                    Rect::new(rect.x0, rect.y0, rect.x1, have.y0),
                    Rect::new(rect.x0, have.y1, rect.x1, rect.y1),
                    Rect::new(rect.x0, have.y0, have.x0, have.y1),
                    Rect::new(have.x1, have.y0, rect.x1, have.y1),
                ];
                for band in bands.into_iter().filter(|band| !band.is_empty()) {
                    blit(&mut part, &read_surface(surface, band)?, band);
                }
                part
            }
            Self::Window(window) => {
                let mut part = blank(rect.intersect(&window.rect), window.ch)?;
                let area = part.rect;
                blit(&mut part, window, area);
                part
            }
        })
    }
}

/// Why [`hold_back`] stopped.
enum Stop {
    Cancelled,
    /// What it needs is more than it may hold, or cannot be had.
    Memory,
}

/// Takes back a part of the sharpening in `sharp`, the result for `out`, at weak edges of `pixels`, which should reach
/// [`reach`] pixels farther than `out`. What a picture has no pixels for makes no edge. A cancel leaves `sharp` half done.
/// `false` if it would hold more than [`MAX_SAMPLES`] or could not get the memory: `sharp` is then as it was.
pub(crate) fn hold_back(sharp: &mut [f32], pixels: &Pixels, out: Rect, ctx: &Ctx, settings: Settings, ctl: &Interrupt) -> bool {
    let Settings { amount, radius, noise } = settings;
    let k = amount / 100.0;
    // Without a result there is nothing to take back: a radius that is too large to run gives none. An amount too small to
    // sharpen gives none either, and could not be divided by.
    if !acts(noise) || k == 0.0 || sharp.is_empty() || out.is_empty() {
        return true;
    }
    let carry = carry(radius);
    let held = samples(u64::from(out.width()), u64::from(out.height()), u64::from(carry.unsigned_abs()), pixels.channels() as u64);
    if held > MAX_SAMPLES {
        return false;
    }
    let Ok(src) = pixels.read(out) else {
        return false;
    };
    // A layer has no pixels past its extent, and the sharpening repeated its last ones. A window read for the sharpening has
    // none past itself, and the sharpening took them as zeros.
    let zeros = matches!(pixels, Pixels::Window(_));
    if src.rect.is_empty() && !zeros {
        return true;
    }
    let most = ((noise - IDLE) / (100.0 - IDLE)).min(1.0);
    let strongest = match strongest_near(pixels, out, carry, ctx.alpha, ctl) {
        Ok(strongest) => strongest,
        Err(Stop::Cancelled) => return true,
        Err(Stop::Memory) => return false,
    };
    let n = src.ch;
    let colour = n - usize::from(ctx.alpha);
    let nothing = vec![0.0; n];
    for ((i, px), strong) in sharp.chunks_exact_mut(n).enumerate().zip(strongest) {
        let weak = 1.0 - ((strong - STRONG.0) / (STRONG.1 - STRONG.0)).clamp(0.0, 1.0);
        if weak <= 0.0 {
            continue;
        }
        let (x, y) = (i % out.width() as usize, i / out.width() as usize);
        let (x, y) = (out.x0 + x as i32, out.y0 + y as i32);
        let original = if zeros && !src.rect.contains(x, y) { &nothing[..] } else { nearest(&src, x, y) };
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
    true
}

fn nearest(src: &Image, x: i32, y: i32) -> &[f32] {
    src.px(x.clamp(src.rect.x0, src.rect.x1 - 1), y.clamp(src.rect.y0, src.rect.y1 - 1))
}

/// `len` zeros, or [`Stop::Memory`].
fn zeros(len: usize) -> Result<Vec<f32>, Stop> {
    super::exact::zeros(len).ok_or(Stop::Memory)
}

/// The largest value within `r` of each value of `src` (clipped at its ends), in `out`: van Herk and Gil-Werman, three
/// comparisons per value whatever `r`. `g` and `hb` are scratch.
fn running_max(src: &[f32], out: &mut [f32], r: usize, g: &mut Vec<f32>, hb: &mut Vec<f32>) -> Result<(), Stop> {
    let (n, k) = (src.len(), 2 * r + 1);
    let m = (n + 2 * r).div_ceil(k) * k;
    for scratch in [&mut *g, &mut *hb] {
        scratch.clear();
        scratch.try_reserve_exact(m).map_err(|_| Stop::Memory)?;
        scratch.resize(m, f32::NEG_INFINITY);
    }
    let p = |j: usize| if j >= r && j < r + n { src[j - r] } else { f32::NEG_INFINITY };
    for j in 0..m {
        g[j] = if j % k == 0 { p(j) } else { g[j - 1].max(p(j)) };
    }
    for j in (0..m).rev() {
        hb[j] = if j % k == k - 1 || j == m - 1 { p(j) } else { hb[j + 1].max(p(j)) };
    }
    for (i, o) in out.iter_mut().enumerate() {
        *o = hb[i].max(g[i + 2 * r]);
    }
    Ok(())
}

/// The strongest edge within `carry` pixels of each pixel of `out`, across and along. Of the lines around `out` only [`LINES`]
/// are looked at together, so a large `carry` takes time but little memory.
fn strongest_near(pixels: &Pixels, out: Rect, carry: i32, alpha: bool, ctl: &Interrupt) -> Result<Vec<f32>, Stop> {
    let area = out.inflate(carry);
    let (w, h, around_w, around_h) = (out.width() as usize, out.height() as usize, area.width() as usize, area.height() as usize);
    let (mut g, mut hb) = (Vec::new(), Vec::new());
    let first = carry as usize;
    // The strongest edge of each line around `out`, for each column of `out`.
    let mut lines = Vec::new();
    lines.try_reserve_exact(w.checked_mul(around_h).ok_or(Stop::Memory)?).map_err(|_| Stop::Memory)?;
    let mut near = zeros(around_w)?;
    for y in (area.y0..area.y1).step_by(LINES as usize) {
        if ctl.cancelled() {
            return Err(Stop::Cancelled);
        }
        let strip = Rect::new(area.x0, y, area.x1, y.saturating_add(LINES as i32).min(area.y1));
        for line in strength(pixels, strip, alpha)?.chunks_exact(around_w) {
            running_max(line, &mut near, first.min(around_w - 1), &mut g, &mut hb)?;
            lines.extend_from_slice(&near[first..first + w]);
        }
    }
    let mut strongest = zeros(w.checked_mul(h).ok_or(Stop::Memory)?)?;
    let (mut column, mut near) = (zeros(around_h)?, zeros(around_h)?);
    for x in 0..w {
        for (value, line) in column.iter_mut().zip(lines.chunks_exact(w)) {
            *value = line[x];
        }
        running_max(&column, &mut near, first.min(around_h - 1), &mut g, &mut hb)?;
        for (line, value) in strongest.chunks_exact_mut(w).zip(&near[first..]) {
            line[x] = *value;
        }
    }
    Ok(strongest)
}

/// How much the two sides of the steepest edge through each pixel of `area` differ, in the channel where they differ most.
/// Transparent pixels have no colour and count for neither side. Where the stretch along an edge lies partly past the last
/// pixels, the difference counts less, and less again if a side does across it, so that a single pixel in a corner stays a
/// weak edge. Where the stretch is whole, a side counts fully with the pixels it has.
fn strength(pixels: &Pixels, area: Rect, alpha: bool) -> Result<Vec<f32>, Stop> {
    let (w, h, side) = (area.width() as usize, area.height() as usize, SIDE as usize);
    let mut strongest = zeros(w.checked_mul(h).ok_or(Stop::Memory)?)?;
    let wide = area.inflate(SIDE);
    let src = pixels.read(wide)?;
    if src.rect.is_empty() {
        return Ok(strongest);
    }
    let along = 2 * side + 1;
    let (ww, wh) = (w + 2 * side, h + 2 * side);
    let colour = src.ch - usize::from(alpha);
    let there = |i: usize| {
        let (x, y) = (wide.x0 + (i % ww) as i32, wide.y0 + (i / ww) as i32);
        src.rect.contains(x, y).then(|| src.px(x, y))
    };
    // How much of the smaller side has pixels, for an edge through the pixel at `at` of `from..to`, counted across it and along.
    // A picture narrower than `along` pixels can have no more of them: its full support counts fully, so that a strong edge in
    // a picture of one, two or three lines is no weaker than in a larger one.
    let (wide_size, high_size) = pixels.size().unwrap_or((along as i32, along as i32));
    let had = |at: i32, (from, to): (i32, i32), whole: i32| {
        let within = |a: i32, b: i32| (b.min(to) - a.max(from)).max(0) as f32;
        let possible = whole.clamp(1, along as i32) as f32;
        (within(at - SIDE, at).min(within(at + 1, at + 1 + SIDE)) / side as f32, within(at - SIDE, at + 1 + SIDE) / possible)
    };
    // Colours times coverage and the coverage, of the pixels and of the stretches along an edge that stands or lies.
    let (mut value, mut cover) = (zeros(ww * wh)?, zeros(ww * wh)?);
    let across = |v: &[f32]| -> Result<[Vec<f32>; 2], Stop> {
        let sum = |step: usize| -> Result<Vec<f32>, Stop> {
            let mut sums = zeros(ww * wh)?;
            for (i, sum) in sums.iter_mut().enumerate() {
                *sum = (0..along).map(|j| v.get(i + j * step).copied().unwrap_or(0.0)).sum();
            }
            Ok(sums)
        };
        Ok([sum(ww)?, sum(1)?])
    };
    for (i, c) in cover.iter_mut().enumerate() {
        *c = there(i).map_or(0.0, |px| if alpha { px[colour] } else { 1.0 });
    }
    let covers = across(&cover)?;
    for channel in 0..colour {
        for (i, v) in value.iter_mut().enumerate() {
            // The colour of a transparent pixel can be anything, also infinite.
            *v = there(i).filter(|_| cover[i] > 0.0).map_or(0.0, |px| px[channel] * cover[i]);
        }
        let sums = across(&value)?;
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
            let ((across_x, along_x), (across_y, along_y)) = (had(x, (src.rect.x0, src.rect.x1), wide_size), had(y, (src.rect.y0, src.rect.y1), high_size));
            // A strong edge one pixel from the border has only that pixel on one side. A single pixel is still averaged with
            // the others of a whole stretch.
            let counts = |across: f32, along: f32| if along < 1.0 { across * along } else { 1.0 };
            *strongest = strongest.max((stands * counts(across_x, along_y)).hypot(lies * counts(across_y, along_x)));
        }
    }
    Ok(strongest)
}
