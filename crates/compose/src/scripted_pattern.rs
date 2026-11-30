//! Scripted patterns: Edit › Fill › Pattern with Script on lays the chosen pattern out as separate tiles instead of a
//! plain repeat. Brick Fill and Spiral paint today; the others extend [`SCRIPTS`], [`controls`] and [`render`] with their
//! own layout.
//!
//! Every script shares the per-tile Color and Brightness randomness ([`Jitter`]): at 0 a tile keeps the pattern's
//! exact colours, above 0 each placed tile drifts by its own random amount. Areas no tile covers stay transparent.

use std::f64::consts::{PI, TAU};

use photocraft_geom::Rect;

use crate::pattern::{Placement, Tile};

/// The scripts in the Script list's order: (parameter value, name). The name is also the script dialog's title.
pub const SCRIPTS: [(&str, &str); 6] = [
    ("brickFill", "Brick Fill"),
    ("crossWeave", "Cross Weave"),
    ("placeAlongPath", "Place Along Path"),
    ("randomFill", "Random Fill"),
    ("spiral", "Spiral"),
    ("symmetryFill", "Symmetry Fill"),
];

/// The scripts that paint today; the rest are listed but answer "not supported yet".
pub const SUPPORTED: [&str; 2] = ["brickFill", "spiral"];

/// The parameter value of a script name, matched without regard to case.
pub fn script_key(name: &str) -> Option<&'static str> {
    SCRIPTS.iter().map(|(k, _)| *k).find(|k| k.eq_ignore_ascii_case(name))
}

/// One value of a script dialog: its parameter key, factory value and range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Control {
    pub key: &'static str,
    pub default: f64,
    pub min: f64,
    pub max: f64,
    /// The most digits shown after the decimal mark.
    pub decimals: u32,
    /// A check box rather than a number: off is 0, on is 1.
    pub toggle: bool,
}

impl Control {
    const fn new(key: &'static str, default: f64, min: f64, max: f64, decimals: u32) -> Control {
        Control { key, default, min, max, decimals, toggle: false }
    }

    const fn toggle(key: &'static str, on: bool) -> Control {
        Control { key, default: if on { 1.0 } else { 0.0 }, min: 0.0, max: 1.0, decimals: 0, toggle: true }
    }

    /// `v` inside the range; a non-finite value takes the factory value.
    pub fn clamp(&self, v: f64) -> f64 {
        if v.is_finite() { v.clamp(self.min, self.max) } else { self.default }
    }
}

/// The Spacing range for a `width` x `height` pattern tile, in pixels: up to three tile widths apart, and overlapping
/// by up to the shorter side less 2 px (the measured -28 to 120 for a 40 x 30 tile). It does not change with the scale.
pub fn spacing_range(width: u32, height: u32) -> (f64, f64) {
    let min = -f64::from(width.min(height).saturating_sub(2));
    (min, 3.0 * f64::from(width))
}

/// The Ring spacing and Pattern spacing range of Spiral for a `width` x `height` tile, in pixels: the same overlap as
/// [`spacing_range`], and up to two and a half tile widths apart (the measured -28 to 100 for a 40 x 30 tile).
pub fn spiral_spacing_range(width: u32, height: u32) -> (f64, f64) {
    (spacing_range(width, height).0, 2.5 * f64::from(width))
}

/// The values of `script` in its dialog's order, for a `width` x `height` pattern; `None` for an unknown script or one
/// that does not paint yet.
pub fn controls(script: &str, width: u32, height: u32) -> Option<Vec<Control>> {
    match script {
        "brickFill" => {
            let (lo, hi) = spacing_range(width, height);
            Some(vec![
                Control::new("patternScale", 1.0, 0.1, 1.25, 2),
                Control::new("spacing", 0.0, lo, hi, 0),
                Control::new("offsetBetweenRows", 50.0, -100.0, 100.0, 0),
                Control::new("colorRandomness", 0.05, 0.0, 1.0, 2),
                Control::new("brightnessRandomness", 0.1, 0.0, 1.0, 2),
                Control::new("patternRotateAngle", 0.0, -180.0, 180.0, 0),
            ])
        }
        "spiral" => {
            let (lo, hi) = spiral_spacing_range(width, height);
            Some(vec![
                Control::new("patternScale", 1.0, 0.1, 1.25, 2),
                Control::new("ringSpacing", 0.0, lo, hi, 0),
                Control::new("patternSpacing", 0.0, lo, hi, 0),
                Control::toggle("keepUpright", false),
                Control::new("colorRandomness", 0.05, 0.0, 1.0, 2),
                Control::new("brightnessRandomness", 0.1, 0.0, 1.0, 2),
            ])
        }
        _ => None,
    }
}

/// `script` laid out over `rect` of the document `canvas` (its bounds) with a `size` (width, height) pattern, its values read
/// with `get` (already in range) and the per-tile randomness repeatable for `seed`; `None` for a script that does not
/// paint.
pub fn render(script: &str, get: &dyn Fn(&str) -> f64, seed: u64, canvas: Rect, tile: &Tile, size: (u32, u32), rect: Rect) -> Option<Vec<[f32; 4]>> {
    let (width, height) = size;
    let jitter = Jitter { color: get("colorRandomness") as f32, brightness: get("brightnessRandomness") as f32, seed };
    match script {
        "brickFill" => {
            let brick =
                BrickFill { scale: get("patternScale"), spacing: get("spacing"), offset: get("offsetBetweenRows"), angle: get("patternRotateAngle"), jitter };
            Some(brick.render(tile, width, height, rect))
        }
        "spiral" => {
            let spiral = Spiral {
                scale: get("patternScale"),
                ring_spacing: get("ringSpacing"),
                pattern_spacing: get("patternSpacing"),
                upright: get("keepUpright") >= 0.5,
                centre: ((f64::from(canvas.x0) + f64::from(canvas.x1)) / 2.0, (f64::from(canvas.y0) + f64::from(canvas.y1)) / 2.0),
                jitter,
            };
            Some(spiral.render(tile, width, height, rect))
        }
        _ => None,
    }
}

/// Per-tile colour and brightness drift, both 0..1, repeatable for one `seed`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Jitter {
    pub color: f32,
    pub brightness: f32,
    pub seed: u64,
}

/// How far each channel moves at randomness 1: a quarter of the range, so the default 0.05 / 0.1 shift a channel by a
/// few levels (one measured tile: blue 245 instead of 255).
const JITTER_REACH: f32 = 0.25;

impl Jitter {
    /// The change added to each channel of tile `(row, col)`: its own colour offsets plus one shared brightness offset.
    fn offsets(&self, row: i64, col: i64) -> [f32; 3] {
        if self.color <= 0.0 && self.brightness <= 0.0 {
            return [0.0; 3];
        }
        let mut state = self.seed ^ (row as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (col as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
        let mut next = || {
            // splitmix64: a well-mixed value per call, in -1..1.
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            ((z >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
        };
        let light = next() * self.brightness * JITTER_REACH;
        let mut out = [0.0; 3];
        for o in &mut out {
            *o = next() * self.color * JITTER_REACH + light;
        }
        out
    }
}

/// Brick Fill: rows of whole tiles from the canvas origin, every second row shifted by a share of the tile width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrickFill {
    /// Tile size as a fraction (0.1..1.25).
    pub scale: f64,
    /// Pixels between neighbouring tiles, across and down; negative overlaps them.
    pub spacing: f64,
    /// Shift of every second row to the left, in percent of the tile width (negative shifts right).
    pub offset: f64,
    /// Rotation of each tile about its centre, degrees counter-clockwise.
    pub angle: f64,
    pub jitter: Jitter,
}

/// Most tiles composited into one pixel, front to back: bounds the work of extreme overlaps. Only a pixel whose
/// frontmost tiles all let some of it through ever reaches it; an opaque tile ends the pixel at once.
const MAX_LAYERS: usize = 1024;

/// The x range where the convex polygon `corners` (in order) meets the line at height `y`, if it does.
fn span(corners: &[(f64, f64); 4], y: f64) -> Option<(f64, f64)> {
    let mut range: Option<(f64, f64)> = None;
    for i in 0..4 {
        let (a, b) = (corners[i], corners[(i + 1) % 4]);
        if (a.1 - y) * (b.1 - y) > 0.0 {
            continue;
        }
        let x = if a.1 == b.1 { [a.0, b.0] } else { [a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1); 2] };
        for x in x {
            range = Some(range.map_or((x, x), |(lo, hi)| (lo.min(x), hi.max(x))));
        }
    }
    range
}

impl BrickFill {
    /// The tiles of a `width` x `height` pattern laid out over `rect` (row-major straight RGBA, transparent where no
    /// tile lies). Later tiles (down, then right) lie over earlier ones where they overlap.
    pub fn render(&self, tile: &Tile, width: u32, height: u32, rect: Rect) -> Vec<[f32; 4]> {
        let len = rect.width() as usize * rect.height() as usize;
        let mut out = vec![[0.0f32; 4]; len];
        // At the f32 precision the placement maps with, so the tile bounds here are the ones it samples.
        let scale = if self.scale.is_finite() && self.scale > 0.0 { f64::from(self.scale as f32) } else { 1.0 };
        let (tw, th) = (f64::from(width) * scale, f64::from(height) * scale);
        if len == 0 || tw <= 0.0 || th <= 0.0 {
            return out;
        }
        let spacing = if self.spacing.is_finite() { self.spacing } else { 0.0 };
        // At least a pixel between tile origins, so every layout ends.
        let (pitch_x, pitch_y) = ((tw + spacing).max(1.0), (th + spacing).max(1.0));
        let shift = if self.offset.is_finite() { self.offset / 100.0 * tw } else { 0.0 };
        let angle = if self.angle.is_finite() { self.angle } else { 0.0 };
        let (c, s) = (angle.to_radians().cos(), angle.to_radians().sin());
        // The tile centres that put a pixel inside their tile form the turned tile rectangle around the pixel: its
        // corners, relative to the pixel, and how far it reaches down.
        let (a, b) = (tw / 2.0, th / 2.0);
        let corners = [(a, b), (a, -b), (-a, -b), (-a, b)].map(|(hx, hy)| (hx * c + hy * s, -hx * s + hy * c));
        let reach_y = s.abs() * a + c.abs() * b;
        let placement = |row: i64, col: i64| {
            let x0 = col as f64 * pitch_x - if row.rem_euclid(2) == 1 { shift } else { 0.0 };
            let y0 = row as f64 * pitch_y;
            let (cx, cy) = (x0 + tw / 2.0, y0 + th / 2.0);
            // The corner the tile's (0, 0) lands on once it is turned about its centre (y down, counter-clockwise).
            let (hx, hy) = (-tw / 2.0, -th / 2.0);
            let origin = (cx + hx * c + hy * s, cy - hx * s + hy * c);
            Placement::anchored(origin, true, (0.0, 0.0), scale as f32, angle as f32)
        };
        let mut i = 0;
        for y in rect.y0..rect.y1 {
            let py = f64::from(y) + 0.5;
            // Rows whose tiles can reach this line, the last drawn (topmost) first.
            let top_row = ((py + reach_y - th / 2.0) / pitch_y).floor() as i64;
            let low_row = ((py - reach_y - th / 2.0) / pitch_y).ceil() as i64;
            for x in rect.x0..rect.x1 {
                let px = f64::from(x) + 0.5;
                let mut acc = [0.0f32; 4];
                let mut layers = 0;
                'rows: for row in (low_row..=top_row).rev() {
                    // Only the tiles of this row whose centre lies in the turned rectangle around the pixel cover it.
                    let Some((lo, hi)) = span(&corners, row as f64 * pitch_y + th / 2.0 - py) else { continue };
                    let row_shift = if row.rem_euclid(2) == 1 { shift } else { 0.0 };
                    let right = ((px + hi + row_shift - tw / 2.0) / pitch_x).floor() as i64;
                    let left = ((px + lo + row_shift - tw / 2.0) / pitch_x).ceil() as i64;
                    for col in (left..=right).rev() {
                        if layers >= MAX_LAYERS || acc[3] >= 1.0 {
                            break 'rows;
                        }
                        let place = placement(row, col);
                        let (u, v) = place.map(px, py);
                        if !(0.0..f64::from(width)).contains(&u) || !(0.0..f64::from(height)).contains(&v) {
                            continue;
                        }
                        layers += 1;
                        let mut q = tile.sample_area(&place, px, py);
                        let d = self.jitter.offsets(row, col);
                        // Without a drift a tile keeps its exact colour, also a float one past 1.
                        for ch in 0..3 {
                            if d[ch] != 0.0 {
                                q[ch] = (q[ch] + d[ch]).clamp(0.0, 1.0);
                            }
                        }
                        // Front to back: what is already in front covers this tile.
                        let k = q[3] * (1.0 - acc[3]);
                        for ch in 0..3 {
                            acc[ch] += q[ch] * k;
                        }
                        acc[3] += k;
                    }
                }
                if acc[3] > 0.0 {
                    out[i] = [acc[0] / acc[3], acc[1] / acc[3], acc[2] / acc[3], acc[3].min(1.0)];
                }
                i += 1;
            }
        }
        out
    }
}

/// Spiral: tiles one after another along a spiral that starts at `centre` and winds outwards counter-clockwise, its rings
/// one tile height plus the Ring spacing apart and its tiles one tile width plus the Pattern spacing apart along the
/// curve. Each tile turns with the curve (its top towards the centre) unless kept upright. Later, outer tiles lie over
/// earlier ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spiral {
    /// Tile size as a fraction (0.1..1.25).
    pub scale: f64,
    /// Pixels between neighbouring rings; negative overlaps them.
    pub ring_spacing: f64,
    /// Pixels between neighbouring tiles along the curve; negative overlaps them.
    pub pattern_spacing: f64,
    /// Keep every tile upright instead of turning it with the curve.
    pub upright: bool,
    /// Where the spiral starts, in document pixels.
    pub centre: (f64, f64),
    pub jitter: Jitter,
}

/// Most tile positions worked out once per fill; a layout with more works each one out where a pixel needs it.
const MAX_TABLE: usize = 1 << 20;

/// Most tiles tried for one pixel: bounds the work of layouts packed far tighter than a tile.
const MAX_CANDIDATES: usize = 4096;

/// The spiral r = `b` θ, θ from 0 at the centre.
#[derive(Clone, Copy)]
struct Curve {
    b: f64,
}

impl Curve {
    /// The length of the curve from the centre to angle `t`.
    fn arc(self, t: f64) -> f64 {
        0.5 * self.b * (t * (1.0 + t * t).sqrt() + t.asinh())
    }

    /// The angle at curve length `s`. Starts above the answer (the length grows at least as fast as `b` t and as `b` t²/2),
    /// from where Newton's steps on the convex length fall towards it without passing it.
    fn angle_at(self, s: f64) -> f64 {
        if s.is_nan() || s <= 0.0 {
            return 0.0;
        }
        let mut t = (s / self.b).min((2.0 * s / self.b).sqrt());
        for _ in 0..64 {
            let next = (t - (self.arc(t) - s) / (self.b * (1.0 + t * t).sqrt())).max(0.0);
            let done = (t - next).abs() <= 1e-12 * (1.0 + t);
            t = next;
            if done {
                break;
            }
        }
        t
    }
}

impl Spiral {
    /// The tiles of a `width` x `height` pattern laid along the spiral over `rect` (row-major straight RGBA, transparent
    /// where no tile lies).
    pub fn render(&self, tile: &Tile, width: u32, height: u32, rect: Rect) -> Vec<[f32; 4]> {
        let len = rect.width() as usize * rect.height() as usize;
        let mut out = vec![[0.0f32; 4]; len];
        // At the f32 precision the placement maps with, so the tile bounds here are the ones it samples.
        let scale = if self.scale.is_finite() && self.scale > 0.0 { f64::from(self.scale as f32) } else { 1.0 };
        let (tw, th) = (f64::from(width) * scale, f64::from(height) * scale);
        let (cx, cy) = self.centre;
        if len == 0 || tw <= 0.0 || th <= 0.0 || !cx.is_finite() || !cy.is_finite() {
            return out;
        }
        let finite = |v: f64| if v.is_finite() { v } else { 0.0 };
        // At least a pixel between rings and between tiles, so every layout ends.
        let ring = (th + finite(self.ring_spacing)).max(1.0);
        let pitch = (tw + finite(self.pattern_spacing)).max(1.0);
        let curve = Curve { b: ring / TAU };
        // A tile can cover a pixel only when its centre lies within half its diagonal.
        let reach = tw.hypot(th) / 2.0;
        let far = [(rect.x0, rect.y0), (rect.x1, rect.y0), (rect.x0, rect.y1), (rect.x1, rect.y1)]
            .iter()
            .map(|&(x, y)| (f64::from(x) - cx).hypot(f64::from(y) - cy))
            .fold(0.0, f64::max);
        let last = (curve.arc((far + reach) / curve.b) / pitch).ceil();
        // Each tile's angle on the curve, worked out once when the layout is small enough.
        let table: Vec<f64> = if last < MAX_TABLE as f64 { (0..=last as usize).map(|n| curve.angle_at(n as f64 * pitch)).collect() } else { Vec::new() };
        let angle_of = |n: i64| table.get(n as usize).copied().unwrap_or_else(|| curve.angle_at(n as f64 * pitch));
        let placement = |n: i64| {
            let t = angle_of(n);
            let r = curve.b * t;
            let (sin, cos) = t.sin_cos();
            // The centre on the curve (y down) and the direction the curve runs there, counter-clockwise.
            let (x, y) = (cx + r * cos, cy - r * sin);
            let angle = if self.upright { 0.0 } else { (curve.b * sin + r * cos).atan2(curve.b * cos - r * sin).to_degrees() };
            let (c, s) = (angle.to_radians().cos(), angle.to_radians().sin());
            // The corner the tile's (0, 0) lands on once it is turned about its centre (y down, counter-clockwise).
            let (hx, hy) = (-tw / 2.0, -th / 2.0);
            Placement::anchored((x + hx * c + hy * s, y - hx * s + hy * c), true, (0.0, 0.0), scale as f32, angle as f32)
        };
        let mut spans: Vec<(i64, i64)> = Vec::new();
        let mut i = 0;
        for y in rect.y0..rect.y1 {
            let py = f64::from(y) + 0.5;
            for x in rect.x0..rect.x1 {
                let px = f64::from(x) + 0.5;
                let (dx, dy) = (px - cx, cy - py);
                let r = dx.hypot(dy);
                let phi = dy.atan2(dx).rem_euclid(TAU);
                // The curve within reach lies between these angles, and on each turn only within `half` of the pixel's
                // own direction: a point at angle δ from it is at least 2 √(r ρ) sin(δ/2) away.
                let (lo, hi) = (((r - reach) / curve.b).max(0.0), (r + reach) / curve.b);
                let q = reach / (2.0 * (r * (r - reach).max(0.0)).sqrt());
                let half = if q.is_finite() && q < 1.0 { 2.0 * q.asin() } else { PI };
                // The tiles near the pixel on each turn, the outermost (topmost) turn first, until enough to try.
                spans.clear();
                let first = ((lo - half - phi) / TAU).ceil() as i64;
                let turns = ((hi + half - phi) / TAU).floor() as i64;
                let mut count = 0;
                for k in (first..=turns).rev() {
                    let t = phi + TAU * k as f64;
                    let (a, b) = ((t - half).max(lo), (t + half).min(hi));
                    if a > b {
                        continue;
                    }
                    let (n0, n1) = ((curve.arc(a) / pitch).floor().max(0.0) as i64, (curve.arc(b) / pitch).ceil() as i64);
                    match spans.last_mut() {
                        Some(last) if n1 + 1 >= last.0 => last.0 = last.0.min(n0),
                        _ => spans.push((n0, n1)),
                    }
                    count += n1 - n0 + 1;
                    if count > MAX_CANDIDATES as i64 {
                        break;
                    }
                }
                let mut acc = [0.0f32; 4];
                let (mut layers, mut tried) = (0, 0);
                'tiles: for &(n0, n1) in &spans {
                    for n in (n0..=n1).rev() {
                        tried += 1;
                        if layers >= MAX_LAYERS || tried > MAX_CANDIDATES || acc[3] >= 1.0 {
                            break 'tiles;
                        }
                        let place = placement(n);
                        let (u, v) = place.map(px, py);
                        if !(0.0..f64::from(width)).contains(&u) || !(0.0..f64::from(height)).contains(&v) {
                            continue;
                        }
                        layers += 1;
                        let mut q = tile.sample_area(&place, px, py);
                        let d = self.jitter.offsets(n, 0);
                        // Without a drift a tile keeps its exact colour, also a float one past 1.
                        for ch in 0..3 {
                            if d[ch] != 0.0 {
                                q[ch] = (q[ch] + d[ch]).clamp(0.0, 1.0);
                            }
                        }
                        // Front to back: what is already in front covers this tile.
                        let k = q[3] * (1.0 - acc[3]);
                        for ch in 0..3 {
                            acc[ch] += q[ch] * k;
                        }
                        acc[3] += k;
                    }
                }
                if acc[3] > 0.0 {
                    out[i] = [acc[0] / acc[3], acc[1] / acc[3], acc[2] / acc[3], acc[3].min(1.0)];
                }
                i += 1;
            }
        }
        out
    }
}
