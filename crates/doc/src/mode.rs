//! Colour-mode side data: the Indexed Color table and pixel indices, Duotone inks, and smart-object stack modes.
//!
//! Indexed, Bitmap and Duotone documents keep their pixels expanded (RGB / Gray, see
//! [`crate::Document::pixel_format`]); these structs carry what the mode adds on top.

use std::sync::Arc;

use photocraft_color::PixelFormat;
use photocraft_color::convert::{linear_to_srgb, srgb_to_linear};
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
    /// Ink density for a gray density (0 = paper, 1 = solid) through the ink's curve.
    pub fn density(&self, gray_density: f32) -> f32 {
        curve_eval(&self.curve, gray_density.clamp(0.0, 1.0)).clamp(0.0, 1.0)
    }
}

impl Duotone {
    /// Simulated print colour of a gray value (0 = black, 1 = white), sRGB like the inks. See
    /// [`DuotonePrint`] for the model; for many grays, build the [print](Self::print) once.
    pub fn render(&self, gray: f32) -> [f32; 3] {
        self.print().color(gray)
    }

    /// The print model of these inks, with the colours of every ink overlap worked out once.
    pub fn print(&self) -> DuotonePrint<'_> {
        let n = self.inks.len();
        let overlaps = if n <= MAX_MIXED_INKS {
            (0..1usize << n)
                .map(|set| {
                    let mut c = [1.0f32; 3];
                    for (_, ink) in self.inks.iter().enumerate().filter(|(i, _)| set & (1 << i) != 0) {
                        for (o, v) in c.iter_mut().zip(ink.color) {
                            *o *= v.clamp(0.0, 1.0);
                        }
                    }
                    c.map(srgb_to_linear)
                })
                .collect()
        } else {
            Vec::new()
        };
        DuotonePrint { duotone: self, overlaps }
    }
}

/// A Duotone document has at most four inks; past that (a damaged file), [`DuotonePrint`] falls
/// back to multiplying the ink colours, rather than mixing 2^n overlaps per pixel.
const MAX_MIXED_INKS: usize = 4;

/// How a Duotone's inks print (#30451). An ink of density `c` (its curve at the gray's density)
/// covers the share `1 - (1 - c)^1.5` of the paper. The inks are laid independently, and the
/// colours mix in linear light: bare paper counts as white, paper under one ink as that ink's
/// colour, and paper under several inks as their overprint colour, the product of their colours
/// (black as soon as one of them is black). One black ink with a straight curve turns stored gray
/// 128 into 161, as the reference application does with Gray Gamma 2.2. Gray profiles were not
/// measured, so the stored number is used whatever the profile. Ink colours and the result are
/// sRGB, the space [`DuotoneInk::color`] is defined in.
pub struct DuotonePrint<'a> {
    duotone: &'a Duotone,
    /// Linear-light colour of every set of inks, indexed by a bit mask over the inks (bit `i` for
    /// ink `i`; 0 is bare paper). Empty past [`MAX_MIXED_INKS`].
    overlaps: Vec<[f32; 3]>,
}

impl DuotonePrint<'_> {
    /// The printed colour (sRGB 0..=1) of a gray value (0 = black, 1 = white).
    pub fn color(&self, gray: f32) -> [f32; 3] {
        let density = 1.0 - gray.clamp(0.0, 1.0);
        let inks = &self.duotone.inks;
        if self.overlaps.is_empty() {
            let mut out = [1.0f32; 3];
            for ink in inks {
                let d = ink.density(density);
                for (o, c) in out.iter_mut().zip(ink.color) {
                    *o *= 1.0 - d * (1.0 - c);
                }
            }
            return out;
        }
        // The share of the paper each ink leaves bare.
        let mut bare = [1.0f32; MAX_MIXED_INKS];
        for (b, ink) in bare.iter_mut().zip(inks) {
            let open = 1.0 - ink.density(density);
            *b = open * open.max(0.0).sqrt();
        }
        let mut lin = [0.0f32; 3];
        for (set, c) in self.overlaps.iter().enumerate() {
            let w: f32 = bare.iter().take(inks.len()).enumerate().map(|(i, b)| if set & (1 << i) != 0 { 1.0 - b } else { *b }).product();
            for (l, v) in lin.iter_mut().zip(c) {
                *l += w * v;
            }
        }
        lin.map(|v| linear_to_srgb(v.clamp(0.0, 1.0)))
    }
}

impl Duotone {
    /// A Gradient Map that turns the gray composite into the printed look; displays and flat
    /// exports put it on top of a copy of the document. Its stops are the printed colours of the
    /// 8-bit grays that a linear gradient needs to stay within [`DISPLAY_TOLERANCE`] of every
    /// 8-bit gray: few where the print is nearly straight, every level where it bends fast (an
    /// ink curve's knee next to black).
    pub fn display_adjustment(&self) -> crate::Adjustment {
        let print = self.print();
        let levels: Vec<(f32, [f32; 3])> = (0..=255u16)
            .map(|i| {
                let t = f32::from(i) / 255.0;
                (t, print.color(t))
            })
            .collect();
        crate::Adjustment::GradientMap { stops: display_stops(&levels), reverse: false, dither: false, source: None }
    }
}

/// How far (sRGB 0..=1, per channel) the Duotone display gradient may stray from the printed
/// colour of an 8-bit gray: a quarter level.
const DISPLAY_TOLERANCE: f32 = 0.25 / 255.0;

/// The stops of `levels` (positions in increasing order with their colours) that a linear
/// gradient needs to pass within [`DISPLAY_TOLERANCE`] of every one: from each stop, the next is
/// the farthest one the straight line to it still fits. The first and the last are always kept.
fn display_stops(levels: &[(f32, [f32; 3])]) -> Vec<(f32, [f32; 3])> {
    let fits = |from: usize, to: usize| {
        let (Some(&(t0, c0)), Some(&(t1, c1)), Some(between)) = (levels.get(from), levels.get(to), levels.get(from + 1..to)) else {
            return false;
        };
        let span = (t1 - t0).max(f32::EPSILON);
        between.iter().all(|(t, c)| {
            let k = (t - t0) / span;
            (0..3).all(|i| (c0[i] + (c1[i] - c0[i]) * k - c[i]).abs() <= DISPLAY_TOLERANCE)
        })
    };
    let Some(&first) = levels.first() else { return Vec::new() };
    let mut stops = vec![first];
    let mut from = 0;
    while from + 1 < levels.len() {
        let mut to = from + 1;
        while to + 1 < levels.len() && fits(from, to + 1) {
            to += 1;
        }
        if let Some(&stop) = levels.get(to) {
            stops.push(stop);
        }
        from = to;
    }
    stops
}

/// Piecewise-linear evaluation (Photoshop's duotone curves are 13-point linear transfer curves).
fn curve_eval(pts: &[CurvePoint], x: f32) -> f32 {
    match pts {
        [] => x,
        [p] => p.output,
        _ => {
            if x <= pts[0].input {
                return pts[0].output;
            }
            for w in pts.windows(2) {
                if x <= w[1].input {
                    let span = (w[1].input - w[0].input).max(1e-6);
                    return w[0].output + (w[1].output - w[0].output) * (x - w[0].input) / span;
                }
            }
            pts[pts.len() - 1].output
        }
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
        // Stored gray 128 prints as 161, as the reference application measured (#30451).
        for (g, want) in [(0.0, 0.0), (128.0 / 255.0, 161.0 / 255.0), (1.0, 1.0)] {
            let c = d.render(g);
            assert!((c[0] - want).abs() < 1.0 / 255.0 && c[0] == c[1] && c[0] == c[2], "{g}: {c:?}");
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
    fn duotone_render_past_four_inks_multiplies_the_inks() {
        // A damaged file can hold more inks than a Duotone has; they multiply as before rather
        // than mix 2^n overlaps per pixel.
        let d = Duotone { inks: (0..40).map(|i| DuotoneInk::new(format!("Ink {i}"), [1.0, 1.0, 0.5])).collect(), psd_raw: None };
        assert_eq!(d.render(1.0), [1.0; 3]);
        let c = d.render(0.0);
        assert!(c[0] == 1.0 && c[1] == 1.0 && c[2] < 1e-6, "{c:?}");
    }

    #[test]
    fn the_display_gradient_follows_every_8_bit_gray_with_few_stops() {
        // One black ink with a straight curve, and one with a knee next to black (#30451): every
        // 8-bit gray within a quarter level, with far fewer stops than levels where the print is
        // smooth.
        let knee = DuotoneInk {
            curve: vec![CurvePoint { input: 0.0, output: 0.0 }, CurvePoint { input: 0.875, output: 0.0 }, CurvePoint { input: 1.0, output: 1.0 }],
            ..DuotoneInk::new("Black", [0.0; 3])
        };
        for (ink, most) in [(DuotoneInk::new("Black", [0.0; 3]), 64), (knee, 128)] {
            let d = Duotone { inks: vec![ink], psd_raw: None };
            let crate::Adjustment::GradientMap { stops, .. } = d.display_adjustment() else { panic!("a Gradient Map") };
            assert!(stops.len() <= most, "{} stops", stops.len());
            assert_eq!((stops.first().map(|s| s.0), stops.last().map(|s| s.0)), (Some(0.0), Some(1.0)));
            for i in 0..=255u16 {
                let t = f32::from(i) / 255.0;
                let w = stops.windows(2).find(|w| t <= w[1].0).expect("t within the stops");
                let k = (t - w[0].0) / (w[1].0 - w[0].0);
                let shown: [f32; 3] = std::array::from_fn(|c| w[0].1[c] + (w[1].1[c] - w[0].1[c]) * k);
                let printed = d.render(t);
                assert!((0..3).all(|k| (shown[k] - printed[k]).abs() <= 0.25 / 255.0 + 1e-6), "gray {i}: {shown:?} vs {printed:?}");
            }
        }
    }

    #[test]
    fn stack_mode_ids_roundtrip() {
        for m in StackMode::ALL {
            assert_eq!(StackMode::from_id(m.id()), Some(m));
        }
    }
}
