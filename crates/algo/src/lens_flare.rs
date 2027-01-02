//! Filter › Render › Lens Flare.
//!
//! A flare is built from elements placed along its axis: the line from the flare centre (t = 0)
//! through the centre of the image (t = 1), as in a real lens, where the internal reflections line
//! up with the optical centre. Each lens has its own set, measured from Photoshop's output
//! (`lens_flare_data.rs`):
//!
//! - radial elements: a colour profile by distance around a point on the axis (the core, glows,
//!   rings and the reflection discs, with their coloured rims);
//! - streaks: straight lines centred on the axis (Movie Prime's horizontal and diagonal streaks, the
//!   105 mm Prime's spike). On a small image a Movie Prime streak would fall between pixel rows, so it is drawn at least
//!   0.8 pixel wide, with its colour scaled to keep its light. The rays along the streaks are one pixel wide at any size
//!   and would double up their light, so on an image of 600 px and less they are left out there, fading in to 700 px,
//!   from which they are drawn as measured;
//! - rays: thin one-pixel rays out of the centre, drawn without antialiasing as Photoshop does.
//!
//! Sizes are in units of 1/800 of the image width: Photoshop sizes a flare by the width alone, the
//! same in landscape, square and portrait images. Brightness changes the shape of the elements, not
//! just their light (the core grows, the glows widen, at 300 % most lenses wash out to white), so
//! each lens is measured at several brightnesses; between two the flare blends them evenly, but
//! between 200 and 300 % it grows as [`flood`] says, except the Movie Prime lens, which was measured to brighten evenly there.
//! The light is screened onto the pixels.

use photocraft_geom::Rect;

use crate::LensType;
use crate::fxutil::{rgba, set_rgba, smoothstep};
use crate::image::Image;
use crate::{Ctx, lens_flare_data as data};

/// A colour profile by distance (in flare units) around a point on the axis; zero outside the
/// first and last knot, linear between knots.
pub(crate) struct Radial {
    pub t: f32,
    /// Offset across the axis, in flare units.
    pub perp: f32,
    pub knots: &'static [(f32, [f32; 3])],
}

/// A straight streak centred on the axis: full strength along `half · (1 − taper)`, fading to
/// nothing at `half`; a Gaussian `width` across.
pub(crate) struct Streak {
    pub t: f32,
    pub perp: f32,
    /// Degrees, clockwise from the +x axis (image y points down).
    pub angle: f32,
    pub half: f32,
    pub taper: f32,
    pub width: f32,
    pub rgb: [f32; 3],
}

/// A one-pixel ray out of the flare centre from radius `r0` to `r1`, fading in and out over
/// `fade` of its length.
pub(crate) struct Ray {
    pub angle: f32,
    pub r0: f32,
    pub r1: f32,
    pub fade: f32,
    pub rgb: [f32; 3],
}

/// The narrowest a Movie Prime streak is drawn, in pixels. Its measured streaks get thinner with the image until they
/// fall between pixel rows and break up. The floor is below the narrowest streak measured at 1024 × 768 (the main
/// diagonal at 300 %, 0.82 px), so an image of that size is drawn as measured at every brightness. At 100 % the
/// narrowest streak (1.0663 flare units) reaches the floor at 600 px (0.8 px).
const MIN_STREAK_PX: f32 = 0.8;

/// The rays are one pixel wide whatever the image size, but the streaks they lie along get thinner with it, so on a small
/// image the rays double up the light of the streak. Movie Prime rays on a streak are left out on an image no wider than
/// `RAYS_OUT_UNIT` × 800 px (600 px) and drawn as measured from `RAYS_IN_UNIT` × 800 px (700 px) on; between the two
/// they fade in, so the light does not jump as the image grows. An image that size and more, such as 800 px, keeps
/// every ray at every brightness, whether or not its streak is widened.
const RAYS_OUT_UNIT: f32 = 0.75;
const RAYS_IN_UNIT: f32 = 0.875;

/// How far, in pixels, the edge of the area of a streak within which rays are left out is feathered, across the
/// streak and at its ends, so that a ray coming out from it lights its pixels gradually and not one pixel at full strength.
const RAY_FEATHER_PX: f32 = 2.0;

/// A lens's flare at one measured brightness (percent).
pub(crate) struct Level {
    pub brightness: f32,
    pub radial: &'static [Radial],
    pub streaks: &'static [Streak],
    pub rays: &'static [Ray],
}

fn levels(lens: LensType) -> &'static [Level] {
    match lens {
        LensType::Zoom => data::ZOOM,
        LensType::Prime35 => data::PRIME35,
        LensType::Prime105 => data::PRIME105,
        LensType::MoviePrime => data::MOVIE_PRIME,
    }
}

/// The two measured levels around `brightness` and how far it is from the first to the second, 0 to 1 (levels are sorted).
fn bracket(levels: &[Level], brightness: f32) -> Option<(&Level, &Level, f32)> {
    let first = levels.first()?;
    let last = levels.last()?;
    if brightness <= first.brightness {
        return Some((first, first, 0.0));
    }
    let i = levels.partition_point(|l| l.brightness < brightness);
    let Some(hi) = levels.get(i) else { return Some((last, last, 0.0)) };
    let Some(lo) = i.checked_sub(1).and_then(|j| levels.get(j)) else { return Some((hi, hi, 0.0)) };
    let span = hi.brightness - lo.brightness;
    Some((lo, hi, if span > 0.0 { (brightness - lo.brightness) / span } else { 0.0 }))
}

/// The light of a channel between the levels at 200 and 300 %, the last two of every lens, at `t` from 0 to 1 of the way, from its light at the level
/// `before` the two and at the two. It goes on growing as it does up to 200 %, and faster and faster: half of the picture is
/// white long before 300 %. Fitted to the image measured at 230 % (#30723). It is never less than the even blend of the two
/// levels and never passes its light at 300 %. Where that has less light than 200 %, as beyond the edge of its largest disc,
/// it fades evenly.
fn flood(t: f32, before: f32, second: f32, last: f32) -> f32 {
    if ![before, second, last].iter().all(|v| v.is_finite()) {
        return 0.0;
    }
    let even = second + t * (last - second);
    if last <= second {
        return even;
    }
    let steps = 2.0 * t + 8.2 * t * t;
    (second + steps * (second - before)).max(even).min(last)
}

/// The profile at distance `d`; `None` outside it.
fn profile(knots: &[(f32, [f32; 3])], d: f32) -> Option<[f32; 3]> {
    let (first, last) = (knots.first()?, knots.last()?);
    if d < first.0 || d > last.0 {
        return None;
    }
    // The first knot at or beyond `d` (binary search: profiles have up to a few hundred knots).
    let i = knots.partition_point(|k| k.0 < d);
    let Some(hi) = knots.get(i) else { return Some(last.1) };
    let Some(lo) = i.checked_sub(1).and_then(|j| knots.get(j)) else { return Some(hi.1) };
    let span = hi.0 - lo.0;
    let f = if span > 0.0 { (d - lo.0) / span } else { 0.0 };
    Some(std::array::from_fn(|k| lo.1[k] + (hi.1[k] - lo.1[k]) * f))
}

/// Flare geometry in document pixels, and the output tile it is drawn into.
struct Geometry {
    centre: (f32, f32),
    /// Axis: image centre minus flare centre.
    axis: (f32, f32),
    /// Unit normal to the axis.
    normal: (f32, f32),
    /// Pixels per flare unit.
    unit: f32,
    /// The narrowest a streak is drawn, in pixels (0 for no floor).
    min_streak: f32,
    /// Output tile: origin and size.
    origin: (f32, f32),
    size: (usize, usize),
}

impl Geometry {
    fn point(&self, t: f32, perp: f32) -> (f32, f32) {
        (self.centre.0 + t * self.axis.0 + perp * self.unit * self.normal.0, self.centre.1 + t * self.axis.1 + perp * self.unit * self.normal.1)
    }
}

/// A streak's Gaussian width across (in flare units) and the gain on its colour. A streak narrower than `g.min_streak`
/// pixels falls between pixel rows and breaks up, so it is drawn that wide, with its colour scaled down by the same ratio:
/// the light across the line stays what the table measured. A wide enough streak is drawn as it is (gain 1).
fn streak_width(s: &Streak, g: &Geometry) -> (f32, f32) {
    let width = s.width.max(1e-3);
    let floor = g.min_streak / g.unit;
    if width < floor { (floor, width / floor) } else { (width, 1.0) }
}

/// How much of the rays at the pixel centre `(x, y)` of `level` is drawn, 0 to 1. On an image narrower than
/// `RAYS_IN_UNIT` × 800 px the rays on a streak are faded out (see `RAYS_OUT_UNIT`), less and less towards the edge of
/// the streak's area (twice its drawn width across, its length along, feathered by `RAY_FEATHER_PX`). Off the streaks
/// and on a large enough image they are drawn as measured.
fn ray_weight(level: &Level, g: &Geometry, x: f32, y: f32) -> f32 {
    let scale = smoothstep(RAYS_OUT_UNIT, RAYS_IN_UNIT, g.unit);
    if g.min_streak <= 0.0 || scale >= 1.0 {
        return 1.0;
    }
    level
        .streaks
        .iter()
        .map(|s| {
            let (width, _) = streak_width(s, g);
            let p = g.point(s.t, s.perp);
            let (sin, cos) = s.angle.to_radians().sin_cos();
            let (fx, fy) = (x - p.0, y - p.1);
            let across = (-fx * sin + fy * cos).abs();
            let along = ((fx * cos + fy * sin) / g.unit).abs();
            let half = s.half.max(1e-3);
            let edge = 2.0 * width * g.unit;
            let covered = (1.0 - smoothstep(edge, edge + RAY_FEATHER_PX, across)) * (1.0 - smoothstep(half - RAY_FEATHER_PX / g.unit, half, along));
            1.0 - covered * (1.0 - scale)
        })
        .fold(1.0, f32::min)
}

/// Adds `weight` times the light of one level into `light` (the output tile, row-major).
fn add_level(level: &Level, weight: f32, g: &Geometry, light: &mut [[f32; 3]]) {
    if weight <= 0.0 {
        return;
    }
    let (w, h) = g.size;
    let (ox, oy) = g.origin;
    // Radial elements, each only over the pixels it can reach.
    for e in level.radial {
        let Some(reach) = e.knots.last().map(|k| k.0 * g.unit) else { continue };
        let p = g.point(e.t, e.perp);
        let x0 = ((p.0 - reach - ox).floor().max(0.0) as usize).min(w);
        let x1 = ((p.0 + reach - ox).ceil().max(0.0) as usize).min(w);
        let y0 = ((p.1 - reach - oy).floor().max(0.0) as usize).min(h);
        let y1 = ((p.1 + reach - oy).ceil().max(0.0) as usize).min(h);
        for y in y0..y1 {
            let fy = oy + y as f32 + 0.5 - p.1;
            for x in x0..x1 {
                let fx = ox + x as f32 + 0.5 - p.0;
                if let Some(v) = profile(e.knots, fx.hypot(fy) / g.unit)
                    && let Some(px) = light.get_mut(y * w + x)
                {
                    for (p, v) in px.iter_mut().zip(v) {
                        *p += weight * v;
                    }
                }
            }
        }
    }

    for s in level.streaks {
        let p = g.point(s.t, s.perp);
        let (sin, cos) = s.angle.to_radians().sin_cos();
        let half = s.half.max(1e-3);
        let taper = s.taper.clamp(0.01, 1.0);
        let (width, gain) = streak_width(s, g);
        for (i, px) in light.iter_mut().enumerate() {
            let fx = ox + (i % w) as f32 + 0.5 - p.0;
            let fy = oy + (i / w) as f32 + 0.5 - p.1;
            let across = (-fx * sin + fy * cos) / g.unit / width;
            // NaN comes from overflowing geometry and must not reach the pixels.
            if across.is_nan() || across.abs() > 4.0 {
                continue;
            }
            let along = ((fx * cos + fy * sin) / g.unit).abs();
            let k = weight * (1.0 - smoothstep(half * (1.0 - taper), half, along)) * (-across * across).exp();
            for (p, c) in px.iter_mut().zip(s.rgb) {
                *p += k * gain * c;
            }
        }
    }

    // Rays: walk each ray in short steps and light every pixel it crosses once.
    for r in level.rays {
        let (sin, cos) = r.angle.to_radians().sin_cos();
        let (r0, r1) = (r.r0 * g.unit, r.r1 * g.unit);
        let length = (r1 - r0).max(1e-6);
        let fade = r.fade.max(1e-3);
        // Skip a ray whose segment misses this tile: none of its samples can land inside it.
        let (sx, sy) = (g.centre.0 + r0 * cos, g.centre.1 + r0 * sin);
        let (ex, ey) = (g.centre.0 + r1 * cos, g.centre.1 + r1 * sin);
        if sx.max(ex) < ox - 1.0 || sx.min(ex) > ox + w as f32 + 1.0 || sy.max(ey) < oy - 1.0 || sy.min(ey) > oy + h as f32 + 1.0 {
            continue;
        }
        let steps = ((r1 - r0) / 0.35).ceil().clamp(0.0, 1e6) as usize;
        let mut last = None;
        for i in 0..steps {
            let rad = r0 + i as f32 * 0.35;
            let (px, py) = ((g.centre.0 + rad * cos).floor(), (g.centre.1 + rad * sin).floor());
            if last == Some((px, py)) {
                continue;
            }
            last = Some((px, py));
            let (lx, ly) = (px - ox, py - oy);
            if lx < 0.0 || ly < 0.0 || lx >= w as f32 || ly >= h as f32 {
                continue;
            }
            let shown = ray_weight(level, g, px + 0.5, py + 0.5);
            if shown <= 0.0 {
                continue;
            }
            let pos = (rad - r0) / length;
            let env = weight * shown * ((pos.min(1.0 - pos)) / fade).clamp(0.0, 1.0);
            if let Some(v) = light.get_mut(ly as usize * w + lx as usize) {
                for (p, c) in v.iter_mut().zip(r.rgb) {
                    *p += env * c;
                }
            }
        }
    }
}

pub(crate) fn lens_flare(src: &Image, out: Rect, ctx: &Ctx, brightness: f32, centre: (f32, f32), lens: LensType) -> Vec<f32> {
    let n = src.ch;
    let b = ctx.bounds;
    let (bw, bh) = (b.width() as f32, b.height() as f32);
    let c = (b.x0 as f32 + centre.0 * bw, b.y0 as f32 + centre.1 * bh);
    let mid = (b.x0 as f32 + bw / 2.0, b.y0 as f32 + bh / 2.0);
    let axis = (mid.0 - c.0, mid.1 - c.1);
    let len = axis.0.hypot(axis.1);
    // A centre so far off the canvas that the geometry overflows f32 (e.g. 1e300 from a command)
    // lights nothing here; without this, NaN would reach every pixel through the streaks.
    if ![c.0, c.1, len].iter().all(|v| v.is_finite()) {
        return src.crop(out);
    }
    // At the image centre the axis has no direction; the offsets across it are tiny anyway.
    let normal = if len > 1e-6 { (-axis.1 / len, axis.0 / len) } else { (0.0, 1.0) };
    let (w, h) = (out.width() as usize, out.height() as usize);
    let g = Geometry {
        centre: c,
        axis,
        normal,
        unit: (bw / 800.0).max(1e-6),
        min_streak: if matches!(lens, LensType::MoviePrime) { MIN_STREAK_PX } else { 0.0 },
        origin: (out.x0 as f32, out.y0 as f32),
        size: (w, h),
    };

    let mut light = vec![[0.0f32; 3]; w * h];
    let levels = levels(lens);
    if let Some((lo, hi, f)) = bracket(levels, brightness.clamp(10.0, 300.0)) {
        match levels {
            [.., before, second, last] if f < 1.0 && !matches!(lens, LensType::MoviePrime) && std::ptr::eq(lo, second) && std::ptr::eq(hi, last) => {
                // The level before 200 % only measures how the light grows. The 200 % level of these lenses has no rays, so
                // the rays of the level before it are left out: they would come out as dark lines `steps` times as strong.
                let before = Level { brightness: before.brightness, radial: before.radial, streaks: before.streaks, rays: &[] };
                let [before, second, last] = [&before, second, last].map(|level| {
                    let mut light = vec![[0.0f32; 3]; w * h];
                    add_level(level, 1.0, &g, &mut light);
                    light
                });
                for (((px, before), second), last) in light.iter_mut().zip(before).zip(second).zip(last) {
                    *px = std::array::from_fn(|k| flood(f, before[k], second[k], last[k]));
                }
            }
            _ => {
                add_level(lo, 1.0 - f, &g, &mut light);
                if !std::ptr::eq(lo, hi) {
                    add_level(hi, f, &g, &mut light);
                }
            }
        }
    }

    let mut res = src.crop(out);
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let Some(f) = light.get(i) else { break };
        let mut c = rgba(ctx, px);
        for k in 0..3 {
            // `clamp` keeps NaN; a non-finite amount adds no light.
            let a = if f[k].is_finite() { f[k].clamp(0.0, 1.0) } else { 0.0 };
            // Screen (c + a·(1 − c)) keeps display-referred values below white; a 32-bit value
            // already above white is left as is rather than pulled down towards it.
            c[k] += a * (1.0 - c[k]).max(0.0);
        }
        set_rgba(ctx, px, c);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_above_white_stays_white_until_it_has_faded_below() {
        // From 1.5 at 200 % to 0.5 at 300 %: still above white at 230 %, below it at 270 %.
        assert!(flood(0.3, 1.5, 1.5, 0.5) >= 1.0);
        assert!(flood(0.7, 1.5, 1.5, 0.5) < 1.0);
    }

    #[test]
    fn brightness_between_levels_blends_the_two_around_it() {
        let lv = levels(LensType::Zoom);
        let (a, b) = (&lv[0], &lv[1]);
        let mid = (a.brightness + b.brightness) / 2.0;
        let (lo, hi, f) = bracket(lv, mid).unwrap();
        assert!(std::ptr::eq(lo, a) && std::ptr::eq(hi, b) && (f - 0.5).abs() < 1e-6);
        // Exactly on a level, and outside the measured range, one level is used as is.
        let (_, hi, f) = bracket(lv, b.brightness).unwrap();
        assert!(std::ptr::eq(hi, b) && f == 1.0);
        let (lo, hi, f) = bracket(lv, 1.0).unwrap();
        assert!(std::ptr::eq(lo, a) && std::ptr::eq(hi, a) && f == 0.0);
        let last = lv.last().unwrap();
        let (lo, _, f) = bracket(lv, 1000.0).unwrap();
        assert!(std::ptr::eq(lo, last) && f == 0.0);
    }

    /// The share of the rays drawn on the main diagonal (the second streak) of the Movie Prime level at `brightness`, on an
    /// image `width` px wide at the aspect 4:3, with the flare centre at 30 %.
    fn diagonal_ray_weight(brightness: f32, width: f32) -> f32 {
        let level = data::MOVIE_PRIME.iter().find(|l| l.brightness == brightness).unwrap();
        let (w, h) = (width, width * 0.75);
        let c = (0.3 * w, 0.3 * h);
        let axis = (w / 2.0 - c.0, h / 2.0 - c.1);
        let len = axis.0.hypot(axis.1);
        let g = Geometry {
            centre: c,
            axis,
            normal: (-axis.1 / len, axis.0 / len),
            unit: w / 800.0,
            min_streak: MIN_STREAK_PX,
            origin: (0.0, 0.0),
            size: (w as usize, h as usize),
        };
        let s = &level.streaks[1];
        let (sin, cos) = s.angle.to_radians().sin_cos();
        let p = g.point(s.t, s.perp);
        let along = 0.3 * s.half * g.unit;
        ray_weight(level, &g, p.0 + along * cos, p.1 + along * sin)
    }

    #[test]
    fn the_rays_on_the_main_diagonal_are_kept_at_the_measured_size_and_dropped_on_a_small_image() {
        // 1024 × 768 is the size the table was measured at, and 800 px is what a flare unit is: every brightness keeps its rays
        // there, streak widened or not (the 75 % and 125 % diagonals are 0.79 and 0.80 px at 800 px).
        for width in [800.0, 1000.0, 1024.0] {
            for brightness in [75.0, 100.0, 125.0, 200.0] {
                assert_eq!(diagonal_ray_weight(brightness, width), 1.0, "{brightness} % at {width} px");
            }
        }
        assert_eq!(diagonal_ray_weight(100.0, 300.0), 0.0);
        assert_eq!(diagonal_ray_weight(100.0, 600.0), 0.0);
    }

    #[test]
    fn the_rays_on_the_main_diagonal_fade_in_with_the_image_width() {
        let weights: Vec<f32> = (600..=700).map(|w| diagonal_ray_weight(100.0, w as f32)).collect();
        assert!(weights.windows(2).all(|p| p[0] <= p[1] && p[1] - p[0] < 0.1), "{weights:?}");
        assert!(weights[0] == 0.0 && weights[weights.len() - 1] == 1.0);
    }

    #[test]
    fn the_rays_fade_in_across_the_edge_of_a_streak_and_not_in_one_step() {
        let level = data::MOVIE_PRIME.iter().find(|l| l.brightness == 100.0).unwrap();
        let (w, h) = (600.0f32, 400.0f32);
        let c = (0.3 * w, 0.3 * h);
        let axis = (w / 2.0 - c.0, h / 2.0 - c.1);
        let len = axis.0.hypot(axis.1);
        let g = Geometry {
            centre: c,
            axis,
            normal: (-axis.1 / len, axis.0 / len),
            unit: w / 800.0,
            min_streak: MIN_STREAK_PX,
            origin: (0.0, 0.0),
            size: (600, 400),
        };
        let s = &level.streaks[1];
        let (sin, cos) = s.angle.to_radians().sin_cos();
        let p = g.point(s.t, s.perp);
        let along = 0.3 * s.half * g.unit;
        let weights: Vec<f32> = (0..=80)
            .map(|i| {
                let across = i as f32 * 0.1;
                ray_weight(level, &g, p.0 + along * cos - across * sin, p.1 + along * sin + across * cos)
            })
            .collect();
        assert!(weights.windows(2).all(|p| p[0] <= p[1] && p[1] - p[0] < 0.15), "{weights:?}");
        assert!(weights[0] == 0.0 && weights[weights.len() - 1] == 1.0, "{weights:?}");
    }

    /// The light across the main diagonal of the Movie Prime level at `brightness` alone (no radial light, no rays), before it
    /// is clipped, summed over the rows of the column at 150 flare units along it, at `width` px.
    fn diagonal_light(brightness: f32, width: f32) -> f32 {
        let level = data::MOVIE_PRIME.iter().find(|l| l.brightness == brightness).unwrap();
        let (w, h) = (width, width * 0.75);
        let c = (0.3 * w, 0.3 * h);
        let axis = (w / 2.0 - c.0, h / 2.0 - c.1);
        let len = axis.0.hypot(axis.1);
        let g = Geometry {
            centre: c,
            axis,
            normal: (-axis.1 / len, axis.0 / len),
            unit: w / 800.0,
            min_streak: MIN_STREAK_PX,
            origin: (0.0, 0.0),
            size: (w as usize, h as usize),
        };
        let only = Level { brightness, radial: &[], streaks: &level.streaks[1..2], rays: &[] };
        let mut light = vec![[0.0f32; 3]; g.size.0 * g.size.1];
        add_level(&only, 1.0, &g, &mut light);
        let s = &level.streaks[1];
        let (sin, cos) = s.angle.to_radians().sin_cos();
        let r = 150.0 * g.unit;
        let (x, y) = ((c.0 + r * cos) as usize, (c.1 + r * sin) as usize);
        (y - 8..=y + 8).map(|j| light[j * g.size.0 + x][2]).sum()
    }

    #[test]
    fn the_main_diagonal_carries_the_light_the_table_measured() {
        // The 200 % and 300 % diagonals are under one pixel wide at 1024 × 768, so they are drawn as measured there; a narrower one is
        // widened and dimmed by the same ratio. The light across one row of the line is its peak × width × √π, and the sum over
        // the rows of a 45° line is that × √2 (the line crosses each column diagonally).
        for brightness in [200.0, 300.0] {
            let level = data::MOVIE_PRIME.iter().find(|l| l.brightness == brightness).unwrap();
            let s = &level.streaks[1];
            for width in [300.0f32, 600.0, 1024.0] {
                let expected = s.rgb[2] * s.width * (width / 800.0) * std::f32::consts::PI.sqrt() * std::f32::consts::SQRT_2;
                let got = diagonal_light(brightness, width);
                assert!(expected > 0.0 && (got - expected).abs() < 0.08 * expected, "{brightness} % at {width} px: {got} of {expected}");
            }
        }
    }
}
