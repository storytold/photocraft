//! Colour-mode side data: the Indexed Color table and pixel indices, Duotone inks, and smart-object stack modes.
//!
//! Indexed, Bitmap and Duotone documents keep their pixels expanded (RGB / Gray, see
//! [`crate::Document::pixel_format`]); these structs carry what the mode adds on top.

use std::sync::Arc;

use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde::{Deserialize, Serialize};

use crate::LayerId;
use crate::adjust::CurvePoint;

/// Image › Mode › Color Table: the palette of an Indexed Color document (at most 256 entries).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct ColorTable {
    /// sRGB 8-bit entries.
    pub colors: Vec<[u8; 3]>,
    /// Index of the entry shown as transparent (Indexed Color › Transparency).
    #[serde(default)]
    pub transparent: Option<u8>,
}

impl ColorTable {
    /// Nearest palette index for an RGB colour in 0..=1 (squared distance, ties to the lower index).
    pub fn nearest(&self, c: [f32; 3]) -> usize {
        let mut best = (f32::MAX, 0);
        for (i, e) in self.colors.iter().enumerate() {
            let d: f32 = (0..3).map(|k| (c[k] - f32::from(e[k]) / 255.0).powi(2)).sum();
            if d < best.0 {
                best = (d, i);
            }
        }
        best.1
    }

    /// Nearest entry to an 8-bit colour that is not the transparent one: plain squared RGB
    /// distance in whole levels, so exact ties go to the lower index. `None` when no entry is
    /// opaque.
    pub fn nearest_opaque(&self, c: [u8; 3]) -> Option<usize> {
        let dist = |e: &[u8; 3]| (0..3).map(|k| (i32::from(c[k]) - i32::from(e[k])).pow(2)).sum::<i32>();
        self.colors.iter().enumerate().filter(|&(i, _)| self.transparent.map(usize::from) != Some(i)).min_by_key(|&(_, e)| dist(e)).map(|(i, _)| i)
    }

    /// The entry an opaque pixel of colour `c` (0..=1) takes: the [nearest opaque](Self::nearest_opaque)
    /// one to its 8-bit levels, never the transparent entry, which holds the matte colour. A table
    /// with no opaque entry gives the plain [nearest](Self::nearest).
    pub fn nearest_paint(&self, c: [f32; 3]) -> usize {
        self.nearest_opaque(c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)).unwrap_or_else(|| self.nearest(c))
    }

    /// Entry `i` as RGB in 0..=1 (black past the end).
    pub fn rgb(&self, i: usize) -> [f32; 3] {
        self.colors.get(i).map_or([0.0; 3], |e| e.map(|v| f32::from(v) / 255.0))
    }
}

/// The Color Table index of each pixel of an Indexed Color layer, where it is known (#14342).
/// The layer's pixels are RGB, so two entries of one colour can't be told apart by colour.
///
/// The indices hold while the layer still has the very tiles recorded with them, at the same
/// places. One tile can't prove where its pixels came from: a move shares tiles, and a solid tile
/// can stand in for another solid tile of the same colour. A move or a paint stroke changes the
/// tiles at the layer's edges or under the stroke, though, so after any change but Color Table's
/// the indices are unknown and Color Table falls back to the nearest entry (an opaque one for an
/// opaque pixel). Recording costs no pixel copy while the layer is unchanged. A save keeps the
/// indices only while they hold, and an open pairs them with the layer it loads: identical tiles
/// load as one, so loaded pixels can't prove they are unchanged. Indices that no longer hold are
/// saved as the [marker](Self::unknown) of lost indices, so a reopened document is as unsure of
/// its pixels' origin as it was (Color Table keeps a clear pixel clear that a black transparent
/// entry equals).
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct ColorIndices {
    /// The layer the indices are for.
    pub layer: LayerId,
    /// The layer's pixels when the indices were recorded.
    pub pixels: Surface,
    /// One gray 8-bit sample per pixel: its index.
    pub indices: Surface,
}

impl ColorIndices {
    /// Records `indices`, one byte per pixel row by row over `r`, for `layer`, whose pixels are
    /// `pixels`. `None` when they don't cover `r` or there's no memory for them.
    pub fn new(layer: LayerId, pixels: &Surface, r: Rect, indices: &[u8]) -> Option<Self> {
        let mut map = Surface::new(PixelFormat::GRAY8);
        map.try_write_interleaved(r, indices).ok()?;
        Some(ColorIndices { layer, pixels: pixels.clone(), indices: map })
    }

    /// Whether the indices hold for `layer`, whose pixels are now `pixels`: it is the recorded
    /// layer and has the very tiles recorded, at the same places. A damaged file can name another
    /// format for the indices: they don't hold then, rather than give wrong ones.
    pub fn holds(&self, layer: LayerId, pixels: &Surface) -> bool {
        layer == self.layer
            && self.indices.format() == PixelFormat::GRAY8
            && pixels.format() == self.pixels.format()
            && pixels.tile_count() == self.pixels.tile_count()
            && pixels.tiles().zip(self.pixels.tiles()).all(|((a, x), (b, y))| a == b && Arc::ptr_eq(x, y))
    }

    /// The marker that `layer` was indexed once but its indices are unknown now: an empty map of
    /// another format than the gray 8-bit one the indices have, so it [holds](Self::holds) for no
    /// pixels, as the indices of a changed layer don't. A save writes it for indices that no
    /// longer hold, and an open reads it back as it is.
    pub fn unknown(layer: LayerId) -> Self {
        ColorIndices { layer, pixels: Surface::new(PixelFormat::GRAYA8), indices: Surface::new(PixelFormat::GRAYA8) }
    }

    /// The recorded indices over `r`, one byte per pixel row by row, while they
    /// [hold](Self::holds).
    pub fn known(&self, layer: LayerId, pixels: &Surface, r: Rect) -> Option<Vec<u8>> {
        self.holds(layer, pixels).then(|| self.indices.to_interleaved(r))
    }
}

/// One Duotone ink: its display colour and the curve mapping gray density to ink density.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct DuotoneInk {
    pub name: String,
    /// Display colour of the solid ink (sRGB 0..=1).
    pub color: [f32; 3],
    /// Ink density curve, input = gray *density* (0 = paper, 1 = solid), output = ink density.
    pub curve: Vec<CurvePoint>,
}

impl DuotoneInk {
    pub fn new(name: impl Into<String>, color: [f32; 3]) -> Self {
        DuotoneInk { name: name.into(), color, curve: vec![CurvePoint { input: 0.0, output: 0.0 }, CurvePoint { input: 1.0, output: 1.0 }] }
    }
}

/// Image › Mode › Duotone: 1–4 inks (Monotone, Duotone, Tritone, Quadtone) printed over paper.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct Duotone {
    pub inks: Vec<DuotoneInk>,
    /// The PSD colour-mode data this came from, written back unchanged while the inks are unedited.
    /// Shared between document snapshots (#4535).
    #[serde(default)]
    pub psd_raw: Option<std::sync::Arc<[u8]>>,
}

impl DuotoneInk {
    /// Precomputes normalized points and natural cubic spline coefficients for repeated evaluation.
    pub fn prepare(&self) -> PreparedInkCurve {
        PreparedInkCurve::new(&self.curve)
    }

    /// Ink density for a gray density (0 = paper, 1 = solid) through the ink's curve.
    pub fn density(&self, gray_density: f32) -> f32 {
        self.prepare().density(gray_density)
    }
}

/// Precomputed natural cubic spline for a [`DuotoneInk`] curve so repeated per-pixel evaluations
/// avoid re-sorting, allocating, and solving the spline.
#[derive(Clone, Debug)]
pub struct PreparedInkCurve {
    kind: PreparedInkCurveKind,
}

#[derive(Clone, Debug)]
enum PreparedInkCurveKind {
    Identity,
    Constant(f32),
    Linear { x0: f64, y0: f64, x1: f64, y1: f64 },
    Spline { pts: Vec<(f64, f64)>, m2: Vec<f64> },
}

impl PreparedInkCurve {
    /// Builds a natural cubic spline through `pts`, constant outside the first and last points.
    /// Unsorted, duplicate-input, and non-finite points are normalized so every input produces a
    /// finite result.
    pub fn new(pts: &[CurvePoint]) -> Self {
        let mut clean: Vec<(f64, f64)> =
            pts.iter().filter(|p| p.input.is_finite() && p.output.is_finite()).map(|p| (f64::from(p.input), f64::from(p.output))).collect();
        clean.sort_by(|a, b| a.0.total_cmp(&b.0));
        clean.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6);
        let kind = match clean.as_slice() {
            [] => PreparedInkCurveKind::Identity,
            [p] => PreparedInkCurveKind::Constant(p.1 as f32),
            [a, b] => PreparedInkCurveKind::Linear { x0: a.0, y0: a.1, x1: b.0, y1: b.1 },
            _ => {
                let n = clean.len();
                let mut m2 = vec![0.0f64; n];
                let mut c = vec![0.0f64; n];
                let mut d = vec![0.0f64; n];
                for i in 1..n - 1 {
                    let h0 = clean[i].0 - clean[i - 1].0;
                    let h1 = clean[i + 1].0 - clean[i].0;
                    let a = h0 / 6.0;
                    let b = (h0 + h1) / 3.0;
                    let cc = h1 / 6.0;
                    let r = (clean[i + 1].1 - clean[i].1) / h1 - (clean[i].1 - clean[i - 1].1) / h0;
                    let denom = b - a * c[i - 1];
                    c[i] = cc / denom;
                    d[i] = (r - a * d[i - 1]) / denom;
                }
                for i in (1..n - 1).rev() {
                    m2[i] = d[i] - c[i] * m2[i + 1];
                }
                PreparedInkCurveKind::Spline { pts: clean, m2 }
            }
        };
        Self { kind }
    }

    /// Evaluates the unclamped spline at `x`.
    fn eval(&self, x: f32) -> f32 {
        if x.is_nan() {
            return 0.0;
        }
        match &self.kind {
            PreparedInkCurveKind::Identity => x,
            PreparedInkCurveKind::Constant(y) => *y,
            PreparedInkCurveKind::Linear { x0, y0, x1, y1 } => {
                let t = f64::from(x);
                if t <= *x0 {
                    return *y0 as f32;
                }
                if t >= *x1 {
                    return *y1 as f32;
                }
                let u = (t - *x0) / (*x1 - *x0);
                (*y0 + (*y1 - *y0) * u) as f32
            }
            PreparedInkCurveKind::Spline { pts, m2 } => {
                let t = f64::from(x);
                let (Some(first), Some(last)) = (pts.first(), pts.last()) else {
                    return x;
                };
                if t <= first.0 {
                    return first.1 as f32;
                }
                if t >= last.0 {
                    return last.1 as f32;
                }
                let idx = pts.partition_point(|p| p.0 < t);
                let i = idx.saturating_sub(1).min(pts.len().saturating_sub(2));
                let (x0, y0) = pts[i];
                let (x1, y1) = pts[i + 1];
                let h = x1 - x0;
                let a = (x1 - t) / h;
                let b = (t - x0) / h;
                let y = a * y0 + b * y1 + ((a * a * a - a) * m2[i] + (b * b * b - b) * m2[i + 1]) * h * h / 6.0;
                y as f32
            }
        }
    }

    /// Ink density for a gray density (0 = paper, 1 = solid) through this prepared curve.
    pub fn density(&self, gray_density: f32) -> f32 {
        self.eval(gray_density.clamp(0.0, 1.0)).clamp(0.0, 1.0)
    }
}

/// Precomputed [`Duotone`] ink curves for repeated per-pixel colour evaluation.
#[derive(Clone, Debug)]
pub struct PreparedDuotone {
    inks: Vec<([f32; 3], PreparedInkCurve)>,
}

impl PreparedDuotone {
    /// Simulated print colour of a gray value (0 = black, 1 = white): inks multiply over white paper.
    pub fn render(&self, gray: f32) -> [f32; 3] {
        let density = 1.0 - gray.clamp(0.0, 1.0);
        let mut out = [1.0f32; 3];
        for (color, curve) in &self.inks {
            let d = curve.density(density);
            for (o, &c) in out.iter_mut().zip(color) {
                // Each ink filters light: full density transmits the ink colour.
                *o *= 1.0 - d * (1.0 - c);
            }
        }
        out
    }
}

impl Duotone {
    /// Precomputes every ink's spline once for repeated per-pixel rendering.
    pub fn prepare(&self) -> PreparedDuotone {
        PreparedDuotone { inks: self.inks.iter().map(|ink| (ink.color, ink.prepare())).collect() }
    }

    /// Simulated print colour of a gray value (0 = black, 1 = white): inks multiply over white paper.
    pub fn render(&self, gray: f32) -> [f32; 3] {
        self.prepare().render(gray)
    }
}

impl Duotone {
    /// A Gradient Map that turns the gray composite into the printed look; displays and flat
    /// exports put it on top of a copy of the document.
    pub fn display_adjustment(&self) -> crate::Adjustment {
        let prepared = self.prepare();
        let stops = (0..=255).map(|i| {
            let t = i as f32 / 255.0;
            (t, prepared.render(t))
        });
        crate::Adjustment::GradientMap { stops: stops.collect(), reverse: false, dither: false, source: None }
    }
}

/// Layer › Smart Objects › Stack Mode: a per-pixel statistic over the smart object's layers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum StackMode {
    Entropy,
    Kurtosis,
    Maximum,
    Mean,
    Median,
    Minimum,
    Range,
    Skewness,
    StandardDeviation,
    Summation,
    Variance,
}

impl StackMode {
    pub const ALL: [StackMode; 11] = [
        StackMode::Entropy,
        StackMode::Kurtosis,
        StackMode::Maximum,
        StackMode::Mean,
        StackMode::Median,
        StackMode::Minimum,
        StackMode::Range,
        StackMode::Skewness,
        StackMode::StandardDeviation,
        StackMode::Summation,
        StackMode::Variance,
    ];

    /// The menu-id suffix (`layer.smartObjects.stackMode.<id>`).
    pub fn id(self) -> &'static str {
        match self {
            StackMode::Entropy => "entropy",
            StackMode::Kurtosis => "kurtosis",
            StackMode::Maximum => "maximum",
            StackMode::Mean => "mean",
            StackMode::Median => "median",
            StackMode::Minimum => "minimum",
            StackMode::Range => "range",
            StackMode::Skewness => "skewness",
            StackMode::StandardDeviation => "standardDeviation",
            StackMode::Summation => "summation",
            StackMode::Variance => "variance",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            StackMode::Entropy => "Entropy",
            StackMode::Kurtosis => "Kurtosis",
            StackMode::Maximum => "Maximum",
            StackMode::Mean => "Mean",
            StackMode::Median => "Median",
            StackMode::Minimum => "Minimum",
            StackMode::Range => "Range",
            StackMode::Skewness => "Skewness",
            StackMode::StandardDeviation => "Standard Deviation",
            StackMode::Summation => "Summation",
            StackMode::Variance => "Variance",
        }
    }
}

#[cfg(test)]
#[path = "duotone_curve_smooth_tests.rs"]
mod duotone_curve_smooth_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_table_nearest() {
        let t = ColorTable { colors: vec![[0, 0, 0], [255, 255, 255], [255, 0, 0]], transparent: None };
        assert_eq!(t.nearest([0.9, 0.1, 0.1]), 2);
        assert_eq!(t.nearest([0.6, 0.6, 0.6]), 1);
        assert_eq!(t.rgb(2), [1.0, 0.0, 0.0]);
    }

    #[test]
    fn duotone_render_black_ink_is_gray() {
        let d = Duotone { inks: vec![DuotoneInk::new("Black", [0.0; 3])], psd_raw: None };
        for g in [0.0, 0.25, 1.0] {
            let c = d.render(g);
            assert!((c[0] - g).abs() < 1e-6 && c[0] == c[2]);
        }
        let d = Duotone { inks: vec![DuotoneInk::new("Black", [0.0; 3]), DuotoneInk::new("Orange", [1.0, 0.5, 0.0])], psd_raw: None };
        let c = d.render(0.5);
        assert!(c[0] > c[2], "{c:?}");
    }

    #[test]
    fn duotone_render_clamps_ink_density_like_multichannel() {
        // Curves above 100 % (accepted by `image.mode.duotone`) must not push the print out of
        // gamut: red + blue at full density is black, not green.
        let over = |name: &str, color| {
            let mut ink = DuotoneInk::new(name, color);
            ink.curve = vec![CurvePoint { input: 0.0, output: 0.0 }, CurvePoint { input: 1.0, output: 2.0 }];
            ink
        };
        let d = Duotone { inks: vec![over("Red", [1.0, 0.0, 0.0]), over("Blue", [0.0, 0.0, 1.0])], psd_raw: None };
        assert_eq!(d.render(0.0), [0.0, 0.0, 0.0]);
        for g in [0.0, 0.25, 0.5, 1.0] {
            assert!(d.render(g).iter().all(|c| (0.0..=1.0).contains(c)), "{g}: {:?}", d.render(g));
        }
    }

    #[test]
    fn stack_mode_ids_roundtrip() {
        for m in StackMode::ALL {
            assert_eq!(StackMode::from_id(m.id()), Some(m));
        }
    }
}
