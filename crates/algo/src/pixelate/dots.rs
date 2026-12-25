//! Pointillize: round dots of one size over the background colour, each in one tinted colour of the image (#31649, #31650,
//! #31651, #31652).
//!
//! Every square of a grid holds one dot, anywhere in it. A pixel belongs to the dot with the nearest centre, so two dots
//! that meet share a straight border. Only document coordinates decide, so tiles do not show.

use std::collections::HashMap;

use photocraft_raster::Surface;

use super::{Ctx, Image, MAXC, Rect, hash01, native, ncol};

/// The side of a grid square in cell sizes. It gives the measured number of dots and share of background at 5, 10, 20
/// and 50 px.
const SPACING: f64 = 0.73;

/// How far a channel can move away from the image, as a share of its range. The sum of two random numbers decides how
/// far it does, which gives the measured deviation of 26 levels.
const TINT: f32 = 64.0 / 255.0;

/// From this cell size on a dot keeps the exact colour of the image.
pub const PLAIN_CELL_SIZE: f32 = 120.0;

/// Rows painted at a time, so the distances of a wide area stay a small buffer.
const BAND: i32 = 64;

/// The dots of one run.
pub(super) struct Dots {
    origin: (f64, f64),
    spacing: f64,
    /// Where the soft edge of a dot ends. The flat inside ends one pixel before, so it is narrower than the cell size.
    reach: f32,
    seed: u32,
    tinted: bool,
}

/// The dot of the grid square `square`, with the pixel in its middle.
#[derive(Clone, Copy)]
pub(super) struct Dot {
    pub(super) square: (i32, i32),
    pub(super) x: i32,
    pub(super) y: i32,
}

/// A dot over a pixel, with the squared distance between the pixel and the middle of the dot before it.
pub(super) type Over = (i32, Dot);

impl Dots {
    pub(super) fn new(ctx: &Ctx, cell_size: f32, seed: u32) -> Self {
        let cell = cell_size.max(3.0);
        Self {
            origin: (f64::from(ctx.bounds.x0), f64::from(ctx.bounds.y0)),
            spacing: f64::from(cell) * SPACING,
            reach: cell / 2.0,
            seed,
            tinted: cell < PLAIN_CELL_SIZE,
        }
    }

    /// The grid square that holds the middle of the pixel `(x, y)`.
    pub(super) fn square(&self, x: i32, y: i32) -> (i32, i32) {
        let of = |at: i32, origin: f64| ((f64::from(at) + 0.5 - origin) / self.spacing).floor() as i32;
        (of(x, self.origin.0), of(y, self.origin.1))
    }

    pub(super) fn dot(&self, square: (i32, i32)) -> Dot {
        let at = |origin: f64, g: i32, channel: u32| {
            let place = f64::from(hash01(square.0, square.1, channel, self.seed));
            (origin + (f64::from(g) + place) * self.spacing).floor() as i32
        };
        Dot { square, x: at(self.origin.0, square.0, 11), y: at(self.origin.1, square.1, 12) }
    }

    /// Half the width of a dot `dy` rows from its middle, in whole pixels without the middle one: -1 where it has ended.
    pub(super) fn half_width(&self, dy: i32) -> i32 {
        let rest = f64::from(self.reach).powi(2) - f64::from(dy).powi(2);
        let half = rest.max(0.0).sqrt() as i32;
        // The edge itself has no coverage left.
        if f64::from(half).powi(2) < rest { half } else { half - 1 }
    }

    fn coverage(&self, distance2: i32) -> f32 {
        (self.reach - (distance2 as f32).sqrt()).clamp(0.0, 1.0)
    }

    /// What the second nearest dot takes of a pixel from the nearest one: half on the line halfway between them, and
    /// nothing from half a pixel away.
    fn share(&self, (near, first): Over, (far, second): Over) -> f32 {
        let apart = ((first.x - second.x).pow(2) + (first.y - second.y).pow(2)) as f32;
        let part = 0.5 - (far - near) as f32 / (2.0 * apart.sqrt());
        // Two dots on one pixel show as the first.
        if apart <= 0.0 || part <= 0.0 {
            return 0.0;
        }
        let (first, second) = (self.coverage(near) * (1.0 - part), self.coverage(far) * part);
        second / (first + second)
    }

    /// The one colour of a dot, from the pixel in its middle. `sample` reads a pixel of the image.
    pub(super) fn color(&self, dot: Dot, n: usize, ctx: &Ctx, sample: &impl Fn(i32, i32, &mut [f32])) -> [f32; MAXC] {
        let cc = ncol(ctx, n);
        let mut color = [0.0f32; MAXC];
        sample(dot.x, dot.y, &mut color[..n]);
        // A transparent pixel has no colour to show, so the dot takes the average of what it covers.
        if ctx.alpha && color[cc] <= 0.0 {
            let mut sum = [0.0f32; MAXC];
            let mut pixel = [0.0f32; MAXC];
            let reach = self.reach.ceil() as i32;
            for dy in -reach..=reach {
                let half = self.half_width(dy);
                for dx in -half..=half {
                    sample(dot.x.saturating_add(dx), dot.y.saturating_add(dy), &mut pixel[..n]);
                    if pixel[cc] > 0.0 {
                        for (sum, value) in sum.iter_mut().zip(&pixel[..cc]) {
                            *sum += value * pixel[cc];
                        }
                        sum[cc] += pixel[cc];
                    }
                }
            }
            if sum[cc] > 0.0 {
                for (value, sum_of) in color.iter_mut().zip(&sum[..cc]) {
                    *value = sum_of / sum[cc];
                }
            }
        }
        if self.tinted {
            for (channel, value) in color[..cc].iter_mut().enumerate() {
                let random = |k: u32| hash01(dot.square.0, dot.square.1, 20 + 2 * channel as u32 + k, self.seed);
                *value = (*value + (random(0) + random(1) - 1.0) * TINT).clamp(0.0, 1.0);
            }
        }
        color
    }

    /// Paints one pixel's colour channels: the nearest dot over the background, mixed with the second nearest at their
    /// border. `color` gives the colour of the first (0) and the second (1).
    pub(super) fn paint(&self, pixel: &mut [f32], bg: &[f32; MAXC], over: [Option<Over>; 2], mut color: impl FnMut(usize) -> [f32; MAXC]) {
        let [Some(first), second] = over else {
            pixel.copy_from_slice(&bg[..pixel.len()]);
            return;
        };
        let mut dots = color(0);
        if let Some(second) = second {
            let share = self.share(first, second);
            if share > 0.0 {
                for (value, other) in dots.iter_mut().zip(color(1)) {
                    *value += (other - *value) * share;
                }
            }
        }
        let coverage = self.coverage(first.0);
        for ((value, dot), bg) in pixel.iter_mut().zip(dots).zip(bg) {
            *value = if coverage >= 1.0 { dot } else { bg + (dot - bg) * coverage };
        }
    }
}

/// Pointillize over `out` of `result`, which holds the image there. Its alpha stays as it is.
fn run(result: &mut [f32], n: usize, out: Rect, ctx: &Ctx, dots: &Dots, background: [f32; 4], sample: &impl Fn(i32, i32, &mut [f32])) {
    let width = out.width() as usize;
    if width == 0 || n == 0 {
        return;
    }
    let cc = ncol(ctx, n);
    let bg = native(ctx, background);
    let reach = dots.reach.ceil() as i32;
    let half_widths: Vec<i32> = (0..=reach).map(|dy| dots.half_width(dy)).collect();
    // The two nearest dots over each pixel, by their place in `list`.
    let mut nearest: Vec<[(i32, u32); 2]> = Vec::new();
    let mut list: Vec<Dot> = Vec::new();
    let mut colors: Vec<Option<[f32; MAXC]>> = Vec::new();
    // Dots reach into several bands. On a layer with transparency a colour can be the average of a whole dot, so it is kept.
    let mut averages: HashMap<(i32, i32), [f32; MAXC]> = HashMap::new();
    for (band, pixels) in result.chunks_mut(width * n * BAND as usize).enumerate() {
        if ctx.alpha && pixels.iter().skip(cc).step_by(n).all(|alpha| *alpha <= 0.0) {
            continue;
        }
        let y0 = out.y0 + band as i32 * BAND;
        let rows = Rect::new(out.x0, y0, out.x1, (y0.saturating_add(BAND)).min(out.y1));
        let near_by = rows.inflate(reach);
        let (from, to) = (dots.square(near_by.x0, near_by.y0), dots.square(near_by.x1, near_by.y1));
        list.clear();
        list.extend((from.1 - 1..=to.1 + 1).flat_map(|gy| (from.0 - 1..=to.0 + 1).map(move |gx| (gx, gy))).map(|square| dots.dot(square)));
        nearest.clear();
        nearest.resize(pixels.len() / n, [(i32::MAX, 0); 2]);
        for (index, dot) in list.iter().enumerate() {
            for y in dot.y.saturating_sub(reach).max(rows.y0)..dot.y.saturating_add(reach + 1).min(rows.y1) {
                let half = half_widths[dot.y.abs_diff(y) as usize];
                let (x0, x1) = (dot.x.saturating_sub(half).max(rows.x0), dot.x.saturating_add(half + 1).min(rows.x1));
                if x0 >= x1 {
                    continue;
                }
                let start = (y - rows.y0) as usize * width + (x0 - rows.x0) as usize;
                for (slot, x) in nearest[start..][..(x1 - x0) as usize].iter_mut().zip(x0..x1) {
                    let distance = (x - dot.x).pow(2) + (y - dot.y).pow(2);
                    if distance < slot[0].0 {
                        *slot = [(distance, index as u32), slot[0]];
                    } else if distance < slot[1].0 {
                        slot[1] = (distance, index as u32);
                    }
                }
            }
        }
        colors.clear();
        colors.resize(list.len(), None);
        for (pixel, slot) in pixels.chunks_exact_mut(n).zip(&nearest) {
            // Nothing shows on a transparent pixel, so it stays empty.
            if ctx.alpha && pixel[cc] <= 0.0 {
                continue;
            }
            let over = slot.map(|(distance, index)| (distance < i32::MAX).then(|| (distance, list[index as usize])));
            dots.paint(&mut pixel[..cc], &bg, over, |which| {
                let index = slot[which].1 as usize;
                let color = || dots.color(list[index], n, ctx, sample);
                *colors[index].get_or_insert_with(|| if ctx.alpha { *averages.entry(list[index].square).or_insert_with(color) } else { color() })
            });
        }
    }
}

/// Pointillize over `out` from an image that holds one cell size around it.
pub(super) fn pointillize(src: &Image, out: Rect, ctx: &Ctx, cell_size: f32, seed: u32, background: [f32; 4]) -> Vec<f32> {
    let mut result = src.crop(out);
    let sample = |x: i32, y: i32, pixel: &mut [f32]| {
        for (c, value) in pixel.iter_mut().enumerate() {
            *value = src.get(x, y, c);
        }
    };
    run(&mut result, src.ch, out, ctx, &Dots::new(ctx, cell_size, seed), background, &sample);
    result
}

/// [`pointillize`] straight from a surface: it reads `out` and the middles of the dots, not everything around them. Returns
/// the original pixels as well. `None` where the pixels of `out` itself come from the edge of `extent`.
pub(crate) fn tile(
    surface: &Surface,
    out: Rect,
    ctx: &Ctx,
    cell_size: f32,
    seed: u32,
    background: [f32; 4],
    extent: Option<Rect>,
) -> Option<(Image, Vec<f32>)> {
    if out.is_empty() || extent.is_some_and(|e| out.intersect(&e) != out) {
        return None;
    }
    let original = Image::read(surface, out);
    let mut result = original.data.clone();
    let sample = |x: i32, y: i32, pixel: &mut [f32]| {
        let (x, y) = extent.map_or((x, y), |e| (x.clamp(e.x0, e.x1 - 1), y.clamp(e.y0, e.y1 - 1)));
        surface.read_pixel(x, y, pixel);
    };
    run(&mut result, original.ch, out, ctx, &Dots::new(ctx, cell_size, seed), background, &sample);
    Some((original, result))
}
