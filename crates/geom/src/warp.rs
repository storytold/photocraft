//! Warp geometry shared by Edit › Transform › Warp, smart-object warps and Warp Text.
//!
//! Two kinds of warp, both forward maps from a source box to document space:
//! - **Styles** ([`WarpStyle`], Photoshop's fifteen presets plus bend and horizontal/vertical
//!   distortion, the PSD `warp` descriptor's `warpStyle`/`warpValue`/`warpPerspective*`). Each
//!   is a single bicubic Bezier patch whose control grid follows the bend: measured from
//!   Photoshop's renders (see [`preset_grid`]), not taken from Adobe's code. Every style is the
//!   identity at bend 0 and continuous in the bend.
//! - **Custom meshes** ([`BezierMesh`]): a grid of bicubic Bezier patches. The default is one
//!   patch (a 4×4 control grid); split warps add patch rows/columns by exact de Casteljau
//!   subdivision, so splitting never changes the shape.
//! - **Cylinder** ([`WarpStyle::Cylinder`], Transform Warp only): seven `warpValues` that
//!   Photoshop turns into a 4 × 1 patch mesh wrapping the contents round a cylinder; see
//!   [`cylinder_mesh`].
//!
//! Pure geometry: resampling lives in `photocraft-algo::warp`.

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};

/// Warp style: none, a custom mesh, or one of Photoshop's presets (menu order).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(rename_all = "camelCase")]
pub enum WarpStyle {
    #[default]
    None,
    Custom,
    Arc,
    ArcLower,
    ArcUpper,
    Arch,
    Bulge,
    ShellLower,
    ShellUpper,
    Flag,
    Wave,
    Fish,
    Rise,
    Fisheye,
    Inflate,
    Squeeze,
    Twist,
    /// Edit › Transform › Warp's Cylinder (`warpCylinder`): not one of the fifteen bend presets
    /// (Warp Text doesn't have it), it takes seven values instead of a bend; see
    /// [`Warp::cylinder`].
    Cylinder,
}

impl WarpStyle {
    /// The fifteen presets in Photoshop's menu order.
    pub const PRESETS: [WarpStyle; 15] = [
        WarpStyle::Arc,
        WarpStyle::ArcLower,
        WarpStyle::ArcUpper,
        WarpStyle::Arch,
        WarpStyle::Bulge,
        WarpStyle::ShellLower,
        WarpStyle::ShellUpper,
        WarpStyle::Flag,
        WarpStyle::Wave,
        WarpStyle::Fish,
        WarpStyle::Rise,
        WarpStyle::Fisheye,
        WarpStyle::Inflate,
        WarpStyle::Squeeze,
        WarpStyle::Twist,
    ];

    /// The styles every Warp menu lists: none, custom and the presets. [`WarpStyle::Cylinder`] is
    /// not one of them: Transform Warp's menu adds it after these (it has its own editor there),
    /// while Warp Text has no cylinder.
    pub fn all() -> impl Iterator<Item = WarpStyle> {
        [WarpStyle::None, WarpStyle::Custom].into_iter().chain(Self::PRESETS)
    }

    /// PSD `warpStyle` enum value (`warpArc`, `warpCustom`, `warpNone`…).
    pub fn psd_name(self) -> &'static str {
        match self {
            WarpStyle::None => "warpNone",
            WarpStyle::Custom => "warpCustom",
            WarpStyle::Arc => "warpArc",
            WarpStyle::ArcLower => "warpArcLower",
            WarpStyle::ArcUpper => "warpArcUpper",
            WarpStyle::Arch => "warpArch",
            WarpStyle::Bulge => "warpBulge",
            WarpStyle::ShellLower => "warpShellLower",
            WarpStyle::ShellUpper => "warpShellUpper",
            WarpStyle::Flag => "warpFlag",
            WarpStyle::Wave => "warpWave",
            WarpStyle::Fish => "warpFish",
            WarpStyle::Rise => "warpRise",
            WarpStyle::Fisheye => "warpFisheye",
            WarpStyle::Inflate => "warpInflate",
            WarpStyle::Squeeze => "warpSqueeze",
            WarpStyle::Twist => "warpTwist",
            WarpStyle::Cylinder => "warpCylinder",
        }
    }

    /// Short id used by commands (`arc`, `arcLower`, `custom`, `none`).
    pub fn id(self) -> &'static str {
        let p = self.psd_name().trim_start_matches("warp");
        // Lower-case first letter without allocating: every id is listed.
        match p {
            "None" => "none",
            "Custom" => "custom",
            "Arc" => "arc",
            "ArcLower" => "arcLower",
            "ArcUpper" => "arcUpper",
            "Arch" => "arch",
            "Bulge" => "bulge",
            "ShellLower" => "shellLower",
            "ShellUpper" => "shellUpper",
            "Flag" => "flag",
            "Wave" => "wave",
            "Fish" => "fish",
            "Rise" => "rise",
            "Fisheye" => "fisheye",
            "Inflate" => "inflate",
            "Squeeze" => "squeeze",
            "Cylinder" => "cylinder",
            _ => "twist",
        }
    }

    /// Menu label (`Arc Lower`).
    pub fn label(self) -> &'static str {
        match self {
            WarpStyle::None => "None",
            WarpStyle::Custom => "Custom",
            WarpStyle::Arc => "Arc",
            WarpStyle::ArcLower => "Arc Lower",
            WarpStyle::ArcUpper => "Arc Upper",
            WarpStyle::Arch => "Arch",
            WarpStyle::Bulge => "Bulge",
            WarpStyle::ShellLower => "Shell Lower",
            WarpStyle::ShellUpper => "Shell Upper",
            WarpStyle::Flag => "Flag",
            WarpStyle::Wave => "Wave",
            WarpStyle::Fish => "Fish",
            WarpStyle::Rise => "Rise",
            WarpStyle::Fisheye => "Fisheye",
            WarpStyle::Inflate => "Inflate",
            WarpStyle::Squeeze => "Squeeze",
            WarpStyle::Twist => "Twist",
            WarpStyle::Cylinder => "Cylinder",
        }
    }

    /// Parses a short id, a PSD name or a label (case-insensitive, spaces ignored).
    pub fn parse(s: &str) -> Option<WarpStyle> {
        let k: String = s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
        Self::all().chain([WarpStyle::Cylinder]).find(|w| w.id().to_ascii_lowercase() == k || w.psd_name().to_ascii_lowercase() == k)
    }

    /// One of the fifteen bend presets ([`Self::PRESETS`]).
    pub fn is_preset(self) -> bool {
        Self::PRESETS.contains(&self)
    }

    /// Where a preset's bend handle sits on its box before the warp, as `(across, down)` fractions of the box for the
    /// horizontal orientation (a vertical warp swaps them); `None` for a style with no bend. Measured on the
    /// reference application (#22370): the handle is the warp's image of this point.
    pub fn bend_handle(self) -> Option<(f64, f64)> {
        Some(match self {
            WarpStyle::Arc | WarpStyle::ArcUpper | WarpStyle::Arch | WarpStyle::Bulge | WarpStyle::ShellUpper | WarpStyle::Inflate | WarpStyle::Squeeze => {
                (0.5, 0.0)
            }
            WarpStyle::ArcLower | WarpStyle::ShellLower => (0.5, 1.0),
            WarpStyle::Flag | WarpStyle::Fish => (0.25, 0.0),
            WarpStyle::Wave => (0.25, 0.5),
            WarpStyle::Rise => (0.0, 0.0),
            WarpStyle::Fisheye => (0.5, 1.0 / 3.0),
            WarpStyle::Twist => (1.0 / 3.0, 0.5),
            WarpStyle::None | WarpStyle::Custom | WarpStyle::Cylinder => return None,
        })
    }
}

/// A preset style prepared for one box: its control grid and the box it bends.
#[derive(Clone, Copy, Debug, craft_ui_macros::PlainData)]
pub struct StyleWarp {
    /// The 4 × 4 Bezier control grid in box units (0..1, y down), row-major.
    grid: Grid,
    /// Box origin and size.
    o: (f64, f64),
    size: (f64, f64),
}

/// A single bicubic Bezier patch's control points, `[row][column]`, in box units.
type Grid = [[[f64; 2]; 4]; 4];

impl StyleWarp {
    /// Prepares `style` with bend / distortions in percent (-100..100) for `[x0, y0, x1, y1]`.
    /// `None` for non-presets, an all-zero warp or an empty box.
    pub fn new(style: WarpStyle, bend: f64, h_distort: f64, v_distort: f64, vertical: bool, bounds: [f64; 4]) -> Option<StyleWarp> {
        if !style.is_preset() {
            return None;
        }
        let [x0, y0, x1, y1] = bounds;
        let (hw, hh) = ((x1 - x0) / 2.0, (y1 - y0) / 2.0);
        if !(hw > 0.0 && hh > 0.0) {
            return None;
        }
        let pct = |v: f64| if v.is_finite() { (v / 100.0).clamp(-1.0, 1.0) } else { 0.0 };
        let (b, hd, vd) = (pct(bend), pct(h_distort), pct(v_distort));
        if b == 0.0 && hd == 0.0 && vd == 0.0 {
            return None;
        }
        let grid = preset_grid(style, b, hd, vd, vertical, hh / hw);
        Some(StyleWarp { grid, o: (x0, y0), size: (2.0 * hw, 2.0 * hh) })
    }

    /// Longest segment (px) worth sending through [`StyleWarp::apply`] unsplit.
    pub fn max_segment(&self) -> f64 {
        (self.size.0.min(self.size.1) / 32.0).max(0.5)
    }

    /// Maps a point.
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        let (u, v) = ((x - self.o.0) / self.size.0, (y - self.o.1) / self.size.1);
        let (bu, bv) = (bernstein(u), bernstein(v));
        let (mut px, mut py) = (0.0, 0.0);
        for (row, wv) in self.grid.iter().zip(bv) {
            for (p, wu) in row.iter().zip(bu) {
                px += wu * wv * p[0];
                py += wu * wv * p[1];
            }
        }
        (self.o.0 + px * self.size.0, self.o.1 + py * self.size.1)
    }

    /// The point of the box that [`StyleWarp::apply`] maps nearest `(x, y)`: its inverse for a point the warp
    /// draws on, else the nearest point the warped box reaches.
    pub fn unapply(&self, x: f64, y: f64) -> (f64, f64) {
        const N: usize = 32;
        const STARTS: usize = 6;
        let at = |s: f64, t: f64| self.apply(self.o.0 + s * self.size.0, self.o.1 + t * self.size.1);
        let cost = |s: f64, t: f64| {
            let q = at(s, t);
            (q.0 - x).powi(2) + (q.1 - y).powi(2)
        };
        let mut grid: Vec<(f64, f64, f64)> = Vec::with_capacity((N + 1) * (N + 1));
        for j in 0..=N {
            for i in 0..=N {
                let (s, t) = (i as f64 / N as f64, j as f64 / N as f64);
                grid.push((s, t, cost(s, t)));
            }
        }
        grid.sort_by(|a, b| a.2.total_cmp(&b.2));
        // The best grid points that are apart from each other: the nearest point can lie in any of several basins.
        let mut starts: Vec<(f64, f64)> = Vec::with_capacity(STARTS);
        for &(s, t, _) in &grid {
            if starts.iter().all(|&(a, b)| (a - s).abs().max((b - t).abs()) > 0.2) {
                starts.push((s, t));
                if starts.len() == STARTS {
                    break;
                }
            }
        }
        let mut best = (0.5, 0.5, f64::MAX);
        for (s0, t0) in starts {
            let (s, t, d) = self.refine_unapply((s0, t0), (x, y), &at);
            if d < best.2 {
                best = (s, t, d);
            }
        }
        (self.o.0 + best.0 * self.size.0, self.o.1 + best.1 * self.size.1)
    }

    /// Damped Gauss-Newton on the squared distance from `at(s, t)` to `target`, kept to the unit square: a
    /// coordinate on its bound whose gradient points outward stays there. Returns `(s, t, distance²)`.
    fn refine_unapply(&self, start: (f64, f64), target: (f64, f64), at: &impl Fn(f64, f64) -> (f64, f64)) -> (f64, f64, f64) {
        let cost = |s: f64, t: f64| {
            let q = at(s, t);
            (q.0 - target.0).powi(2) + (q.1 - target.1).powi(2)
        };
        let (mut s, mut t) = start;
        let mut c = cost(s, t);
        let mut lambda = 1e-3;
        for _ in 0..60 {
            if c < 1e-24 {
                break;
            }
            let h = 1e-6;
            let (hs, ht) = (if s + h <= 1.0 { h } else { -h }, if t + h <= 1.0 { h } else { -h });
            let (q, qs, qt) = (at(s, t), at(s + hs, t), at(s, t + ht));
            let j = [[(qs.0 - q.0) / hs, (qt.0 - q.0) / ht], [(qs.1 - q.1) / hs, (qt.1 - q.1) / ht]];
            let r = [q.0 - target.0, q.1 - target.1];
            let g = [j[0][0] * r[0] + j[1][0] * r[1], j[0][1] * r[0] + j[1][1] * r[1]];
            // Free coordinates: not on a bound with the gradient pushing outward.
            let free = [!((s <= 0.0 && g[0] > 0.0) || (s >= 1.0 && g[0] < 0.0)), !((t <= 0.0 && g[1] > 0.0) || (t >= 1.0 && g[1] < 0.0))];
            if !free[0] && !free[1] {
                break;
            }
            let mut a = [[0.0; 2]; 2];
            for (m, row) in a.iter_mut().enumerate() {
                for (n, v) in row.iter_mut().enumerate() {
                    *v = j[0][m] * j[0][n] + j[1][m] * j[1][n];
                }
            }
            let mut moved = false;
            // Raise the damping until a step lowers the distance.
            for _ in 0..12 {
                let (a00, a11) = (a[0][0] * (1.0 + lambda) + 1e-12, a[1][1] * (1.0 + lambda) + 1e-12);
                let step = match free {
                    [true, true] => {
                        let det = a00 * a11 - a[0][1] * a[1][0];
                        if det.abs() < 1e-300 { [0.0, 0.0] } else { [-(a11 * g[0] - a[0][1] * g[1]) / det, -(a00 * g[1] - a[1][0] * g[0]) / det] }
                    }
                    [true, false] => [-g[0] / a00, 0.0],
                    _ => [0.0, -g[1] / a11],
                };
                let (ns, nt) = ((s + step[0]).clamp(0.0, 1.0), (t + step[1]).clamp(0.0, 1.0));
                let nc = cost(ns, nt);
                if nc < c {
                    let gain = c - nc;
                    (s, t, c) = (ns, nt, nc);
                    lambda = (lambda / 3.0).max(1e-9);
                    moved = gain > 1e-18;
                    break;
                }
                lambda *= 4.0;
            }
            if !moved {
                break;
            }
        }
        (s, t, c)
    }

    /// The style as one Bezier patch over its box (every preset is one exactly).
    pub fn mesh(&self) -> BezierMesh {
        let points = self.grid.iter().flatten().map(|p| [self.o.0 + p[0] * self.size.0, self.o.1 + p[1] * self.size.1]).collect();
        BezierMesh { us: vec![0.0, 1.0], vs: vec![0.0, 1.0], points }
    }
}

/// The rest grid (no warp).
fn rest_grid() -> Grid {
    std::array::from_fn(|j| std::array::from_fn(|i| [i as f64 / 3.0, j as f64 / 3.0]))
}

/// A horizontal edge at height `y` (box units, 0..1 across) bent into a circular arc of `|b|·π`
/// that keeps its chord, bowing up when `up == (b > 0)`. `h` is the box's height over its width:
/// the arc is circular in pixels.
fn edge_arc(y: f64, b: f64, up: bool, h: f64) -> [[f64; 2]; 4] {
    if b.abs() < 1e-9 {
        return std::array::from_fn(|i| [i as f64 / 3.0, y]);
    }
    let th = b.abs() * PI;
    let k = 4.0 / 3.0 * (th / 4.0).tan() * 0.5 / (th / 2.0).sin();
    let s = if (b > 0.0) == up { -1.0 } else { 1.0 };
    let (c, n) = ((th / 2.0).cos(), (th / 2.0).sin());
    let dy = s * k * n / h;
    [[0.0, y], [k * c, y + dy], [1.0 - k * c, y + dy], [1.0, y]]
}

/// Arc: every row is a circular arc of `|b|·π` around one centre; the edge on the inside of the
/// bend keeps its chord, and the rows' radii grow by the box height towards the other edge.
/// Worked in units of the box width (`h` = height / width) so the arcs are circular in pixels.
fn arc_grid(b: f64, h: f64) -> Grid {
    if b.abs() < 1e-9 {
        return rest_grid();
    }
    let up = b > 0.0;
    let th = b.abs() * PI;
    let r = 0.5 / (th / 2.0).sin();
    let k = 4.0 / 3.0 * (th / 4.0).tan();
    let s = if up { -1.0 } else { 1.0 };
    let cy = if up { h + r * (th / 2.0).cos() } else { -r * (th / 2.0).cos() };
    std::array::from_fn(|j| {
        let v = j as f64 / 3.0;
        let big = r + h * if up { 1.0 - v } else { v };
        let at = |a: f64| [0.5 + big * a.sin(), cy + s * big * a.cos()];
        let tangent = |a: f64| [a.cos(), -s * a.sin()];
        let (p0, p3, t0, t1) = (at(-th / 2.0), at(th / 2.0), tangent(-th / 2.0), tangent(th / 2.0));
        let l = k * big;
        let pts = [p0, [p0[0] + l * t0[0], p0[1] + l * t0[1]], [p3[0] - l * t1[0], p3[1] - l * t1[1]], p3];
        pts.map(|p| [p[0], p[1] / h])
    })
}

/// Rows blended from `top` to `bottom`.
fn blend_rows(top: [[f64; 2]; 4], bottom: [[f64; 2]; 4]) -> Grid {
    std::array::from_fn(|j| {
        let t = j as f64 / 3.0;
        std::array::from_fn(|i| [top[i][0] + (bottom[i][0] - top[i][0]) * t, top[i][1] + (bottom[i][1] - top[i][1]) * t])
    })
}

/// Photoshop's warp presets as Bezier control grids, measured on Photoshop 27.11: every preset at
/// bend ±50 and ±100, Arc and Bulge with ±50 horizontal and vertical distortion, and the vertical
/// orientation, each fitted from scripted renders of a coordinate-coded grid image (every preset
/// is a single bicubic patch, within 0.5 px). These grids put Photoshop's pixels back within
/// 1 px (median) on all 70 cases, and on 32 more on 256 × 96 and 96 × 256 boxes, vertical, and
/// with both distortions: the arc family stays circular in pixels, the other offsets scale with
/// the box, and a vertical warp is the horizontal one with the axes (and distortions) swapped.
/// `b`, `hd`, `vd` are -1..1; `aspect` is the box's height over its width.
fn preset_grid(style: WarpStyle, b: f64, hd: f64, vd: f64, vertical: bool, aspect: f64) -> Grid {
    // Height over width of the box the bend runs along (the transposed box when vertical); in
    // that frame the two distortions trade places too.
    let h = if vertical { 1.0 / aspect } else { aspect };
    let (hd, vd) = if vertical { (vd, hd) } else { (hd, vd) };
    let mut g = rest_grid();
    match style {
        WarpStyle::Arc => g = arc_grid(b, h),
        WarpStyle::Arch => g = std::array::from_fn(|j| edge_arc(j as f64 / 3.0, b, true, h)),
        WarpStyle::Bulge => g = blend_rows(edge_arc(0.0, b, true, h), edge_arc(1.0, b, false, h)),
        WarpStyle::ArcLower => g = blend_rows(g[0], edge_arc(1.0, b, false, h)),
        WarpStyle::ArcUpper => g = blend_rows(edge_arc(0.0, b, true, h), g[3]),
        // The bulging edge and the outer points of the row next to it come from Arc (bent the
        // other way for Shell Lower); the rest stays put.
        WarpStyle::ShellLower => {
            let a = arc_grid(-b, h);
            g[3] = a[3];
            g[2][0] = a[2][0];
            g[2][3] = a[2][3];
        }
        WarpStyle::ShellUpper => {
            let a = arc_grid(b, h);
            g[0] = a[0];
            g[1][0] = a[1][0];
            g[1][3] = a[1][3];
        }
        WarpStyle::Flag => {
            for row in &mut g {
                row[1][1] -= 2.0 * b;
                row[2][1] += 2.0 * b;
            }
        }
        WarpStyle::Wave => {
            for row in &mut g[1..3] {
                row[1][1] += 4.0 / 3.0 * b;
                row[2][1] -= 4.0 / 3.0 * b;
            }
        }
        WarpStyle::Fish => {
            for (row, f) in g.iter_mut().zip([-2.0, -2.0 / 3.0, 2.0 / 3.0, 2.0]) {
                row[1][1] += f * b;
                row[2][1] -= f * b;
            }
        }
        WarpStyle::Rise => {
            for row in &mut g {
                row[0][1] += 2.0 * b;
                row[1][1] += 2.0 * b;
            }
        }
        WarpStyle::Fisheye => {
            for (j, i, dx, dy) in [(1, 1, -1.0, -1.0), (1, 2, 1.0, -1.0), (2, 1, -1.0, 1.0), (2, 2, 1.0, 1.0)] {
                g[j][i][0] += dx * 2.0 / 3.0 * b;
                g[j][i][1] += dy * 2.0 / 3.0 * b;
            }
        }
        // Edge midpoints move out (Inflate) or the sides in (Squeeze) by b/3, the inner points by b/9.
        WarpStyle::Inflate | WarpStyle::Squeeze => {
            let s = if style == WarpStyle::Inflate { 1.0 } else { -1.0 };
            for p in &mut g[0][1..3] {
                p[1] -= b / 3.0;
            }
            for p in &mut g[3][1..3] {
                p[1] += b / 3.0;
            }
            for row in &mut g[1..3] {
                row[0][0] -= s * b / 3.0;
                row[3][0] += s * b / 3.0;
            }
            for (j, i, dx, dy) in [(1, 1, -1.0, -1.0), (1, 2, 1.0, -1.0), (2, 1, -1.0, 1.0), (2, 2, 1.0, 1.0)] {
                g[j][i][0] += s * dx * b / 9.0;
                g[j][i][1] += dy * b / 9.0;
            }
        }
        // The inner points turn round the centre (the other way for a negative bend).
        WarpStyle::Twist => {
            let a = b.abs();
            if b >= 0.0 {
                g[1][1][0] += a;
                g[1][2][1] += a;
                g[2][1][1] -= a;
                g[2][2][0] -= a;
            } else {
                g[1][1][1] += a;
                g[1][2][0] -= a;
                g[2][1][0] += a;
                g[2][2][1] -= a;
            }
        }
        WarpStyle::None | WarpStyle::Custom | WarpStyle::Cylinder => {}
    }
    // Vertical distortion: the top and bottom rows scale about their end points' midpoint (by
    // 1 ∓ vd) and the middle rows follow by the blend of those two moves.
    if vd != 0.0 {
        let moved = |row: [[f64; 2]; 4], s: f64| -> [[f64; 2]; 4] {
            let m = [(row[0][0] + row[3][0]) / 2.0, (row[0][1] + row[3][1]) / 2.0];
            std::array::from_fn(|i| [m[0] + (row[i][0] - m[0]) * s - row[i][0], m[1] + (row[i][1] - m[1]) * s - row[i][1]])
        };
        let (d0, d3) = (moved(g[0], 1.0 - vd), moved(g[3], 1.0 + vd));
        for (j, row) in g.iter_mut().enumerate() {
            let t = j as f64 / 3.0;
            for (i, p) in row.iter_mut().enumerate() {
                p[0] += d0[i][0] + (d3[i][0] - d0[i][0]) * t;
                p[1] += d0[i][1] + (d3[i][1] - d0[i][1]) * t;
            }
        }
    }
    // Horizontal distortion: each column scales about its end points' midpoint by 1 + hd·(2i/3 − 1).
    if hd != 0.0 {
        for i in 0..4 {
            let s = 1.0 + hd * (2.0 * i as f64 / 3.0 - 1.0);
            let m = [(g[0][i][0] + g[3][i][0]) / 2.0, (g[0][i][1] + g[3][i][1]) / 2.0];
            for row in &mut g {
                row[i] = [m[0] + (row[i][0] - m[0]) * s, m[1] + (row[i][1] - m[1]) * s];
            }
        }
    }
    // Vertical orientation: the same grid with the axes swapped.
    if vertical {
        g = std::array::from_fn(|j| std::array::from_fn(|i| [g[i][j][1], g[i][j][0]]));
    }
    g
}

fn bernstein(t: f64) -> [f64; 4] {
    let s = 1.0 - t;
    [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t]
}

fn lerp(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    std::array::from_fn(|i| {
        // Split parameters lie in [0, 1]. Opposite-sign endpoints can overflow b - a;
        // their weighted terms have opposite signs, so that form cannot overflow.
        // For same-sign endpoints, the difference is finite and keeps the usual rounding.
        if a[i].is_sign_negative() != b[i].is_sign_negative() { (1.0 - t) * a[i] + t * b[i] } else { a[i] + (b[i] - a[i]) * t }
    })
}

/// De Casteljau split of a cubic at `t`: 7 points (left 0..=3, right 3..=6).
fn split_cubic(p: [[f64; 2]; 4], t: f64) -> [[f64; 2]; 7] {
    let a = lerp(p[0], p[1], t);
    let b = lerp(p[1], p[2], t);
    let c = lerp(p[2], p[3], t);
    let d = lerp(a, b, t);
    let e = lerp(b, c, t);
    let f = lerp(d, e, t);
    [p[0], a, d, f, e, c, p[3]]
}

/// Photoshop's Cylinder warp as a Bezier mesh in the `warp` descriptor's value space (the space
/// of its `bounds`), from the seven `warpValues` `v` of a horizontal cylinder with no
/// perspective. Like a custom warp's mesh, its control-point box is what the placement quad
/// frames. `None` unless there are seven finite values with the right silhouette right of the
/// left one.
///
/// The model was measured against Photoshop 2026's renders of a UV grid (issue #4112: within
/// 0.3 px vertically and 1.2 px horizontally at the 99th percentile), not taken from Adobe's code:
/// - `v[0]`, `v[2]`: the left and right silhouettes. Half axis `a = (v[2] − v[0]) / 2`.
/// - `v[3]`, `v[1]`: the top and bottom edges at the silhouettes (the centre lines of the upper
///   and lower ellipses); `v[4]`, `v[5]`: those ellipses' depth in units of `a`.
/// - `v[6]` (0..1): how far the contents wrap round. The outer `uL` of the contents on each side
///   is on the back of the cylinder and collapses onto the silhouette: 1/6 at 0, 0.006 at 1.
///
/// Four patches across (`us = [0, uL, 0.5, 1 − uL, 1]`: back, front left, front right, back) and
/// one down; control rows are linear between the top and bottom edge.
pub fn cylinder_mesh(v: &[f64]) -> Option<BezierMesh> {
    let v: [f64; 7] = v.try_into().ok()?;
    if !v.iter().all(|x| x.is_finite()) || v[2] <= v[0] {
        return None;
    }
    let a = (v[2] - v[0]) / 2.0;
    let cx = (v[0] + v[2]) / 2.0;
    let [ul, kx, ky, my] = cylinder_shape(v[6]);
    let s = [-1.0, -1.0, -1.0, -1.0, -1.0, -kx, 0.0, kx, 1.0, 1.0, 1.0, 1.0, 1.0];
    let e = [0.0, 0.0, 0.0, 0.0, ky, my, 1.0, my, ky, 0.0, 0.0, 0.0, 0.0];
    let mut points = Vec::with_capacity(13 * 4);
    for r in 0..4 {
        let t = f64::from(r) / 3.0;
        for (sk, ek) in s.iter().zip(e) {
            let (top, bottom) = (v[3] + v[4] * a * ek, v[1] + v[5] * a * ek);
            points.push([cx + a * sk, top + (bottom - top) * t]);
        }
    }
    let mesh = BezierMesh { us: vec![0.0, ul, 0.5, 1.0 - ul, 1.0], vs: vec![0.0, 1.0], points };
    mesh.is_valid().then_some(mesh)
}

/// `[uL, kx, ky, my]` for a cylinder's wrap `g` (`warpValues[6]`, clamped to 0..1): the share of
/// the contents on the back on each side, then the front patches' inner x control point (in
/// units of the half axis) and their ellipse factors. Linear between the measured rows.
fn cylinder_shape(g: f64) -> [f64; 4] {
    let n = CYLINDER_SHAPE.len() - 1;
    let x = if g.is_finite() { g.clamp(0.0, 1.0) * n as f64 } else { 0.0 };
    let i = (x.floor() as usize).min(n - 1);
    let (a, b, t) = (CYLINDER_SHAPE[i], CYLINDER_SHAPE[i + 1], x - i as f64);
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

/// [`cylinder_shape`]'s rows for `g` = 0, 0.025 … 1, measured from Photoshop's renders (#4112):
/// no closed form was found.
const CYLINDER_SHAPE: [[f64; 4]; 41] = [
    [0.166169, 0.655404, 0.382374, 1.003104],
    [0.157304, 0.650228, 0.388326, 1.002685],
    [0.148438, 0.645374, 0.394211, 1.007918],
    [0.140060, 0.639652, 0.401415, 1.006938],
    [0.131885, 0.634064, 0.408465, 1.006069],
    [0.123875, 0.628845, 0.414586, 1.005743],
    [0.116162, 0.623565, 0.421033, 1.005233],
    [0.108674, 0.618563, 0.426905, 1.004990],
    [0.101198, 0.614439, 0.431943, 1.010787],
    [0.094322, 0.609611, 0.437749, 1.010560],
    [0.087757, 0.604929, 0.443406, 1.010361],
    [0.081514, 0.600390, 0.448907, 1.010190],
    [0.075599, 0.596012, 0.454288, 1.010019],
    [0.069994, 0.591836, 0.459420, 1.009888],
    [0.064709, 0.587844, 0.464361, 1.009768],
    [0.059740, 0.584026, 0.469109, 1.009669],
    [0.055072, 0.580427, 0.473609, 1.009588],
    [0.050712, 0.576990, 0.477904, 1.009528],
    [0.046635, 0.573760, 0.481968, 1.009477],
    [0.042824, 0.570758, 0.485764, 1.009440],
    [0.039295, 0.567910, 0.489377, 1.009411],
    [0.036023, 0.565229, 0.492800, 1.009382],
    [0.032681, 0.563478, 0.495519, 1.015285],
    [0.029877, 0.561152, 0.498513, 1.015270],
    [0.027282, 0.559012, 0.501313, 1.015245],
    [0.024894, 0.557004, 0.503913, 1.015241],
    [0.022693, 0.555163, 0.506331, 1.015225],
    [0.020668, 0.553463, 0.508575, 1.015213],
    [0.018816, 0.551877, 0.510651, 1.015217],
    [0.017106, 0.550434, 0.512556, 1.015214],
    [0.015542, 0.549100, 0.514319, 1.015213],
    [0.014115, 0.547868, 0.515936, 1.015223],
    [0.012806, 0.546743, 0.517432, 1.015223],
    [0.011600, 0.545730, 0.518775, 1.015228],
    [0.010506, 0.544788, 0.520034, 1.015230],
    [0.009510, 0.543920, 0.521179, 1.015238],
    [0.008600, 0.543134, 0.522224, 1.015244],
    [0.007763, 0.542420, 0.523173, 1.015251],
    [0.007006, 0.541757, 0.524065, 1.015252],
    [0.006315, 0.541164, 0.524867, 1.015252],
    [0.005686, 0.540608, 0.525602, 1.015261],
];

/// Inverse of the Bernstein interpolation matrix at t = 0, 1/3, 2/3, 1 (rows: control point,
/// columns: sample). Exact rational values.
const BERN_INV: [[f64; 4]; 4] = [[1.0, 0.0, 0.0, 0.0], [-5.0 / 6.0, 3.0, -1.5, 1.0 / 3.0], [1.0 / 3.0, -1.5, 3.0, -5.0 / 6.0], [0.0, 0.0, 0.0, 1.0]];

/// A grid of bicubic Bezier patches over the unit square of a source box.
///
/// `us`/`vs` are the patch boundaries in the box's normalised coordinates (`0..=1`, increasing,
/// first 0 and last 1). Control points are a `(3·(us.len()-1)+1) × (3·(vs.len()-1)+1)` grid in
/// row-major order, in output (document) coordinates; neighbouring patches share their edge row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct BezierMesh {
    pub us: Vec<f64>,
    pub vs: Vec<f64>,
    pub points: Vec<[f64; 2]>,
}

impl BezierMesh {
    /// The identity mesh over `bounds` with `cols × rows` patches (Photoshop's default is 1 × 1,
    /// a 4 × 4 control grid).
    pub fn identity(bounds: [f64; 4], cols: usize, rows: usize) -> BezierMesh {
        let (cols, rows) = (cols.clamp(1, 64), rows.clamp(1, 64));
        let us: Vec<f64> = (0..=cols).map(|i| i as f64 / cols as f64).collect();
        let vs: Vec<f64> = (0..=rows).map(|i| i as f64 / rows as f64).collect();
        Self::fit(&|s, t| [bounds[0] + s * (bounds[2] - bounds[0]), bounds[1] + t * (bounds[3] - bounds[1])], us, vs)
    }

    /// Fits a mesh with patch boundaries `us`/`vs` to the map `f` (normalised → output) by
    /// interpolating it at the patch's thirds. Exact for bicubic maps (affine maps included).
    pub fn fit(f: &dyn Fn(f64, f64) -> [f64; 2], us: Vec<f64>, vs: Vec<f64>) -> BezierMesh {
        let (pc, pr) = (us.len() - 1, vs.len() - 1);
        let (nx, ny) = (3 * pc + 1, 3 * pr + 1);
        let mut points = vec![[0.0; 2]; nx * ny];
        for pj in 0..pr {
            for pi in 0..pc {
                let mut s = [[[0.0; 2]; 4]; 4]; // s[row j][col i]
                for (j, row) in s.iter_mut().enumerate() {
                    for (i, v) in row.iter_mut().enumerate() {
                        let u = us[pi] + (us[pi + 1] - us[pi]) * i as f64 / 3.0;
                        let t = vs[pj] + (vs[pj + 1] - vs[pj]) * j as f64 / 3.0;
                        *v = f(u, t);
                    }
                }
                for j in 0..4 {
                    for i in 0..4 {
                        let mut acc = [0.0; 2];
                        for (a, wa) in BERN_INV[j].iter().enumerate() {
                            for (b, wb) in BERN_INV[i].iter().enumerate() {
                                let k = wa * wb;
                                acc[0] += k * s[a][b][0];
                                acc[1] += k * s[a][b][1];
                            }
                        }
                        points[(3 * pj + j) * nx + 3 * pi + i] = acc;
                    }
                }
            }
        }
        BezierMesh { us, vs, points }
    }

    /// This mesh with its points moved so that it sends each sample's normalised position to its target, by least
    /// squares. Points the samples say little about stay near where they are. `None` when no finite mesh comes out.
    pub fn fitted_to(&self, samples: &[([f64; 2], [f64; 2])]) -> Option<BezierMesh> {
        let (nx, n) = (self.nx(), self.points.len());
        let local = |k: &[f64], s: f64| {
            let i = k[1..k.len() - 1].partition_point(|&x| x < s);
            let a = (s - k[i]) / (k[i + 1] - k[i]);
            let b = 1.0 - a;
            (i, [b * b * b, 3.0 * a * b * b, 3.0 * a * a * b, a * a * a])
        };
        if !self.is_valid() || samples.is_empty() {
            return None;
        }
        // The normal equations for how far each point moves; the small diagonal holds the points no sample reaches.
        let (mut m, mut rhs) = (vec![0.0f64; n * n], vec![[0.0f64; 2]; n]);
        for d in 0..n {
            m[d * n + d] = 1e-7 * samples.len() as f64;
        }
        for (at, to) in samples {
            let ((pi, wu), (pj, wv)) = (local(&self.us, at[0].clamp(0.0, 1.0)), local(&self.vs, at[1].clamp(0.0, 1.0)));
            let reach: [(usize, f64); 16] = std::array::from_fn(|k| ((3 * pj + k / 4) * nx + 3 * pi + k % 4, wv[k / 4] * wu[k % 4]));
            let now = self.eval(at[0], at[1]);
            for &(r, wr) in &reach {
                rhs[r][0] += wr * (to[0] - now[0]);
                rhs[r][1] += wr * (to[1] - now[1]);
                for &(c, wc) in &reach {
                    m[r * n + c] += wr * wc;
                }
            }
        }
        // Cholesky: `m` becomes its lower factor, then two triangular solves.
        for j in 0..n {
            for i in j..n {
                let v = m[i * n + j] - (0..j).map(|k| m[i * n + k] * m[j * n + k]).sum::<f64>();
                m[i * n + j] = if i > j {
                    v / m[j * n + j]
                } else if v > 0.0 {
                    v.sqrt()
                } else {
                    return None;
                };
            }
        }
        for axis in 0..2 {
            for i in 0..n {
                let v = rhs[i][axis] - (0..i).map(|k| m[i * n + k] * rhs[k][axis]).sum::<f64>();
                rhs[i][axis] = v / m[i * n + i];
            }
            for i in (0..n).rev() {
                let v = rhs[i][axis] - (i + 1..n).map(|k| m[k * n + i] * rhs[k][axis]).sum::<f64>();
                rhs[i][axis] = v / m[i * n + i];
            }
        }
        let points = self.points.iter().zip(&rhs).map(|(p, d)| [p[0] + d[0], p[1] + d[1]]).collect();
        let mesh = BezierMesh { us: self.us.clone(), vs: self.vs.clone(), points };
        mesh.is_valid().then_some(mesh)
    }

    /// Control points per row.
    pub fn nx(&self) -> usize {
        3usize.saturating_mul(self.us.len().saturating_sub(1)).saturating_add(1)
    }
    /// Control point rows.
    pub fn ny(&self) -> usize {
        3usize.saturating_mul(self.vs.len().saturating_sub(1)).saturating_add(1)
    }
    pub fn point(&self, i: usize, j: usize) -> [f64; 2] {
        self.points.get(j.saturating_mul(self.nx()).saturating_add(i)).copied().unwrap_or([0.0; 2])
    }

    /// Checks the invariants (knots and point count); malformed data from files is rejected.
    pub fn is_valid(&self) -> bool {
        let knots_ok = |k: &[f64]| (2..=65).contains(&k.len()) && k[0] == 0.0 && k[k.len() - 1] == 1.0 && k.windows(2).all(|w| w[1] > w[0]);
        if !knots_ok(&self.us) || !knots_ok(&self.vs) {
            return false;
        }
        let Some(nx) = (self.us.len() - 1).checked_mul(3).and_then(|v| v.checked_add(1)) else {
            return false;
        };
        let Some(ny) = (self.vs.len() - 1).checked_mul(3).and_then(|v| v.checked_add(1)) else {
            return false;
        };
        let Some(expected) = nx.checked_mul(ny) else {
            return false;
        };
        self.points.len() == expected && self.points.iter().all(|p| p[0].is_finite() && p[1].is_finite())
    }

    fn locate(knots: &[f64], s: f64) -> (usize, f64) {
        if knots.len() < 2 {
            return (0, 0.0);
        }
        let n = knots.len() - 1;
        let s = if s.is_finite() { s.clamp(0.0, 1.0) } else { 0.0 };
        let i = knots[1..n].partition_point(|&k| k < s);
        let w = knots[i + 1] - knots[i];
        (i, if w > 0.0 { (s - knots[i]) / w } else { 0.0 })
    }

    /// Evaluates the surface at normalised `(s, t)`.
    pub fn eval(&self, s: f64, t: f64) -> [f64; 2] {
        if self.us.len() < 2 || self.vs.len() < 2 {
            return [0.0; 2];
        }
        let (pi, a) = Self::locate(&self.us, s);
        let (pj, b) = Self::locate(&self.vs, t);
        let (ba, bb) = (bernstein(a), bernstein(b));
        let nx = self.nx();
        let mut out = [0.0; 2];
        for (j, wb) in bb.iter().enumerate() {
            for (i, wa) in ba.iter().enumerate() {
                let idx = (3 * pj + j).saturating_mul(nx).saturating_add(3 * pi + i);
                let Some(&p) = self.points.get(idx) else {
                    return [0.0; 2];
                };
                let k = wa * wb;
                out[0] += p[0] * k;
                out[1] += p[1] * k;
            }
        }
        out
    }

    /// Splits the patch column containing `s` at `s` (a vertical split line). Exact: the surface
    /// is unchanged. Returns false for malformed meshes, at the 64-column limit, or when `s`
    /// is on or too close to an existing boundary.
    pub fn split_u(&mut self, s: f64) -> bool {
        if !self.is_valid() || self.us.len() >= 65 {
            return false;
        }
        let (pi, a) = Self::locate(&self.us, s);
        if !(0.01..=0.99).contains(&a) {
            return false;
        }
        let (nx, ny) = (self.nx(), self.ny());
        let mut pts = Vec::with_capacity((nx + 3) * ny);
        for j in 0..ny {
            let row = &self.points[j * nx..(j + 1) * nx];
            pts.extend_from_slice(&row[..3 * pi]);
            let seg = [row[3 * pi], row[3 * pi + 1], row[3 * pi + 2], row[3 * pi + 3]];
            pts.extend_from_slice(&split_cubic(seg, a));
            pts.extend_from_slice(&row[3 * pi + 4..]);
        }
        self.points = pts;
        self.us.insert(pi + 1, s.clamp(0.0, 1.0));
        true
    }

    /// Splits the patch row containing `t` at `t` (a horizontal split line). Exact; rejects
    /// malformed meshes and splits beyond the 64-row limit.
    pub fn split_v(&mut self, t: f64) -> bool {
        if !self.is_valid() || self.vs.len() >= 65 {
            return false;
        }
        self.transpose();
        let ok = self.split_u(t);
        self.transpose();
        ok
    }

    /// Removes interior vertical boundary `k` (1..us.len()-1), merging its two patch columns.
    /// Exact when the patches came from an unedited split; otherwise the outer control points are
    /// kept and the inner handles extrapolated. Returns false without changes for malformed
    /// meshes or extrapolated handles outside the finite coordinate range.
    pub fn remove_split_u(&mut self, k: usize) -> bool {
        if !self.is_valid() {
            return false;
        }
        if k == 0 || k >= self.us.len().saturating_sub(1) {
            return false;
        }
        let a = (self.us[k] - self.us[k - 1]) / (self.us[k + 1] - self.us[k - 1]);
        let (nx, ny) = (self.nx(), self.ny());
        let mut pts = Vec::with_capacity((nx - 3) * ny);
        let c0 = 3 * (k - 1);
        for j in 0..ny {
            let row = &self.points[j * nx..(j + 1) * nx];
            let (p0, q1, r2, p3) = (row[c0], row[c0 + 1], row[c0 + 5], row[c0 + 6]);
            // De Casteljau inverse: q1 = lerp(p0, p1, a), r2 = lerp(p2, p3, a).
            let p1 = [(q1[0] - (1.0 - a) * p0[0]) / a, (q1[1] - (1.0 - a) * p0[1]) / a];
            let p2 = [(r2[0] - a * p3[0]) / (1.0 - a), (r2[1] - a * p3[1]) / (1.0 - a)];
            // An edited patch can require handles outside f64's finite range when
            // merging. Refuse the candidate before replacing any knots or points.
            if !p1.iter().chain(p2.iter()).all(|v| v.is_finite()) {
                return false;
            }
            pts.extend_from_slice(&row[..c0]);
            pts.extend_from_slice(&[p0, p1, p2, p3]);
            pts.extend_from_slice(&row[c0 + 7..]);
        }
        self.points = pts;
        self.us.remove(k);
        true
    }

    /// Removes interior horizontal boundary `k`; rejects malformed meshes and non-finite results.
    pub fn remove_split_v(&mut self, k: usize) -> bool {
        if !self.is_valid() {
            return false;
        }
        self.transpose();
        let ok = self.remove_split_u(k);
        self.transpose();
        ok
    }

    fn transpose(&mut self) {
        let (nx, ny) = (self.nx(), self.ny());
        let mut pts = vec![[0.0; 2]; nx * ny];
        for j in 0..ny {
            for i in 0..nx {
                pts[i * ny + j] = self.points[j * nx + i];
            }
        }
        self.points = pts;
        std::mem::swap(&mut self.us, &mut self.vs);
    }

    /// Applies `f` to every control point (exact for affine maps).
    pub fn map_points(&self, f: impl Fn([f64; 2]) -> [f64; 2]) -> BezierMesh {
        BezierMesh { us: self.us.clone(), vs: self.vs.clone(), points: self.points.iter().map(|p| f(*p)).collect() }
    }

    /// Normalised `(s, t)` whose surface point is nearest `p` (coarse search, then Newton
    /// steps on the patch). Used to place split lines where the user clicks.
    pub fn param_at(&self, p: [f64; 2]) -> (f64, f64) {
        let distance2 = |s, t| {
            let q = self.eval(s, t);
            (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)
        };
        let n = 48;
        let mut best = (0.5, 0.5, f64::MAX);
        for j in 0..=n {
            for i in 0..=n {
                let (s, t) = (i as f64 / n as f64, j as f64 / n as f64);
                let d = distance2(s, t);
                if d < best.2 {
                    best = (s, t, d);
                }
            }
        }
        let seed = (best.0, best.1);
        // An interior inverse may temporarily step outside the mesh. Projecting
        // that step onto a nearby edge can trap it on a different bend.
        // Try the original Newton path first, then compare the projected path
        // from the same seed when the first path did not reach the click.
        for project in [false, true] {
            if best.2 == 0.0 {
                break;
            }
            let (s, t) = self.refine_param(seed, p, project, &distance2);
            let d = distance2(s, t);
            if d < best.2 {
                best = (s, t, d);
            }
        }
        (best.0, best.1)
    }

    fn refine_param(&self, (mut s, mut t): (f64, f64), p: [f64; 2], project: bool, distance2: &impl Fn(f64, f64) -> f64) -> (f64, f64) {
        'refine: for _ in 0..12 {
            let h = 1e-5;
            let q = self.eval(s, t);
            // eval clamps parameters to the box. Step inward near the upper edges;
            // stepping outside would yield a zero derivative and stop refinement.
            let hs = if s + h <= 1.0 { h } else { -h };
            let ht = if t + h <= 1.0 { h } else { -h };
            let (qs, qt) = (self.eval(s + hs, t), self.eval(s, t + ht));
            let (a, b, c, d) = ((qs[0] - q[0]) / hs, (qt[0] - q[0]) / ht, (qs[1] - q[1]) / hs, (qt[1] - q[1]) / ht);
            let det = a * d - b * c;
            if det.abs() < 1e-12 {
                break;
            }
            let (ex, ey) = (p[0] - q[0], p[1] - q[1]);
            let u = s + (d * ex - b * ey) / det;
            let v = t + (a * ey - c * ex) / det;
            let previous = (s, t);
            s = u.clamp(0.0, 1.0);
            t = v.clamp(0.0, 1.0);
            if project && (s != u || t != v) {
                // Project the overshoot onto the edge tangent in document space.
                let dot = a * b + c * d;
                let mut ps = (u + (v - t) * (dot / (a * a + c * c))).clamp(0.0, 1.0);
                let mut pt = (v + (u - s) * (dot / (b * b + d * d))).clamp(0.0, 1.0);
                // On a curved edge both full steps can overshoot an interior click.
                // Try shorter steps, accepting only one that moves closer.
                for _ in 0..8 {
                    let projected = distance2(ps, pt);
                    let clamped = distance2(s, t);
                    if projected.min(clamped) < ex * ex + ey * ey {
                        if projected < clamped {
                            (s, t) = (ps, pt);
                        }
                        continue 'refine;
                    }
                    ps = previous.0.midpoint(ps);
                    pt = previous.1.midpoint(pt);
                    s = previous.0.midpoint(s);
                    t = previous.1.midpoint(t);
                }
                return previous;
            }
        }
        (s, t)
    }

    /// Pulls the surface point at normalised `(s, t)` by `d`, as dragging the grid anywhere inside
    /// a patch does in other editors. `base` is the control grid at the start of the drag.
    ///
    /// Two parts. The surrounding grid follows loosely: every interior anchor within about two cells
    /// moves by a share of `d` that fades with distance. The picture's outer border stays pinned
    /// (the picture keeps filling its frame) unless the grab is within a
    /// few percent of it, and then it follows more and more. Each anchor
    /// takes its whole 3 x 3 block of control points along, so every grid line stays smooth through
    /// its anchors and the neighbouring cells and dividers bend with the pull. Then the four inner
    /// control points of the grabbed patch make up the rest, so the grabbed point lands exactly at
    /// its start + `d`. Grabbing near an anchor moves that anchor more, and the inner points less.
    /// Malformed meshes, non-finite inputs and drags whose result overflows are left unchanged.
    pub fn pull(&mut self, base: &[[f64; 2]], s: f64, t: f64, d: [f64; 2]) {
        /// Within this distance of the mesh border (in 0..1 box units) a grab starts to drag the
        /// border with it; further in, the border stays exactly where it is.
        const BORDER_ZONE: f64 = 0.12;
        /// Falloff radius, in the grabbed patch's size.
        const REACH: f64 = 1.8;
        if !self.is_valid()
            || base.len() != self.points.len()
            || !s.is_finite()
            || !t.is_finite()
            || !d.iter().all(|v| v.is_finite())
            || !base.iter().flatten().all(|v| v.is_finite())
        {
            return;
        }
        // Keep the last displayed grid until the candidate has finite coordinates.
        let previous_points = std::mem::replace(&mut self.points, base.to_vec());
        let (cols, rows) = (self.us.len() - 1, self.vs.len() - 1);
        let (pi, a) = Self::locate(&self.us, s);
        let (pj, b) = Self::locate(&self.vs, t);
        let (ba, bb) = (bernstein(a), bernstein(b));
        let nx = self.nx();
        let anchor = |ai: usize, aj: usize| base.get(3 * aj * nx + 3 * ai).copied().unwrap_or([0.0; 2]);
        let at0 = self.eval(s, t);
        let target = [at0[0] + d[0], at0[1] + d[1]];
        // The grabbed patch's size and its "interior-ness": 1 in the middle, 0 on its edges.
        let mut size = 1.0f64;
        for k in 0..2 {
            let vals = [anchor(pi, pj)[k], anchor(pi + 1, pj)[k], anchor(pi, pj + 1)[k], anchor(pi + 1, pj + 1)[k]];
            let (lo, hi) = vals.iter().fold((f64::MAX, f64::MIN), |m, v| (m.0.min(*v), m.1.max(*v)));
            size = size.max(hi - lo);
        }
        let radius = REACH * size;
        let inner_w = (ba[1] + ba[2]) * (bb[1] + bb[2]);
        let interior = (inner_w / 0.5625).clamp(0.0, 1.0);
        let to_border = s.min(1.0 - s).min(t.min(1.0 - t));
        let near_border = (1.0 - to_border / BORDER_ZONE).clamp(0.0, 1.0);
        // How much of the pull each corner of the grabbed patch is responsible for.
        // A corner on the picture's border only takes part once the grab is near that border.
        // The picture's four corners never move in a pull (a grab near the border bends the
        // border through its handles instead).
        let mesh_corner = |ai: usize, aj: usize| (ai == 0 || ai == cols) && (aj == 0 || aj == rows);
        let reach = |ai: usize, aj: usize, wa: f64, wb: f64| {
            let border = ai == 0 || ai == cols || aj == 0 || aj == rows;
            if mesh_corner(ai, aj) { 0.0 } else { wa * wb * if border { near_border } else { 1.0 } }
        };
        let corner = [
            (pi, pj, reach(pi, pj, ba[0] + ba[1], bb[0] + bb[1])),
            (pi + 1, pj, reach(pi + 1, pj, ba[2] + ba[3], bb[0] + bb[1])),
            (pi, pj + 1, reach(pi, pj + 1, ba[0] + ba[1], bb[2] + bb[3])),
            (pi + 1, pj + 1, reach(pi + 1, pj + 1, ba[2] + ba[3], bb[2] + bb[3])),
        ];
        // Share of `d` for each anchor.
        let mut share = vec![0.0f64; (cols + 1) * (rows + 1)];
        for aj in 0..=rows {
            for ai in 0..=cols {
                let p = anchor(ai, aj);
                let x = ((p[0] - at0[0]).hypot(p[1] - at0[1]) / radius).clamp(0.0, 1.0);
                let fall = 0.5 * (1.0 + (std::f64::consts::PI * x).cos());
                let border = ai == 0 || ai == cols || aj == 0 || aj == rows;
                let edge = if mesh_corner(ai, aj) {
                    0.0
                } else if border {
                    near_border
                } else {
                    1.0
                };
                share[aj * (cols + 1) + ai] = fall * edge;
            }
        }
        // The grabbed patch's own corners: near one, that corner follows the pointer.
        for (ai, aj, w) in corner {
            let f = &mut share[aj * (cols + 1) + ai];
            *f = f.max((1.0 - interior) * w);
        }
        // Every control point moves with the anchor it is closest to.
        let ny = self.ny();
        move_control_points(&mut self.points, nx, ny, cols, rows, &share, d);
        // Close the gap exactly, with three groups of control points that share the work:
        // - the four inner points of the grabbed patch (all of it in the middle of the patch,
        //   little near a grid line, where they barely reach the surface);
        // - the corner blocks (an anchor with its handles, moving as a whole so lines stay smooth);
        // - when the grab is near the picture's border, that border's own handles: the border
        //   bends into a curve and its corners stay put.
        // Closing nudges the tangents across the grid lines, so they are evened out again and the
        // gap re-closed.
        let norm: f64 = [1, 2].iter().flat_map(|j| [1, 2].iter().map(move |i| (ba[*i] * bb[*j]).powi(2))).sum();
        let corner_norm: f64 = corner.iter().map(|c| c.2 * c.2).sum();
        // With no free corner to help (a one-patch grid, grabbed away from its border) the four
        // inner points do all of it.
        let inner_part = if corner_norm > 1e-12 { (inner_w / 0.15).min(1.0) } else { 1.0 };
        // Handles along the sides of the grabbed patch that lie on the picture's border.
        let mut edge: Vec<(usize, f64)> = Vec::new();
        for k in [1usize, 2] {
            if pi == 0 {
                edge.push(((3 * pj + k) * nx + 3 * pi, ba[0] * bb[k]));
            }
            if pi + 1 == cols {
                edge.push(((3 * pj + k) * nx + 3 * pi + 3, ba[3] * bb[k]));
            }
            if pj == 0 {
                edge.push((3 * pj * nx + 3 * pi + k, ba[k] * bb[0]));
            }
            if pj + 1 == rows {
                edge.push(((3 * pj + 3) * nx + 3 * pi + k, ba[k] * bb[3]));
            }
        }
        let edge_norm: f64 = edge.iter().map(|e| e.1 * e.1).sum();
        let edge_part = if edge_norm > 1e-12 { near_border } else { 0.0 };
        let (inner_share, corner_share) = ((1.0 - edge_part) * inner_part, (1.0 - edge_part) * (1.0 - inner_part));
        for _ in 0..60 {
            let now = self.eval(s, t);
            let rem = [target[0] - now[0], target[1] - now[1]];
            if rem[0].hypot(rem[1]) < 1e-9 {
                break;
            }
            if inner_share > 0.0 && norm > 0.0 {
                for j in [1usize, 2] {
                    for i in [1usize, 2] {
                        let k = ba[i] * bb[j] / norm * inner_share;
                        let p = &mut self.points[(3 * pj + j) * nx + 3 * pi + i];
                        p[0] += rem[0] * k;
                        p[1] += rem[1] * k;
                    }
                }
            }
            if edge_part > 0.0 {
                for (idx, w) in &edge {
                    if let Some(p) = self.points.get_mut(*idx) {
                        let k = w / edge_norm * edge_part;
                        p[0] += rem[0] * k;
                        p[1] += rem[1] * k;
                    }
                }
            }
            if corner_share > 0.0 && corner_norm > 0.0 {
                for (ai, aj, w) in corner {
                    let k = w / corner_norm * corner_share;
                    for dj in -1..=1isize {
                        for di in -1..=1isize {
                            let (i, j) = ((3 * ai) as isize + di, (3 * aj) as isize + dj);
                            if i >= 0 && j >= 0 && (i as usize) < nx && (j as usize) < self.ny() {
                                let p = &mut self.points[j as usize * nx + i as usize];
                                p[0] += rem[0] * k;
                                p[1] += rem[1] * k;
                            }
                        }
                    }
                }
            }
            for _ in 0..3 {
                self.smooth_lines((3 * pi).saturating_sub(3), 3 * pi + 7, (3 * pj).saturating_sub(3), 3 * pj + 7);
            }
        }
        if !self.points.iter().flatten().all(|v| v.is_finite()) {
            self.points = previous_points;
        }
    }

    /// Makes the tangent equal on both sides of every interior grid line, for the control points
    /// in columns `i0..i1` and rows `j0..j1` (exclusive ends, clamped to the grid): each pair of
    /// handles takes the average of the two tangents it had.
    fn smooth_lines(&mut self, i0: usize, i1: usize, j0: usize, j1: usize) {
        let nx = self.nx();
        let (i1, j1) = (i1.min(nx), j1.min(self.ny()));
        let hu = |k: usize| self.us[k + 1] - self.us[k];
        let hv = |k: usize| self.vs[k + 1] - self.vs[k];
        // (left, centre, right, span left, span right)
        let mut triples = Vec::new();
        for a in 1..self.us.len() - 1 {
            if 3 * a >= i0 && 3 * a < i1 {
                for j in j0..j1 {
                    triples.push((j * nx + 3 * a - 1, j * nx + 3 * a, j * nx + 3 * a + 1, hu(a - 1), hu(a)));
                }
            }
        }
        for b in 1..self.vs.len() - 1 {
            if 3 * b >= j0 && 3 * b < j1 {
                for i in i0..i1 {
                    triples.push(((3 * b - 1) * nx + i, 3 * b * nx + i, (3 * b + 1) * nx + i, hv(b - 1), hv(b)));
                }
            }
        }
        for (l, c, r, hl, hr) in triples {
            let (pl, pc, pr) = (self.points[l], self.points[c], self.points[r]);
            let tan = [((pc[0] - pl[0]) / hl + (pr[0] - pc[0]) / hr) / 2.0, ((pc[1] - pl[1]) / hl + (pr[1] - pc[1]) / hr) / 2.0];
            self.points[l] = [pc[0] - tan[0] * hl, pc[1] - tan[1] * hl];
            self.points[r] = [pc[0] + tan[0] * hr, pc[1] + tan[1] * hr];
        }
    }

    /// Drags control point `index` by `d` from the grid `base` it had when the drag began, keeping
    /// the surface smooth across the grid lines:
    /// - an anchor moves with the eight points around it, as one block;
    /// - a handle moves with the two points beside it across its line, and the handle opposite
    ///   it on the same anchor turns the other way (with its two neighbours), so the line keeps
    ///   passing straight through the anchor instead of creasing there.
    ///
    /// Malformed meshes, non-finite inputs and drags whose result overflows are left unchanged.
    pub fn drag_point(&mut self, base: &[[f64; 2]], index: usize, d: [f64; 2]) {
        if !self.is_valid()
            || base.len() != self.points.len()
            || index >= base.len()
            || !d.iter().all(|v| v.is_finite())
            || !base.iter().flatten().all(|v| v.is_finite())
        {
            return;
        }
        // Keep the last displayed grid until the candidate has finite coordinates.
        let previous_points = std::mem::replace(&mut self.points, base.to_vec());
        let (nx, ny) = (self.nx(), self.ny());
        let (i, j) = (index % nx, index / nx);
        let mut shift = |i: isize, j: isize, d: [f64; 2]| {
            if i >= 0 && j >= 0 && (i as usize) < nx && (j as usize) < ny {
                let p = &mut self.points[j as usize * nx + i as usize];
                p[0] += d[0];
                p[1] += d[1];
            }
        };
        let (ii, jj) = (i as isize, j as isize);
        // Spans either side of interior knot `k`.
        let span = |knots: &[f64], k: usize| (k > 0 && k + 1 < knots.len()).then(|| (knots[k] - knots[k - 1], knots[k + 1] - knots[k]));
        match (i % 3, j % 3) {
            (0, 0) => {
                for dj in -1..=1 {
                    for di in -1..=1 {
                        shift(ii + di, jj + dj, d);
                    }
                }
            }
            // A handle along a vertical line: it takes the two points beside it across the line.
            (0, r) => {
                for di in -1..=1 {
                    shift(ii + di, jj, d);
                }
                // The opposite handle of the same anchor turns the other way.
                if let Some((hl, hr)) = span(&self.vs, j / 3 + usize::from(r == 2)) {
                    let (other, k) = if r == 1 { (jj - 2, hl / hr) } else { (jj + 2, hr / hl) };
                    for di in -1..=1 {
                        shift(ii + di, other, [-d[0] * k, -d[1] * k]);
                    }
                }
            }
            // A handle along a horizontal line, likewise.
            (r, 0) => {
                for dj in -1..=1 {
                    shift(ii, jj + dj, d);
                }
                if let Some((hl, hr)) = span(&self.us, i / 3 + usize::from(r == 2)) {
                    let (other, k) = if r == 1 { (ii - 2, hl / hr) } else { (ii + 2, hr / hl) };
                    for dj in -1..=1 {
                        shift(other, jj + dj, [-d[0] * k, -d[1] * k]);
                    }
                }
            }
            // An inner point of a patch has no handle of its own.
            _ => shift(ii, jj, d),
        }
        if !self.points.iter().flatten().all(|v| v.is_finite()) {
            self.points = previous_points;
        }
    }

    /// Whether control point `index` is a split point: an anchor on a split line, inside the grid or on its edge.
    /// The grid's four corners are none, as no line runs on through them.
    pub fn is_split_point(&self, index: usize) -> bool {
        let (nx, ny) = (self.nx(), self.ny());
        let (i, j) = (index % nx, index / nx);
        index < self.points.len() && i.is_multiple_of(3) && j.is_multiple_of(3) && ((i > 0 && i + 1 < nx) || (j > 0 && j + 1 < ny))
    }

    /// The split point at the knots `at`. The match is exact: edits copy the knots they keep, and lines may lie closer
    /// together than any tolerance.
    fn split_point_at(&self, at: [f64; 2]) -> Option<usize> {
        let knot = |knots: &[f64], v: f64| knots.iter().position(|&k| k == v);
        let index = 3 * knot(&self.vs, at[1])? * self.nx() + 3 * knot(&self.us, at[0])?;
        self.is_split_point(index).then_some(index)
    }

    /// The split point and the opposite handle of handle `index`, when a line runs through its anchor.
    fn handle_pair(&self, index: usize) -> Option<(usize, usize)> {
        let (nx, ny) = (self.nx(), self.ny());
        if index >= self.points.len() {
            return None;
        }
        let (i, j) = (index % nx, index / nx);
        let anchor = |k: usize| (k + 1) / 3 * 3;
        let pair = |k: usize, n: usize| (anchor(k) > 0 && anchor(k) + 1 < n).then(|| (anchor(k), 2 * anchor(k) - k));
        match (i % 3, j % 3) {
            (1 | 2, 0) => pair(i, nx).map(|(a, other)| (j * nx + a, j * nx + other)),
            (0, 1 | 2) => pair(j, ny).map(|(a, other)| (a * nx + i, other * nx + i)),
            _ => None,
        }
    }

    /// Whether `index` is a handle of a split point on the grid's edge that points inward along its split line: the
    /// point has no handle opposite to it.
    fn is_edge_handle(&self, index: usize) -> bool {
        let nx = self.nx();
        if index >= self.points.len() {
            return false;
        }
        let (i, j) = (index % nx, index / nx);
        let anchor = |k: usize| (k + 1) / 3 * 3;
        let at = match (i % 3, j % 3) {
            (1 | 2, 0) => j * nx + anchor(i),
            (0, 1 | 2) => anchor(j) * nx + i,
            _ => return false,
        };
        self.handle_pair(index).is_none() && self.is_split_point(at)
    }

    /// Moves handle `index` by `d` with the two points beside it across its line, so the lines that cross there stay
    /// smooth.
    fn shift_handle(&mut self, index: usize, d: [f64; 2]) {
        let (nx, ny) = (self.nx(), self.ny());
        let (i, j) = (index % nx, index / nx);
        let mut shift = |at: Option<usize>| {
            if let Some(p) = at.and_then(|at| self.points.get_mut(at)) {
                *p = [p[0] + d[0], p[1] + d[1]];
            }
        };
        shift(Some(index));
        if j.is_multiple_of(3) {
            shift((j > 0).then(|| index - nx));
            shift((j + 1 < ny).then(|| index + nx));
        } else {
            shift((i > 0).then(|| index - 1));
            shift((i + 1 < nx).then(|| index + 1));
        }
    }

    /// Drags a handle of a split point by `d`. At a smooth point the opposite handle turns by the same angle and keeps
    /// its length, so a straight line stays straight through the point; inside the grid the two handles of the crossing
    /// line turn along as well. At a `corner` the others stay where they are. The inward handle of a split point on the
    /// grid's edge has no opposite one: it moves with the two points beside it only. `None` for any other point, a
    /// malformed mesh and a drag to non-finite coordinates.
    pub fn with_dragged_handle(&self, index: usize, d: [f64; 2], corner: bool) -> Option<BezierMesh> {
        if !self.is_valid() {
            return None;
        }
        let Some((anchor, other)) = self.handle_pair(index) else {
            if !self.is_edge_handle(index) {
                return None;
            }
            let mut out = self.clone();
            out.shift_handle(index, d);
            return out.is_valid().then_some(out);
        };
        let from = |k: usize| [self.points[k][0] - self.points[anchor][0], self.points[k][1] - self.points[anchor][1]];
        let old = from(index);
        let new = [old[0] + d[0], old[1] + d[1]];
        let mut out = self.clone();
        out.shift_handle(index, d);
        // A handle that comes to lie on its point has no direction to turn to: the others stay.
        if let Some(to) = direction(new).filter(|_| !corner) {
            if let Some(was) = direction(old) {
                let (cos, sin) = (was[0] * to[0] + was[1] * to[1], was[0] * to[1] - was[1] * to[0]);
                let mut turn = |k: usize| {
                    let h = from(k);
                    out.shift_handle(k, [h[0] * cos - h[1] * sin - h[0], h[0] * sin + h[1] * cos - h[1]]);
                };
                turn(other);
                // The line that crosses there; at an edge point none runs on through it, and its inward handle stays.
                let across = if index.abs_diff(anchor) == 1 { self.nx() } else { 1 };
                if let Some((_, before)) = self.handle_pair(anchor + across).filter(|&(a, _)| a == anchor) {
                    turn(before);
                    turn(anchor + across);
                }
            } else {
                // It lay on its point, so there is no angle to turn by: the opposite one goes straight across from it.
                let opposite = from(other);
                let length = opposite[0].hypot(opposite[1]);
                out.shift_handle(other, [-to[0] * length - opposite[0], -to[1] * length - opposite[1]]);
            }
        }
        out.is_valid().then_some(out)
    }

    /// Lines up each pair of handles of split point `index`: both go onto the line through the point that runs from one
    /// handle to the other, where they project on it. A pair that lies on such a line already stays.
    fn align_handles(&mut self, index: usize) {
        let nx = self.nx();
        for step in [1, nx] {
            // Asked of the handle after the point: only a line that runs on through the point has one before it too.
            let Some((_, before)) = self.handle_pair(index + step).filter(|&(anchor, _)| anchor == index) else { continue };
            let p = self.points[index];
            let from = |k: usize| [self.points[k][0] - p[0], self.points[k][1] - p[1]];
            let (l, r) = (from(before), from(index + step));
            let mut line = [r[0] - l[0], r[1] - l[1]];
            if line[0].hypot(line[1]) <= 1e-12 {
                // Both handles on one spot give no line between them: theirs runs from the point to that spot.
                line = r;
            }
            let length = line[0].hypot(line[1]);
            if length <= 1e-12 {
                continue;
            }
            let u = [line[0] / length, line[1] / length];
            // A handle folded back over the other one keeps its length instead of crossing to the other side.
            let along = |h: [f64; 2], side: f64| {
                let on = side * (h[0] * u[0] + h[1] * u[1]);
                side * if on > 0.0 { on } else { h[0].hypot(h[1]) }
            };
            for (at, h, side) in [(before, l, -1.0), (index + step, r, 1.0)] {
                let k = along(h, side);
                let d = [u[0] * k - h[0], u[1] * k - h[1]];
                // On the line but for rounding: it stays exactly where it is.
                if d[0].hypot(d[1]) > 1e-9 * length {
                    self.shift_handle(at, d);
                }
            }
        }
    }

    /// Bounding box of the control points (the surface lies inside it).
    pub fn control_bounds(&self) -> [f64; 4] {
        self.points.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])])
    }
}

/// `v` at length 1, `None` when it has no length. Scaled down first, so a long vector does not overflow.
fn direction(v: [f64; 2]) -> Option<[f64; 2]> {
    let largest = v[0].abs().max(v[1].abs());
    if largest <= 1e-12 {
        return None;
    }
    let v = [v[0] / largest, v[1] / largest];
    let length = v[0].hypot(v[1]);
    Some([v[0] / length, v[1] / length])
}

fn move_control_points(points: &mut [[f64; 2]], nx: usize, ny: usize, cols: usize, rows: usize, shares: &[f64], delta: [f64; 2]) {
    for j in 0..ny {
        for i in 0..nx {
            let (ai, aj) = (((i + 1) / 3).min(cols), ((j + 1) / 3).min(rows));
            let share = shares[aj * (cols + 1) + ai];
            let point = &mut points[j * nx + i];
            point[0] += delta[0] * share;
            point[1] += delta[1] * share;
        }
    }
}

/// A complete warp: what Photoshop's `warp` descriptor stores, plus the custom mesh.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(rename_all = "camelCase")]
pub struct Warp {
    pub style: WarpStyle,
    /// Bend in percent (-100..100), presets only.
    #[serde(default)]
    pub bend: f64,
    #[serde(default)]
    pub h_distort: f64,
    #[serde(default)]
    pub v_distort: f64,
    /// Warp along the vertical axis.
    #[serde(default)]
    pub vertical: bool,
    /// The source box `[x0, y0, x1, y1]` the warp is defined over.
    pub bounds: [f64; 4],
    /// Control mesh for [`WarpStyle::Custom`] and [`WarpStyle::Cylinder`] (output coordinates).
    #[serde(default)]
    pub mesh: Option<BezierMesh>,
    /// A cylinder's seven `warpValues` (see [`Warp::cylinder`]); empty for other styles.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<f64>,
    /// The split points of a custom mesh that are corners, by their `(u, v)` knots; every other one is smooth
    /// ([`Warp::is_corner`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub corners: Vec<[f64; 2]>,
}

/// Relative to the magnitude so the fit's rounding at large origins isn't rejected.
fn point_fits(expected: [f64; 2], actual: [f64; 2]) -> bool {
    let tol = |e: f64| (1e-9 * e.abs().max(1.0)).min(1e-6);
    !((actual[0] - expected[0]).abs() >= tol(expected[0]) || (actual[1] - expected[1]).abs() >= tol(expected[1]))
}

impl Warp {
    /// No warp over `bounds`.
    pub fn none(bounds: [f64; 4]) -> Warp {
        Warp { style: WarpStyle::None, bend: 0.0, h_distort: 0.0, v_distort: 0.0, vertical: false, bounds, mesh: None, values: Vec::new(), corners: Vec::new() }
    }

    /// A preset style.
    pub fn preset(style: WarpStyle, bend: f64, bounds: [f64; 4]) -> Warp {
        Warp { style, bend, ..Warp::none(bounds) }
    }

    /// A custom warp from a mesh.
    pub fn custom(mesh: BezierMesh, bounds: [f64; 4]) -> Warp {
        Warp { style: WarpStyle::Custom, mesh: Some(mesh), ..Warp::none(bounds) }
    }

    /// This warp with those of `corners` that are split points of its mesh as its corner points: a grid edit, a split
    /// or the removal of one keeps the others.
    pub fn with_corners(mut self, corners: &[[f64; 2]]) -> Warp {
        let mut kept = Vec::new();
        for &corner in corners {
            let index = self.mesh.as_ref().and_then(|m| m.split_point_at(corner));
            if let Some(at) = index.and_then(|i| self.split_point_knots(i)).filter(|at| !kept.contains(at)) {
                kept.push(at);
            }
        }
        self.corners = kept;
        self
    }

    /// The knots of split point `index` of the custom mesh.
    fn split_point_knots(&self, index: usize) -> Option<[f64; 2]> {
        let mesh = self.mesh.as_ref().filter(|m| self.style == WarpStyle::Custom && m.is_split_point(index))?;
        Some([*mesh.us.get(index % mesh.nx() / 3)?, *mesh.vs.get(index / mesh.nx() / 3)?])
    }

    /// Whether the handles of split point `index` of the custom mesh move alone instead of turning together.
    pub fn is_corner(&self, index: usize) -> bool {
        let mesh = self.mesh.as_ref().filter(|_| self.style == WarpStyle::Custom);
        mesh.is_some_and(|m| self.corners.iter().any(|&c| m.split_point_at(c) == Some(index)))
    }

    /// Switches split point `index` of the custom mesh between smooth and corner. Smooth to corner moves nothing; corner
    /// to smooth lines the handles up again. `None` for any other point, and for a malformed mesh in either direction.
    pub fn with_converted_anchor(&self, index: usize) -> Option<Warp> {
        let at = self.split_point_knots(index)?;
        let mut out = self.clone();
        let mesh = out.mesh.as_mut().filter(|m| m.is_valid())?;
        if self.is_corner(index) {
            out.corners.retain(|&c| mesh.split_point_at(c) != Some(index));
            mesh.align_handles(index);
            if !mesh.is_valid() {
                return None;
            }
        } else {
            out.corners.push(at);
        }
        Some(out)
    }

    /// The custom mesh after a drag of handle `index` by `d` from `mesh`, a mesh of this warp's knots: unless their point
    /// is a corner, the opposite handle turns with it, and inside the grid the crossing line's two handles too. The
    /// inward handle of an edge split point has none to turn and moves with its neighbours. `None` for any other point.
    pub fn drag_handle(&self, mesh: &BezierMesh, index: usize, d: [f64; 2]) -> Option<BezierMesh> {
        let corner = mesh.handle_pair(index).is_some_and(|(anchor, _)| self.is_corner(anchor));
        mesh.with_dragged_handle(index, d, corner)
    }

    /// A horizontal Cylinder warp over `bounds` from its seven `warpValues` (see
    /// [`cylinder_mesh`]). `None` when they don't describe one.
    pub fn cylinder(values: &[f64], bounds: [f64; 4]) -> Option<Warp> {
        let mesh = cylinder_mesh(values)?;
        Some(Warp { style: WarpStyle::Cylinder, mesh: Some(mesh), values: values.to_vec(), ..Warp::none(bounds) })
    }

    fn style_warp(&self) -> Option<StyleWarp> {
        StyleWarp::new(self.style, self.bend, self.h_distort, self.v_distort, self.vertical, self.bounds)
    }

    /// Whether the warp maps every point of its box onto itself (within `1e-9` px).
    pub fn is_identity(&self) -> bool {
        match self.style {
            WarpStyle::None => true,
            WarpStyle::Custom | WarpStyle::Cylinder => match &self.mesh {
                None => true,
                Some(m) => self.mesh_is_box_fit(m),
            },
            _ => self.style_warp().is_none(),
        }
    }

    /// True when every control point of `m` sits where the box's own grid puts it.
    fn mesh_is_box_fit(&self, m: &BezierMesh) -> bool {
        if !m.is_valid() {
            return false;
        }
        let (pc, pr) = (m.us.len() - 1, m.vs.len() - 1);
        for pj in 0..pr {
            for j in 0..4 {
                if !self.mesh_row_is_box_fit(m, pj, j, pc) {
                    return false;
                }
            }
        }
        true
    }

    /// One sample row (`j` within patch row `pj`) of [`Self::mesh_is_box_fit`].
    fn mesh_row_is_box_fit(&self, m: &BezierMesh, pj: usize, j: usize, pc: usize) -> bool {
        let nx = m.nx();
        let (Some(&v0), Some(&v1)) = (m.vs.get(pj), m.vs.get(pj + 1)) else {
            return false;
        };
        let v = v0 + (v1 - v0) * j as f64 / 3.0;
        for pi in 0..pc {
            let (Some(&u0), Some(&u1)) = (m.us.get(pi), m.us.get(pi + 1)) else {
                return false;
            };
            for i in 0..4 {
                let u = u0 + (u1 - u0) * i as f64 / 3.0;
                let expected = self.box_point(u, v);
                let Some(&actual) = m.points.get((3 * pj + j) * nx + 3 * pi + i) else {
                    return false;
                };
                if !point_fits(expected, actual) {
                    return false;
                }
            }
        }
        true
    }

    fn box_point(&self, s: f64, t: f64) -> [f64; 2] {
        let b = self.bounds;
        [b[0] + s * (b[2] - b[0]), b[1] + t * (b[3] - b[1])]
    }

    /// Where this preset's bend handle sits in output space ([`WarpStyle::bend_handle`] taken through the warp);
    /// `None` for a warp that is no preset.
    pub fn bend_handle(&self) -> Option<[f64; 2]> {
        let (across, down) = self.style.bend_handle()?;
        let (across, down) = if self.vertical { (down, across) } else { (across, down) };
        let [x0, y0, x1, y1] = self.bounds;
        let (x, y) = self.map(x0 + across * (x1 - x0), y0 + down * (y1 - y0));
        (x.is_finite() && y.is_finite()).then_some([x, y])
    }

    /// The bend (-100..100) that puts the bend handle nearest to `target`, the other values kept: the handle follows
    /// the pointer along its path. A scan in steps of 0.5 finds the nearest stretch, a ternary search refines it. The
    /// current bend stays unless another lies strictly nearer, so a handle that sits still for every bend (Arch with
    /// V 100 folds its top edge to one point) changes nothing; also for a warp that is no preset or a target that is
    /// not a point.
    pub fn bend_for_handle(&self, target: [f64; 2]) -> f64 {
        let distance = |bend: f64| match (Warp { bend, ..self.clone() }).bend_handle() {
            Some([x, y]) => (x - target[0]).hypot(y - target[1]),
            None => f64::INFINITY,
        };
        if self.style.bend_handle().is_none() || !(target[0].is_finite() && target[1].is_finite()) {
            return self.bend;
        }
        const STEP: f64 = 0.5;
        // Nearer by less than this is a tie, which the current bend wins.
        const NEARER: f64 = 1e-9;
        let current = self.bend.clamp(-100.0, 100.0);
        let (mut best, mut best_d) = (current, distance(current));
        for i in 0..=400 {
            let bend = -100.0 + STEP * f64::from(i);
            let d = distance(bend);
            if d < best_d - NEARER {
                (best, best_d) = (bend, d);
            }
        }
        let (mut lo, mut hi) = ((best - STEP).max(-100.0), (best + STEP).min(100.0));
        for _ in 0..60 {
            let (a, b) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
            if distance(a) <= distance(b) {
                hi = b;
            } else {
                lo = a;
            }
        }
        let refined = (lo + hi) / 2.0;
        if distance(refined) < best_d - NEARER { refined } else { best }
    }

    /// Maps a source point (inside the box) to output space.
    pub fn map(&self, x: f64, y: f64) -> (f64, f64) {
        match self.style {
            WarpStyle::None => (x, y),
            WarpStyle::Custom | WarpStyle::Cylinder => match &self.mesh {
                Some(m) => {
                    let b = self.bounds;
                    let (w, h) = (b[2] - b[0], b[3] - b[1]);
                    if w <= 0.0 || h <= 0.0 {
                        return (x, y);
                    }
                    let p = m.eval((x - b[0]) / w, (y - b[1]) / h);
                    (p[0], p[1])
                }
                None => (x, y),
            },
            _ => match self.style_warp() {
                Some(sw) => sw.apply(x, y),
                None => (x, y),
            },
        }
    }

    /// The warp as a control mesh (a preset is its own Bezier patch split into `cols × rows`;
    /// custom and cylinder warps return their own mesh).
    pub fn to_mesh(&self, cols: usize, rows: usize) -> BezierMesh {
        if let (WarpStyle::Custom | WarpStyle::Cylinder, Some(m)) = (self.style, &self.mesh) {
            return m.clone();
        }
        let (cols, rows) = (cols.clamp(1, 64), rows.clamp(1, 64));
        // A preset is one Bezier patch: split it exactly.
        if let Some(sw) = self.style_warp() {
            let mut m = sw.mesh();
            for i in 1..cols {
                m.split_u(i as f64 / cols as f64);
            }
            for j in 1..rows {
                m.split_v(j as f64 / rows as f64);
            }
            return m;
        }
        let us: Vec<f64> = (0..=cols).map(|i| i as f64 / cols as f64).collect();
        let vs: Vec<f64> = (0..=rows).map(|i| i as f64 / rows as f64).collect();
        BezierMesh::fit(
            &|s, t| {
                let p = self.box_point(s, t);
                let (x, y) = self.map(p[0], p[1]);
                [x, y]
            },
            us,
            vs,
        )
    }

    /// The same warp followed by the affine map `[a, b, c, d, e, f]` (`x' = a·x + c·y + e`,
    /// `y' = b·x + d·y + f`), as a custom mesh (exact for custom warps).
    pub fn then_affine(&self, m: [f64; 6]) -> Warp {
        let mesh = self.to_mesh(4, 4).map_points(|p| [m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5]]);
        Warp::custom(mesh, self.bounds)
    }

    /// Approximate output bounds (sampled; includes the control mesh for custom warps).
    pub fn output_bounds(&self) -> [f64; 4] {
        let n = 32;
        let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for j in 0..=n {
            for i in 0..=n {
                let p = self.box_point(i as f64 / n as f64, j as f64 / n as f64);
                let (x, y) = self.map(p[0], p[1]);
                b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
        }
        b
    }
}

#[cfg(test)]
mod tests;
