//! The even average along the long arcs of a spin. All pixels at one distance from the centre turn along the same ring, so
//! one running sum along the ring gives each of them its arc, however long that is.

use std::f64::consts::TAU;

use photocraft_geom::Rect;

use crate::SpinPin;
use crate::fxutil::MAXC;

/// Rings half a pixel apart keep the detail from the centre outward.
const RINGS_PER_PIXEL: f32 = 2.0;
/// The samples on a ring are 1 px apart, but no arc takes more of them than this. A thing between two samples would be too
/// faint to see in so long an arc. A flash is no longer than its own arc, so it is the narrowest of the two that this counts.
const MAX_SAMPLES: f64 = 4096.0;

/// The ellipse of a pin in the document.
pub(super) struct Ellipse {
    centre: (f32, f32),
    radii: (f32, f32),
    sin: f32,
    cos: f32,
}

impl Ellipse {
    pub(super) fn new(p: &SpinPin, b: Rect) -> Self {
        let size = super::short_side(b);
        let angle = if p.angle.is_finite() { p.angle } else { 0.0 };
        let (sin, cos) = angle.to_radians().sin_cos();
        Self {
            centre: (b.x0 as f32 + p.x * b.width() as f32, b.y0 as f32 + p.y * b.height() as f32),
            radii: (p.radius_x.max(1e-3) * size, p.radius_y.max(1e-3) * size),
            sin,
            cos,
        }
    }

    /// The place of a point that is given in parts of the two radii.
    pub(super) fn place(&self, u: f32, v: f32) -> (f32, f32) {
        let (u, v) = (u * self.radii.0, v * self.radii.1);
        (self.centre.0 + u * self.cos - v * self.sin, self.centre.1 + u * self.sin + v * self.cos)
    }

    pub(super) fn long_radius(&self) -> f32 {
        self.radii.0.max(self.radii.1)
    }

    /// The number of rings from the centre to the outline. They follow the long radius in a narrow ellipse too: rings further
    /// apart there would smear the detail at its two ends.
    fn rings(&self) -> f32 {
        RINGS_PER_PIXEL * self.long_radius()
    }
}

/// A pixel with a long arc.
pub(super) struct Far {
    /// Its number in the tile.
    pub pixel: usize,
    /// Its distance from the centre, as a part of the radius.
    pub distance: f32,
    /// Its direction from the centre, in radians from minus half a turn to half a turn.
    direction: f32,
    /// The ring inside of it, and how far it is on the way to the next one, from 0 to 1.
    ring: u32,
    between: f32,
}

impl Far {
    /// The pixel at `(u, v)`, in parts of the two radii.
    pub(super) fn new(pixel: usize, ellipse: &Ellipse, distance: f32, u: f32, v: f32) -> Self {
        let ring = distance * ellipse.rings();
        Self { pixel, distance, direction: v.atan2(u), ring: ring as u32, between: ring.fract() }
    }

    /// Its half of the ellipse and its ring. In one half the directions have no jump.
    fn part(&self) -> (bool, u32) {
        (self.direction < 0.0, self.ring)
    }
}

/// The flashes of a strobe: each is the average over `width` radians around its direction from a pixel's own.
pub(super) struct Flashes<'a> {
    /// The direction of each flash from the pixel, in radians.
    pub angles: &'a [f32],
    /// The arc of every flash, in radians. Above zero.
    pub width: f32,
    /// Whether a pixel at this distance from the centre, as a part of the radius, gets its flashes averaged along the ring.
    pub wanted: &'a dyn Fn(f32) -> bool,
}

/// Calls `put` with every pixel of `far`, the average along its arc of `turn` radians, and, for the pixels `flashes` wants,
/// the average of the flashes. `add` adds the source at a place.
pub(super) fn averages(
    far: &mut [Far],
    ellipse: &Ellipse,
    turn: f32,
    flashes: Option<Flashes>,
    add: &impl Fn(f32, f32, &mut [f32; MAXC]),
    mut put: impl FnMut(&Far, &mut [f32; MAXC], Option<[f32; MAXC]>),
) {
    let arcs = Arcs { turn: f64::from(turn), flash: flashes.as_ref().map_or(0.0, |f| f64::from(f.width)) };
    far.sort_unstable_by_key(Far::part);
    let (mut inner, mut outer, mut ready) = (Ring::default(), Ring::default(), None);
    let mut parts = far.chunk_by(|a, b| a.part() == b.part()).peekable();
    while let Some(pixels) = parts.next() {
        let Some((half, ring)) = pixels.first().map(Far::part) else { continue };
        let mut range = directions(pixels);
        if ready == Some((half, ring)) {
            std::mem::swap(&mut inner, &mut outer);
        } else {
            inner.walk(ring, ellipse, arcs, range, add);
        }
        // The next pixels need the ring outside of these as well.
        ready = Some((half, ring + 1));
        if let Some(next) = parts.peek().filter(|next| next.first().map(Far::part) == ready) {
            let (first, last) = directions(next);
            range = (range.0.min(first), range.1.max(last));
        }
        outer.walk(ring + 1, ellipse, arcs, range, add);
        for p in pixels {
            let (inside, outside) = (inner.average(p.direction), outer.average(p.direction));
            let between =
                |inside: [f64; MAXC], outside: [f64; MAXC]| std::array::from_fn(|c| (inside[c] + (outside[c] - inside[c]) * f64::from(p.between)) as f32);
            let flash = flashes.as_ref().filter(|f| (f.wanted)(p.distance)).map(|f| between(inner.flash(p.direction, f), outer.flash(p.direction, f)));
            put(p, &mut between(inside, outside), flash);
        }
    }
}

/// The arcs a ring is walked for, in radians.
#[derive(Clone, Copy)]
struct Arcs {
    /// The arc of the even blur.
    turn: f64,
    /// The arc of a flash, or nothing without flashes.
    flash: f64,
}

/// The first and the last direction of some pixels.
fn directions(pixels: &[Far]) -> (f32, f32) {
    pixels.iter().fold((f32::MAX, f32::MIN), |(first, last), p| (first.min(p.direction), last.max(p.direction)))
}

/// The running sums along a part of a ring.
#[derive(Default)]
struct Ring {
    /// Samples per radian. Each stands for the part of the ring around it.
    density: f64,
    /// Where the part of the first sample starts, counted in samples.
    start: f64,
    /// The arc of a pixel, counted in samples.
    arc: f64,
    /// The sum of the samples before each one, and of all.
    sums: Vec<[f64; MAXC]>,
}

impl Ring {
    /// Sums the ring `number` up, as far as the pixels from the first to the last direction in `range` need it, with half a
    /// flash more on each side.
    fn walk(&mut self, number: u32, ellipse: &Ellipse, arcs: Arcs, range: (f32, f32), add: &impl Fn(f32, f32, &mut [f32; MAXC])) {
        let Arcs { turn, flash } = arcs;
        let distance = f64::from(number) / f64::from(ellipse.rings());
        // A whole number all the way round, so that every tile takes the same samples.
        let narrowest = if flash > 0.0 { turn.min(flash) } else { turn };
        let around = (TAU * distance * f64::from(ellipse.long_radius())).min(MAX_SAMPLES * TAU / narrowest);
        self.density = around.ceil().max(8.0) / TAU;
        // A strobe can bring a pixel here whose arc is no wider than a sample, or none at all.
        self.arc = (turn * self.density).max(1.0);
        let beyond = self.arc / 2.0 + flash / 2.0 * self.density;
        self.start = (f64::from(range.0) * self.density - beyond).floor();
        let count = (f64::from(range.1) * self.density + beyond - self.start).ceil().max(1.0) as usize;
        let (step_sin, step_cos) = self.density.recip().sin_cos();
        let (mut sin, mut cos) = ((self.start + 0.5) / self.density).sin_cos();
        let mut sum = [0.0; MAXC];
        self.sums.clear();
        self.sums.reserve(count + 1);
        self.sums.push(sum);
        for _ in 0..count {
            let (x, y) = ellipse.place((distance * cos) as f32, (distance * sin) as f32);
            let mut sample = [0.0; MAXC];
            add(x, y, &mut sample);
            sum.iter_mut().zip(sample).for_each(|(sum, v)| *sum += f64::from(v));
            self.sums.push(sum);
            (sin, cos) = (sin * step_cos + cos * step_sin, cos * step_cos - sin * step_sin);
        }
    }

    /// The average along the arc of a pixel in a direction inside the range.
    fn average(&self, direction: f32) -> [f64; MAXC] {
        let from = f64::from(direction) * self.density - self.arc / 2.0 - self.start;
        let (before, all) = (self.up_to(from), self.up_to(from + self.arc));
        std::array::from_fn(|c| (all[c] - before[c]) / self.arc)
    }

    /// The average of the flashes around a pixel in a direction inside the range.
    fn flash(&self, direction: f32, flashes: &Flashes) -> [f64; MAXC] {
        let arc = f64::from(flashes.width) * self.density;
        let mut sum = [0.0; MAXC];
        for &angle in flashes.angles {
            let from = f64::from(direction + angle) * self.density - arc / 2.0 - self.start;
            let (before, all) = (self.up_to(from), self.up_to(from + arc));
            sum.iter_mut().zip(before.into_iter().zip(all)).for_each(|(sum, (before, all))| *sum += all - before);
        }
        let total = arc * flashes.angles.len().max(1) as f64;
        sum.map(|sum| sum / total)
    }

    /// The sum of the first `count` samples, the last one in part.
    fn up_to(&self, count: f64) -> [f64; MAXC] {
        let whole = (count as usize).min(self.sums.len().saturating_sub(2));
        let part = count - whole as f64;
        match self.sums.get(whole..) {
            Some([sum, next, ..]) => std::array::from_fn(|c| sum[c] + (next[c] - sum[c]) * part),
            _ => [0.0; MAXC],
        }
    }
}
