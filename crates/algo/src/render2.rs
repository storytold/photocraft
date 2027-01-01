//! Procedural renderers of Filter › Render: Flame, Picture Frame and Tree.
//!
//! Each renderer turns its options into a list of anti-aliased vector
//! primitives ([`Prim`]: tapered capsules and shaded ellipses, blended
//! normally or additively). [`composite`] rasterizes the list over a surface
//! tile by tile (in parallel on native targets), in straight sRGB converted to
//! and from the surface's own colour model and depth, mixed by the selection.
//!
//! The shapes are our own designs (L-system-like recursive branching for
//! trees, turbulent flame strands, ornaments walked along the frame edge),
//! built from observation of what the options do, not from any reference
//! implementation.

use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba_into, to_rgba};
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Primitives and compositing
// ---------------------------------------------------------------------------

/// Geometry of a primitive (document pixel coordinates).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// A segment from `a` to `b` whose radius goes from `ra` to `rb`; colour goes `c0` → `c1` along it.
    Capsule { a: (f32, f32), b: (f32, f32), ra: f32, rb: f32 },
    /// An ellipse rotated by `angle` radians; colour goes `c0` (centre) → `c1` (rim).
    Ellipse { c: (f32, f32), rx: f32, ry: f32, angle: f32 },
}

/// One drawable primitive. Colours are straight sRGB RGBA (0–1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prim {
    pub shape: Shape,
    pub c0: [f32; 4],
    pub c1: [f32; 4],
    /// Edge softness in pixels (≥ 1 for anti-aliasing; larger for glows).
    pub soft: f32,
    pub blend: Blend,
}

/// How a primitive combines with what is under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Blend {
    /// Source over.
    #[default]
    Normal,
    /// Additive light (glows).
    Add,
    /// Per-channel maximum of the premultiplied values (overlapping strands don't build up).
    Lighten,
}

impl Prim {
    pub fn capsule(a: (f32, f32), b: (f32, f32), ra: f32, rb: f32, c0: [f32; 4], c1: [f32; 4]) -> Prim {
        Prim { shape: Shape::Capsule { a, b, ra, rb }, c0, c1, soft: 1.0, blend: Blend::Normal }
    }
    pub fn ellipse(c: (f32, f32), rx: f32, ry: f32, angle: f32, c0: [f32; 4], c1: [f32; 4]) -> Prim {
        Prim { shape: Shape::Ellipse { c, rx, ry, angle }, c0, c1, soft: 1.0, blend: Blend::Normal }
    }
    pub fn disc(c: (f32, f32), r: f32, col: [f32; 4]) -> Prim {
        Prim::ellipse(c, r, r, 0.0, col, col)
    }
    fn with_soft(mut self, s: f32) -> Prim {
        self.soft = s;
        self
    }
    fn additive(mut self) -> Prim {
        self.blend = Blend::Add;
        self
    }
    fn lighten(mut self) -> Prim {
        self.blend = Blend::Lighten;
        self
    }

    /// Pixel bounds this primitive can touch.
    pub fn bounds(&self) -> Rect {
        let s = self.soft.max(1.0) + 1.0;
        let (x0, y0, x1, y1) = self.extent();
        let (x0, y0, x1, y1) = (x0 - s, y0 - s, x1 + s, y1 + s);
        if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
            return Rect::EMPTY;
        }
        let cl = |v: f32| v.clamp(-1.0e8, 1.0e8) as i32;
        Rect::new(cl(x0.floor()), cl(y0.floor()), cl(x1.ceil()), cl(y1.ceil()))
    }

    /// The shape's left, top, right and bottom without its soft edge.
    fn extent(&self) -> (f32, f32, f32, f32) {
        match self.shape {
            Shape::Capsule { a, b, ra, rb } => {
                let r = ra.max(rb);
                (a.0.min(b.0) - r, a.1.min(b.1) - r, a.0.max(b.0) + r, a.1.max(b.1) + r)
            }
            Shape::Ellipse { c, rx, ry, angle } => {
                let (sn, cs) = angle.sin_cos();
                let ex = ((rx * cs).powi(2) + (ry * sn).powi(2)).sqrt();
                let ey = ((rx * sn).powi(2) + (ry * cs).powi(2)).sqrt();
                (c.0 - ex, c.1 - ey, c.0 + ex, c.1 + ey)
            }
        }
    }

    /// Scales the shape by `k` and moves the point `from` to `to`.
    fn place(&mut self, k: f32, from: (f32, f32), to: (f32, f32)) {
        let at = |p: (f32, f32)| (to.0 + (p.0 - from.0) * k, to.1 + (p.1 - from.1) * k);
        match &mut self.shape {
            Shape::Capsule { a, b, ra, rb } => {
                (*a, *b) = (at(*a), at(*b));
                (*ra, *rb) = (*ra * k, *rb * k);
            }
            Shape::Ellipse { c, rx, ry, .. } => {
                *c = at(*c);
                (*rx, *ry) = (*rx * k, *ry * k);
            }
        }
    }

    /// Coverage (0–1) and colour position (0–1) at a pixel centre.
    #[inline]
    fn eval(&self, x: f32, y: f32) -> (f32, f32) {
        let soft = self.soft.max(1.0);
        match self.shape {
            Shape::Capsule { a, b, ra, rb } => {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let l2 = dx * dx + dy * dy;
                let t = if l2 > 1e-9 { (((x - a.0) * dx + (y - a.1) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
                let (px, py) = (a.0 + dx * t - x, a.1 + dy * t - y);
                let d = (px * px + py * py).sqrt();
                let r = ra + (rb - ra) * t;
                // Hairlines thinner than a pixel fade instead of vanishing.
                let thin = (2.0 * r).clamp(0.0, 1.0);
                (((r.max(0.5) - d) / soft + 0.5).clamp(0.0, 1.0) * thin, t)
            }
            Shape::Ellipse { c, rx, ry, angle } => {
                let (s, co) = angle.sin_cos();
                let (dx, dy) = (x - c.0, y - c.1);
                let (u, v) = (dx * co + dy * s, -dx * s + dy * co);
                let (rx, ry) = (rx.max(0.05), ry.max(0.05));
                let e = ((u / rx).powi(2) + (v / ry).powi(2)).sqrt();
                let edge = (1.0 - e) * rx.min(ry);
                let thin = (2.0 * rx.min(ry)).clamp(0.0, 1.0);
                ((edge / soft + 0.5).clamp(0.0, 1.0) * thin, e.min(1.0))
            }
        }
    }
}

#[inline]
fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t, a[3] + (b[3] - a[3]) * t]
}

/// Rasterizes `prims` (in order) into a premultiplied RGBA buffer covering `t`.
fn raster_tile(prims: &[Prim], idx: &[u32], t: Rect) -> Vec<[f32; 4]> {
    let w = t.width() as usize;
    let mut buf = vec![[0.0f32; 4]; w * t.height() as usize];
    for &k in idx {
        let p = &prims[k as usize];
        let r = p.bounds().intersect(&t);
        if r.is_empty() {
            continue;
        }
        for y in r.y0..r.y1 {
            let row = (y - t.y0) as usize * w;
            for x in r.x0..r.x1 {
                let (cov, ct) = p.eval(x as f32 + 0.5, y as f32 + 0.5);
                if cov <= 0.0 {
                    continue;
                }
                let c = if p.c0 == p.c1 { p.c0 } else { lerp4(p.c0, p.c1, ct) };
                let a = (c[3] * cov).clamp(0.0, 1.0);
                if a <= 0.0 {
                    continue;
                }
                let d = &mut buf[row + (x - t.x0) as usize];
                match p.blend {
                    Blend::Add => {
                        d[0] += c[0] * a;
                        d[1] += c[1] * a;
                        d[2] += c[2] * a;
                        d[3] += a * (1.0 - d[3]);
                    }
                    Blend::Lighten => {
                        d[0] = d[0].max(c[0] * a);
                        d[1] = d[1].max(c[1] * a);
                        d[2] = d[2].max(c[2] * a);
                        d[3] = d[3].max(a);
                    }
                    Blend::Normal => {
                        let k = 1.0 - a;
                        d[0] = c[0] * a + d[0] * k;
                        d[1] = c[1] * a + d[1] * k;
                        d[2] = c[2] * a + d[2] * k;
                        d[3] = a + d[3] * k;
                    }
                }
            }
        }
    }
    buf
}

/// Size of the tiles [`composite`] works in.
const CTILE: i32 = 128;

/// Draws `prims` over `surface` inside `clip`, mixed by the selection coverage
/// (channel 0 of `selection`). Returns the bounds of what was drawn.
pub fn composite(surface: &mut Surface, prims: &[Prim], clip: Rect, selection: Option<&Surface>) -> Rect {
    let mut used = Rect::EMPTY;
    let bounds: Vec<Rect> = prims.iter().map(|p| p.bounds().intersect(&clip)).collect();
    for b in &bounds {
        if !b.is_empty() {
            used = if used.is_empty() { *b } else { used.union(b) };
        }
    }
    if used.is_empty() {
        return used;
    }
    // Bin primitives into tiles (order preserved within a tile).
    let tx0 = used.x0.div_euclid(CTILE);
    let ty0 = used.y0.div_euclid(CTILE);
    let tx1 = (used.x1 - 1).div_euclid(CTILE);
    let ty1 = (used.y1 - 1).div_euclid(CTILE);
    let (nx, ny) = ((tx1 - tx0 + 1) as usize, (ty1 - ty0 + 1) as usize);
    let mut bins: Vec<Vec<u32>> = vec![Vec::new(); nx * ny];
    for (k, b) in bounds.iter().enumerate() {
        if b.is_empty() {
            continue;
        }
        for ty in b.y0.div_euclid(CTILE)..=(b.y1 - 1).div_euclid(CTILE) {
            for tx in b.x0.div_euclid(CTILE)..=(b.x1 - 1).div_euclid(CTILE) {
                bins[(ty - ty0) as usize * nx + (tx - tx0) as usize].push(k as u32);
            }
        }
    }
    let fmt = surface.format();
    let n = fmt.channels();
    let jobs: Vec<(Rect, &Vec<u32>)> = bins
        .iter()
        .enumerate()
        .filter(|(_, b)| !b.is_empty())
        .map(|(i, b)| {
            let (tx, ty) = (tx0 + (i % nx) as i32, ty0 + (i / nx) as i32);
            (Rect::new(tx * CTILE, ty * CTILE, (tx + 1) * CTILE, (ty + 1) * CTILE).intersect(&clip), b)
        })
        .filter(|(r, _)| !r.is_empty())
        .collect();
    let src: &Surface = surface;
    let run = |(t, idx): &(Rect, &Vec<u32>)| -> (Rect, Vec<f32>) {
        let paint = raster_tile(prims, idx, *t);
        let mut data = src.read_region(*t);
        let sel = selection.map(|s| s.read_region(*t));
        let sn = selection.map_or(1, Surface::channels);
        let mut tmp = [0.0f32; 8];
        for (i, px) in data.chunks_exact_mut(n).enumerate() {
            let s = paint[i];
            let k = sel.as_ref().map_or(1.0, |v| v[i * sn].clamp(0.0, 1.0));
            let sa = s[3].clamp(0.0, 1.0) * k;
            if sa <= 0.0 {
                continue;
            }
            let inv = 1.0 / s[3].max(1e-6);
            let sc = [(s[0] * inv).clamp(0.0, 1.0), (s[1] * inv).clamp(0.0, 1.0), (s[2] * inv).clamp(0.0, 1.0)];
            let d = to_rgba(&fmt, px);
            let da = if fmt.alpha { d[3] } else { 1.0 };
            let oa = sa + da * (1.0 - sa);
            let mix = |sv: f32, dv: f32| if oa > 1e-7 { (sv * sa + dv * da * (1.0 - sa)) / oa } else { 0.0 };
            let o = [mix(sc[0], d[0]), mix(sc[1], d[1]), mix(sc[2], d[2]), oa];
            let m = from_rgba_into(&fmt, o, &mut tmp);
            px.copy_from_slice(&tmp[..m.min(n)]);
        }
        (*t, data)
    };
    #[cfg(not(target_arch = "wasm32"))]
    let results: Vec<(Rect, Vec<f32>)> = {
        use rayon::prelude::*;
        jobs.par_iter().map(run).collect()
    };
    #[cfg(target_arch = "wasm32")]
    let results: Vec<(Rect, Vec<f32>)> = jobs.iter().map(run).collect();
    for (t, data) in results {
        surface.write_region(t, &data);
    }
    used
}

// ---------------------------------------------------------------------------
// Randomness
// ---------------------------------------------------------------------------

/// Small deterministic PRNG (SplitMix64).
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    /// A generator whose sequence is fixed by `seed` and `salt`.
    pub fn new(seed: u32, salt: u64) -> Rng {
        Rng(((seed as u64) << 32) ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x2545_F491_4F6C_DD1D)
    }
    /// The next value of the SplitMix64 sequence.
    pub fn next_u64(&mut self) -> u64 {
        crate::photo_util::splitmix64(&mut self.0)
    }
    /// Uniform in [0, 1).
    pub fn f(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
    /// Uniform in [a, b).
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
    /// Uniform in [-1, 1).
    pub fn sym(&mut self) -> f32 {
        self.f() * 2.0 - 1.0
    }
}

/// Smooth 1-D value noise in [-1, 1].
fn noise1(x: f32, seed: u64) -> f32 {
    let h = |i: i64| -> f32 {
        let mut r = Rng((i as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93) ^ seed);
        r.sym()
    };
    let i = x.floor();
    let f = x - i;
    let i = i as i64;
    let t = f * f * (3.0 - 2.0 * f);
    h(i) + (h(i + 1) - h(i)) * t
}

/// Two octaves of [`noise1`].
fn fbm1(x: f32, seed: u64) -> f32 {
    (noise1(x, seed) + 0.5 * noise1(x * 2.13 + 7.1, seed ^ 0xA5A5)) / 1.5
}

// ---------------------------------------------------------------------------
// Polylines
// ---------------------------------------------------------------------------

/// A polyline parameterized by arc length.
struct Spine {
    pts: Vec<(f32, f32)>,
    cum: Vec<f32>,
}

impl Spine {
    fn new(pts: Vec<(f32, f32)>) -> Spine {
        let mut cum = vec![0.0];
        for w in pts.windows(2) {
            let l = ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
            cum.push(cum.last().copied().unwrap_or(0.0) + l);
        }
        Spine { pts, cum }
    }
    fn len(&self) -> f32 {
        self.cum.last().copied().unwrap_or(0.0)
    }
    /// Point and unit tangent at arc length `s`.
    fn at(&self, s: f32) -> ((f32, f32), (f32, f32)) {
        let n = self.pts.len();
        if n == 0 {
            return ((0.0, 0.0), (1.0, 0.0));
        }
        if n == 1 {
            return (self.pts[0], (0.0, -1.0));
        }
        let s = s.clamp(0.0, self.len());
        let k = match self.cum.binary_search_by(|v| v.partial_cmp(&s).unwrap_or(std::cmp::Ordering::Less)) {
            Ok(i) => i.min(n - 2),
            Err(i) => i.saturating_sub(1).min(n - 2),
        };
        let (a, b) = (self.pts[k], self.pts[k + 1]);
        let seg = (self.cum[k + 1] - self.cum[k]).max(1e-6);
        let t = ((s - self.cum[k]) / seg).clamp(0.0, 1.0);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = (dx * dx + dy * dy).sqrt().max(1e-6);
        ((a.0 + dx * t, a.1 + dy * t), (dx / l, dy / l))
    }

    /// Indices of interior vertices to keep so that the polyline through them strays at
    /// most `tol` from the whole polyline (Douglas–Peucker). At most `max` are returned,
    /// the ones that matter most first, so a path with very many bends stays bounded.
    fn significant_vertices(&self, tol: f32, max: usize) -> Vec<usize> {
        let dist = |p: (f32, f32), a: (f32, f32), b: (f32, f32)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let l2 = dx * dx + dy * dy;
            let t = if l2 > 1e-12 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
            ((a.0 + dx * t - p.0).powi(2) + (a.1 + dy * t - p.1).powi(2)).sqrt()
        };
        // The farthest vertex strictly between `lo` and `hi`, as (distance bits, lo, hi, index).
        let farthest = |lo: usize, hi: usize| {
            let mut best = (0.0f32, lo);
            for k in lo + 1..hi {
                let d = dist(self.pts[k], self.pts[lo], self.pts[hi]);
                if d.is_finite() && d > best.0 {
                    best = (d, k);
                }
            }
            (best.0.to_bits(), lo, hi, best.1)
        };
        let mut kept = Vec::new();
        if self.pts.len() < 3 {
            return kept;
        }
        // Non-negative floats order like their bit patterns.
        let mut heap = std::collections::BinaryHeap::new();
        heap.push(farthest(0, self.pts.len() - 1));
        while let Some((bits, lo, hi, k)) = heap.pop() {
            if kept.len() >= max || f32::from_bits(bits) <= tol {
                break;
            }
            kept.push(k);
            heap.push(farthest(lo, k));
            heap.push(farthest(k, hi));
        }
        kept.sort_unstable();
        kept
    }
}

// ---------------------------------------------------------------------------
// Flame
// ---------------------------------------------------------------------------

/// Flame placement (Photoshop's six flame types).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum FlameType {
    /// One flame whose spine is the path (path start = flame base).
    #[default]
    OneFlameAlongPath,
    /// Flames at `interval` along the path, following its bends.
    MultipleFlamesAlongPath,
    /// Flames at `interval` along the path, rising from its left side, turned by `angle`.
    MultipleFlamesPathDirections,
    /// Flames at `interval` along the path, leaning by different angles, turned by `angle`.
    #[serde(alias = "multipleFlamesVariousLength")]
    MultipleFlamesVariousAngle,
    /// One smooth, tapering candle flame along each subpath.
    CandleLight,
    /// Flames at `interval` along the path, all pointing at `angle`.
    MultipleFlamesOneDirection,
}

/// Overall motion of the flame lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum FlameStyle {
    #[default]
    Normal,
    Violent,
    Flat,
}

/// How the flame lines converge towards the tip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum FlameShape {
    #[default]
    Parallel,
    ToCenter,
    Spread,
    Oval,
    Pointed,
}

/// Flame options (Photoshop's Flame dialog, Basic + Advanced).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlameSpec {
    pub flame_type: FlameType,
    /// Flame length in px (1–1000).
    pub length: f32,
    pub randomize_length: bool,
    /// Flame width in px (1–1000).
    pub width: f32,
    /// Clockwise turn in degrees (0 = up for one-direction, 0 = path-relative for path-directed and various-angle).
    pub angle: f32,
    /// Spacing between flames along the path in px (1–1000).
    pub interval: f32,
    /// Spread the flames evenly so a closed path loops seamlessly.
    pub adjust_interval_for_loops: bool,
    /// `Some` = custom flame colour; `None` = natural flame colours.
    pub color: Option<[f32; 4]>,
    /// 0–100.
    pub turbulent: f32,
    /// 0–100.
    pub jag: f32,
    /// 0–100 %.
    pub opacity: f32,
    /// Flame lines (complexity) 1–100.
    pub flame_lines: f32,
    /// 0–100: how unevenly the lines start along the flame.
    pub flame_bottom_alignment: f32,
    pub flame_style: FlameStyle,
    pub flame_shape: FlameShape,
    pub randomize_shapes: bool,
    /// 0–100: arrangement seed.
    pub seed: u32,
    /// 0 (draft) … 4 (fine): segments per flame line.
    pub quality: u32,
}

impl Default for FlameSpec {
    fn default() -> Self {
        FlameSpec {
            flame_type: FlameType::OneFlameAlongPath,
            length: 150.0,
            randomize_length: false,
            width: 40.0,
            angle: 0.0,
            interval: 60.0,
            adjust_interval_for_loops: true,
            color: None,
            turbulent: 25.0,
            jag: 25.0,
            opacity: 75.0,
            flame_lines: 20.0,
            flame_bottom_alignment: 20.0,
            flame_style: FlameStyle::Normal,
            flame_shape: FlameShape::Parallel,
            randomize_shapes: false,
            seed: 0,
            quality: 2,
        }
    }
}

/// Natural flame colour at position `t` along the flame (0 = base, 1 = tip).
fn flame_colour(t: f32, custom: Option<[f32; 4]>) -> [f32; 4] {
    let a = (1.0 - t).powf(0.7) * 0.9 + 0.1 * (1.0 - t);
    match custom {
        Some(c) => {
            // Hot near-white core → the colour → a darker rim.
            let core = [c[0] * 0.4 + 0.6, c[1] * 0.4 + 0.6, c[2] * 0.4 + 0.6];
            let rim = [c[0] * 0.6, c[1] * 0.6, c[2] * 0.6];
            let k = t.clamp(0.0, 1.0);
            let rgb = if k < 0.35 {
                let u = k / 0.35;
                [core[0] + (c[0] - core[0]) * u, core[1] + (c[1] - core[1]) * u, core[2] + (c[2] - core[2]) * u]
            } else {
                let u = (k - 0.35) / 0.65;
                [c[0] + (rim[0] - c[0]) * u, c[1] + (rim[1] - c[1]) * u, c[2] + (rim[2] - c[2]) * u]
            };
            [rgb[0], rgb[1], rgb[2], a * c[3]]
        }
        None => {
            const STOPS: [(f32, [f32; 3]); 5] =
                [(0.0, [1.0, 0.98, 0.85]), (0.2, [1.0, 0.86, 0.35]), (0.45, [1.0, 0.55, 0.08]), (0.75, [0.9, 0.25, 0.02]), (1.0, [0.6, 0.08, 0.0])];
            let k = t.clamp(0.0, 1.0);
            let mut rgb = STOPS[4].1;
            for w in STOPS.windows(2) {
                if k <= w[1].0 {
                    let u = (k - w[0].0) / (w[1].0 - w[0].0);
                    rgb = [w[0].1[0] + (w[1].1[0] - w[0].1[0]) * u, w[0].1[1] + (w[1].1[1] - w[0].1[1]) * u, w[0].1[2] + (w[1].1[2] - w[0].1[2]) * u];
                    break;
                }
            }
            [rgb[0], rgb[1], rgb[2], a]
        }
    }
}

/// One flame: its spine (base → tip), how wide it is, and its random stream.
fn draw_flame(out: &mut Vec<Prim>, spine: &Spine, width: f32, spec: &FlameSpec, rng: &mut Rng) {
    let len = spine.len();
    if len < 1.0 {
        return;
    }
    let lines = (spec.flame_lines.clamp(1.0, 100.0) * 0.6 + 3.0).round() as usize;
    let segs = [6usize, 10, 16, 24, 36][spec.quality.min(4) as usize].max((len / 12.0) as usize).min(160);
    let (mut turb, mut jag) = (spec.turbulent.clamp(0.0, 100.0) / 100.0, spec.jag.clamp(0.0, 100.0) / 100.0);
    match spec.flame_style {
        FlameStyle::Violent => {
            turb = (turb * 1.8 + 0.2).min(2.0);
            jag = (jag * 1.8 + 0.15).min(2.0);
        }
        FlameStyle::Flat => {
            turb *= 0.35;
            jag *= 0.35;
        }
        FlameStyle::Normal => {}
    }
    let shape = if spec.randomize_shapes {
        [FlameShape::Parallel, FlameShape::ToCenter, FlameShape::Spread, FlameShape::Oval, FlameShape::Pointed][(rng.next_u64() % 5) as usize]
    } else {
        spec.flame_shape
    };
    let opacity = spec.opacity.clamp(0.0, 100.0) / 100.0;
    let half = width.max(1.0) / 2.0;
    let seed = rng.next_u64();
    // The whole flame sways; each line adds its own flicker on top.
    let sway = |u: f32| turb * half * 1.6 * fbm1(u * 1.7, seed ^ 0x5A5A) * u.powf(1.4);
    // A soft additive body glow along the spine.
    for k in 0..6 {
        let u = k as f32 / 6.0 * 0.75 + 0.05;
        let ((px, py), (dx, dy)) = spine.at(u * len);
        let o = sway(u);
        let c = flame_colour(u, spec.color);
        let r = half * (1.25 - u) + 2.0;
        out.push(
            Prim::ellipse((px - dy * o, py + dx * o), r, r * 1.2, dy.atan2(dx), [c[0], c[1], c[2], 0.16 * opacity], [c[0], c[1] * 0.6, c[2] * 0.3, 0.0])
                .with_soft(r.max(2.0))
                .additive(),
        );
    }
    let line_r = (half / lines as f32 * 2.2).clamp(0.8, 10.0);
    for li in 0..lines {
        let lane = if lines == 1 { 0.0 } else { li as f32 / (lines - 1) as f32 * 2.0 - 1.0 };
        let lseed = seed ^ (li as u64).wrapping_mul(0x51_7CC1_B727_220A);
        let start = (spec.flame_bottom_alignment.clamp(0.0, 100.0) / 100.0) * rng.f() * 0.4;
        // Outer lines are shorter, giving the flame its tongue shape.
        let reach = (1.0 - 0.55 * lane.abs().powf(1.5)) * rng.range(0.7, 1.0);
        let end = (start + reach * (1.0 - start)).clamp(start + 0.05, 1.0);
        let lr = line_r * rng.range(0.6, 1.3);
        let mut prev: Option<((f32, f32), f32, f32)> = None;
        for k in 0..=segs {
            let u = start + (end - start) * k as f32 / segs as f32;
            let s = u * len;
            let ((px, py), (dx, dy)) = spine.at(s);
            let (nx, ny) = (-dy, dx);
            let spread = match shape {
                FlameShape::Parallel => 1.0 - 0.6 * u,
                FlameShape::ToCenter => 1.0 - u,
                FlameShape::Spread => 1.0 + u,
                FlameShape::Oval => (std::f32::consts::PI * (0.15 + 0.85 * u)).sin() * 1.3,
                FlameShape::Pointed => (1.0 - u).powi(2),
            };
            let flick = turb * half * 0.5 * fbm1(s / (len * 0.2 + 6.0) + li as f32 * 0.37, lseed) * u + jag * half * 0.25 * noise1(s / 5.0, lseed ^ 0x77) * u;
            let off = lane * half * spread + sway(u) + flick;
            let p = (px + nx * off, py + ny * off);
            let r = lr * (1.0 - u * 0.75);
            // Lines fade out towards their own tip.
            let fade_t = ((u - start) / (end - start).max(1e-3)).clamp(0.0, 1.0);
            if let Some((q, rq, uq)) = prev {
                // Fade in over the first tenth (a soft base) and out towards the line's tip.
                let f = |c: [f32; 4], uu: f32, t: f32| {
                    let coverage = (opacity * c[3] * (1.0 - t.powi(3))).clamp(0.0, 1.0);
                    // Approximate accumulated coverage within a tongue before Lighten combines the strands.
                    let body = 1.0 - (1.0 - coverage).powi(12);
                    let base = ((uu - start) / 0.08).clamp(0.0, 1.0).sqrt();
                    [c[0], c[1], c[2], body * base * (1.0 - uu).max(0.0).sqrt()]
                };
                out.push(
                    Prim::capsule(q, p, rq, r, f(flame_colour(uq, spec.color), uq, fade_t), f(flame_colour(u, spec.color), u, fade_t))
                        .with_soft(1.0 + lr * 0.6)
                        .lighten(),
                );
            }
            prev = Some((p, r, u));
        }
    }
}

/// The most vertices a section that wraps round a loop may hold.
const MAX_SECTION_VERTICES: usize = 4096;

/// The section of `spine` from arc length `s` for a length `l`, keeping the vertices in between.
/// An open path stops at its end. A `closed` loop wraps past its end back to its start
/// (by the arc length's remainder after dividing by the loop's length) for at most 64 laps, so
/// a section keeps its full length. Once the section holds [`MAX_SECTION_VERTICES`] vertices,
/// the later laps add no more and it ends at the last vertex kept.
fn path_section(spine: &Spine, s: f32, l: f32, closed: bool) -> Spine {
    let total = spine.len();
    let (x, y) = spine.at(s).0;
    let end = s + l;
    let mut pts = vec![(x, y)];
    let mut lap = 0usize;
    loop {
        let base = lap as f32 * total;
        let lap_from = if lap == 0 { s } else { 0.0 };
        let lap_end = (end - base).min(total);
        let first = spine.cum.partition_point(|&d| d <= lap_from);
        let last = spine.cum.partition_point(|&d| d < lap_end);
        // After the first lap, keep to the vertex budget and stop at the last vertex kept
        // rather than drawing across the ones left out.
        let room = if lap == 0 { usize::MAX } else { MAX_SECTION_VERTICES.saturating_sub(pts.len()) };
        let inner = last.saturating_sub(first);
        if inner + 1 > room {
            pts.extend_from_slice(&spine.pts[first..first + room.min(inner)]);
            break;
        }
        if first < last {
            pts.extend_from_slice(&spine.pts[first..last]);
        }
        pts.push(spine.at(lap_end).0);
        lap += 1;
        if !closed || end - base <= total || lap >= 64 || pts.len() >= MAX_SECTION_VERTICES {
            break;
        }
    }
    Spine::new(pts)
}

/// Builds flame primitives. `paths` are flattened polylines in document pixels.
pub fn flame(spec: &FlameSpec, paths: &[Vec<(f32, f32)>]) -> Vec<Prim> {
    let mut out = Vec::new();
    let mut rng = Rng::new(spec.seed, 0xF1A3);
    let length = spec.length.clamp(1.0, 1000.0);
    let width = spec.width.clamp(1.0, 1000.0);
    let interval = spec.interval.clamp(1.0, 1000.0);
    for path in paths.iter().filter(|p| !p.is_empty()) {
        let spine = Spine::new(path.clone());
        let total = spine.len();
        match spec.flame_type {
            FlameType::OneFlameAlongPath if path.len() >= 2 && total >= 1.0 => draw_flame(&mut out, &spine, width, spec, &mut rng),
            FlameType::CandleLight => {
                // A lone point (including the no-path default) supplies just the base.
                let spine = if total >= 1.0 {
                    spine
                } else {
                    let base = path[0];
                    Spine::new(vec![base, (base.0, base.1 - width * 3.0)])
                };
                let steps = ((spine.len() / 6.0).ceil() as usize).clamp(8, 160);
                let opacity = spec.opacity.clamp(0.0, 100.0) / 100.0;
                let turb = spec.turbulent.clamp(0.0, 100.0) / 100.0;
                let turb = match spec.flame_style {
                    FlameStyle::Violent => (turb * 1.8 + 0.2).min(2.0),
                    FlameStyle::Flat => turb * 0.35,
                    FlameStyle::Normal => turb,
                };
                let sway = width * 0.1 * turb;
                let phase = rng.f() * std::f32::consts::TAU;
                // Evenly spaced samples, plus up to `MAX_BENDS` significant vertices, the most
                // significant first, selected with a half-pixel tolerance. The fixed budget
                // bounds the work on paths with many bends, but the tolerance is not
                // guaranteed once the budget is used up.
                const MAX_BENDS: usize = 128;
                let len = spine.len();
                let corners: Vec<f32> = spine
                    .significant_vertices(0.5, MAX_BENDS)
                    .into_iter()
                    .filter(|&k| spine.cum[k] > 0.5 && spine.cum[k] < len - 0.5)
                    .map(|k| spine.cum[k] / len)
                    .collect();
                let mut us: Vec<f32> = (0..=steps)
                    .map(|i| i as f32 / steps as f32)
                    .filter(|u| *u == 0.0 || *u == 1.0 || corners.iter().all(|c| ((c - u) * len).abs() >= 0.5))
                    .chain(corners.iter().copied())
                    .collect();
                us.sort_by(f32::total_cmp);
                let sample = |u: f32| {
                    let ((x, y), (dx, dy)) = spine.at(u * len);
                    let offset = sway * u * (phase + u * std::f32::consts::TAU * 2.0).sin();
                    let radius = width * 0.5 * (1.0 - u);
                    let mut color = flame_colour(u, spec.color);
                    color[3] *= opacity;
                    ((x - dy * offset, y + dx * offset), radius, color)
                };
                // A single continuous taper, with no overlapping tongues or bright joints.
                let (mut a, mut ra, mut ca) = sample(us[0]);
                for &u in &us[1..] {
                    let (b, rb, cb) = sample(u);
                    out.push(Prim::capsule(a, b, ra, rb, ca, cb).with_soft(width * 0.15).lighten());
                    (a, ra, ca) = (b, rb, cb);
                }
            }
            FlameType::OneFlameAlongPath => {
                // The single-point fallback rises straight up from the start.
                let base = path[0];
                let h = length.min(400.0);
                let candle = Spine::new(vec![base, (base.0, base.1 - h)]);
                let c = FlameSpec { flame_shape: FlameShape::Oval, turbulent: spec.turbulent * 0.3, jag: spec.jag * 0.2, ..spec.clone() };
                draw_flame(&mut out, &candle, (width * 0.6).max(4.0), &c, &mut rng);
                let core = flame_colour(0.05, spec.color);
                out.push(
                    Prim::ellipse(
                        (base.0, base.1 - h * 0.28),
                        (width * 0.12).max(1.5),
                        h * 0.22,
                        0.0,
                        [core[0], core[1], core[2], 0.9 * spec.opacity.clamp(0.0, 100.0) / 100.0],
                        [core[0], core[1], core[2], 0.0],
                    )
                    .with_soft(2.0)
                    .additive(),
                );
            }
            _ => {
                let closed = path.len() > 2 && {
                    let (a, b) = (path[0], path[path.len() - 1]);
                    (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0
                };
                // A path drawn as a loop repeats its first point exactly, so wrapping needs an
                // exact match; the 1 px tolerance above only decides how the starts are spaced.
                let wraps = path.len() > 2 && path[0] == path[path.len() - 1];
                let count = if spec.adjust_interval_for_loops && closed {
                    let c = (total / interval).round();
                    if c.is_finite() && c > 1.0 { (c as usize).min(2048) } else { 1 }
                } else {
                    let c = (total / interval).floor();
                    if c.is_finite() && c >= 0.0 { (c as usize).saturating_add(1).min(2048) } else { 1 }
                };
                let step = if spec.adjust_interval_for_loops && closed { total / count as f32 } else { interval };
                for k in 0..count {
                    if out.len() >= 65536 {
                        break;
                    }
                    let s = k as f32 * step;
                    // Without interval adjustment a loop gets a start at its end, the same
                    // place as its first; a wrapping Along Path flame there would repeat it.
                    if wraps && spec.flame_type == FlameType::MultipleFlamesAlongPath && k > 0 && total - s < 0.5 * step.min(1.0) {
                        continue;
                    }
                    let ((x, y), (dx, dy)) = spine.at(s);
                    let l = if spec.randomize_length { length * rng.range(0.6, 1.2) } else { length };
                    let fl = if spec.flame_type == FlameType::MultipleFlamesAlongPath && total >= 1.0 {
                        // Keep the vertices between the base and tip so the flame follows
                        // a bend instead of continuing along the initial tangent.
                        // A closed loop has no visible end, so the flame carries on past the
                        // start and keeps its full length; an open path stops at its end.
                        path_section(&spine, s, l, wraps)
                    } else {
                        let dir = match spec.flame_type {
                            FlameType::MultipleFlamesOneDirection => {
                                let a = spec.angle.to_radians();
                                (a.sin(), -a.cos())
                            }
                            _ => {
                                // Left of the path direction (up for a left-to-right path). Path
                                // Directions and Various Angle turn it clockwise by `angle` and
                                // Various Angle adds a per-flame lean; the Along Path fallback for a
                                // path shorter than 1 px keeps the plain direction.
                                let lean = if spec.flame_type == FlameType::MultipleFlamesVariousAngle { rng.range(-35.0, 35.0) } else { 0.0 };
                                let turns = matches!(spec.flame_type, FlameType::MultipleFlamesPathDirections | FlameType::MultipleFlamesVariousAngle);
                                let a = if turns { (spec.angle + lean).to_radians() } else { 0.0 };
                                if a == 0.0 {
                                    (dy, -dx)
                                } else {
                                    let (s, c) = a.sin_cos();
                                    (dy * c + dx * s, dy * s - dx * c)
                                }
                            }
                        };
                        Spine::new(vec![(x, y), (x + dir.0 * l, y + dir.1 * l)])
                    };
                    draw_flame(&mut out, &fl, width, spec, &mut rng);
                }
            }
        }
    }
    out
}

/// The path Flame uses when the document has none: a gentle arc across the lower part of the canvas.
pub fn default_flame_path(canvas: Rect) -> Vec<(f32, f32)> {
    let (w, h) = (canvas.width() as f32, canvas.height() as f32);
    (0..=32)
        .map(|k| {
            let t = k as f32 / 32.0;
            (canvas.x0 as f32 + w * (0.15 + 0.7 * t), canvas.y0 as f32 + h * (0.8 - 0.08 * (std::f32::consts::PI * t).sin()))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Tree
// ---------------------------------------------------------------------------

/// Leaf form of a tree type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leaf {
    None,
    Round,
    Oval,
    Needle,
    Heart,
    Blossom,
    Long,
    Frond,
}

/// Branch architecture of a tree type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Habit {
    /// Recursive branching (deciduous trees).
    Branching,
    /// A dominant stem with whorls of side branches (conifers).
    Conifer,
    /// A tall trunk crowned with fronds.
    Palm,
    /// Several straight jointed stalks.
    Bamboo,
}

/// One base tree type.
struct TreeKind {
    name: &'static str,
    habit: Habit,
    levels: u32,
    children: u32,
    /// Branch spread (degrees from the parent).
    spread: f32,
    /// Child / parent length ratio.
    ratio: f32,
    /// Trunk share of the total height.
    trunk: f32,
    /// Downward bend per unit length at deep levels (willow > 0, upright < 0).
    droop: f32,
    /// Random bend.
    wiggle: f32,
    /// Trunk radius as a fraction of the height.
    thick: f32,
    leaf: Leaf,
    leaf_col: [f32; 3],
    bark: [f32; 3],
    /// Fruit or blossom accent dots.
    accent: Option<[f32; 3]>,
}

#[allow(clippy::too_many_arguments)]
const fn tk(
    name: &'static str,
    habit: Habit,
    levels: u32,
    children: u32,
    spread: f32,
    ratio: f32,
    trunk: f32,
    droop: f32,
    wiggle: f32,
    thick: f32,
    leaf: Leaf,
    leaf_col: [f32; 3],
    bark: [f32; 3],
    accent: Option<[f32; 3]>,
) -> TreeKind {
    TreeKind { name, habit, levels, children, spread, ratio, trunk, droop, wiggle, thick, leaf, leaf_col, bark, accent }
}

const BROWN: [f32; 3] = [0.36, 0.25, 0.16];
const GREY_BARK: [f32; 3] = [0.45, 0.42, 0.38];
const GREEN: [f32; 3] = [0.24, 0.52, 0.16];
const DARK_GREEN: [f32; 3] = [0.12, 0.36, 0.14];

/// The base tree types (index = `baseTreeType` − 1).
const TREES: [TreeKind; 34] = [
    tk("Oak", Habit::Branching, 5, 3, 28.0, 0.74, 0.16, 0.05, 0.25, 0.035, Leaf::Round, GREEN, BROWN, None),
    tk("Maple", Habit::Branching, 5, 3, 34.0, 0.74, 0.32, 0.0, 0.25, 0.03, Leaf::Heart, [0.3, 0.55, 0.15], BROWN, None),
    tk("Pine", Habit::Conifer, 3, 2, 70.0, 0.5, 0.15, 0.25, 0.1, 0.025, Leaf::Needle, DARK_GREEN, BROWN, None),
    tk("Palm", Habit::Palm, 1, 9, 0.0, 0.0, 0.85, 0.0, 0.15, 0.022, Leaf::Frond, [0.25, 0.5, 0.18], [0.55, 0.45, 0.32], None),
    tk("Birch", Habit::Branching, 5, 2, 28.0, 0.75, 0.4, 0.1, 0.3, 0.02, Leaf::Oval, [0.45, 0.65, 0.2], [0.88, 0.86, 0.82], None),
    tk("Weeping Willow", Habit::Branching, 5, 3, 40.0, 0.78, 0.3, 0.9, 0.2, 0.035, Leaf::Long, [0.45, 0.62, 0.22], GREY_BARK, None),
    tk("Cherry Blossom", Habit::Branching, 5, 3, 42.0, 0.7, 0.3, 0.0, 0.45, 0.03, Leaf::Blossom, [0.98, 0.75, 0.82], [0.3, 0.2, 0.17], None),
    tk("Bamboo", Habit::Bamboo, 1, 5, 6.0, 0.0, 1.0, 0.0, 0.05, 0.012, Leaf::Long, [0.35, 0.6, 0.2], [0.55, 0.65, 0.3], None),
    tk("Cypress", Habit::Branching, 5, 3, 10.0, 0.8, 0.1, -0.1, 0.1, 0.02, Leaf::Needle, DARK_GREEN, BROWN, None),
    tk("Baobab", Habit::Branching, 3, 4, 50.0, 0.55, 0.65, 0.0, 0.3, 0.09, Leaf::Round, [0.35, 0.55, 0.2], [0.55, 0.47, 0.4], None),
    tk("Ginkgo", Habit::Branching, 4, 3, 30.0, 0.72, 0.35, 0.0, 0.2, 0.025, Leaf::Heart, [0.75, 0.75, 0.2], GREY_BARK, None),
    tk("Spruce", Habit::Conifer, 3, 2, 80.0, 0.45, 0.1, 0.45, 0.08, 0.025, Leaf::Needle, [0.1, 0.3, 0.2], BROWN, None),
    tk("Bare Winter Tree", Habit::Branching, 6, 2, 34.0, 0.74, 0.3, 0.05, 0.35, 0.03, Leaf::None, GREEN, [0.3, 0.25, 0.22], None),
    tk("Apple", Habit::Branching, 5, 3, 46.0, 0.68, 0.3, 0.1, 0.4, 0.03, Leaf::Round, GREEN, BROWN, Some([0.85, 0.1, 0.1])),
    tk("Acacia", Habit::Branching, 4, 3, 55.0, 0.75, 0.45, -0.25, 0.25, 0.03, Leaf::Round, [0.35, 0.5, 0.18], BROWN, None),
    tk("Poplar", Habit::Branching, 5, 3, 12.0, 0.8, 0.15, -0.15, 0.1, 0.025, Leaf::Oval, [0.3, 0.55, 0.15], GREY_BARK, None),
    tk("Elm", Habit::Branching, 5, 2, 24.0, 0.8, 0.3, 0.15, 0.25, 0.032, Leaf::Oval, GREEN, BROWN, None),
    tk("Magnolia", Habit::Branching, 4, 3, 40.0, 0.7, 0.3, 0.0, 0.3, 0.03, Leaf::Blossom, [0.98, 0.9, 0.92], [0.35, 0.28, 0.25], Some([0.85, 0.5, 0.65])),
    tk("Banana", Habit::Palm, 1, 7, 0.0, 0.0, 0.6, 0.0, 0.05, 0.04, Leaf::Frond, [0.45, 0.7, 0.2], [0.5, 0.6, 0.3], None),
    tk("Bonsai", Habit::Branching, 4, 3, 60.0, 0.6, 0.45, 0.2, 0.7, 0.05, Leaf::Round, DARK_GREEN, [0.4, 0.3, 0.22], None),
    tk("Jacaranda", Habit::Branching, 5, 3, 44.0, 0.72, 0.3, 0.0, 0.35, 0.03, Leaf::Blossom, [0.6, 0.45, 0.85], BROWN, None),
    tk("Autumn Maple", Habit::Branching, 5, 3, 34.0, 0.74, 0.32, 0.0, 0.25, 0.03, Leaf::Heart, [0.85, 0.3, 0.1], BROWN, None),
    tk("Golden Autumn", Habit::Branching, 5, 3, 36.0, 0.72, 0.33, 0.05, 0.3, 0.03, Leaf::Round, [0.9, 0.7, 0.15], BROWN, None),
    tk("Olive", Habit::Branching, 4, 3, 48.0, 0.68, 0.35, 0.1, 0.6, 0.04, Leaf::Long, [0.5, 0.58, 0.42], GREY_BARK, Some([0.25, 0.28, 0.12])),
    tk("Fir", Habit::Conifer, 3, 2, 75.0, 0.5, 0.12, 0.15, 0.05, 0.025, Leaf::Needle, [0.12, 0.38, 0.22], BROWN, None),
    tk("Cedar", Habit::Conifer, 3, 3, 88.0, 0.6, 0.2, 0.0, 0.15, 0.03, Leaf::Needle, [0.2, 0.4, 0.25], BROWN, None),
    tk("Lemon", Habit::Branching, 4, 3, 45.0, 0.68, 0.3, 0.05, 0.35, 0.03, Leaf::Oval, DARK_GREEN, BROWN, Some([0.98, 0.88, 0.15])),
    tk("Wisteria", Habit::Branching, 5, 3, 45.0, 0.72, 0.3, 0.7, 0.3, 0.03, Leaf::Blossom, [0.7, 0.55, 0.9], [0.35, 0.3, 0.27], None),
    tk("Young Sapling", Habit::Branching, 3, 2, 30.0, 0.7, 0.45, 0.0, 0.2, 0.015, Leaf::Oval, [0.4, 0.7, 0.2], [0.45, 0.35, 0.22], None),
    tk("Dead Tree", Habit::Branching, 5, 2, 45.0, 0.68, 0.4, 0.1, 0.8, 0.035, Leaf::None, GREEN, [0.32, 0.29, 0.26], None),
    tk("Coconut Palm", Habit::Palm, 1, 11, 0.0, 0.0, 0.88, 0.0, 0.35, 0.018, Leaf::Frond, [0.3, 0.55, 0.15], [0.6, 0.5, 0.36], Some([0.4, 0.3, 0.15])),
    tk("Shrub", Habit::Branching, 4, 4, 55.0, 0.7, 0.05, 0.0, 0.35, 0.02, Leaf::Round, GREEN, BROWN, None),
    tk("Plum Blossom", Habit::Branching, 5, 2, 48.0, 0.7, 0.3, 0.1, 0.6, 0.03, Leaf::Blossom, [0.95, 0.6, 0.7], [0.25, 0.18, 0.15], None),
    tk("Cloud Pine", Habit::Branching, 4, 3, 70.0, 0.65, 0.35, 0.2, 0.5, 0.035, Leaf::Needle, [0.15, 0.4, 0.2], [0.35, 0.27, 0.2], None),
];

/// Names of the base tree types (1-based `baseTreeType` = index + 1).
pub fn tree_type_names() -> Vec<&'static str> {
    TREES.iter().map(|t| t.name).collect()
}

/// Number of selectable leaf shapes for `TreeSpec::leaves_type` (1-based: `1..=LEAF_TYPES`).
pub const LEAF_TYPES: u32 = 16;

/// Rotates a local `(x, y)` offset by `ang` radians around `p`.
fn leaf_pt(p: (f32, f32), ang: f32, lx: f32, ly: f32) -> (f32, f32) {
    let (sn, cs) = ang.sin_cos();
    (p.0 + lx * cs - ly * sn, p.1 + lx * sn + ly * cs)
}

/// Builds a radiating fan of tapered leaf lobes around `p`.
fn leaf_fan(p: (f32, f32), s: f32, ang: f32, lobes: &[(f32, f32, f32, f32)], colors: ([f32; 4], [f32; 4])) -> Vec<Prim> {
    lobes
        .iter()
        .map(|&(da, dist, rx, ry)| {
            let a = ang + da;
            let c = (p.0 + a.cos() * dist * s, p.1 + a.sin() * dist * s);
            Prim::ellipse(c, rx * s, ry * s, a, colors.0, colors.1)
        })
        .collect()
}

/// Builds leaf shapes `1..=8` (round cluster, lance, maple, heart, needle tuft, clover, pinnate fern, ginkgo fan).
fn leaf_type_low(kind: u32, p: (f32, f32), s: f32, ang: f32, c0: [f32; 4], c1: [f32; 4]) -> Vec<Prim> {
    match kind {
        // 1: Dense, rounder cluster (visibly fuller and rounder than Oak's default single ellipse).
        1 => vec![
            Prim::ellipse(leaf_pt(p, ang, -0.35 * s, -0.45 * s), s * 0.85, s * 0.82, ang, c1, c1),
            Prim::ellipse(leaf_pt(p, ang, 0.35 * s, 0.45 * s), s * 0.85, s * 0.82, ang, c0, c1),
            Prim::ellipse(p, s * 0.98, s * 0.96, ang, c0, c1),
        ],
        // 2: Pointed lance blade with midrib tip.
        2 => vec![
            Prim::ellipse(p, s * 1.45, s * 0.42, ang, c0, c1),
            Prim::capsule(leaf_pt(p, ang, -1.2 * s, 0.0), leaf_pt(p, ang, 1.65 * s, 0.0), (s * 0.14).max(0.4), (s * 0.06).max(0.3), c1, c0),
        ],
        // 3: Palmate five-lobe maple leaf.
        3 => leaf_fan(
            p,
            s,
            ang,
            &[(-1.3, 0.45, 0.68, 0.24), (-0.65, 0.65, 0.88, 0.28), (0.0, 0.8, 1.0, 0.32), (0.65, 0.65, 0.88, 0.28), (1.3, 0.45, 0.68, 0.24)],
            (c0, c1),
        ),
        // 4: Cordate heart leaf.
        4 => vec![
            Prim::ellipse(leaf_pt(p, ang, -0.32 * s, -0.44 * s), s * 0.66, s * 0.56, ang - 0.3, c0, c1),
            Prim::ellipse(leaf_pt(p, ang, -0.32 * s, 0.44 * s), s * 0.66, s * 0.56, ang + 0.3, c0, c1),
            Prim::ellipse(leaf_pt(p, ang, 0.35 * s, 0.0), s * 0.95, s * 0.52, ang, c0, c1),
        ],
        // 5: Radiating conifer needle tuft.
        5 => (-3i32..=3)
            .map(|j| {
                let a = ang + j as f32 * 0.38;
                let len = s * (1.55 - (j.unsigned_abs() as f32) * 0.1);
                let q = (p.0 + a.cos() * len, p.1 + a.sin() * len);
                Prim::capsule(p, q, (s * 0.11).max(0.45), (s * 0.05).max(0.3), c1, c0)
            })
            .collect(),
        // 6: Trifoliate clover.
        6 => leaf_fan(p, s, ang, &[(-1.05, 0.62, 0.66, 0.52), (0.0, 0.72, 0.7, 0.54), (1.05, 0.62, 0.66, 0.52)], (c0, c1)),
        // 7: Pinnate fern frond.
        7 => {
            let mut out = vec![Prim::capsule(leaf_pt(p, ang, -1.1 * s, 0.0), leaf_pt(p, ang, 1.35 * s, 0.0), (s * 0.1).max(0.4), (s * 0.05).max(0.3), c1, c1)];
            for i in 0..3 {
                let x = (-0.6 + i as f32 * 0.65) * s;
                let scale = 1.0 - i as f32 * 0.15;
                for side in [-1.0f32, 1.0] {
                    out.push(Prim::ellipse(leaf_pt(p, ang, x, side * 0.52 * s * scale), s * 0.52 * scale, s * 0.2 * scale, ang + side * 0.85, c0, c1));
                }
            }
            out.push(Prim::ellipse(leaf_pt(p, ang, 1.35 * s, 0.0), s * 0.45, s * 0.22, ang, c0, c1));
            out
        }
        // 8: Split ginkgo fan.
        _ => vec![
            Prim::capsule(leaf_pt(p, ang, -1.05 * s, 0.0), leaf_pt(p, ang, -0.1 * s, 0.0), (s * 0.09).max(0.35), (s * 0.12).max(0.4), c1, c1),
            Prim::ellipse(leaf_pt(p, ang, 0.42 * s, -0.45 * s), s * 0.88, s * 0.52, ang - 0.48, c0, c1),
            Prim::ellipse(leaf_pt(p, ang, 0.42 * s, 0.45 * s), s * 0.88, s * 0.52, ang + 0.48, c0, c1),
        ],
    }
}

/// Builds leaf shapes `9..=16` (blossom, slender willow, lobed oak, diamond, sickle arc, berry cluster, starburst, broad ribbed).
fn leaf_type_high(kind: u32, p: (f32, f32), s: f32, ang: f32, c0: [f32; 4], c1: [f32; 4]) -> Vec<Prim> {
    match kind {
        // 9: Five-petal rosette blossom.
        9 => {
            let mut out: Vec<Prim> = (0..5)
                .map(|j| {
                    let a = ang + j as f32 * std::f32::consts::TAU / 5.0;
                    Prim::ellipse((p.0 + a.cos() * 0.62 * s, p.1 + a.sin() * 0.62 * s), s * 0.54, s * 0.36, a, c0, c1)
                })
                .collect();
            out.push(Prim::disc(p, (s * 0.28).max(0.5), c1));
            out
        }
        // 10: Slender twin willow blades.
        10 => vec![
            Prim::ellipse(leaf_pt(p, ang, 0.15 * s, -0.22 * s), s * 1.85, s * 0.21, ang - 0.14, c0, c1),
            Prim::ellipse(leaf_pt(p, ang, -0.1 * s, 0.24 * s), s * 1.65, s * 0.19, ang + 0.18, c0, c1),
        ],
        // 11: Lobed oak silhouette.
        11 => {
            let mut out = vec![Prim::ellipse(p, s * 1.35, s * 0.34, ang, c0, c1)];
            for (x, y, r) in [(-0.55, 0.44, 0.38), (0.05, 0.56, 0.44), (0.65, 0.42, 0.36)] {
                for side in [-1.0f32, 1.0] {
                    out.push(Prim::ellipse(leaf_pt(p, ang, x * s, side * y * s), s * r, s * r * 0.78, ang + side * 0.5, c0, c1));
                }
            }
            out.push(Prim::ellipse(leaf_pt(p, ang, 1.15 * s, 0.0), s * 0.42, s * 0.32, ang, c0, c1));
            out
        }
        // 12: Crisp diamond / poplar leaf.
        12 => vec![
            Prim::ellipse(leaf_pt(p, ang, 0.0, 0.0), s * 1.25, s * 0.65, ang, c0, c1),
            Prim::ellipse(leaf_pt(p, ang, 0.25 * s, 0.0), s * 0.55, s * 1.05, ang, c0, c1),
        ],
        // 13: Curved sickle / eucalyptus arc.
        13 => {
            let p0 = leaf_pt(p, ang, -1.15 * s, -0.35 * s);
            let p1 = leaf_pt(p, ang, -0.15 * s, 0.35 * s);
            let p2 = leaf_pt(p, ang, 0.85 * s, 0.22 * s);
            let p3 = leaf_pt(p, ang, 1.45 * s, -0.42 * s);
            vec![
                Prim::capsule(p0, p1, (s * 0.14).max(0.4), (s * 0.36).max(0.5), c1, c0),
                Prim::capsule(p1, p2, (s * 0.36).max(0.5), (s * 0.28).max(0.45), c0, c0),
                Prim::capsule(p2, p3, (s * 0.28).max(0.45), (s * 0.07).max(0.3), c0, c1),
            ]
        }
        // 14: Berry / bud spray along a short twig.
        14 => vec![
            Prim::capsule(leaf_pt(p, ang, -s, 0.0), leaf_pt(p, ang, s, 0.0), (s * 0.09).max(0.35), (s * 0.07).max(0.3), c1, c1),
            Prim::disc(leaf_pt(p, ang, -0.45 * s, -0.48 * s), (s * 0.36).max(0.6), c0),
            Prim::disc(leaf_pt(p, ang, 0.15 * s, 0.5 * s), (s * 0.38).max(0.6), c0),
            Prim::disc(leaf_pt(p, ang, 0.65 * s, -0.36 * s), (s * 0.34).max(0.6), c0),
            Prim::disc(leaf_pt(p, ang, 1.05 * s, 0.12 * s), (s * 0.32).max(0.6), c0),
        ],
        // 15: Narrow palm starburst fan.
        15 => leaf_fan(
            p,
            s,
            ang,
            &[(-1.05, 0.72, 0.95, 0.13), (-0.52, 0.85, 1.1, 0.14), (0.0, 0.92, 1.18, 0.15), (0.52, 0.85, 1.1, 0.14), (1.05, 0.72, 0.95, 0.13)],
            (c0, c1),
        ),
        // 16: Broad ribbed tropical leaf.
        _ => vec![
            Prim::ellipse(leaf_pt(p, ang, 0.0, -0.45 * s), s * 1.15, s * 0.58, ang - 0.22, c0, c1),
            Prim::ellipse(leaf_pt(p, ang, 0.0, 0.45 * s), s * 1.15, s * 0.58, ang + 0.22, c0, c1),
            Prim::capsule(leaf_pt(p, ang, -1.25 * s, 0.0), leaf_pt(p, ang, 1.25 * s, 0.0), (s * 0.14).max(0.4), (s * 0.08).max(0.3), c1, c0),
        ],
    }
}

/// Primitives for one selectable leaf shape (`leaves_type` in `1..=LEAF_TYPES`, clamped).
/// Used both by [`tree`] when `default_leaves` is off and by the Tree dialog's `Leaves Type` previews.
pub fn leaf_type_prims(leaves_type: u32, p: (f32, f32), s: f32, ang: f32, c0: [f32; 4], c1: [f32; 4]) -> Vec<Prim> {
    let kind = leaves_type.clamp(1, LEAF_TYPES);
    if kind <= 8 { leaf_type_low(kind, p, s, ang, c0, c1) } else { leaf_type_high(kind, p, s, ang, c0, c1) }
}

/// Tree options (Photoshop's Tree dialog).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TreeSpec {
    /// 1–34.
    pub base_tree_type: u32,
    /// 1 (light from the left) … 3 (above) … 5 (right).
    pub light_direction: u32,
    /// 0–100.
    pub leaves_amount: f32,
    /// 0–200 %.
    pub leaves_size: f32,
    /// 50–300 %: how high the branching starts.
    pub branches_height: f32,
    /// 50–200 %.
    pub branches_thickness: f32,
    /// Use the type's own leaf shape and colour; otherwise `leaves_type` (if given) and `leaves_color`.
    pub default_leaves: bool,
    /// 1–16 when `default_leaves` is off; `None` keeps the tree type's own leaf shape.
    pub leaves_type: Option<u32>,
    pub leaves_color: [f32; 4],
    /// Use `branches_color` instead of the type's bark.
    pub custom_branch_color: bool,
    pub branches_color: [f32; 4],
    /// Flat shading (no light variation).
    pub flat_shading: bool,
    /// Camera tilt, 0–24 (0 = straight from the side).
    pub tilt: f32,
    pub seed: u32,
    /// Where the tree stands, the middle of its lower edge, as a fraction of the area.
    pub x: f32,
    pub y: f32,
    /// Size as a fraction of the area's shorter side. At 0.8 the whole tree takes 0.89 of it. An Oak is measured with its
    /// full crown at every `leaves_amount`, so with fewer leaves it takes less.
    pub size: f32,
}

impl Default for TreeSpec {
    fn default() -> Self {
        TreeSpec {
            base_tree_type: 1,
            light_direction: 3,
            leaves_amount: 50.0,
            leaves_size: 100.0,
            branches_height: 100.0,
            branches_thickness: 100.0,
            default_leaves: true,
            leaves_type: None,
            leaves_color: [0.24, 0.52, 0.16, 1.0],
            custom_branch_color: false,
            branches_color: [0.36, 0.25, 0.16, 1.0],
            flat_shading: false,
            tilt: 0.0,
            seed: 0,
            x: 0.5,
            y: 0.95,
            size: 0.8,
        }
    }
}

struct TreeCtx<'a> {
    kind: &'a TreeKind,
    spec: &'a TreeSpec,
    rng: Rng,
    branches: Vec<Prim>,
    leaves: Vec<(f32, Prim)>,
    /// Leaves of the Oak's full crown that `leaves_amount` leaves out: not drawn, but the tree is fitted with them.
    spare: Vec<Prim>,
    bark: [f32; 3],
    leaf: [f32; 3],
    light: (f32, f32),
    centre: (f32, f32),
    leaf_px: f32,
    /// The y of the foot of the trunk, before the tree is scaled and stood.
    foot: f32,
}

fn shade(c: [f32; 3], k: f32) -> [f32; 4] {
    [(c[0] * k).clamp(0.0, 1.0), (c[1] * k).clamp(0.0, 1.0), (c[2] * k).clamp(0.0, 1.0), 1.0]
}

impl TreeCtx<'_> {
    /// Brightness of a leaf at `p` (lit side of the crown brighter).
    fn light_at(&mut self, p: (f32, f32)) -> f32 {
        if self.spec.flat_shading {
            return 1.0;
        }
        let (dx, dy) = (p.0 - self.centre.0, p.1 - self.centre.1);
        let l = (dx * dx + dy * dy).sqrt().max(1.0);
        0.78 + 0.32 * ((dx * self.light.0 + dy * self.light.1) / l) + 0.12 * self.rng.sym()
    }

    fn add_accent(&mut self, p: (f32, f32), s: f32, k: f32) {
        if let Some(acc) = self.kind.accent
            && self.rng.f() < 0.12
        {
            let q = (p.0 + self.rng.sym() * s, p.1 + self.rng.sym() * s);
            let r = (s * 0.45).max(1.0);
            self.leaves.push((k + 1.0, Prim::ellipse(q, r, r, 0.0, shade(acc, k * 1.15), shade(acc, k * 0.75))));
        }
    }

    fn add_leaf(&mut self, p: (f32, f32), dir: f32) {
        if self.kind.leaf == Leaf::None {
            return;
        }
        let r = &mut self.rng;
        let s = self.leaf_px * r.range(0.7, 1.2);
        let ang = dir + r.sym() * 1.2;
        let k = self.light_at(p);
        let col = self.leaf;
        // Palms, needles and blossoms are not measured for custom leaf shapes and keep today's renderers (#32279).
        if !self.spec.default_leaves
            && !matches!(self.kind.leaf, Leaf::Needle | Leaf::Blossom | Leaf::Frond)
            && let Some(leaves_type) = self.spec.leaves_type
        {
            let order = k + self.rng.f() * 0.05;
            for prim in leaf_type_prims(leaves_type, p, s, ang, shade(col, k * 1.1), shade(col, k * 0.8)) {
                self.leaves.push((order, prim));
            }
            self.add_accent(p, s, k);
            return;
        }
        let prim = match self.kind.leaf {
            Leaf::None => return,
            Leaf::Round => Prim::ellipse(p, s, s * 0.85, ang, shade(col, k * 1.1), shade(col, k * 0.8)),
            Leaf::Oval => Prim::ellipse(p, s * 1.2, s * 0.55, ang, shade(col, k * 1.1), shade(col, k * 0.8)),
            Leaf::Long => Prim::ellipse(p, s * 1.6, s * 0.28, ang, shade(col, k * 1.1), shade(col, k * 0.8)),
            Leaf::Heart => Prim::ellipse(p, s * 0.9, s * 1.1, ang, shade(col, k * 1.1), shade(col, k * 0.75)),
            Leaf::Needle => {
                // A tuft of needles fanning out from the twig.
                let n = 7;
                for j in 0..n {
                    let a = ang + (j as f32 / (n - 1) as f32 - 0.5) * 2.4 + self.rng.sym() * 0.15;
                    let l = s * self.rng.range(1.1, 1.7);
                    let q = (p.0 + a.cos() * l, p.1 + a.sin() * l);
                    let kk = k + 0.1 * self.rng.sym();
                    self.leaves.push((kk, Prim::capsule(p, q, (s * 0.1).max(0.45), (s * 0.05).max(0.3), shade(col, kk * 0.85), shade(col, kk * 1.1))));
                }
                return;
            }
            Leaf::Blossom => Prim::ellipse(p, s * 0.75, s * 0.75, 0.0, shade(col, k * 1.08), shade(col, k * 0.85)),
            Leaf::Frond => Prim::ellipse(p, s * 1.6, s * 0.3, ang, shade(col, k), shade(col, k * 0.8)),
        };
        let order = k + self.rng.f() * 0.05;
        self.leaves.push((order, prim));
        self.add_accent(p, s, k);
    }

    /// The Oak has its own dense crown; every other type keeps leaves at the ends of its limbs only.
    fn is_oak(&self) -> bool {
        self.kind.name == "Oak"
    }

    /// One leaf of the Oak's full crown, drawn only if `shown`.
    fn crown_leaf(&mut self, p: (f32, f32), dir: f32, shown: bool) {
        // A leaf that would hang below the foot of the trunk is mirrored upwards: no random draw, so it keeps its place at
        // every amount. The margin is the reach of a round leaf, so the whole leaf stays above the foot.
        let ceil = self.foot - self.leaf_px * 1.2;
        let p = if p.1 > ceil { (p.0, 2.0 * ceil - p.1) } else { p };
        let from = self.leaves.len();
        self.add_leaf(p, dir);
        if !shown {
            self.spare.extend(self.leaves.drain(from..).map(|(_, p)| p));
        }
    }

    /// A curved branch from `p` heading `ang` (radians, 0 = right, y down).
    /// Returns its end point and end heading.
    fn limb(&mut self, p: (f32, f32), ang: f32, len: f32, r0: f32, r1: f32, depth01: f32) -> ((f32, f32), f32) {
        let segs = ((len / 6.0) as usize).clamp(2, 10);
        let (mut q, mut a) = (p, ang);
        let droop = self.kind.droop * depth01;
        let col0 = shade(self.bark, 0.9 + 0.2 * depth01);
        let amount = self.spec.leaves_amount.clamp(0.0, 100.0) / 100.0;
        // The Oak's segment leaves have their own stream: it never moves a branch.
        let mut picks = Rng(self.rng.0 ^ ((depth01.to_bits() as u64) << 16) ^ 0x4C45_4146);
        for k in 0..segs {
            let t0 = k as f32 / segs as f32;
            let t1 = (k + 1) as f32 / segs as f32;
            a += self.kind.wiggle * self.rng.sym() * 0.25;
            // Gravity pulls the heading towards straight down (π/2).
            let down = std::f32::consts::FRAC_PI_2;
            let diff = (down - a).sin().atan2((down - a).cos());
            a += diff * droop * 0.12;
            let step = len / segs as f32;
            let nq = (q.0 + a.cos() * step, q.1 + a.sin() * step);
            let (ra, rb) = (r0 + (r1 - r0) * t0, r0 + (r1 - r0) * t1);
            self.branches.push(Prim::capsule(q, nq, ra, rb, col0, col0));
            if self.is_oak() {
                if depth01 > 0.0 && k > 0 {
                    // Both draws happen for every segment, so a leaf keeps its place and look at every amount.
                    let (roll, look) = (picks.f(), picks.next_u64());
                    let prob = if depth01 > 0.99 { 0.10 } else { 0.06 };
                    if roll < prob {
                        let branch_rng = std::mem::replace(&mut self.rng.0, look);
                        self.crown_leaf(nq, a, roll < amount * prob);
                        self.rng.0 = branch_rng;
                    }
                }
            } else if depth01 > 0.99 && self.kind.leaf != Leaf::None && k > 0 && self.rng.f() < amount * 0.9 {
                self.add_leaf(nq, a);
            }
            q = nq;
        }
        (q, a)
    }

    fn branch(&mut self, p: (f32, f32), ang: f32, len: f32, r: f32, level: u32) {
        let levels = self.kind.levels;
        let depth01 = level as f32 / levels.max(1) as f32;
        let r_end = r * 0.62;
        let (end, a) = self.limb(p, ang, len, r, r_end, depth01);
        let amount = self.spec.leaves_amount.clamp(0.0, 100.0) / 100.0;
        if self.is_oak() {
            // Leaves around the tip of a last branch, or scattered along an inner one.
            let branch_rng = self.rng.0;
            self.rng.0 ^= (level as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x4252_414E;
            let inner = levels.saturating_sub(level) as f32;
            let full = if level >= levels { 8.0 } else { 6.0 + inner * 16.0 };
            let shown = (amount * full).round() as usize;
            for i in 0..full as usize {
                let (mid, reach) = if level >= levels {
                    (end, 0.50)
                } else {
                    let t = 0.20 + 0.80 * self.rng.f();
                    ((p.0 + (end.0 - p.0) * t, p.1 + (end.1 - p.1) * t), 0.45 + 0.08 * inner.min(3.0))
                };
                let d = len * reach * self.rng.f().sqrt();
                let th = self.rng.f() * std::f32::consts::TAU;
                self.crown_leaf((mid.0 + th.cos() * d, mid.1 + th.sin() * d), a, i < shown);
            }
            self.rng.0 = branch_rng;
        } else if level >= levels && self.kind.leaf != Leaf::None {
            let n = (amount * 9.0).round() as usize;
            for _ in 0..n {
                let d = len * 0.5 * self.rng.f();
                let th = self.rng.f() * std::f32::consts::TAU;
                self.add_leaf((end.0 + th.cos() * d, end.1 + th.sin() * d), a);
            }
        }
        if level >= levels {
            return;
        }
        let spread = self.kind.spread.to_radians();
        let n = self.kind.children;
        for c in 0..n {
            let side = if n == 1 { 0.0 } else { c as f32 / (n - 1) as f32 * 2.0 - 1.0 };
            let ca = a + side * spread + self.rng.sym() * spread * 0.35;
            let cl = len * self.kind.ratio * self.rng.range(0.8, 1.1);
            let cr = r_end * self.rng.range(0.75, 0.95);
            self.branch(end, ca, cl, cr, level + 1);
        }
    }
}

/// Scales `tree` so that its larger side is `side` px and stands it on `foot`: the crowns of some types are wider than the
/// tree is high, and some hang below the foot of the trunk. Uses `spare` for the bounds and returns where `foot` landed.
fn stand(tree: &mut [Prim], spare: &[Prim], foot: (f32, f32), side: f32) -> (f32, f32) {
    let Some(b) = tree.iter().chain(spare).map(Prim::extent).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))) else {
        return foot;
    };
    let k = side / (b.2 - b.0).max(b.3 - b.1);
    if k.is_finite() {
        let from = ((b.0 + b.2) / 2.0, b.3);
        tree.iter_mut().for_each(|p| p.place(k, from, foot));
        (foot.0 + (foot.0 - from.0) * k, foot.1 + (foot.1 - from.1) * k)
    } else {
        foot
    }
}

/// Projects the stood tree from an elevated camera tilted by `tilt` (0–24) around `anchor`,
/// keeping the foot of the trunk in place while foreshortening height and gently flaring higher
/// branches closer to the camera.
fn tilt_view(tree: &mut [Prim], anchor: (f32, f32), ref_height: f32, tilt: f32) {
    if tilt <= 0.0 || !ref_height.is_finite() || ref_height <= 1e-3 {
        return;
    }
    let (sin_t, cos_t) = (tilt * 2.0).to_radians().sin_cos();
    let dist = ref_height * 8.0;
    let proj = |p: (f32, f32)| -> ((f32, f32), f32) {
        let dx = p.0 - anchor.0;
        let dy = p.1 - anchor.1;
        // Above anchor dy < 0, so higher parts sit closer to an elevated camera (scale > 1).
        let s = 1.0 / (1.0 + (dy / dist) * sin_t).clamp(0.4, 2.5);
        ((anchor.0 + dx * s, anchor.1 + dy * cos_t * s), s)
    };
    for prim in tree.iter_mut() {
        match &mut prim.shape {
            Shape::Capsule { a, b, ra, rb } => {
                let (pa, sa) = proj(*a);
                let (pb, sb) = proj(*b);
                *a = pa;
                *b = pb;
                *ra *= sa;
                *rb *= sb;
            }
            Shape::Ellipse { c, rx, ry, angle } => {
                let (pc, sc) = proj(*c);
                *c = pc;
                let (sx, sy) = (sc, sc * cos_t);
                let (sn, cs) = angle.sin_cos();
                let (a, b) = (sx * *rx * cs, -sx * *ry * sn);
                let (e, f) = (sy * *rx * sn, sy * *ry * cs);
                let s00 = a * a + b * b;
                let s11 = e * e + f * f;
                let s01 = a * e + b * f;
                let avg = 0.5 * (s00 + s11);
                let rad = (0.5 * (s00 - s11)).hypot(s01);
                *rx = (avg + rad).max(0.0).sqrt();
                *ry = (avg - rad).max(0.0).sqrt();
                *angle = 0.5 * (2.0 * s01).atan2(s00 - s11);
            }
        }
    }
}

/// Builds the primitives of a tree that stands in `area` (#32287).
pub fn tree(spec: &TreeSpec, area: Rect) -> Vec<Prim> {
    let kind = &TREES[(spec.base_tree_type.clamp(1, TREES.len() as u32) - 1) as usize];
    let h = area.width().min(area.height()) as f32 * spec.size.clamp(0.05, 2.0);
    let base = (area.x0 as f32 + area.width() as f32 * spec.x, area.y0 as f32 + area.height() as f32 * spec.y);
    let la = match spec.light_direction.clamp(1, 5) {
        1 => 180.0f32,
        2 => 225.0,
        3 => 270.0,
        4 => 315.0,
        _ => 0.0,
    }
    .to_radians();
    let leaf = if spec.default_leaves { kind.leaf_col } else { [spec.leaves_color[0], spec.leaves_color[1], spec.leaves_color[2]] };
    let bark = if spec.custom_branch_color { [spec.branches_color[0], spec.branches_color[1], spec.branches_color[2]] } else { kind.bark };
    let thick = spec.branches_thickness.clamp(50.0, 200.0) / 100.0;
    let bh = spec.branches_height.clamp(50.0, 300.0) / 100.0;
    let mut t = TreeCtx {
        kind,
        spec,
        rng: Rng::new(spec.seed, 0x7EE + spec.base_tree_type as u64),
        branches: Vec::new(),
        leaves: Vec::new(),
        spare: Vec::new(),
        bark,
        leaf,
        light: (la.cos(), la.sin()),
        centre: (base.0, base.1 - h * 0.65),
        leaf_px: (h * 0.012 * spec.leaves_size.clamp(0.0, 200.0) / 100.0).max(0.6),
        foot: base.1,
    };
    let up = -std::f32::consts::FRAC_PI_2;
    let r0 = (h * kind.thick * thick).max(0.8);
    match kind.habit {
        Habit::Branching => {
            let trunk = (h * kind.trunk * bh).min(h * 0.92);
            let (top, a) = t.limb(base, up, trunk.max(1.0), r0, r0 * 0.75, 0.0);
            // Crown length so the tree reaches about `h`.
            let geo: f32 = (0..kind.levels).map(|k| kind.ratio.powi(k as i32)).sum();
            let first = ((h - trunk).max(h * 0.08) / geo.max(0.5)) * 1.05;
            let n = kind.children.max(2);
            for c in 0..n {
                let side = c as f32 / (n - 1) as f32 * 2.0 - 1.0;
                let sp = kind.spread.to_radians() * 0.8;
                let ca = a + side * sp + t.rng.sym() * 0.15;
                let fl = first * t.rng.range(0.85, 1.05);
                t.branch(top, ca, fl, r0 * 0.7, 1);
            }
        }
        Habit::Conifer => {
            let (top, _) = t.limb(base, up, h, r0, r0 * 0.1, 0.0);
            let start = (h * kind.trunk * bh).min(h * 0.8);
            let whorls = (14.0 * (h / 300.0).sqrt().clamp(0.6, 2.5)) as usize;
            let spread = kind.spread.to_radians();
            for k in 0..whorls {
                let f = k as f32 / whorls as f32;
                let y = base.1 - start - (h - start) * f;
                let x = base.0 + (top.0 - base.0) * ((base.1 - y) / h);
                let span = (h - start) * 0.42 * (1.0 - f).powf(0.9) + h * 0.03;
                for side in [-1.0f32, 1.0] {
                    let ang = up + side * spread + t.rng.sym() * 0.1;
                    t.branch((x, y), ang, span, (r0 * 0.35 * (1.0 - f)).max(0.6), kind.levels);
                    if kind.levels >= 2 {
                        let (s2, c2) = (ang + side * 0.5).sin_cos();
                        let mid = (x + c2 * span * 0.5, y + s2 * span * 0.5);
                        t.branch(mid, ang + side * 0.6, span * 0.4, (r0 * 0.15).max(0.5), kind.levels);
                    }
                }
            }
        }
        Habit::Palm => {
            let trunk = (h * kind.trunk * bh.min(1.15)).max(1.0);
            let lean = t.rng.sym() * kind.wiggle;
            let segs = 12;
            let mut p = base;
            for k in 0..segs {
                let f = k as f32 / segs as f32;
                let a = up + lean * f;
                let q = (p.0 + a.cos() * trunk / segs as f32, p.1 + a.sin() * trunk / segs as f32);
                let r = r0 * (1.0 - 0.35 * f);
                let ring = shade(bark, if k % 2 == 0 { 1.0 } else { 0.85 });
                t.branches.push(Prim::capsule(p, q, r, r * 0.97, ring, ring));
                p = q;
            }
            let fronds = kind.children;
            let flen = h * 0.38 * (spec.leaves_size.clamp(10.0, 200.0) / 100.0).sqrt();
            for k in 0..fronds {
                let a = up + (k as f32 / fronds as f32 - 0.5) * std::f32::consts::PI * 1.7 + t.rng.sym() * 0.2;
                let mut q = p;
                let mut ang = a;
                let segs = 10;
                let leaflets = (spec.leaves_amount.clamp(0.0, 100.0) / 100.0 * 3.0).round() as usize;
                for s in 0..segs {
                    // Fronds arch over and droop towards the ground.
                    let d = std::f32::consts::FRAC_PI_2 - ang;
                    ang += 0.06 * d.sin().atan2(d.cos());
                    let nq = (q.0 + ang.cos() * flen / segs as f32, q.1 + ang.sin() * flen / segs as f32);
                    let k2 = t.light_at(nq);
                    t.leaves
                        .push((k2 - 0.1, Prim::capsule(q, nq, (r0 * 0.15).max(0.6), (r0 * 0.1).max(0.4), shade(t.leaf, k2 * 0.8), shade(t.leaf, k2 * 0.8))));
                    for j in 0..leaflets {
                        let along = j as f32 / leaflets as f32;
                        let at = (q.0 + (nq.0 - q.0) * along, q.1 + (nq.1 - q.1) * along);
                        for side in [-1.0f32, 1.0] {
                            let la = ang + side * 1.1;
                            let ll = flen * 0.22 * (1.0 - s as f32 / segs as f32 * 0.7);
                            let tip = (at.0 + la.cos() * ll, at.1 + la.sin() * ll + ll * 0.25);
                            t.leaves.push((k2, Prim::capsule(at, tip, (ll * 0.08).max(0.5), 0.3, shade(t.leaf, k2), shade(t.leaf, k2 * 0.9))));
                        }
                    }
                    q = nq;
                }
            }
            if let Some(acc) = kind.accent {
                for _ in 0..4 {
                    let c = (p.0 + t.rng.sym() * r0 * 2.0, p.1 + t.rng.f() * r0 * 2.0);
                    t.leaves.push((2.0, Prim::disc(c, r0 * 1.1, shade(acc, 1.0))));
                }
            }
        }
        Habit::Bamboo => {
            let stalks = kind.children;
            for k in 0..stalks {
                let x = base.0 + (k as f32 - (stalks - 1) as f32 / 2.0) * r0 * 5.0 + t.rng.sym() * r0;
                let hh = h * t.rng.range(0.7, 1.0);
                let a = up + t.rng.sym() * kind.spread.to_radians() * 0.5;
                let joints = 8;
                let mut p = (x, base.1);
                for j in 0..joints {
                    let q = (p.0 + a.cos() * hh / joints as f32, p.1 + a.sin() * hh / joints as f32);
                    t.branches.push(Prim::capsule(p, q, r0, r0, shade(bark, 1.0), shade(bark, 0.85)));
                    t.branches.push(Prim::capsule((q.0 - r0 * 1.1, q.1), (q.0 + r0 * 1.1, q.1), r0 * 0.25, r0 * 0.25, shade(bark, 0.7), shade(bark, 0.7)));
                    if j >= joints / 3 {
                        let leaves = (spec.leaves_amount.clamp(0.0, 100.0) / 100.0 * 4.0).round() as usize;
                        for _ in 0..leaves {
                            let side = if t.rng.f() < 0.5 { -1.0 } else { 1.0 };
                            let la = a + side * t.rng.range(0.6, 1.4);
                            let ll = t.leaf_px * 2.2;
                            t.add_leaf((q.0 + la.cos() * ll, q.1 + la.sin() * ll), la);
                        }
                    }
                    p = q;
                }
            }
        }
    }
    // Back leaves first: darker ones underneath, lit ones on top.
    t.leaves.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut out = t.branches;
    out.extend(t.leaves.into_iter().map(|(_, p)| p));
    let anchor = stand(&mut out, &t.spare, base, h / 0.9);
    let tilt = if spec.tilt.is_finite() { spec.tilt.clamp(0.0, 24.0) } else { 0.0 };
    if tilt > 0.0 {
        tilt_view(&mut out, anchor, h / 0.9, tilt);
    }
    out
}

// ---------------------------------------------------------------------------
// Picture Frame
// ---------------------------------------------------------------------------

/// Picture frame designs (index = `frame` − 1).
pub const FRAME_STYLES: [&str; 16] = [
    "vineWithFlowers",
    "vineWithLeaves",
    "ivy",
    "roses",
    "daisies",
    "berries",
    "bamboo",
    "waves",
    "zigzag",
    "dots",
    "rope",
    "scallops",
    "doubleLine",
    "snowflakes",
    "stars",
    "hearts",
];

/// Picture Frame options.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FrameSpec {
    /// 1-based design (see [`FRAME_STYLES`]).
    pub frame: u32,
    /// Distance of the frame from the canvas edge, % of the shorter side (0–30).
    pub margin: f32,
    /// Ornament size 1–100.
    pub size: f32,
    /// Ornament spacing / density 1–100 (higher = denser).
    pub arrangement: f32,
    /// Number of parallel lines for line designs (1–5).
    pub lines: u32,
    /// Line / vine thickness 1–100.
    pub thickness: f32,
    /// 0–100 %: fade the ornaments towards the inside.
    pub fade: f32,
    pub vine_color: [f32; 4],
    pub flower_color: [f32; 4],
    pub leaf_color: [f32; 4],
    pub seed: u32,
}

impl Default for FrameSpec {
    fn default() -> Self {
        FrameSpec {
            frame: 1,
            margin: 4.0,
            size: 50.0,
            arrangement: 50.0,
            lines: 1,
            thickness: 30.0,
            fade: 0.0,
            vine_color: [64.0 / 255.0, 84.0 / 255.0, 35.0 / 255.0, 1.0],
            flower_color: [0.0, 88.0 / 255.0, 220.0 / 255.0, 1.0],
            leaf_color: [128.0 / 255.0, 215.0 / 255.0, 72.0 / 255.0, 1.0],
            seed: 0,
        }
    }
}

/// The frame rectangle walked by arc length (clockwise from the top-left).
struct Border {
    x0: f32,
    y0: f32,
    w: f32,
    h: f32,
}

impl Border {
    fn len(&self) -> f32 {
        2.0 * (self.w + self.h)
    }
    /// Point, unit tangent and inward normal at arc length `s`.
    fn at(&self, s: f32) -> ((f32, f32), (f32, f32), (f32, f32)) {
        let s = s.rem_euclid(self.len());
        let (w, h) = (self.w, self.h);
        if s < w {
            ((self.x0 + s, self.y0), (1.0, 0.0), (0.0, 1.0))
        } else if s < w + h {
            ((self.x0 + w, self.y0 + s - w), (0.0, 1.0), (-1.0, 0.0))
        } else if s < 2.0 * w + h {
            ((self.x0 + w - (s - w - h), self.y0 + h), (-1.0, 0.0), (0.0, -1.0))
        } else {
            ((self.x0, self.y0 + h - (s - 2.0 * w - h)), (0.0, -1.0), (1.0, 0.0))
        }
    }
}

fn flower(out: &mut Vec<Prim>, c: (f32, f32), r: f32, petals: usize, petal: [f32; 4], centre: [f32; 4], rot: f32) {
    for k in 0..petals {
        let a = rot + k as f32 / petals as f32 * std::f32::consts::TAU;
        let p = (c.0 + a.cos() * r * 0.55, c.1 + a.sin() * r * 0.55);
        out.push(Prim::ellipse(p, r * 0.5, r * 0.26, a, petal, shade([petal[0], petal[1], petal[2]], 0.8)));
    }
    out.push(Prim::ellipse(c, r * 0.28, r * 0.28, 0.0, centre, shade([centre[0], centre[1], centre[2]], 0.75)));
}

fn leaf(out: &mut Vec<Prim>, p: (f32, f32), ang: f32, len: f32, col: [f32; 4]) {
    let c = (p.0 + ang.cos() * len * 0.5, p.1 + ang.sin() * len * 0.5);
    out.push(Prim::ellipse(c, len * 0.5, len * 0.22, ang, shade([col[0], col[1], col[2]], 1.12), shade([col[0], col[1], col[2]], 0.8)));
}

fn star(out: &mut Vec<Prim>, c: (f32, f32), r: f32, points: usize, col: [f32; 4], rot: f32) {
    for k in 0..points {
        let a = rot + k as f32 / points as f32 * std::f32::consts::TAU;
        out.push(Prim::capsule(c, (c.0 + a.cos() * r, c.1 + a.sin() * r), r * 0.28, 0.4, col, col));
    }
}

/// Resolved geometry and palette shared by every picture-frame style.
struct FrameLayout {
    b: Border,
    unit: f32,
    thick: f32,
    spacing: f32,
    total: f32,
    count: usize,
    step: f32,
    lines: usize,
    vine: [f32; 4],
    fl: [f32; 4],
    lf: [f32; 4],
    style: &'static str,
}

const FRAME_WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const FRAME_YELLOW: [f32; 4] = [0.98, 0.82, 0.2, 1.0];

fn wave_off(s: f32, amp: f32, wl: f32) -> f32 {
    amp * (s / wl * std::f32::consts::TAU).sin()
}

impl FrameLayout {
    fn new(spec: &FrameSpec, canvas: Rect) -> Self {
        let short = (canvas.width().min(canvas.height()) as f32).max(8.0);
        let margin = short * spec.margin.clamp(0.0, 30.0) / 100.0;
        let unit = short * (0.008 + spec.size.clamp(1.0, 100.0) / 100.0 * 0.05);
        let thick = (unit * 0.04 + short * 0.00012 * spec.thickness.clamp(1.0, 100.0)).max(0.6);
        let spacing = unit * (4.0 - 3.2 * spec.arrangement.clamp(1.0, 100.0) / 100.0);
        let inset = margin + unit;
        let b = Border {
            x0: canvas.x0 as f32 + inset,
            y0: canvas.y0 as f32 + inset,
            w: (canvas.width() as f32 - 2.0 * inset).max(1.0),
            h: (canvas.height() as f32 - 2.0 * inset).max(1.0),
        };
        let total = b.len();
        let count = (total / spacing).round().max(4.0) as usize;
        Self {
            b,
            unit,
            thick,
            spacing,
            total,
            count,
            step: total / count as f32,
            lines: spec.lines.clamp(1, 5) as usize,
            vine: spec.vine_color,
            fl: spec.flower_color,
            lf: spec.leaf_color,
            style: FRAME_STYLES[(spec.frame.clamp(1, FRAME_STYLES.len() as u32) - 1) as usize],
        }
    }

    /// A wavy vine along the border.
    fn vine_path(&self, out: &mut Vec<Prim>, amp: f32, wl: f32, col: [f32; 4], r: f32) {
        let n = (self.total / 3.0).ceil().max(8.0) as usize;
        let mut prev: Option<(f32, f32)> = None;
        for k in 0..=n {
            let s = k as f32 / n as f32 * self.total;
            let (p, _, nn) = self.b.at(s);
            let o = wave_off(s, amp, wl);
            let q = (p.0 + nn.0 * o, p.1 + nn.1 * o);
            if let Some(pp) = prev {
                out.push(Prim::capsule(pp, q, r, r, col, col));
            }
            prev = Some(q);
        }
    }

    /// Vine styles: a wavy stem with a leaf cluster or bloom at each step.
    fn vine_styles(&self, out: &mut Vec<Prim>, rng: &mut Rng) {
        let (unit, step, fl, lf) = (self.unit, self.step, self.fl, self.lf);
        let amp = unit * 0.5;
        let wl = step * 2.0;
        self.vine_path(out, amp, wl, self.vine, self.thick);
        for k in 0..self.count {
            let s = k as f32 * step + step * 0.5;
            let (p, t, nn) = self.b.at(s);
            let o = wave_off(s, amp, wl);
            let q = (p.0 + nn.0 * o, p.1 + nn.1 * o);
            let side = if k % 2 == 0 { 1.0 } else { -1.0 };
            let ta = t.1.atan2(t.0);
            let la = ta + side * 0.9 + rng.sym() * 0.3;
            let ll = unit * rng.range(0.9, 1.2);
            match self.style {
                "vineWithFlowers" => {
                    leaf(out, q, la, ll, lf);
                    if k % 2 == 0 {
                        let c = (q.0 + nn.0 * unit * 0.7 * side, q.1 + nn.1 * unit * 0.7 * side);
                        flower(out, c, unit * 0.65, 5, fl, FRAME_YELLOW, rng.f() * 6.3);
                    }
                }
                "vineWithLeaves" => {
                    leaf(out, q, la, ll, lf);
                    leaf(out, q, ta - side * 0.9, ll * 0.8, lf);
                }
                "ivy" => {
                    for j in 0..3 {
                        let a = la + (j as f32 - 1.0) * 0.7;
                        leaf(out, q, a, ll * 0.75, shade([lf[0], lf[1], lf[2]], 0.75 + 0.15 * j as f32));
                    }
                }
                "roses" => {
                    leaf(out, q, la, ll, lf);
                    if k % 3 == 0 {
                        let r = unit * 0.7;
                        for (j, f) in [1.0f32, 0.75, 0.5, 0.28].iter().enumerate() {
                            let c = shade([fl[0], fl[1], fl[2]], 0.75 + 0.1 * j as f32);
                            out.push(Prim::ellipse(q, r * f, r * f * 0.9, rng.f() * 3.0, c, shade([fl[0], fl[1], fl[2]], 0.55)));
                        }
                    }
                }
                "daisies" => {
                    leaf(out, q, la, ll * 0.8, lf);
                    if k % 2 == 1 {
                        flower(out, q, unit * 0.6, 12, FRAME_WHITE, FRAME_YELLOW, rng.f());
                    }
                }
                _ => {
                    leaf(out, q, la, ll, lf);
                    for _ in 0..3 {
                        let c = (q.0 + rng.sym() * unit * 0.4, q.1 + rng.sym() * unit * 0.4);
                        out.push(Prim::ellipse(c, unit * 0.2, unit * 0.2, 0.0, shade([fl[0], fl[1], fl[2]], 1.2), shade([fl[0], fl[1], fl[2]], 0.6)));
                    }
                }
            }
        }
    }

    /// Bamboo: jointed canes along each edge with a few leaves.
    fn bamboo(&self, out: &mut Vec<Prim>, rng: &mut Rng) {
        let (b, unit, vine) = (&self.b, self.unit, self.vine);
        for edge in 0..4 {
            let (s0, l) = match edge {
                0 => (0.0, b.w),
                1 => (b.w, b.h),
                2 => (b.w + b.h, b.w),
                _ => (2.0 * b.w + b.h, b.h),
            };
            let (a, _, _) = b.at(s0 + 0.01);
            let (z, _, _) = b.at(s0 + l - 0.01);
            let joints = (l / (self.spacing * 2.0)).round().max(1.0) as usize;
            for j in 0..joints {
                let f0 = j as f32 / joints as f32;
                let f1 = (j + 1) as f32 / joints as f32;
                let p0 = (a.0 + (z.0 - a.0) * f0, a.1 + (z.1 - a.1) * f0);
                let p1 = (a.0 + (z.0 - a.0) * f1, a.1 + (z.1 - a.1) * f1);
                out.push(Prim::capsule(p0, p1, unit * 0.35, unit * 0.35, vine, shade([vine[0], vine[1], vine[2]], 0.8)));
                out.push(Prim::disc(p1, unit * 0.4, shade([vine[0], vine[1], vine[2]], 0.7)));
            }
            // A few leaves per edge.
            for _ in 0..(joints / 2).max(1) {
                let f = rng.f();
                let p = (a.0 + (z.0 - a.0) * f, a.1 + (z.1 - a.1) * f);
                leaf(out, p, rng.f() * 6.3, unit * 1.4, self.lf);
            }
        }
    }

    /// Continuous rule styles: waves, zigzag, double line and rope.
    fn rule_styles(&self, out: &mut Vec<Prim>) {
        let (b, unit, thick, step, vine) = (&self.b, self.unit, self.thick, self.step, self.vine);
        for li in 0..self.lines {
            let off = (li as f32 - (self.lines - 1) as f32 / 2.0) * thick * 4.0;
            let n = (self.total / 2.0).ceil().max(8.0) as usize;
            let mut prev: Option<(f32, f32)> = None;
            for k in 0..=n {
                let s = k as f32 / n as f32 * self.total;
                let (p, _, nn) = b.at(s);
                let o = off
                    + match self.style {
                        "waves" => wave_off(s + li as f32 * step * 0.25, unit * 0.4, step),
                        "zigzag" => {
                            let ph = (s / step).fract();
                            unit * 0.4 * (4.0 * (ph - 0.5).abs() - 1.0)
                        }
                        _ => 0.0,
                    };
                let q = (p.0 + nn.0 * o, p.1 + nn.1 * o);
                if self.style == "rope" {
                    if k % 2 == 0 {
                        let (_, t, _) = b.at(s);
                        out.push(Prim::ellipse(
                            q,
                            unit * 0.45,
                            unit * 0.2,
                            t.1.atan2(t.0) + 0.7,
                            shade([vine[0], vine[1], vine[2]], 1.1),
                            shade([vine[0], vine[1], vine[2]], 0.65),
                        ));
                    }
                } else if let Some(pp) = prev {
                    out.push(Prim::capsule(pp, q, thick, thick, vine, vine));
                }
                prev = Some(q);
            }
            if self.style == "doubleLine" {
                self.inner_rule(out, off);
            }
        }
        if self.style == "doubleLine" {
            for e in 0..4 {
                let (p, _, _) = b.at([0.0, b.w, b.w + b.h, 2.0 * b.w + b.h][e]);
                out.push(Prim::ellipse(p, unit * 0.45, unit * 0.45, std::f32::consts::FRAC_PI_4, self.fl, self.fl));
            }
        }
    }

    /// A second rule inside each double line.
    fn inner_rule(&self, out: &mut Vec<Prim>, off: f32) {
        let (b, unit) = (&self.b, self.unit);
        let inner = Border { x0: b.x0 + unit * 0.6 + off, y0: b.y0 + unit * 0.6 + off, w: b.w - 2.0 * (unit * 0.6 + off), h: b.h - 2.0 * (unit * 0.6 + off) };
        for e in 0..4 {
            let (p, _, _) = inner.at([0.0, inner.w, inner.w + inner.h, 2.0 * inner.w + inner.h][e]);
            let (q, _, _) = inner.at([inner.w, inner.w + inner.h, 2.0 * inner.w + inner.h, inner.len() - 0.001][e]);
            out.push(Prim::capsule(p, q, self.thick * 0.6, self.thick * 0.6, self.vine, self.vine));
        }
    }

    /// Evenly spaced motif styles: dots, scallops, snowflakes, stars and hearts.
    fn motif_styles(&self, out: &mut Vec<Prim>) {
        let (unit, fl) = (self.unit, self.fl);
        for k in 0..self.count {
            let s = k as f32 * self.step;
            let (p, t, nn) = self.b.at(s);
            let ta = t.1.atan2(t.0);
            match self.style {
                "dots" => {
                    let r = unit * if k % 2 == 0 { 0.4 } else { 0.22 };
                    out.push(Prim::ellipse(p, r, r, 0.0, shade([fl[0], fl[1], fl[2]], 1.15), shade([fl[0], fl[1], fl[2]], 0.75)));
                }
                "scallops" => self.scallop(out, s, p, t, nn),
                "snowflakes" => self.snowflake(out, p, ta),
                "stars" => star(out, p, unit * 0.55, 5, if k % 2 == 0 { FRAME_YELLOW } else { fl }, ta - std::f32::consts::FRAC_PI_2),
                _ => self.heart(out, p, t, nn),
            }
        }
    }

    fn scallop(&self, out: &mut Vec<Prim>, s: f32, p: (f32, f32), t: (f32, f32), nn: (f32, f32)) {
        let (c0, _, _) = self.b.at(s - self.step * 0.5);
        let mid = ((c0.0 + p.0) / 2.0, (c0.1 + p.1) / 2.0);
        let n = 8;
        for j in 0..n {
            let a0 = std::f32::consts::PI * j as f32 / n as f32;
            let a1 = std::f32::consts::PI * (j + 1) as f32 / n as f32;
            let r = self.step * 0.5;
            let pt = |a: f32| (mid.0 - t.0 * r * a.cos() - nn.0 * r * a.sin(), mid.1 - t.1 * r * a.cos() - nn.1 * r * a.sin());
            out.push(Prim::capsule(pt(a0), pt(a1), self.thick, self.thick, self.vine, self.vine));
        }
    }

    fn snowflake(&self, out: &mut Vec<Prim>, p: (f32, f32), ta: f32) {
        let thick = self.thick;
        let r = self.unit * 0.6;
        let c = [0.85, 0.92, 1.0, 1.0];
        for j in 0..6 {
            let a = ta + j as f32 * std::f32::consts::FRAC_PI_3;
            let e = (p.0 + a.cos() * r, p.1 + a.sin() * r);
            out.push(Prim::capsule(p, e, (thick * 0.6).max(0.6), (thick * 0.4).max(0.5), c, c));
            let m = (p.0 + a.cos() * r * 0.6, p.1 + a.sin() * r * 0.6);
            for sd in [-0.7f32, 0.7] {
                let b2 = (m.0 + (a + sd).cos() * r * 0.3, m.1 + (a + sd).sin() * r * 0.3);
                out.push(Prim::capsule(m, b2, (thick * 0.4).max(0.5), 0.4, c, c));
            }
        }
    }

    /// Heart: two lobes and a point towards the inside.
    fn heart(&self, out: &mut Vec<Prim>, p: (f32, f32), t: (f32, f32), nn: (f32, f32)) {
        let r = self.unit * 0.3;
        let (tx, ty) = t;
        let l = (p.0 - tx * r * 0.8 - nn.0 * r * 0.3, p.1 - ty * r * 0.8 - nn.1 * r * 0.3);
        let rr = (p.0 + tx * r * 0.8 - nn.0 * r * 0.3, p.1 + ty * r * 0.8 - nn.1 * r * 0.3);
        let tip = (p.0 + nn.0 * r * 1.6, p.1 + nn.1 * r * 1.6);
        out.push(Prim::capsule(l, tip, r, 0.6, self.fl, self.fl));
        out.push(Prim::capsule(rr, tip, r, 0.6, self.fl, self.fl));
    }

    /// Fade: lower the opacity of ornaments that reach further inside.
    fn apply_fade(&self, out: &mut [Prim], fade: f32, canvas: Rect) {
        let cx = canvas.x0 as f32 + canvas.width() as f32 / 2.0;
        let cy = canvas.y0 as f32 + canvas.height() as f32 / 2.0;
        for p in out {
            let c = match p.shape {
                Shape::Capsule { a, .. } => a,
                Shape::Ellipse { c, .. } => c,
            };
            let edge = ((c.0 - cx).abs() / (self.b.w / 2.0)).max((c.1 - cy).abs() / (self.b.h / 2.0)).clamp(0.0, 1.0);
            let k = 1.0 - fade * (1.0 - edge) * 8.0;
            p.c0[3] *= k.clamp(0.0, 1.0);
            p.c1[3] *= k.clamp(0.0, 1.0);
        }
    }
}

/// Builds picture-frame primitives inside `canvas`.
pub fn picture_frame(spec: &FrameSpec, canvas: Rect) -> Vec<Prim> {
    let mut out = Vec::new();
    let layout = FrameLayout::new(spec, canvas);
    let mut rng = Rng::new(spec.seed, 0xF8A3E + spec.frame as u64);
    match layout.style {
        "vineWithFlowers" | "vineWithLeaves" | "ivy" | "roses" | "daisies" | "berries" => layout.vine_styles(&mut out, &mut rng),
        "bamboo" => layout.bamboo(&mut out, &mut rng),
        "waves" | "zigzag" | "doubleLine" | "rope" => layout.rule_styles(&mut out),
        "dots" | "scallops" | "snowflakes" | "stars" | "hearts" => layout.motif_styles(&mut out),
        _ => {}
    }
    let fade = spec.fade.clamp(0.0, 100.0) / 100.0;
    if fade > 0.0 {
        layout.apply_fade(&mut out, fade, canvas);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::{ColorMode, PixelFormat, SampleType};

    #[test]
    fn significant_vertices_follow_an_error_bound_and_a_budget() {
        // A shallow zigzag turning 7° at every vertex of a long path keeps them all.
        let (mut p, mut pts) = ((0.0f32, 0.0f32), vec![(0.0f32, 0.0f32)]);
        for i in 0..13 {
            let a = if i % 2 == 0 { 3.5f32 } else { -3.5 }.to_radians();
            p = (p.0 + 1000.0 * a.cos(), p.1 + 1000.0 * a.sin());
            pts.push(p);
        }
        assert_eq!(Spine::new(pts).significant_vertices(0.5, 128), (1..13).collect::<Vec<_>>());
        // Collinear points and vertices within the tolerance are dropped.
        assert!(Spine::new(vec![(0.0, 0.0), (50.0, 0.0), (100.0, 0.2), (200.0, 0.0)]).significant_vertices(0.5, 128).is_empty());
        // A path with thousands of bends is capped at the budget.
        let zigzag: Vec<(f32, f32)> = (0..4096).map(|i| (i as f32 * 2.0, if i % 2 == 0 { 0.0 } else { 3.0 })).collect();
        assert_eq!(Spine::new(zigzag).significant_vertices(0.5, 128).len(), 128);
    }

    #[test]
    fn composite_draws_a_disc_and_respects_the_clip() {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
        let p = [Prim::disc((20.0, 20.0), 8.0, [1.0, 0.0, 0.0, 1.0])];
        let used = composite(&mut s, &p, Rect::new(0, 0, 20, 40), None);
        assert_eq!(used.x1, 20);
        let c = s.pixel(18, 20);
        assert!(c[0] > 0.99 && c[3] > 0.99);
        assert_eq!(s.pixel(22, 20)[3], 0.0, "clipped");
        assert_eq!(s.pixel(2, 2)[3], 0.0);
    }

    #[test]
    fn a_flame_section_wraps_past_the_start_of_a_closed_loop_only() {
        let square = Spine::new(vec![(100.0, 50.0), (250.0, 50.0), (250.0, 200.0), (100.0, 200.0), (100.0, 50.0)]);
        let closed = path_section(&square, 540.0, 150.0, true);
        assert!((closed.len() - 150.0).abs() < 0.01, "{}", closed.len());
        let tip = closed.pts[closed.pts.len() - 1];
        assert!((tip.0 - 190.0).abs() < 0.01 && (tip.1 - 50.0).abs() < 0.01, "{tip:?}");
        let open = path_section(&square, 540.0, 150.0, false);
        assert!((open.len() - 60.0).abs() < 0.01, "{}", open.len());
        // A section longer than a lap still ends after the length asked for.
        let long = path_section(&square, 540.0, 700.0, true);
        assert!((long.len() - 700.0).abs() < 0.1, "{}", long.len());
    }

    #[test]
    fn a_wrapping_flame_section_keeps_to_the_vertex_budget() {
        let n = 3000;
        let mut ring: Vec<(f32, f32)> = (0..n)
            .map(|k| {
                let a = k as f32 / n as f32 * std::f32::consts::TAU;
                (200.0 + 50.0 * a.cos(), 200.0 + 50.0 * a.sin())
            })
            .collect();
        ring.push(ring[0]);
        let section = path_section(&Spine::new(ring), 0.0, 700.0, true);
        assert!(section.pts.len() <= MAX_SECTION_VERTICES, "{}", section.pts.len());
        assert!(section.pts.len() > n, "{}", section.pts.len());
    }

    #[test]
    fn a_loop_without_interval_adjustment_has_no_repeat_flame_at_its_end() {
        let square = vec![(100.0, 50.0), (250.0, 50.0), (250.0, 200.0), (100.0, 200.0), (100.0, 50.0)];
        let spec = |interval| FlameSpec { flame_type: FlameType::MultipleFlamesAlongPath, interval, adjust_interval_for_loops: false, ..Default::default() };
        // A start at 600 (the loop's end) is the first start again, so it draws nothing more.
        assert_eq!(flame(&spec(600.0), std::slice::from_ref(&square)), flame(&spec(1000.0), std::slice::from_ref(&square)));
        // A start before the end is kept: 650 round, a start at 600.
        let long = vec![(100.0, 50.0), (250.0, 50.0), (250.0, 250.0), (100.0, 250.0), (100.0, 50.0)];
        assert_ne!(flame(&spec(600.0), std::slice::from_ref(&long)), flame(&spec(1000.0), std::slice::from_ref(&long)));
    }

    #[test]
    fn an_open_path_with_ends_under_a_pixel_apart_does_not_wrap() {
        // The flame based at 540 reaches 60 px on before the end of the path, then 90 px more
        // if it wraps: along the top edge, past x = 150, where the first flame is not drawn.
        let spec =
            FlameSpec { flame_type: FlameType::MultipleFlamesAlongPath, interval: 540.0, width: 10.0, adjust_interval_for_loops: false, ..Default::default() };
        let reach = |last: (f32, f32)| {
            let path = vec![(100.0, 50.0), (250.0, 50.0), (250.0, 200.0), (100.0, 200.0), last];
            let first = flame(&FlameSpec { interval: 1000.0, ..spec.clone() }, std::slice::from_ref(&path));
            let both = flame(&spec, std::slice::from_ref(&path));
            assert!(both.len() > first.len());
            let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
            composite(&mut surface, &both[first.len()..], Rect::new(0, 0, 400, 300), None);
            surface.content_bounds()
        };
        assert!(reach((100.0, 50.0)).x1 > 150, "closed");
        assert!(reach((100.0, 49.6)).x1 < 150, "open");
    }

    #[test]
    fn renderers_are_deterministic_and_seeded() {
        let canvas = Rect::new(0, 0, 400, 300);
        let a = tree(&TreeSpec::default(), canvas);
        assert_eq!(a, tree(&TreeSpec::default(), canvas));
        assert_ne!(a, tree(&TreeSpec { seed: 7, ..Default::default() }, canvas));
        for k in 1..=34 {
            assert!(!tree(&TreeSpec { base_tree_type: k, ..Default::default() }, canvas).is_empty(), "tree {k}");
        }
        for k in 1..=FRAME_STYLES.len() as u32 {
            assert!(!picture_frame(&FrameSpec { frame: k, ..Default::default() }, canvas).is_empty(), "frame {k}");
        }
        let path = default_flame_path(canvas);
        for t in [
            FlameType::OneFlameAlongPath,
            FlameType::MultipleFlamesAlongPath,
            FlameType::MultipleFlamesPathDirections,
            FlameType::MultipleFlamesVariousAngle,
            FlameType::CandleLight,
            FlameType::MultipleFlamesOneDirection,
        ] {
            assert!(!flame(&FlameSpec { flame_type: t, ..Default::default() }, std::slice::from_ref(&path)).is_empty(), "{t:?}");
        }
    }
}
