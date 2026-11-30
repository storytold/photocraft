//! Scripted patterns: Edit › Fill › Pattern with Script on lays the chosen pattern out as separate tiles instead of a
//! plain repeat. Brick Fill, Cross Weave and Symmetry Fill ([`symmetry`]) paint today; the others extend [`SCRIPTS`],
//! [`controls`] and [`render`] with their own layout.
//!
//! Every script shares the per-tile Color and Brightness randomness ([`Jitter`]): at 0 a tile keeps the pattern's
//! exact colours, above 0 each placed tile drifts by its own random amount. Areas no tile covers stay transparent.

use photocraft_geom::Rect;

use crate::pattern::{Placement, Tile};

pub mod symmetry;

pub use symmetry::{SYMMETRY_TYPES, SymmetryFill};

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
pub const SUPPORTED: [&str; 3] = ["brickFill", "crossWeave", "symmetryFill"];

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
}

impl Control {
    const fn new(key: &'static str, default: f64, min: f64, max: f64, decimals: u32) -> Control {
        Control { key, default, min, max, decimals }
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
        "crossWeave" => {
            let (lo, hi) = spacing_range(width, height);
            Some(vec![
                Control::new("patternScale", 1.0, 0.1, 1.25, 2),
                Control::new("spacing", 0.0, lo, hi, 0),
                Control::new("colorRandomness", 0.05, 0.0, 1.0, 2),
                Control::new("brightnessRandomness", 0.1, 0.0, 1.0, 2),
            ])
        }
        "symmetryFill" => Some(vec![
            Control::new("symmetryType", symmetry::DEFAULT_TYPE as f64, 1.0, SYMMETRY_TYPES.len() as f64, 0),
            Control::new("patternScale", 1.0, 0.25, 1.25, 2),
            Control::new("translationAlongWidth", 75.0, -100.0, 100.0, 0),
            Control::new("translationAlongHeight", 75.0, -100.0, 100.0, 0),
            Control::new("colorRandomness", 0.05, 0.0, 1.0, 2),
            Control::new("brightnessRandomness", 0.1, 0.0, 1.0, 2),
        ]),
        _ => None,
    }
}

/// Where a scripted pattern goes: the area it paints and the centre the symmetry turns about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub rect: Rect,
    pub centre: (f64, f64),
}

/// `script` laid out over `area` with a `width` x `height` pattern: its values from `value` (by [`Control`] key, each in
/// its range) and `seed` for the per-tile randomness. `None` for a script that does not paint yet.
pub fn render(script: &str, value: impl Fn(&str) -> f64, seed: u64, tile: &Tile, (width, height): (u32, u32), area: Area) -> Option<Vec<[f32; 4]>> {
    let jitter = Jitter { color: value("colorRandomness") as f32, brightness: value("brightnessRandomness") as f32, seed };
    match script {
        "brickFill" => {
            let brick = BrickFill {
                scale: value("patternScale"),
                spacing: value("spacing"),
                offset: value("offsetBetweenRows"),
                angle: value("patternRotateAngle"),
                jitter,
            };
            Some(brick.render(tile, width, height, area.rect))
        }
        "crossWeave" => Some(CrossWeave { scale: value("patternScale"), spacing: value("spacing"), jitter }.render(tile, width, height, area.rect)),
        "symmetryFill" => {
            let fill = SymmetryFill {
                kind: value("symmetryType"),
                scale: value("patternScale"),
                shift: (value("translationAlongWidth"), value("translationAlongHeight")),
                centre: area.centre,
                jitter,
            };
            Some(fill.render(tile, width, height, area.rect))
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
/// frontmost tiles all let some of it through ever reaches it; an opaque tile ends the pixel at once. A tile that is
/// transparent at the pixel does not count, so it cannot use up the limit before the tiles that show there.
const MAX_LAYERS: usize = 1024;

/// Most tiles looked at for one pixel, transparent there or not: the work bound when many overlapping tiles are clear
/// at that pixel (a mostly transparent pattern at the largest overlap).
const MAX_VISITS: usize = 16 * MAX_LAYERS;

/// A repeatable value for tile `(row, col)` from `seed`, independent of the colour drift.
fn tile_bits(seed: u64, row: i64, col: i64) -> u64 {
    let mut z = (seed ^ 0xD6E8_FEB8_6659_FD93)
        .wrapping_add((row as u64).wrapping_mul(0xA076_1D64_78BD_642F))
        .wrapping_add((col as u64).wrapping_mul(0xE703_7ED1_A0B4_28DB));
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Adds tile colour `q`, drifted by `d`, behind what `acc` already holds (front to back: what is in front covers it).
fn blend_behind(acc: &mut [f32; 4], mut q: [f32; 4], d: [f32; 3]) {
    // Without a drift a tile keeps its exact colour, also a float one past 1.
    for ch in 0..3 {
        if d[ch] != 0.0 {
            q[ch] = (q[ch] + d[ch]).clamp(0.0, 1.0);
        }
    }
    let k = q[3] * (1.0 - acc[3]);
    for ch in 0..3 {
        acc[ch] += q[ch] * k;
    }
    acc[3] += k;
}

/// The straight colour of a front-to-back sum; transparent where no tile covered the pixel.
fn finish(acc: [f32; 4]) -> [f32; 4] {
    if acc[3] > 0.0 { [acc[0] / acc[3], acc[1] / acc[3], acc[2] / acc[3], acc[3].min(1.0)] } else { [0.0; 4] }
}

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
                let (mut layers, mut visits) = (0, 0);
                'rows: for row in (low_row..=top_row).rev() {
                    // Only the tiles of this row whose centre lies in the turned rectangle around the pixel cover it.
                    let Some((lo, hi)) = span(&corners, row as f64 * pitch_y + th / 2.0 - py) else { continue };
                    let row_shift = if row.rem_euclid(2) == 1 { shift } else { 0.0 };
                    let right = ((px + hi + row_shift - tw / 2.0) / pitch_x).floor() as i64;
                    let left = ((px + lo + row_shift - tw / 2.0) / pitch_x).ceil() as i64;
                    for col in (left..=right).rev() {
                        if layers >= MAX_LAYERS || visits >= MAX_VISITS || acc[3] >= 1.0 {
                            break 'rows;
                        }
                        let place = placement(row, col);
                        let (u, v) = place.map(px, py);
                        if !(0.0..f64::from(width)).contains(&u) || !(0.0..f64::from(height)).contains(&v) {
                            continue;
                        }
                        visits += 1;
                        let q = tile.sample_area(&place, px, py);
                        if q[3] <= 0.0 {
                            continue;
                        }
                        layers += 1;
                        blend_behind(&mut acc, q, self.jitter.offsets(row, col));
                    }
                }
                out[i] = finish(acc);
                i += 1;
            }
        }
        out
    }
}

/// Cross Weave: a basket weave on a square grid of cells, each as wide as the mean of the tile's sides plus the spacing.
/// The cells alternate like a checkerboard between the tile lying flat and the tile turned a quarter (the origin cell),
/// every tile centred half its longer side right of and below its cell's corner, so a 40 x 30 tile leaves a 5 x 5 hole
/// at every 35 px grid point. Each tile is also turned half way or not at random (flat ones lie at 0° or 180°, upright
/// ones at 90° either way), as in the reference result with no colour randomness.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrossWeave {
    /// Tile size as a fraction (0.1..1.25).
    pub scale: f64,
    /// Pixels between neighbouring tiles; negative overlaps them.
    pub spacing: f64,
    pub jitter: Jitter,
}

impl CrossWeave {
    /// Whether cell `(row, col)` holds the tile turned a quarter.
    pub fn upright(row: i64, col: i64) -> bool {
        (row + col).rem_euclid(2) == 0
    }

    /// The tiles of a `width` x `height` pattern woven over `rect` (row-major straight RGBA, transparent in the holes).
    /// Later tiles (down, then right) lie over earlier ones where they overlap.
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
        // At least a pixel between cells, so every layout ends.
        let pitch = ((tw + th) / 2.0 + spacing).max(1.0);
        // A tile's centre lies this far right of and below its cell's corner, and reaches at most this far from it.
        let reach = tw.max(th) / 2.0;
        let centre = |i: i64| i as f64 * pitch + reach;
        let placement = |row: i64, col: i64| {
            let quarter = if Self::upright(row, col) { 90.0 } else { 0.0 };
            let angle: f64 = quarter + if tile_bits(self.jitter.seed, row, col) & 1 == 1 { 180.0 } else { 0.0 };
            let (c, s) = (angle.to_radians().cos(), angle.to_radians().sin());
            // The corner the tile's (0, 0) lands on once it is turned about its centre (y down, counter-clockwise).
            let (hx, hy) = (-tw / 2.0, -th / 2.0);
            let origin = (centre(col) + hx * c + hy * s, centre(row) - hx * s + hy * c);
            Placement::anchored(origin, true, (0.0, 0.0), scale as f32, angle as f32)
        };
        let mut i = 0;
        for y in rect.y0..rect.y1 {
            let py = f64::from(y) + 0.5;
            // Rows and columns whose tiles can reach this pixel, the last drawn (topmost) first.
            let top_row = (py / pitch).floor() as i64;
            let low_row = ((py - 2.0 * reach) / pitch).ceil() as i64;
            for x in rect.x0..rect.x1 {
                let px = f64::from(x) + 0.5;
                let right = (px / pitch).floor() as i64;
                let left = ((px - 2.0 * reach) / pitch).ceil() as i64;
                let mut acc = [0.0f32; 4];
                let (mut layers, mut visits) = (0, 0);
                'rows: for row in (low_row..=top_row).rev() {
                    for col in (left..=right).rev() {
                        if layers >= MAX_LAYERS || visits >= MAX_VISITS || acc[3] >= 1.0 {
                            break 'rows;
                        }
                        // A flat tile reaches half its width across and half its height down; an upright one the other way.
                        let (ax, ay) = if Self::upright(row, col) { (th / 2.0, tw / 2.0) } else { (tw / 2.0, th / 2.0) };
                        if (px - centre(col)).abs() > ax || (py - centre(row)).abs() > ay {
                            continue;
                        }
                        let place = placement(row, col);
                        let (u, v) = place.map(px, py);
                        if !(0.0..f64::from(width)).contains(&u) || !(0.0..f64::from(height)).contains(&v) {
                            continue;
                        }
                        visits += 1;
                        let q = tile.sample_area(&place, px, py);
                        if q[3] <= 0.0 {
                            continue;
                        }
                        layers += 1;
                        blend_behind(&mut acc, q, self.jitter.offsets(row, col));
                    }
                }
                out[i] = finish(acc);
                i += 1;
            }
        }
        out
    }
}
