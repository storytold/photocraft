//! Lights a photo with lamps placed in it, from a depth map of the photo: surfaces that face a lamp
//! and are near it brighten, and what stands in the way casts a shadow.
//!
//! [`Scene::from_depth`] turns the depth into the place and direction of every surface and guesses
//! the light already in the photo. It needs only the photo, so a live preview keeps it while a lamp
//! moves. [`Scene::light`] then works out the new light, and [`Light::apply`] multiplies the photo by
//! it: nothing is ever drawn, so no shape or texture can change.
//!
//! The scene is measured on a reduced copy of the photo. [`Light`] is kept as a straight-line fit of
//! the light against the photo's brightness around each pixel (a guided filter), so on the
//! full-size photo the light still ends at the edges of things.
//!
//! Lengths in the scene are in units of the distance from the camera to the nearest surface.

use photocraft_geom::Rect;

use crate::matting::{box_mean, guided_filter_gray};
use crate::photo_util::{bilinear, linear_to_srgb, par_map, par_rows, srgb_to_linear};

/// How far away the farthest surface is. A depth map gives the order of things, not their distance.
const FAR: f32 = 2.9;
/// The camera's focal length, as a fraction of the image's longer side: a normal lens.
const FOCAL: f32 = 1.1;
/// Radius of the smoothing that lines the depth, and later the light, up with the photo's edges, as
/// a fraction of the longer side.
const ALIGN: f32 = 0.004;
/// Radius of the slope a depth map has at the outline of a thing, as a fraction of the longer side, and
/// the change of distance there, as a share of the distance, that makes it an outline.
const OUTLINE_SLOPE: f32 = 0.006;
const STEP: f32 = 0.15;
/// Radius over which the light already in the photo is guessed, as a fraction of the longer side.
const OLD_LIGHT: f32 = 0.02;
/// The share of the photo's broad light and dark taken to be light rather than paint.
const OLD_SHARE: f32 = 0.6;
/// How bright a lamp at full power makes the best-lit surfaces, in linear light, wherever it stands.
const LEVEL: f32 = 0.36;
/// The most a lamp may multiply a pixel by, so noise in the dark isn't lit up.
const MAX_GAIN: f32 = 6.0;
/// Brightness above which a lit pixel rolls off towards white instead of clipping.
const SHOULDER: f32 = 0.6;
/// Steps along each ray from a surface to a lamp, and rays to different parts of the lamp.
const STEPS: usize = 28;
const RAYS: usize = 4;
/// The height of a lamp level with the nearest thing, and how quickly height moves a lamp nearer.
const BESIDE: f32 = 0.3;
const BESIDE_SPREAD: f32 = 2.5;
/// How far away a lamp put on a surface stands, as a share of the surface's distance: in front of it, so that it
/// lights the surface and doesn't touch it.
const BEFORE: f32 = 0.85;
/// How thick things are taken to be: a ray that passes farther than this behind one isn't blocked.
const THICK: f32 = 0.7;
/// The most of the way from a thing's surface to the lamp that the thing fills: a lamp stands in the open,
/// not inside what it is behind.
const OPEN: f32 = 0.8;
/// The order the 4 × 4 neighbouring pixels sample their rays in, so banding turns into fine noise,
/// which a small blur removes.
const DITHER: [f32; 16] = [0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0];

/// A lamp in the photo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lamp {
    /// Where it stands, as fractions of the photo's width and height. It may be outside the photo.
    pub x: f32,
    pub y: f32,
    /// How far it stands towards the camera: 0.3 is level with the nearest thing in the photo, less
    /// is among the things behind it, and more is in front of everything.
    pub height: f32,
    /// Its colour, linear RGB.
    pub color: [f32; 3],
    /// 1 lights the best-lit surfaces normally; 0 is off.
    pub power: f32,
    /// How large it is, in scene units: a larger lamp casts softer shadows.
    pub size: f32,
}

/// The surfaces in a photo and the light already on them.
#[derive(Clone, Debug)]
pub struct Scene {
    w: usize,
    h: usize,
    /// Each pixel's place: right, down and away from the camera.
    place: Vec<[f32; 3]>,
    /// How far away what blocks light is, which ends at a thing's outline instead of sloping there.
    solid: Vec<f32>,
    /// The direction each surface faces.
    facing: Vec<[f32; 3]>,
    /// The brightness of the photo's own light on each surface.
    old: Vec<f32>,
    /// The photo's brightness, which the new light is lined up with.
    guide: Vec<f32>,
}

/// The light of some lamps on a photo, as a gain on its pixels.
#[derive(Clone, Debug)]
pub struct Light {
    w: usize,
    h: usize,
    /// For each colour, `slope` and `base` of the gain `slope × brightness + base` around each pixel.
    fit: Vec<f32>,
    /// How much of the photo's own light stays.
    keep: f32,
}

/// The value `q` (0 to 1) of the way through the values `v` in order.
fn quantile(v: &mut [f32], q: f32) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let k = ((v.len() - 1) as f32 * q.clamp(0.0, 1.0)).round() as usize;
    *v.select_nth_unstable_by(k, f32::total_cmp).1
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let len = dot(v, v).sqrt();
    if len > 1e-12 { v.map(|c| c / len) } else { [0.0, 0.0, -1.0] }
}

/// `v` as linear light, 0 where it isn't a number.
fn to_linear(v: f32, linear: bool) -> f32 {
    match v {
        v if !v.is_finite() => 0.0,
        v if linear => v.max(0.0),
        v => srgb_to_linear(v.max(0.0)),
    }
}

fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// The brightness the light is lined up with: roughly even steps to the eye.
fn brightness(c: [f32; 3]) -> f32 {
    luminance(c).min(1.0).sqrt()
}

/// A blur or filter radius of `part` of the longer side, in pixels.
fn radius(part: f32, w: usize, h: usize) -> usize {
    ((part * w.max(h) as f32).round() as usize).max(2)
}

/// The direction each surface faces. Of the steps to the neighbours on either side it takes the one
/// that changes depth less, so the outline of a thing doesn't turn into a slope.
fn facing(place: &[[f32; 3]], w: usize, h: usize) -> Vec<[f32; 3]> {
    let step = |i: usize, before: Option<usize>, after: Option<usize>| {
        let back = before.map(|j| sub(place[i], place[j]));
        let on = after.map(|j| sub(place[j], place[i]));
        match (back, on) {
            (Some(b), Some(o)) => {
                if b[2].abs() < o[2].abs() {
                    b
                } else {
                    o
                }
            }
            (b, o) => b.or(o).unwrap_or_default(),
        }
    };
    let mut out = vec![[0.0; 3]; w * h];
    par_rows(&mut out, w, 1, |y, row| {
        for (x, n) in row.iter_mut().enumerate() {
            let i = y * w + x;
            let a = step(i, (x > 0).then(|| i - 1), (x + 1 < w).then_some(i + 1));
            let b = step(i, (y > 0).then(|| i - w), (y + 1 < h).then_some(i + w));
            *n = unit([b[1] * a[2] - b[2] * a[1], b[2] * a[0] - b[0] * a[2], b[0] * a[1] - b[1] * a[0]]);
        }
    });
    // A depth map's fine ripples would show as stripes of light.
    let soft: Vec<Vec<f32>> = par_map(3, |c| box_mean(&out.iter().map(|n| n[c]).collect::<Vec<_>>(), w, h, radius(ALIGN / 2.0, w, h)));
    (0..w * h).map(|i| unit([soft[0][i], soft[1][i], soft[2][i]])).collect()
}

/// The distance of each surface, with the slope a depth map has at the outline of a thing turned into
/// a step: each pixel on one takes the nearest or the farthest distance around it. On a slope, light
/// would be blocked by ragged bits of something that isn't there.
fn solid(place: &[[f32; 3]], w: usize, h: usize) -> Vec<f32> {
    let r = radius(OUTLINE_SLOPE, w, h);
    let extreme = |pick: fn(f32, f32) -> f32| {
        let mut across = vec![0.0f32; w * h];
        par_rows(&mut across, w, 1, |y, row| {
            let line = &place[y * w..(y + 1) * w];
            for (x, v) in row.iter_mut().enumerate() {
                *v = line[x.saturating_sub(r)..(x + r + 1).min(w)].iter().map(|p| p[2]).fold(line[x][2], pick);
            }
        });
        let mut out = vec![0.0f32; w * h];
        par_rows(&mut out, w, 1, |y, row| {
            for (x, v) in row.iter_mut().enumerate() {
                *v = (y.saturating_sub(r)..(y + r + 1).min(h)).map(|y| across[y * w + x]).fold(across[y * w + x], pick);
            }
        });
        out
    };
    let (near, far) = (extreme(f32::min), extreme(f32::max));
    let snap = |i: usize| match place[i][2] {
        z if far[i] - near[i] < STEP * z => z,
        z if z - near[i] < far[i] - z => near[i],
        _ => far[i],
    };
    (0..w * h).map(snap).collect()
}

impl Scene {
    /// The scene in the straight RGBA image `px` (`w` × `h`, sRGB-encoded unless `linear`), from
    /// `depth`: one value per pixel, 1 the nearest and 0 the farthest. `None` when the sizes don't
    /// fit or are too small to have a shape.
    #[must_use]
    pub fn from_depth(px: &[[f32; 4]], depth: &[f32], w: usize, h: usize, linear: bool) -> Option<Scene> {
        if w < 2 || h < 2 || w.checked_mul(h) != Some(px.len()) || px.len() != depth.len() {
            return None;
        }
        let light: Vec<[f32; 3]> = px.iter().map(|p| [p[0], p[1], p[2]].map(|v| to_linear(v, linear))).collect();
        let guide: Vec<f32> = light.iter().map(|c| brightness(*c)).collect();
        let near: Vec<f32> = depth.iter().map(|d| if d.is_finite() { d.clamp(0.0, 1.0) } else { 0.0 }).collect();
        let near = guided_filter_gray(&guide, &near, w, h, radius(ALIGN, w, h), 1e-3);
        let focal = FOCAL * w.max(h) as f32;
        let place: Vec<[f32; 3]> = near
            .iter()
            .enumerate()
            .map(|(i, near)| {
                // A depth map is even in 1 / distance.
                let z = 1.0 / (1.0 / FAR + (1.0 - 1.0 / FAR) * near.clamp(0.0, 1.0));
                let (x, y) = ((i % w) as f32 + 0.5 - w as f32 / 2.0, (i / w) as f32 + 0.5 - h as f32 / 2.0);
                [x * z / focal, y * z / focal, z]
            })
            .collect();
        // The light already there: the photo's broad light and dark, less a share that is paint.
        let log: Vec<f32> = light.iter().map(|c| luminance(*c).max(0.004).ln()).collect();
        let broad = guided_filter_gray(&log, &log, w, h, radius(OLD_LIGHT, w, h), 0.15);
        let middle = quantile(&mut broad.clone(), 0.5);
        let old = broad.iter().map(|s| (middle + OLD_SHARE * (s - middle)).exp()).collect();
        Some(Scene { w, h, facing: facing(&place, w, h), solid: solid(&place, w, h), place, old, guide })
    }

    /// Where `lamp` stands in the scene.
    fn stand(&self, lamp: &Lamp) -> [f32; 3] {
        let (w, h) = (self.w as f32, self.h as f32);
        let focal = FOCAL * w.max(h);
        // Even steps of height are even steps of distance to the eye, and none passes the camera.
        let z = (BESIDE_SPREAD * (BESIDE - lamp.height)).exp2().max(0.3);
        [(lamp.x - 0.5) * w * z / focal, (lamp.y - 0.5) * h * z / focal, z]
    }

    /// The [`Lamp::height`] that stands a lamp just in front of what is seen at (`x`, `y`), fractions of the photo's
    /// width and height. Outside the photo, what is seen at its nearest edge.
    #[must_use]
    pub fn height_at(&self, x: f32, y: f32) -> f32 {
        let pixel = |part: f32, size: usize| ((part * size as f32).max(0.0) as usize).min(size - 1);
        let z = BEFORE * self.place[pixel(y, self.h) * self.w + pixel(x, self.w)][2];
        BESIDE - z.log2() / BESIDE_SPREAD
    }

    /// How brightly a lamp of size `size` at `at` lights each surface, before anything casts a shadow.
    fn lit(&self, at: [f32; 3], size: f32) -> Vec<f32> {
        par_map(self.place.len(), |i| {
            let to = sub(at, self.place[i]);
            let far = dot(to, to);
            // A large lamp reaches a little round the edge of things.
            let wrap = (size / (2.0 * far.sqrt() + 1e-6)).min(0.35);
            let face = (dot(self.facing[i], unit(to)) + wrap) / (1.0 + wrap);
            face.max(0.0) / (far + size * size + 0.002)
        })
    }

    /// Whether something is in the way from `from`, along `to`, of a lamp at `at`, looked for at the
    /// fractions `steps` of the way.
    fn blocked(&self, at: [f32; 3], from: [f32; 3], to: [f32; 3], steps: &[f32]) -> bool {
        let (w, h) = (self.w, self.h);
        let focal = FOCAL * w.max(h) as f32;
        for &t in steps {
            let p = [from[0] + t * to[0], from[1] + t * to[1], from[2] + t * to[2]];
            if p[2] < 0.25 {
                return false;
            }
            let (x, y) = (p[0] * focal / p[2] + w as f32 / 2.0, p[1] * focal / p[2] + h as f32 / 2.0);
            if x < 0.0 || y < 0.0 || x >= w as f32 || y >= h as f32 {
                return false;
            }
            let i = y as usize * w + x as usize;
            let behind = p[2] - self.solid[i];
            if behind > 0.006 + 0.02 * t && behind < THICK {
                let to_lamp = sub(at, self.place[i].map(|c| c * self.solid[i] / self.place[i][2]));
                if behind < OPEN * dot(to_lamp, to_lamp).sqrt() {
                    return true;
                }
            }
        }
        false
    }

    /// How much of a lamp of size `size` at `at` each surface sees, 0 to 1, by walking from the
    /// surface to points on the lamp and looking for something in the way.
    fn seen(&self, at: [f32; 3], size: f32, lit: &[f32]) -> Vec<f32> {
        let (w, h) = (self.w, self.h);
        // Steps close together near the surface, where a shadow meets what casts it.
        let order = DITHER.map(|d| (d + 0.5) / 16.0);
        let steps = order.map(|o| std::array::from_fn::<f32, STEPS, _>(|k| ((k as f32 + o + 0.3) / STEPS as f32).powf(1.6)));
        let mut seen = vec![1.0f32; w * h];
        par_rows(&mut seen, w, 1, |y, row| {
            for (x, v) in row.iter_mut().enumerate() {
                let i = y * w + x;
                if lit[i] <= 0.0 {
                    continue;
                }
                let cell = (y % 4) * 4 + x % 4;
                let (order, steps) = (order[cell], &steps[cell]);
                let from = self.place[i];
                let hits = (0..RAYS).filter(|ray| {
                    // Points spread evenly over the lamp's disc (a sunflower spiral).
                    let (turn, out) = (2.399_963 * (*ray as f32 + order), size * ((*ray as f32 + 0.5) / RAYS as f32).sqrt());
                    let (sin, cos) = (turn + std::f32::consts::TAU * order).sin_cos();
                    let to = sub([at[0] + out * cos, at[1] + out * sin, at[2]], from);
                    self.blocked(at, from, to, steps)
                });
                *v = 1.0 - hits.count() as f32 / RAYS as f32;
            }
        });
        box_mean(&seen, w, h, 2)
    }

    /// The light of `lamps`, over `keep` (0 to 1) of the photo's own light.
    #[must_use]
    pub fn light(&self, lamps: &[Lamp], keep: f32) -> Light {
        let mut gain = vec![[0.0f32; 3]; self.w * self.h];
        for lamp in lamps.iter().filter(|l| l.power > 0.0) {
            let at = self.stand(lamp);
            let size = lamp.size.max(0.01);
            let lit = self.lit(at, size);
            let seen = self.seen(at, size, &lit);
            // Exposed for its best-lit surfaces, so a lamp doesn't go dark as it is moved away.
            let best = quantile(&mut lit.clone(), 0.92).max(1e-6);
            for (i, g) in gain.iter_mut().enumerate() {
                let v = lamp.power * LEVEL * lit[i] / best * seen[i] / self.old[i];
                *g = std::array::from_fn(|c| g[c] + v * lamp.color[c]);
            }
        }
        Light { w: self.w, h: self.h, fit: self.line_up(&gain), keep }
    }

    /// The straight-line fit of each colour of `gain` against the photo's brightness, as [`Light::fit`].
    fn line_up(&self, gain: &[[f32; 3]]) -> Vec<f32> {
        // All three colours are held back together, so a coloured lamp stays coloured on dark things.
        let held = |g: &[f32; 3]| MAX_GAIN / g[0].max(g[1]).max(g[2]).max(MAX_GAIN);
        let planes = par_map(3, |c| self.fit(&gain.iter().map(|g| g[c] * held(g)).collect::<Vec<_>>()));
        (0..self.w * self.h).flat_map(|i| planes.iter().flat_map(move |[slope, base]| [slope[i], base[i]])).collect()
    }

    /// `slope` and `base` of `v` as `slope × brightness + base` around each pixel.
    fn fit(&self, v: &[f32]) -> [Vec<f32>; 2] {
        let (w, h, r) = (self.w, self.h, radius(ALIGN, self.w, self.h));
        let mean = |v: &[f32]| box_mean(v, w, h, r);
        let g = &self.guide;
        let (mg, mgg) = (mean(g), mean(&g.iter().map(|g| g * g).collect::<Vec<_>>()));
        let (mv, mgv) = (mean(v), mean(&v.iter().zip(g).map(|(v, g)| v * g).collect::<Vec<_>>()));
        let slope: Vec<f32> = (0..w * h).map(|i| (mgv[i] - mg[i] * mv[i]) / (mgg[i] - mg[i] * mg[i] + 2e-3)).collect();
        let base: Vec<f32> = (0..w * h).map(|i| mv[i] - slope[i] * mg[i]).collect();
        [mean(&slope), mean(&base)]
    }
}

impl Light {
    /// Lights the straight RGBA pixels `px`, which cover `area` of a photo of `photo` pixels (width,
    /// height), sRGB-encoded unless `linear`. Alpha stays as it is.
    pub fn apply(&self, px: &mut [[f32; 4]], area: Rect, photo: (u32, u32), linear: bool) {
        let scale = (self.w as f32 / photo.0.max(1) as f32, self.h as f32 / photo.1.max(1) as f32);
        par_rows(px, area.width() as usize, 1, |row, line| {
            let y = ((area.y0 + row as i32) as f32 + 0.5) * scale.1 - 0.5;
            for (col, p) in line.iter_mut().enumerate() {
                if !p.iter().all(|v| v.is_finite()) {
                    continue;
                }
                let x = ((area.x0 + col as i32) as f32 + 0.5) * scale.0 - 0.5;
                let at = |c: usize| bilinear(&self.fit, self.w, self.h, 6, c, x, y);
                let was = [p[0], p[1], p[2]].map(|v| to_linear(v, linear));
                let bright = brightness(was);
                for (c, was) in was.into_iter().enumerate() {
                    let gain = (at(2 * c) * bright + at(2 * c + 1)).max(0.0);
                    let lit = roll_off(was * (self.keep + gain), was);
                    p[c] = if linear { lit } else { linear_to_srgb(lit) };
                }
            }
        });
    }
}

/// `v` eased towards white above the shoulder, or above `was` when the photo was already brighter.
fn roll_off(v: f32, was: f32) -> f32 {
    let knee = was.max(SHOULDER);
    if v <= knee || knee >= 1.0 {
        return v.min(knee.max(1.0));
    }
    let room = 1.0 - knee;
    knee + room * (1.0 - (-(v - knee) / room).exp())
}

#[cfg(test)]
#[path = "lamps_tests.rs"]
mod tests;
