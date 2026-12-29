//! The streak Path Blur gives each pixel.

use photocraft_geom::Rect;

use crate::fxutil::MAXC;
use crate::image::Image;

/// Added to the length of a streak: with it the two end pixels get three quarters of the light of the others, as
/// measured for streaks of 8, 16 and 32 px (#31519).
const ENDS: f32 = 0.5;
/// How fast a full Taper lets the light fall along a streak, in powers of e per length. Fits the measured rows (#31518).
const TAPER: f32 = 12.0;

/// The pixels a streak reads. A place outside `clip` reads its edge.
pub(super) struct Source<'a> {
    pub image: &'a Image,
    pub clip: Rect,
    pub alpha: bool,
}

/// One pixel's streak, counted in whole pixels along the axis it follows most. A sample per pixel of that axis, read
/// between the two nearest pixels across it, gives every pixel along the way the same light. A curved streak takes the
/// same steps, which leave that axis as it turns: it reads between the nearest pixels both ways.
pub(super) struct Streak {
    /// That axis is the vertical one.
    steep: bool,
    /// How far the streak moves across that axis for one pixel along it.
    slope: f32,
    /// Which way along that axis the direction points: 1 or -1.
    forward: f32,
    /// On the two halves of a curved streak, how much the step along and across that axis changes per pixel.
    bend: [(f32, f32); 2],
    /// Half its length along that axis, ends included.
    half: f32,
    /// The light at a distance of `d` pixels is `exp(-fade * d)`.
    fade: f32,
}

impl Streak {
    /// A streak of `len` px in the direction `(dx, dy)`, which need not have the length 1, with a `taper` of 0 to 1. `None`
    /// for one too short to change the pixel.
    pub(super) fn new((dx, dy): (f32, f32), len: f32, taper: f32) -> Option<Self> {
        let length = dx.hypot(dy);
        if !(length >= 1e-6 && length.is_finite() && len.is_finite()) {
            return None;
        }
        let steep = dy.abs() > dx.abs();
        let (along, across) = if steep { (dy, dx) } else { (dx, dy) };
        let len = len * along.abs() / length;
        let half = (len + ENDS) / 2.0;
        // Up to half a pixel on either side it stays on the pixel itself.
        (half > 0.5).then(|| Self { steep, slope: across / along, forward: along.signum(), bend: [(0.0, 0.0); 2], half, fade: TAPER * taper / len })
    }

    /// Estimate each half's displacement from the direction halfway along it (the midpoint rule), turning from the
    /// centre direction so both halves join smoothly. `direction` is the mean direction at an offset from the pixel, of
    /// length 1 at most. The bend is a vector, so it may cross the diagonal at which the sampling axis changes; no
    /// sample gets farther from the pixel than on the straight streak. This needs only two more motion lookups per
    /// pixel, regardless of the streak length.
    pub(super) fn bend(&mut self, direction: impl Fn(f32, f32) -> (f32, f32)) {
        // The length of one step of the straight streak.
        let step = 1.0f32.hypot(self.slope);
        self.bend = [-0.5, 0.5].map(|side| {
            let along = self.half * side;
            let across = self.slope * along;
            let (a, b) = if self.steep {
                let (x, y) = direction(across, along);
                (y, x)
            } else {
                direction(along, across)
            };
            let length = a.hypot(b);
            if !(length > 0.0 && length.is_finite()) {
                return (0.0, 0.0);
            }
            // Where opposing paths cancel there is no direction to turn to: fade the bend out toward that.
            let share = (2.0 * length).min(1.0);
            let turned = self.forward * step / length;
            ((a * turned - 1.0) * share / self.half, (b * turned - self.slope) * share / self.half)
        });
    }

    /// Adds the streak of the pixel `(x, y)` to `acc`, premultiplied when the source has alpha, and returns the sum of its
    /// weights. `N` is the number of channels, or 0 to take it from the source.
    pub(super) fn add_to<const N: usize, const CURVED: bool>(&self, acc: &mut [f32; MAXC], source: &Source, at: (i32, i32)) -> f32 {
        // The light at a distance of `d` pixels, and on the next `d` pixels from a place where it is 1.
        let light = |d: f32| (-self.fade * d).exp();
        let over = |d: f32| if self.fade > 0.0 { -(-self.fade * d).exp_m1() / self.fade } else { d };
        let mut total = 2.0 * over(self.half.min(0.5));
        self.sample::<N, CURVED>(acc, source, at, 0, total);
        let last = (self.half + 0.5).floor() as i32;
        let (mut whole, fall) = (light(0.5) * over(1.0), light(1.0));
        for d in 1..=last {
            // The streak ends somewhere on the last pixel.
            let start = d as f32 - 0.5;
            let weight = if d == last { light(start) * over(self.half - start) } else { whole };
            self.sample::<N, CURVED>(acc, source, at, d, weight);
            self.sample::<N, CURVED>(acc, source, at, -d, weight);
            total += 2.0 * weight;
            whole *= fall;
        }
        total
    }

    /// Adds the source `d` pixels along the streak of `(x, y)` with `weight`.
    #[inline]
    fn sample<const N: usize, const CURVED: bool>(&self, acc: &mut [f32; MAXC], source: &Source, (x, y): (i32, i32), d: i32, weight: f32) {
        let clip = source.clip;
        let ((along, across), (first, last), (low, high)) =
            if self.steep { ((y, x), (clip.y0, clip.y1 - 1), (clip.x0, clip.x1 - 1)) } else { ((x, y), (clip.x0, clip.x1 - 1), (clip.y0, clip.y1 - 1)) };
        // The pixel `step` places along the axis, then across it between the two pixels nearest to `aside`.
        // Only offsets are fractions: added to a large coordinate, they would be rounded away.
        let mut add = |step: i32, aside: f32, weight: f32| {
            let along = along.saturating_add(step).clamp(first, last);
            let near = aside.floor();
            let between = aside - near;
            for (step, weight) in [(near as i32, weight * (1.0 - between)), (near as i32 + 1, weight * between)] {
                if weight > 0.0 {
                    let across = across.saturating_add(step).clamp(low, high);
                    source.add_pixel::<N>(acc, if self.steep { (across, along) } else { (along, across) }, weight);
                }
            }
        };
        if !CURVED {
            add(d, self.slope * d as f32, weight);
            return;
        }
        // A curve leaves the whole pixels of the axis too. Turn fully at the end of the streak, not beyond.
        let (ahead, aside) = self.bend[usize::from(d > 0)];
        let turn = (d.abs() as f32).min(self.half);
        let ahead = ahead * turn * d as f32;
        let aside = (self.slope + aside * turn) * d as f32;
        let near = ahead.floor();
        let between = ahead - near;
        let step = d.saturating_add(near as i32);
        add(step, aside, weight * (1.0 - between));
        if between > 0.0 {
            add(step.saturating_add(1), aside, weight * between);
        }
    }
}

impl Source<'_> {
    /// Adds the pixel `(x, y)` with `weight`, its colour premultiplied when there is alpha.
    #[inline]
    fn add_pixel<const N: usize>(&self, acc: &mut [f32; MAXC], (x, y): (i32, i32), weight: f32) {
        let rect = self.image.rect;
        let n = if N == 0 { self.image.ch } else { N };
        let start = ((y - rect.y0) as usize * rect.width() as usize + (x - rect.x0) as usize) * n;
        let Some(px) = self.image.data.get(start..start + n) else { return };
        if !self.alpha {
            acc.iter_mut().zip(px).for_each(|(sum, v)| *sum += v * weight);
            return;
        }
        let Some((a, colour)) = px.split_last() else { return };
        let weight = a * weight;
        acc.iter_mut().zip(colour).for_each(|(sum, v)| *sum += v * weight);
        if let Some(sum) = acc.get_mut(colour.len()) {
            *sum += weight;
        }
    }
}
