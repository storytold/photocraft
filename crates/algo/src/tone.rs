//! Destructive tone and colour adjustments that need more than a per-pixel formula:
//! Shadows/Highlights, Replace Color, Match Color and HDR Toning (Image › Adjustments).
//!
//! All work on straight (non-premultiplied) RGBA buffers in 0..=1, row-major `w × h`, so callers
//! convert any colour model / bit depth to RGBA first (as `Image › Adjustments` does for the
//! per-pixel adjustments). Formulas are documented approximations of Photoshop's behaviour,
//! derived from its manual and observation, not from its implementation; Shadows/Highlights is
//! measured on Photoshop (see [`shadows_highlights()`]).

use photocraft_color::convert::{D50, SRGB_TO_XYZ_D50, XYZ_D50_TO_SRGB, lab_to_srgb, linear_to_srgb, mat3_mul, srgb_to_lab, srgb_to_linear};
use serde::{Deserialize, Serialize};

use crate::fxutil::gauss_blur_n;
use crate::photo_util::{par_map, par_rows};

pub mod hue_saturation;
use hue_saturation::{hue_saturation, lighten, rgb_to_hsl};

fn luma(c: [f32; 3]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

/// Image › Adjustments › Shadows/Highlights parameters (Photoshop's dialog, percentages as 0..=100).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShadowsHighlights {
    pub shadow_amount: f32,
    pub shadow_tone: f32,
    pub shadow_radius: f32,
    pub highlight_amount: f32,
    pub highlight_tone: f32,
    pub highlight_radius: f32,
    /// Colour correction for changed tones. The dialog range is -100..=100. The script range is -300..=300.
    pub color: f32,
    /// Midtone contrast in -100..=100.
    pub midtone: f32,
    /// Black and white clip percentages of all RGB samples with positive alpha. The dialog limit is 50. Scripts can supply up to 100.
    pub black_clip: f32,
    pub white_clip: f32,
}

impl Default for ShadowsHighlights {
    fn default() -> Self {
        ShadowsHighlights {
            shadow_amount: 35.0,
            shadow_tone: 50.0,
            shadow_radius: 30.0,
            highlight_amount: 0.0,
            highlight_tone: 50.0,
            highlight_radius: 30.0,
            color: 20.0,
            midtone: 0.0,
            black_clip: 0.01,
            white_clip: 0.01,
        }
    }
}

mod shadows_highlights;
pub use shadows_highlights::shadows_highlights;

/// Image › Adjustments › Replace Color: Color Range-style selection (fuzziness in 0..=200 levels)
/// around `color`, then a hue (±180°), saturation and lightness (±100) shift weighted by it.
/// Returns the selection mask (what the dialog previews).
pub fn replace_color(px: &mut [[f32; 4]], color: [f32; 3], fuzziness: f32, hue: f32, saturation: f32, lightness: f32) -> Vec<f32> {
    let mask = crate::selection::color_range(px, color, fuzziness);
    replace_color_masked(px, &mask, hue, saturation, lightness);
    mask
}

/// Replace Color's match with Localized Color Clusters on (#26049): a colour rule with no spatial part, as the
/// reference application has it (its recorded settings hold three colour dimensions and nothing about where the sample
/// was picked, and a matching patch far from the click changes as much as the clicked one).
///
/// Per axis, the CIE Lab (D50) distance from `color`, lightness ×2 and a and b ×2.55; the largest of the three falls
/// off through Color Range's quadratic B-spline of width `fuzziness` × 256/255 (full at the sample, half at half the
/// width, nothing beyond it), in 256 levels. Fitted by hand to the measured weights of a gray sample (Fuzziness 40:
/// (120,128,140) 0.52, (150,120,120) 0.11; Fuzziness 80: (192,192,192) 0.31, (64,64,64) 0.23; Fuzziness 160: white
/// 0.33), each within 0.03. Fuzziness 0 keeps only the sample's colour. Transparent and non-finite pixels get 0.
pub fn replace_color_localized_mask(px: &[[f32; 4]], color: [f32; 3], fuzziness: f32) -> Vec<f32> {
    let lab = |c: [f32; 3]| srgb_to_lab(c.map(|v| v.clamp(0.0, 1.0)));
    let sample = lab(color);
    let width = fuzziness.max(0.0) * 256.0 / 255.0;
    par_map(px.len(), |i| {
        let [r, g, b, a] = px[i];
        if !(r.is_finite() && g.is_finite() && b.is_finite()) || a.is_nan() || a <= 0.0 {
            return 0.0;
        }
        let [l, u, v] = lab([r, g, b]);
        let d = ((l - sample[0]).abs() * 2.0).max((u - sample[1]).abs() * 2.55).max((v - sample[2]).abs() * 2.55);
        if width <= 0.0 {
            return if d < 0.5 { 1.0 } else { 0.0 };
        }
        let t = d / width;
        let k = if t <= 0.5 {
            1.0 - 2.0 * t * t
        } else if t < 1.0 {
            2.0 * (1.0 - t) * (1.0 - t)
        } else {
            0.0
        };
        (k * 256.0).floor().clamp(0.0, 255.0) / 255.0
    })
}

/// Replace Color's Result swatch: `color` after the hue (±180°), saturation and lightness (±100)
/// shift, as a fully matched pixel of that colour becomes.
pub fn replace_color_result(color: [f32; 3], hue: f32, saturation: f32, lightness: f32) -> [f32; 3] {
    let mut px = [[color[0], color[1], color[2], 1.0]];
    replace_color_masked(&mut px, &[1.0], hue, saturation, lightness);
    [px[0][0], px[0][1], px[0][2]]
}

/// The hue (±180°), saturation and lightness (±100) shift set when picking `to` as the Result
/// colour for sample `from`. Hue turns the short way round (a grey target keeps it at 0),
/// saturation inverts `replace_color_masked`, and lightness is the plain HSL lightness difference
/// (`(tl - fl) * 100`), clamped to the slider range (#26051).
pub fn replace_color_shift(from: [f32; 3], to: [f32; 3]) -> (f32, f32, f32) {
    let (fh, _, fl) = rgb_to_hsl(from);
    let (th, ts, tl) = rgb_to_hsl(to);
    // Hue turns the short way round; a grey target keeps the hue where it is.
    let hue = if ts <= 0.0 { 0.0 } else { ((th - fh + 0.5).rem_euclid(1.0) - 0.5) * 360.0 };
    // Lightness is the plain HSL lightness difference, not the inverse of `replace_color_masked` (#26051).
    let lightness = tl - fl;
    // Saturation inverts the shift relative to the lightened sample, as `replace_color_masked`
    // applies lightness to the channels first: raising divides by 1 - s, lowering multiplies by
    // 1 + s. A gray stays gray.
    let (_, fs, _) = rgb_to_hsl(from.map(|v| lighten(v, lightness.clamp(-1.0, 1.0))));
    let saturation = if fs <= 0.0 {
        0.0
    } else if ts > fs {
        1.0 - fs / ts
    } else {
        ts / fs - 1.0
    };
    (hue.clamp(-180.0, 180.0), saturation.clamp(-1.0, 1.0) * 100.0, lightness.clamp(-1.0, 1.0) * 100.0)
}

/// Replace Color's hue, saturation and lightness shift, applied to each pixel as far as `mask`
/// (`0..=1`, one per pixel: the colour match, localized or not) covers it.
pub fn replace_color_masked(px: &mut [[f32; 4]], mask: &[f32], hue: f32, saturation: f32, lightness: f32) {
    for (q, &k) in px.iter_mut().zip(mask) {
        if k <= 0.0 {
            continue;
        }
        let c = [q[0], q[1], q[2]];
        // The result is clamped to 0..1 below, so the transform gets a colour in 0..1: HSL
        // saturation of a pixel outside it can be infinite (divisor 0), which Saturation -100
        // turns into NaN.
        let o = hue_saturation(c.map(|v| v.clamp(0.0, 1.0)), hue, saturation / 100.0, lightness / 100.0, false);
        for i in 0..3 {
            q[i] = (c[i] + (o[i] - c[i]) * k).clamp(0.0, 1.0);
        }
    }
}

/// Mean and standard deviation of the opaque pixels in Lab (`[L, a, b]` each) and in the log
/// cone-opponent space Neutralize and [`match_color_to_source`] work in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LabStats {
    pub mean: [f32; 3],
    pub std: [f32; 3],
    /// Mean of the same pixels in the log cone-opponent space
    /// ([`to_opponent`]), `[l, α, β]`.
    pub opponent_mean: [f32; 3],
    /// Standard deviation in that space.
    pub opponent_std: [f32; 3],
}

/// Hunt-Pointer-Estevez cone responses from XYZ divided by its white point, so a gray has three
/// equal responses, and the inverse.
const XYZ_TO_CONE: [[f32; 3]; 3] = [[0.389_71, 0.688_98, -0.078_68], [-0.229_81, 1.183_40, 0.046_41], [0.0, 0.0, 1.0]];
const CONE_TO_XYZ: [[f32; 3]; 3] = [[1.910_196_8, -1.112_123_9, 0.201_908], [0.370_950_1, 0.629_054_3, -0.000_008_1], [0.0, 0.0, 1.0]];

/// Added to a cone response before its logarithm, so black has one. Fitted to the reference
/// application's results (#25762, #25763), not derived: it sets how dark black comes out when a source is
/// matched, and every measured value is within one 8-bit level from 1.0e-5 to 1.3e-5.
const CONE_FLOOR: f32 = 1.1e-5;

/// An encoded sRGB colour as the logarithms of its cone responses, turned to one achromatic and two
/// opponent axes (yellow-blue, red-green), as in Reinhard and others' "Color Transfer between
/// Images" (2001): `[l, α, β]`. A gray has no `α` and no `β`, and a shift of those two multiplies
/// the cone responses, so it keeps black black.
fn to_opponent(rgb: [f32; 3]) -> [f32; 3] {
    let xyz = mat3_mul(&SRGB_TO_XYZ_D50, rgb.map(srgb_to_linear));
    let cone = mat3_mul(&XYZ_TO_CONE, [xyz[0] / D50[0], xyz[1] / D50[1], xyz[2] / D50[2]]);
    let [l, m, s] = cone.map(|v| (v.max(0.0) + CONE_FLOOR).ln());
    [(l + m + s) / 3f32.sqrt(), (l + m - 2.0 * s) / 6f32.sqrt(), (l - m) / 2f32.sqrt()]
}

/// The inverse of [`to_opponent`]. A colour outside the gamut is cut off at the white point in XYZ
/// (D50) and then at the sRGB range, as the reference's results show on saturated colours:
/// Neutralize turns (0,255,255) into (11,253,255), not (0,253,255).
fn from_opponent([l, a, b]: [f32; 3]) -> [f32; 3] {
    // Past any colour; keeps the exponentials finite.
    const MAX_LOG: f32 = 16.0;
    let (l, a, b) = (l / 3f32.sqrt(), a / 6f32.sqrt(), b / 2f32.sqrt());
    let cone = [l + a + b, l + a - b, l - 2.0 * a].map(|v| v.min(MAX_LOG).exp() - CONE_FLOOR);
    let xyz = mat3_mul(&CONE_TO_XYZ, cone);
    let xyz = std::array::from_fn(|i| (xyz[i] * D50[i]).clamp(0.0, D50[i]));
    mat3_mul(&XYZ_D50_TO_SRGB, xyz).map(|v| linear_to_srgb(v.clamp(0.0, 1.0)))
}

/// A mean and a deviation, as one stored set of six values holds them.
type StatisticsSet = ([f32; 3], [f32; 3]);

impl LabStats {
    /// The Lab mean then deviation as a statistics file stores them: six big-endian `f32`.
    fn to_bytes(self) -> [u8; 24] {
        Self::set_to_bytes(self.mean, self.std)
    }

    /// The cone-opponent mean then deviation, stored in the same way in the block after the thumbnail.
    fn opponent_to_bytes(self) -> [u8; 24] {
        Self::set_to_bytes(self.opponent_mean, self.opponent_std)
    }

    fn set_to_bytes(mean: [f32; 3], std: [f32; 3]) -> [u8; 24] {
        let mut out = [0u8; 24];
        for (slot, value) in out.as_chunks_mut::<4>().0.iter_mut().zip(mean.into_iter().chain(std)) {
            *slot = value.to_be_bytes();
        }
        out
    }

    /// Reads [`Self::set_to_bytes`]. `Ok(None)` is the all-NaN block of a set that was not measured; values that are
    /// not finite, or a negative deviation, are an error.
    fn set_from_bytes(bytes: &[u8]) -> Result<Option<StatisticsSet>, LabStatsFileError> {
        if bytes.len() != 24 {
            return Err(LabStatsFileError::Truncated);
        }
        let mut v = [0.0f32; 6];
        for (value, chunk) in v.iter_mut().zip(bytes.as_chunks::<4>().0) {
            *value = f32::from_be_bytes(*chunk);
        }
        if v.iter().all(|x| x.is_nan()) {
            return Ok(None);
        }
        if v.iter().any(|x| !x.is_finite()) || v[3..].iter().any(|x| *x < 0.0) {
            return Err(LabStatsFileError::BadStatistics);
        }
        Ok(Some(([v[0], v[1], v[2]], [v[3], v[4], v[5]])))
    }

    /// Reads [`Self::to_bytes`]; the cone-opponent statistics are zero until the file's extra block gives them.
    fn from_bytes(bytes: &[u8]) -> Result<Option<Self>, LabStatsFileError> {
        Ok(Self::set_from_bytes(bytes)?.map(|(mean, std)| LabStats { mean, std, opponent_mean: [0.0; 3], opponent_std: [0.0; 3] }))
    }
}

/// Why bytes are not an image statistics file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabStatsFileError {
    /// The file does not start with the statistics header.
    NotStatistics,
    /// The file ends before its statistics or its thumbnail do.
    Truncated,
    /// A statistic is not a finite number, or a deviation is negative.
    BadStatistics,
    /// The thumbnail block is missing or its length does not fit the file.
    BadThumbnail,
    /// What follows the thumbnail is not a whole cone-opponent block that agrees with the statistics before it.
    BadExtraBlock,
}

impl std::fmt::Display for LabStatsFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotStatistics => "not an image statistics file",
            Self::Truncated => "the statistics file is cut short",
            Self::BadStatistics => "the statistics file holds values that are not statistics",
            Self::BadThumbnail => "the statistics file's thumbnail block is damaged",
            Self::BadExtraBlock => "the statistics file's block after the thumbnail is damaged",
        })
    }
}

impl std::error::Error for LabStatsFileError {}

/// Match Color's image statistics file (`.sta`): the statistics of the whole source layer and of the source
/// selection, so a look can be matched again after the source document is closed.
///
/// Layout: the six header bytes [`Self::HEADER`], 48 bytes of statistics (two sets of six big-endian `f32`:
/// whole layer, then selection; each the Lab mean then the Lab deviation), the tag `TIFF`, a big-endian `u32`
/// length and that many bytes of thumbnail (a TIFF image, kept as given). A source without a selection stores
/// NaN for the second set.
///
/// After the thumbnail this application adds an extra block, so that a match from the file equals a match from the
/// live source: the tag `COPP`, one flags byte ([`Self::EIGHT_BIT`], [`Self::EIGHT_BIT_RGB`]) and the cone-opponent
/// statistics of the two sets in the same form as the Lab ones (53 bytes). A file without the block still reads, as
/// a source that matches with the Lab transfer.
#[derive(Clone, Debug, PartialEq)]
pub struct LabStatsFile {
    /// Statistics of the whole source layer.
    pub whole: LabStats,
    /// Statistics inside the source's selection; `None` when it had none.
    pub selection: Option<LabStats>,
    /// The thumbnail block's bytes.
    pub thumbnail: Vec<u8>,
    /// The source document has 8 bits per channel: a match may use the measured transfer from a picked source.
    /// `false` for a file without the extra block.
    pub eight_bit: bool,
    /// The source document is 8-bit RGB, the only format the measured Color Intensity and Neutralize paths apply to.
    /// `false` for a file without the extra block.
    pub eight_bit_rgb: bool,
}

impl LabStatsFile {
    /// The bytes every statistics file starts with.
    pub const HEADER: [u8; 6] = [0, 1, 0, 2, 0, 3];
    const THUMBNAIL_TAG: &[u8; 4] = b"TIFF";
    const OPPONENT_TAG: &[u8; 4] = b"COPP";
    /// The flags byte's bit for a source of 8 bits per channel.
    const EIGHT_BIT: u8 = 1;
    /// The flags byte's bit for an 8-bit RGB source.
    const EIGHT_BIT_RGB: u8 = 2;

    /// The statistics a match uses: the selection's when asked for and stored, else the whole layer's, as a live
    /// source without a selection answers.
    pub fn stats(&self, use_selection: bool) -> LabStats {
        self.selection.filter(|_| use_selection).unwrap_or(self.whole)
    }

    /// The file's bytes, with the extra block. `None` when the thumbnail is too long for the block's 32-bit length.
    pub fn to_bytes(&self) -> Option<Vec<u8>> {
        let length = u32::try_from(self.thumbnail.len()).ok()?;
        let unmeasured = [f32::NAN.to_be_bytes(); 6].concat();
        let mut out = Vec::with_capacity(115 + self.thumbnail.len());
        out.extend_from_slice(&Self::HEADER);
        out.extend_from_slice(&self.whole.to_bytes());
        out.extend_from_slice(&self.selection.map_or(unmeasured.clone(), |set| set.to_bytes().to_vec()));
        out.extend_from_slice(Self::THUMBNAIL_TAG);
        out.extend_from_slice(&length.to_be_bytes());
        out.extend_from_slice(&self.thumbnail);
        out.extend_from_slice(Self::OPPONENT_TAG);
        out.push(if self.eight_bit { Self::EIGHT_BIT } else { 0 } | if self.eight_bit_rgb { Self::EIGHT_BIT_RGB } else { 0 });
        out.extend_from_slice(&self.whole.opponent_to_bytes());
        out.extend_from_slice(&self.selection.map_or(unmeasured, |set| set.opponent_to_bytes().to_vec()));
        Some(out)
    }

    /// Reads [`Self::to_bytes`], or the same file without its extra block; anything else is an error.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, LabStatsFileError> {
        let rest = bytes.strip_prefix(&Self::HEADER).ok_or(LabStatsFileError::NotStatistics)?;
        let (whole, rest) = rest.split_at_checked(24).ok_or(LabStatsFileError::Truncated)?;
        let (selection, rest) = rest.split_at_checked(24).ok_or(LabStatsFileError::Truncated)?;
        let mut whole = LabStats::from_bytes(whole)?.ok_or(LabStatsFileError::BadStatistics)?;
        let mut selection = LabStats::from_bytes(selection)?;
        let rest = rest.strip_prefix(Self::THUMBNAIL_TAG).ok_or(LabStatsFileError::BadThumbnail)?;
        let (length, rest) = rest.split_at_checked(4).ok_or(LabStatsFileError::BadThumbnail)?;
        let length = length.iter().fold(0usize, |n, byte| (n << 8) | usize::from(*byte));
        let (thumbnail, extra) = rest.split_at_checked(length).ok_or(LabStatsFileError::BadThumbnail)?;
        let (mut eight_bit, mut eight_bit_rgb) = (false, false);
        if !extra.is_empty() {
            let damaged = LabStatsFileError::BadExtraBlock;
            let extra = extra.strip_prefix(Self::OPPONENT_TAG).ok_or(damaged)?;
            let (&flags, extra) = extra.split_first().ok_or(damaged)?;
            let (whole_set, selection_set) = extra.split_at_checked(24).ok_or(damaged)?;
            if flags & !(Self::EIGHT_BIT | Self::EIGHT_BIT_RGB) != 0 || (flags & Self::EIGHT_BIT_RGB != 0 && flags & Self::EIGHT_BIT == 0) {
                return Err(damaged);
            }
            eight_bit = flags & Self::EIGHT_BIT != 0;
            eight_bit_rgb = flags & Self::EIGHT_BIT_RGB != 0;
            let (mean, std) = LabStats::set_from_bytes(whole_set)?.ok_or(damaged)?;
            (whole.opponent_mean, whole.opponent_std) = (mean, std);
            // A set is stored in both spaces or in neither.
            match (selection.as_mut(), LabStats::set_from_bytes(selection_set)?) {
                (Some(set), Some((mean, std))) => (set.opponent_mean, set.opponent_std) = (mean, std),
                (None, None) => {}
                _ => return Err(damaged),
            }
        }
        Ok(LabStatsFile { whole, selection, thumbnail: thumbnail.to_vec(), eight_bit, eight_bit_rgb })
    }
}

/// Statistics for Match Color (pixels weighted by alpha × optional mask).
pub fn lab_stats(px: &[[f32; 4]], mask: Option<&[f32]>) -> Option<LabStats> {
    // Lab in 0..3, the log cone-opponent space in 3..6.
    let mut sum = [0.0f64; 6];
    let mut sq = [0.0f64; 6];
    let mut reference = None;
    let mut wsum = 0.0f64;
    for (i, q) in px.iter().enumerate() {
        let w = f64::from(q[3] * mask.map_or(1.0, |m| m.get(i).copied().unwrap_or(0.0)));
        if w <= 0.0 {
            continue;
        }
        let lab = srgb_to_lab([q[0], q[1], q[2]]);
        let opponent = to_opponent([q[0], q[1], q[2]]);
        let values: [f64; 6] = std::array::from_fn(|k| f64::from(if k < 3 { lab[k] } else { opponent[k - 3] }));
        let reference = *reference.get_or_insert(values);
        for k in 0..6 {
            let delta = values[k] - reference[k];
            sum[k] += w * delta;
            sq[k] += w * delta * delta;
        }
        wsum += w;
    }
    if wsum <= 0.0 {
        return None;
    }
    let reference = reference?;
    let mean = |k: usize| (reference[k] + sum[k] / wsum) as f32;
    let std = |k: usize| ((sq[k] / wsum - (sum[k] / wsum).powi(2)).max(0.0).sqrt()) as f32;
    Some(LabStats {
        mean: std::array::from_fn(mean),
        std: std::array::from_fn(std),
        opponent_mean: std::array::from_fn(|k| mean(k + 3)),
        opponent_std: std::array::from_fn(|k| std(k + 3)),
    })
}

/// Image › Adjustments › Match Color options (Photoshop ranges).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatchColor {
    /// 1..=200 (100 = matched luminance).
    pub luminance: f32,
    /// Color intensity 1..=200 (100 = matched chroma). Below 100 colours move toward a common
    /// tint (the layer's average with no source, the source's mean a*/b* with one), not to
    /// gray; above 100 they spread further.
    pub intensity: f32,
    /// 0..=100: blend back toward the original.
    pub fade: f32,
    /// Remove the colour cast. In an 8-bit RGB document at Luminance 100, Color Intensity 100 and
    /// Fade 0 (any Fade with no source) the mean colour of the result goes toward gray, less so the
    /// lighter a pixel is, and white keeps its colour; otherwise the Lab a* and b* means are set to 0
    /// ([`match_color`]).
    pub neutralize: bool,
    /// The pixels, and those of a picked source, come from 8-bit RGB documents, the only format the
    /// measured paths of Neutralize and of Luminance alone apply to. Not an option of the dialog: the
    /// caller sets it from the documents.
    #[serde(default)]
    pub eight_bit_rgb: bool,
}

impl MatchColor {
    /// Do these options have the measured transfer from a picked source, [`match_color_to_source`] (#25763)?
    pub fn source_transfer_measured(&self) -> bool {
        self.intensity == 100.0 && !self.neutralize
    }
}

impl Default for MatchColor {
    fn default() -> Self {
        MatchColor { luminance: 100.0, intensity: 100.0, fade: 0.0, neutralize: false, eight_bit_rgb: false }
    }
}

/// The least cone response Color Intensity takes the logarithm of, so black has one (#25759). Its
/// results were fitted apart from Neutralize's, which adds [`CONE_FLOOR`] instead.
const INTENSITY_CONE_FLOOR: f32 = 1.0e-6;

/// Natural logarithms of the cone responses of an encoded sRGB colour.
fn log_cone(c: [f32; 3]) -> [f32; 3] {
    let xyz = mat3_mul(&SRGB_TO_XYZ_D50, c.map(srgb_to_linear));
    mat3_mul(&XYZ_TO_CONE, std::array::from_fn(|k| xyz[k] / D50[k])).map(|v| v.max(INTENSITY_CONE_FLOOR).ln())
}

/// The colour contrast Color Intensity leaves, given the contrast at Intensity 100 (1 with no
/// source, source spread / target spread with one). Measured on the reference application
/// (#25759): the logarithm of Intensity / 100 is added, and the result stops at 0, where every
/// colour sits at the common tint (the layer's average with no source, the source's mean with
/// one) rather than gray.
fn intensity_gain(at_100: f32, intensity: f32) -> f32 {
    (at_100 + (intensity / 100.0).max(f32::MIN_POSITIVE).ln()).max(0.0)
}

/// Color Intensity with no source (#25759): scale each pixel's colour around the layer's average
/// colour in logarithmic cone space, keeping the pixel's lightness there. Below 100 every pixel
/// moves toward the average tint, grays included; above 100 it moves away from it.
fn match_color_intensity(px: &mut [[f32; 4]], intensity: f32) {
    // A pixel's colour is its three log responses minus their average: zero for grays.
    let colour = |q: &[f32; 4]| {
        let log = log_cone([q[0], q[1], q[2]]);
        let light = (log[0] + log[1] + log[2]) / 3.0;
        (light, log.map(|v| v - light))
    };
    let mut sum = [0.0f64; 3];
    let mut wsum = 0.0f64;
    for q in px.iter().filter(|q| q[3] > 0.0) {
        let (_, c) = colour(q);
        for k in 0..3 {
            sum[k] += f64::from(q[3]) * f64::from(c[k]);
        }
        wsum += f64::from(q[3]);
    }
    if wsum <= 0.0 {
        return;
    }
    let centre = sum.map(|v| (v / wsum) as f32);
    let gain = intensity_gain(1.0, intensity);
    for q in px.iter_mut().filter(|q| q[3] > 0.0) {
        let (light, c) = colour(q);
        let cone: [f32; 3] = std::array::from_fn(|k| (light + centre[k] + (c[k] - centre[k]) * gain).exp());
        let xyz = mat3_mul(&CONE_TO_XYZ, cone);
        // Colours leave the gamut at a high Intensity: stop at the white point, then at sRGB.
        let rgb = mat3_mul(&XYZ_D50_TO_SRGB, std::array::from_fn(|k| (xyz[k] * D50[k]).clamp(0.0, D50[k])));
        for k in 0..3 {
            q[k] = linear_to_srgb(rgb[k].clamp(0.0, 1.0));
        }
    }
}

/// Reinhard-style colour transfer in Lab: shift and scale each channel of `px` (statistics
/// `target`) toward `source`'s statistics; with no source only Neutralize / intensity / luminance
/// act on the image's own statistics.
///
/// Neutralize in an 8-bit RGB document ([`MatchColor::eight_bit_rgb`]) at Luminance 100, Color
/// Intensity 100 and Fade 0 follows the reference application's results (#25762): the same transfer
/// in the log cone-opponent space ([`to_opponent`]), and from each pixel the mean colour cast of the
/// result is taken out, in full at black and not at all at white. Without a source Fade has no
/// effect, so that path runs at any Fade. Neutralize together with another Luminance or Color
/// Intensity, with a Fade above 0 when a source is given, or in another bit depth or colour mode is
/// not measured yet and still sets the Lab a* and b* means to 0.
///
/// Color Intensity follows the reference application's measured results (#25759); use
/// [`match_color_unmeasured`] for the cases those results do not cover.
///
/// Luminance alone in an 8-bit RGB document (no source, Color Intensity 100, Neutralize off) follows
/// the reference application's results (#25758): the colour times `(Luminance / 100)^(1/√3)` in
/// linear light, the gain [`match_color_to_source`] gives it, cut off at the white point like there.
/// This case reads no statistics, so a pixel's result does not depend on the other pixels. Luminance
/// together with another Color Intensity or Neutralize, in another bit depth or colour mode, or
/// with a source given to this function, still multiplies L*. That is much stronger, so the result
/// steps where one of those begins: between Color Intensity 100 and 101, for one.
pub fn match_color(px: &mut [[f32; 4]], target: &LabStats, source: Option<&LabStats>, o: &MatchColor) {
    match_color_with(px, target, source, o, true);
}

/// [`match_color`] with Color Intensity as a plain multiply of Lab a* and b*, for what the
/// reference application was not measured in (#25759): a selection in the target or the source,
/// and anything but the composite pixels of an 8-bit RGB document. Neutralize and Luminance alone go
/// by [`MatchColor::eight_bit_rgb`] in both.
pub fn match_color_unmeasured(px: &mut [[f32; 4]], target: &LabStats, source: Option<&LabStats>, o: &MatchColor) {
    match_color_with(px, target, source, o, false);
}

fn match_color_with(px: &mut [[f32; 4]], target: &LabStats, source: Option<&LabStats>, o: &MatchColor, measured: bool) {
    let src = source.copied().unwrap_or(*target);
    let lum = o.luminance / 100.0;
    let fade = if source.is_some() { (o.fade / 100.0).clamp(0.0, 1.0) } else { 0.0 };
    if fade == 1.0 {
        return;
    }
    // Luminance alone, as measured on the reference application (#25758): the lift the source
    // transfer adds to `l`, on the pixel's own colour.
    if o.eight_bit_rgb && source.is_none() && o.intensity == 100.0 && !o.neutralize && o.luminance != 100.0 {
        let lift = lum.max(0.01).ln();
        for q in px.iter_mut().filter(|q| q[3] > 0.0) {
            let mut v = to_opponent([q[0], q[1], q[2]]);
            v[0] += lift;
            q[..3].copy_from_slice(&from_opponent(v));
        }
        return;
    }
    // Color Intensity as measured on the reference application (#25759): Luminance 100, Fade 0,
    // Neutralize off. The cases it was not measured in keep the plain multiply.
    let measured = measured && o.luminance == 100.0 && fade == 0.0 && !o.neutralize;
    if measured && source.is_none() && o.intensity != 100.0 {
        match_color_intensity(px, o.intensity);
        return;
    }
    let measured_source = measured && source.is_some();
    let inten = if measured_source { 1.0 } else { o.intensity / 100.0 };
    // A nearly flat source cannot supply useful contrast. Shift that channel's mean but
    // retain the target's deviations, just as for a nearly flat target. The source's
    // contrast ratio is phased in only across the numerical low-spread guard. A real but
    // low-contrast source still supplies its measured ratio instead of being attenuated.
    const LOW_SPREAD: f32 = 1e-4;
    let spread_ratio = |target: f32, src: f32| {
        if target > LOW_SPREAD {
            let ratio = src / target;
            if src >= LOW_SPREAD {
                ratio
            } else {
                let weight = (src / LOW_SPREAD).clamp(0.0, 1.0);
                1.0 + weight * (ratio - 1.0)
            }
        } else {
            1.0
        }
    };
    if o.neutralize && o.eight_bit_rgb && o.luminance == 100.0 && o.intensity == 100.0 && fade == 0.0 {
        let scale: [f32; 3] = std::array::from_fn(|k| spread_ratio(target.opponent_std[k], src.opponent_std[k]));
        let white = to_opponent([1.0; 3])[0];
        for q in px.iter_mut().filter(|q| q[3] > 0.0) {
            let v = to_opponent([q[0], q[1], q[2]]);
            let mut out: [f32; 3] = std::array::from_fn(|k| (v[k] - target.opponent_mean[k]) * scale[k] + src.opponent_mean[k]);
            // How much of the cast a pixel keeps: none at black, all of it at white.
            let kept = (v[0] - white).exp().min(1.0);
            out[1] -= (1.0 - kept) * src.opponent_mean[1];
            out[2] -= (1.0 - kept) * src.opponent_mean[2];
            let rgb = from_opponent(out);
            q[..3].copy_from_slice(&rgb);
        }
        return;
    }
    let scale = |k: usize| spread_ratio(target.std[k], src.std[k]);
    // With a source, Color Intensity adds to the colour contrast taken from the source.
    let chroma = |k: usize| if measured_source { intensity_gain(scale(k), o.intensity) } else { scale(k) };
    let mut dst_mean = src.mean;
    if o.neutralize {
        dst_mean[1] = 0.0;
        dst_mean[2] = 0.0;
    }
    for q in px.iter_mut().filter(|q| q[3] > 0.0) {
        let c = [q[0], q[1], q[2]];
        let lab = srgb_to_lab(c);
        let l = ((lab[0] - target.mean[0]) * scale(0) + dst_mean[0]) * lum;
        let a = ((lab[1] - target.mean[1]) * chroma(1) + dst_mean[1]) * inten;
        let b = ((lab[2] - target.mean[2]) * chroma(2) + dst_mean[2]) * inten;
        let o = lab_to_srgb([l.clamp(0.0, 100.0), a, b]);
        for i in 0..3 {
            q[i] = (o[i] + (c[i] - o[i]) * fade).clamp(0.0, 1.0);
        }
    }
}

/// Match Color with a picked source, following the reference application's results (#25763):
/// each pixel's `[l, α, β]` ([`to_opponent`]) is moved from the target's mean to the source's and
/// scaled by `source deviation / target deviation`. Luminance multiplies the colour by
/// `(Luminance / 100)^(1/√3)` in linear light (it is added, as a logarithm, to `l`), and Fade blends
/// the result with the original in the same space, not in RGB.
///
/// Measured at Color Intensity 100 with Neutralize off, on 8-bit documents (the command keeps the
/// Lab transfer for other depths). Another Color Intensity or Neutralize with a source goes to
/// [`match_color`].
pub fn match_color_to_source(px: &mut [[f32; 4]], target: &LabStats, source: &LabStats, o: &MatchColor) {
    if !o.source_transfer_measured() {
        return match_color(px, target, Some(source), o);
    }
    let fade = (o.fade / 100.0).clamp(0.0, 1.0);
    let lift = (o.luminance / 100.0).max(0.01).ln();
    let same = target.opponent_mean == source.opponent_mean && target.opponent_std == source.opponent_std;
    if fade == 1.0 || (same && lift == 0.0) {
        return;
    }
    // A one-colour source has no ratio to give. The measured one (#25755, #25763) leaves the target
    // its own spread in `l` and `α` and gives its one value in `β`. Other single colours differ from
    // axis to axis without a pattern, so this one stands for all: the target keeps its detail.
    // A source flat only in `α` and `β` is a gray picture, and its ratio of 0 makes the result gray.
    // A target without spread keeps its own, as in `match_color`.
    const LOW_SPREAD: f32 = 1e-4;
    const ONE_COLOUR_SCALE: [f32; 3] = [1.0, 1.0, 0.0];
    let one_colour = source.opponent_std.iter().all(|&s| s < LOW_SPREAD);
    let scale: [f32; 3] = std::array::from_fn(|k| {
        let (t, s) = (target.opponent_std[k], source.opponent_std[k]);
        if t <= LOW_SPREAD {
            1.0
        } else if one_colour {
            ONE_COLOUR_SCALE[k]
        } else {
            s / t
        }
    });
    for q in px.iter_mut().filter(|q| q[3] > 0.0) {
        let from = to_opponent([q[0], q[1], q[2]]);
        let mut to: [f32; 3] = std::array::from_fn(|k| (from[k] - target.opponent_mean[k]) * scale[k] + source.opponent_mean[k]);
        to[0] += lift;
        let rgb = from_opponent(std::array::from_fn(|k| to[k] + (from[k] - to[k]) * fade));
        q[..3].copy_from_slice(&rgb);
    }
}

/// Image › Adjustments › HDR Toning ("Local Adaptation" method) parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HdrToning {
    /// Edge glow radius in px (1..=500).
    pub radius: f32,
    /// Edge glow strength 0.1..=4.
    pub strength: f32,
    /// 0.01..=9.99 (1 = neutral; lower = more contrast).
    pub gamma: f32,
    /// -5..=5 stops.
    pub exposure: f32,
    /// -100..=300 %.
    pub detail: f32,
    /// Accepted, and has no effect: the reference application's Shadow changed neither measured
    /// document, and what it does on high-dynamic-range data isn't measured yet (#14724).
    pub shadow: f32,
    pub highlight: f32,
    /// -100..=100.
    pub vibrance: f32,
    pub saturation: f32,
    /// Toning curve on luminance; empty = identity.
    pub curve: Vec<HdrCurvePoint>,
}

pub mod auto_levels;
pub mod checked_hdr;

impl Default for HdrToning {
    fn default() -> Self {
        HdrToning {
            // The reference application's factory defaults (#14720).
            radius: 7.68,
            strength: 0.5296,
            gamma: 1.0,
            exposure: 0.0,
            detail: 30.0,
            shadow: 0.0,
            highlight: 0.0,
            vibrance: 0.0,
            saturation: 20.0,
            curve: Vec::new(),
        }
    }
}

/// A luminance curve point with normalized input and output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "SerializedHdrCurvePoint", into = "SerializedHdrCurvePoint")]
pub struct HdrCurvePoint {
    pub input: f32,
    pub output: f32,
    /// Use the segment's own slope on each side of a corner.
    pub corner: bool,
}

/// Existing HDR Toning payloads store pairs and use linear segments. A third value preserves a smooth point.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum SerializedHdrCurvePoint {
    WithFlag(f32, f32, bool),
    Legacy(f32, f32),
}

impl From<SerializedHdrCurvePoint> for HdrCurvePoint {
    fn from(point: SerializedHdrCurvePoint) -> Self {
        match point {
            SerializedHdrCurvePoint::WithFlag(input, output, corner) => Self { input, output, corner },
            SerializedHdrCurvePoint::Legacy(input, output) => Self { input, output, corner: true },
        }
    }
}

impl From<HdrCurvePoint> for SerializedHdrCurvePoint {
    fn from(HdrCurvePoint { input, output, corner }: HdrCurvePoint) -> Self {
        if corner { Self::Legacy(input, output) } else { Self::WithFlag(input, output, corner) }
    }
}

fn curve_eval(pts: &[HdrCurvePoint], x: f32) -> f32 {
    let n = pts.len();
    if n < 2 {
        return x;
    }
    if x <= pts[0].input {
        return pts[0].output;
    }
    let index = pts[1..].partition_point(|point| point.input < x);
    if index == n - 1 {
        return pts[index].output;
    }

    let (a, b) = (pts[index], pts[index + 1]);
    let span = b.input - a.input;
    let rise = b.output - a.output;
    let smooth_left = index > 0 && !a.corner;
    let smooth_right = index + 2 < n && !b.corner;
    if !smooth_left && !smooth_right {
        // Keep the former piecewise-linear arithmetic for corner segments.
        return a.output + rise * (x - a.input) / span.max(1e-6);
    }

    // Cubic Hermite through a and b. Smooth knots share their centered slope
    // across both segments; corners and endpoints use the local secant.
    let scaled_slope = |lo: HdrCurvePoint, hi: HdrCurvePoint| (hi.output - lo.output) * span / (hi.input - lo.input).max(1e-6);
    let m0 = if smooth_left { scaled_slope(pts[index - 1], b) } else { rise };
    let m1 = if smooth_right { scaled_slope(a, pts[index + 2]) } else { rise };
    let t = (x - a.input) / span;
    let s = 1.0 - t;
    let linear = a.output * s + b.output * t;
    (linear + t * s * (s * (m0 - rise) - t * (m1 - rise))).clamp(0.0, 1.0)
}

/// HDR Toning's Highlight on the tone-mapped luminance (#14724): `l + c·l³`, so -100 compresses
/// the highlights and +100 lifts them (main had the sign the other way round). +100 is c = 0.5.
/// -100 is c = -1/3, the strongest darkening whose slope stays at or above 0 up to white, so a
/// brighter input never comes out darker: the bare cubic at c = -0.5 turned back down past 0.82
/// and went black past 1.41. White comes out at 2/3, near the reference's 253 → 156. A darkening
/// holds its peak past the turning point 1/√(-3c), which is 1.0 at -100 and further out for milder
/// settings, so a high-dynamic-range value above 1.0 still maps below white while it can.
#[derive(Clone, Copy)]
pub(crate) struct HdrHighlight {
    c: f64,
    knee: f64,
}

impl HdrHighlight {
    pub(crate) fn new(highlight: f32) -> Self {
        let h = f64::from(highlight);
        let c = if h < 0.0 { h / 300.0 } else { h / 200.0 };
        Self { c, knee: if c < 0.0 { (-1.0 / (3.0 * c)).sqrt() } else { f64::INFINITY } }
    }

    pub(crate) fn apply(self, l: f64) -> f64 {
        // A NaN stays NaN for the checked path to refuse: `min` would turn it into the knee.
        if self.c == 0.0 || l.is_nan() {
            return l;
        }
        let l = l.min(self.knee);
        l + self.c * l.powi(3)
    }
}

/// Local adaptation tone mapping (Durand–Dorsey style base/detail split in log luminance): the
/// blurred log luminance (radius) is the base layer, compressed by `strength` toward its brightest
/// value, which becomes white, so an ordinary image is stretched to the full range and its dark
/// tones are lifted (#14723); the detail (log luminance less the base, boosted by `detail`) is
/// compressed with it, so a darker tone never comes out brighter on a smooth gradient; then
/// exposure, gamma, the highlight curve, the toning curve, and vibrance/saturation. Like
/// Photoshop the result is a flattened, low-dynamic-range image.
pub fn hdr_toning(px: &mut [[f32; 4]], w: usize, h: usize, p: &HdrToning) {
    local_adaptation(px, w, h, p, Anchor::White);
}

/// Merge to HDR Pro's Local Adaptation until the merge moves to the reference's radiance and
/// [`hdr_toning`] (#14023, #14021): the base is compressed toward its mean, which stays put, and
/// the detail is not compressed. On today's merge radiance this is closer to the reference than
/// the white-anchored map (#14723).
pub(crate) fn hdr_toning_mean_anchored(px: &mut [[f32; 4]], w: usize, h: usize, p: &HdrToning) {
    local_adaptation(px, w, h, p, Anchor::Mean);
}

/// The log luminance a Local Adaptation base is compressed toward.
#[derive(Clone, Copy)]
enum Anchor {
    /// The brightest visible base, which becomes white.
    White,
    /// The mean visible base, which stays put.
    Mean,
}

fn local_adaptation(px: &mut [[f32; 4]], w: usize, h: usize, p: &HdrToning, anchor: Anchor) {
    if px.is_empty() {
        return;
    }
    const EPS: f32 = 1e-4;
    let logl: Vec<f32> = par_map(px.len(), |i| {
        let q = px[i];
        (luma([q[0], q[1], q[2]]).max(0.0) + EPS).ln()
    });
    let mut base = logl.clone();
    gauss_blur_n(&mut base, w, h, 1, p.radius.max(1.0) / 2.0);
    // Only visible pixels are toned, so only they set the anchor.
    let visible = || base.iter().zip(px.iter()).filter(|(_, q)| q[3] > 0.0).map(|(b, _)| *b);
    let (anchor_log, compress) = match anchor {
        // Fitted to the reference application's samples (#14723): Strength 0.5296 compresses the
        // base's log range to about 0.39 of its span.
        Anchor::White => (visible().fold(f32::NEG_INFINITY, f32::max), 1.0 / (1.0 + 3.0 * p.strength.max(0.0))),
        Anchor::Mean => {
            let n = visible().count().max(1) as f64;
            // Match the checked path: narrow sums lose log-luminance samples on large scenes.
            ((visible().map(f64::from).sum::<f64>() / n) as f32, 1.0 / (1.0 + p.strength.max(0.0)))
        }
    };
    let detail = 1.0 + p.detail / 100.0;
    let exposure = 2f32.powf(p.exposure);
    let gamma = p.gamma.clamp(0.01, 9.99);
    let mut sorted = p.curve.clone();
    sorted.sort_by(|a, b| a.input.total_cmp(&b.input));
    let highlight = HdrHighlight::new(p.highlight);
    // Per-pixel tone map: embarrassingly parallel (base/logl read by index).
    par_rows(px, w, 1, |y, row| {
        for (x, q) in row.iter_mut().enumerate() {
            let i = y * w + x;
            if q[3] <= 0.0 {
                continue;
            }
            let c = [q[0], q[1], q[2]];
            let l0 = luma(c).max(0.0) + EPS;
            let new_log = match anchor {
                Anchor::White => ((base[i] - anchor_log) + (logl[i] - base[i]) * detail) * compress,
                Anchor::Mean => anchor_log + (base[i] - anchor_log) * compress + (logl[i] - base[i]) * detail,
            };
            // The contract is "lower = more contrast", i.e. gamma is the divisor of
            // the exponent, matching the crate's other gamma controls (hdr.rs, proof_sim.rs).
            let mut l1 = (new_log.exp() * exposure).max(0.0).powf(1.0 / gamma);
            l1 = highlight.apply(f64::from(l1)) as f32;
            l1 = curve_eval(&sorted, l1.clamp(0.0, 1.0));
            let ratio = l1 / l0;
            let mut out = c.map(|v| v * ratio);
            // Saturation then vibrance (less saturated colours move more), around the new luminance.
            let ll = luma(out);
            let sat_now = {
                let (mx, mn) = (out[0].max(out[1]).max(out[2]), out[0].min(out[1]).min(out[2]));
                if mx > 0.0 { (mx - mn) / mx } else { 0.0 }
            };
            let s = 1.0 + p.saturation / 100.0 + p.vibrance / 100.0 * (1.0 - sat_now);
            out = out.map(|v| ll + (v - ll) * s.max(0.0));
            q[0] = out[0].clamp(0.0, 1.0);
            q[1] = out[1].clamp(0.0, 1.0);
            q[2] = out[2].clamp(0.0, 1.0);
        }
    });
}

#[cfg(test)]
mod hdr_toning_highlight_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_color_preserves_neutrals_and_blends_the_adjusted_pixel_by_coverage() {
        let gray = [0.5; 3];
        assert_eq!(replace_color_result(gray, 0.0, 50.0, 0.0), gray);
        let pink = [1.0, 0.8, 0.8];
        let darkened = replace_color_result(pink, 0.0, 0.0, -50.0);
        for (out, input) in darkened.into_iter().zip(pink) {
            assert!((out - input * 0.5).abs() < 1e-6);
        }

        let input = [60.0, 20.0, 20.0].map(|v| v / 255.0);
        let result = replace_color_result(input, 90.0, 50.0, 30.0);
        let mut pixels = [[input[0], input[1], input[2], 0.6]];
        replace_color_masked(&mut pixels, &[0.25], 90.0, 50.0, 30.0);
        for (i, expected) in [104.0, 132.0, 76.0].into_iter().enumerate() {
            assert!((result[i] * 255.0 - expected).abs() <= 1.0);
            assert!((pixels[0][i] - (input[i] * 0.75 + result[i] * 0.25)).abs() < 1e-6);
        }
        assert_eq!(pixels[0][3], 0.6);
    }

    #[test]
    fn replace_color_never_writes_non_finite_pixels_for_out_of_range_input() {
        for c in [[1.5, 0.5, 0.5], [2.0, 0.0, 0.0], [0.5, 0.0, -0.5], [-0.5, 0.0, 0.5]] {
            for k in [0.5, 1.0] {
                let mut px = [[c[0], c[1], c[2], 1.0]];
                replace_color_masked(&mut px, &[k], 0.0, -100.0, 0.0);
                for v in &px[0][..3] {
                    assert!(v.is_finite() && (0.0..=1.0).contains(v), "{c:?} gave {:?}", px[0]);
                }
            }
        }
    }

    /// #6278, #26051: the Result swatch is the sampled colour after the shift; a picked Result
    /// round-trips hue and saturation and sets lightness to the plain HSL lightness difference.
    #[test]
    fn replace_color_result_and_shift_round_trip() {
        let from = [0.8, 0.2, 0.2];
        let (_, _, fl) = rgb_to_hsl(from);
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 2e-3);
        assert!(near(replace_color_result(from, 0.0, 0.0, 0.0), from), "no shift, no change");
        for to in [[0.2, 0.3, 0.9], [0.9, 0.85, 0.1], [0.4, 0.1, 0.1], [0.95, 0.6, 0.6], [0.1, 0.6, 0.3]] {
            let (h, s, l) = replace_color_shift(from, to);
            assert!((-180.0..=180.0).contains(&h) && (-100.0..=100.0).contains(&s) && (-100.0..=100.0).contains(&l));
            let (th, ts, tl) = rgb_to_hsl(to);
            let (rh, rs, _) = rgb_to_hsl(replace_color_result(from, h, s, l));
            assert!(((rh - th + 0.5).rem_euclid(1.0) - 0.5).abs() < 2e-3 && (rs - ts).abs() < 2e-3, "{to:?}: ({h}, {s}, {l}) gives H={rh}, S={rs}");
            assert!((l - (tl - fl) * 100.0).abs() < 1e-3, "{to:?}: lightness {l} != {}", (tl - fl) * 100.0);
        }
        // Red to blue turns the short way (−120°, not +240°).
        assert!((replace_color_shift([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]).0 + 120.0).abs() < 0.5);
        // A grey target: saturation all the way down, the hue left alone.
        let (h, s, _) = replace_color_shift(from, [0.5, 0.5, 0.5]);
        assert_eq!((h, s), (0.0, -100.0));
        // Black has no saturation to raise: the slider stays put rather than dividing by zero.
        let (h, s, l) = replace_color_shift([0.0, 0.0, 0.0], [0.2, 0.6, 0.3]);
        assert!(h.is_finite() && s.is_finite() && l > 0.0);
    }

    fn ramp(w: usize, h: usize) -> Vec<[f32; 4]> {
        (0..w * h)
            .map(|i| {
                let x = (i % w) as f32 / (w - 1) as f32;
                [x, x * 0.8, x * 0.6 + 0.1, 1.0]
            })
            .collect()
    }

    #[test]
    fn replace_color_only_touches_matching_pixels() {
        let mut px = vec![[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]];
        let m = replace_color(&mut px, [1.0, 0.0, 0.0], 40.0, 120.0, 0.0, 0.0);
        assert_eq!(m[1], 0.0);
        assert!(px[0][1] > 0.9 && px[0][0] < 0.1, "{:?}", px[0]);
        assert_eq!(px[1], [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn match_color_moves_statistics_toward_source() {
        let src: Vec<[f32; 4]> = (0..64).map(|i| [0.8, 0.4 + (i % 8) as f32 * 0.02, 0.2, 1.0]).collect();
        let mut tgt: Vec<[f32; 4]> = (0..64).map(|i| [0.2, 0.3, 0.6 + (i % 8) as f32 * 0.03, 1.0]).collect();
        let s = lab_stats(&src, None).unwrap();
        let t = lab_stats(&tgt, None).unwrap();
        match_color(&mut tgt, &t, Some(&s), &MatchColor::default());
        let after = lab_stats(&tgt, None).unwrap();
        for k in 0..3 {
            assert!((after.mean[k] - s.mean[k]).abs() < (t.mean[k] - s.mean[k]).abs() * 0.2 + 1.0, "{k}: {after:?} vs {s:?}");
        }
        // Neutralize with no source: the mean colour goes gray.
        let mut tint: Vec<[f32; 4]> = (0..16).map(|i| [0.7, 0.5, 0.3 + i as f32 * 0.01, 1.0]).collect();
        let t = lab_stats(&tint, None).unwrap();
        match_color(&mut tint, &t, None, &MatchColor { neutralize: true, ..Default::default() });
        let n = lab_stats(&tint, None).unwrap();
        assert!(n.mean[1].abs() < 2.0 && n.mean[2].abs() < 2.0, "{n:?}");
    }

    #[test]
    fn hdr_toning_keeps_legacy_serialized_pairs_linear() -> serde_json::Result<()> {
        let mut payload = serde_json::to_value(HdrToning::default())?;
        payload["curve"] = serde_json::json!([[0.0, 0.0], [0.25, 0.5], [1.0, 1.0]]);
        let legacy: HdrToning = serde_json::from_value(payload.clone())?;
        assert!(legacy.curve.iter().all(|point| point.corner));
        assert_eq!(serde_json::to_value(&legacy)?, payload);

        payload["curve"][1] = serde_json::json!([0.25, 0.5, false]);
        let mixed: HdrToning = serde_json::from_value(payload.clone())?;
        assert!(!mixed.curve[1].corner);
        assert_ne!(curve_eval(&legacy.curve, 0.5), curve_eval(&mixed.curve, 0.5));
        assert_eq!(serde_json::to_value(&mixed)?, payload);

        payload["curve"][1] = serde_json::json!([0.25, 0.5, "false"]);
        assert!(serde_json::from_value::<HdrToning>(payload).is_err());
        Ok(())
    }

    #[test]
    fn hdr_curve_corner_segments_keep_the_previous_linear_result() {
        let positions: [(f32, f32); 5] = [(0.0, 0.0), (0.25, 0.25), (0.5, 0.78), (0.500_000_2, 0.8), (1.0, 1.0)];
        let corners = positions.map(|(input, output)| HdrCurvePoint { input, output, corner: true });
        for x in (0..=512).map(|i| i as f32 / 512.0).chain([0.500_000_1, 0.500_000_2]) {
            let end = positions.windows(2).find(|w| x <= w[1].0);
            let expected = end.map_or(1.0, |w| w[0].1 + (w[1].1 - w[0].1) * (x - w[0].0) / (w[1].0 - w[0].0).max(1e-6));
            assert_eq!(curve_eval(&corners, x), expected, "x = {x}");
        }
    }

    #[test]
    fn hdr_curve_corner_breaks_the_slope_only_at_the_marked_point() {
        let smooth = [(0.0, 0.0), (0.25, 0.25), (0.5, 0.78), (1.0, 1.0)].map(|(input, output)| HdrCurvePoint { input, output, corner: false });
        let mut mixed = smooth;
        mixed[1].corner = true;
        for pt in smooth {
            assert_eq!(curve_eval(&smooth, pt.input), pt.output);
            assert_eq!(curve_eval(&mixed, pt.input), pt.output);
        }
        let slopes = |curve: &[HdrCurvePoint], x| {
            let y = curve_eval(curve, x);
            ((y - curve_eval(curve, x - 0.0001)) / 0.0001, (curve_eval(curve, x + 0.0001) - y) / 0.0001)
        };
        let (a, b) = slopes(&smooth, 0.25);
        assert!((a - b).abs() < 0.01, "smooth slopes: {a} {b}");
        let (a, b) = slopes(&mixed, 0.25);
        assert!((a - b).abs() > 0.5, "corner slopes: {a} {b}");
        let (a, b) = slopes(&mixed, 0.5);
        assert!((a - b).abs() < 0.01, "remaining smooth slopes: {a} {b}");
    }

    #[test]
    fn hdr_toning_compresses_range_and_keeps_bounds() {
        let mut px = ramp(40, 10);
        hdr_toning(&mut px, 40, 10, &HdrToning { strength: 2.0, detail: 0.0, saturation: 0.0, ..Default::default() });
        let l0 = luma([px[2][0], px[2][1], px[2][2]]);
        let l1 = luma([px[38][0], px[38][1], px[38][2]]);
        assert!(l1 > l0);
        assert!(px.iter().all(|q| q[..3].iter().all(|v| (0.0..=1.0).contains(v))));
        // A toning curve that inverts luminance flips the order.
        let mut px = ramp(40, 10);
        hdr_toning(
            &mut px,
            40,
            10,
            &HdrToning {
                strength: 0.0,
                detail: 0.0,
                saturation: 0.0,
                curve: vec![HdrCurvePoint { input: 0.0, output: 1.0, corner: false }, HdrCurvePoint { input: 1.0, output: 0.0, corner: false }],
                ..Default::default()
            },
        );
        assert!(luma([px[2][0], px[2][1], px[2][2]]) > luma([px[38][0], px[38][1], px[38][2]]));
    }
}

#[cfg(test)]
mod hdr_toning_range_tests;

#[cfg(test)]
mod replace_color_result_picker_tests;

#[cfg(test)]
#[path = "tone_match_color_flat_source_tests.rs"]
mod match_color_flat_source_tests;

#[cfg(test)]
#[path = "tone_match_color_fade_none_tests.rs"]
mod match_color_fade_none_tests;

#[cfg(test)]
#[path = "tone_match_color_source_tests.rs"]
mod match_color_source_tests;

#[cfg(test)]
#[path = "tone_match_color_neutralize_tests.rs"]
mod match_color_neutralize_tests;

#[cfg(test)]
#[path = "tone_match_color_intensity_tests.rs"]
mod match_color_intensity_tests;

#[cfg(test)]
#[path = "tone_match_color_luminance_tests.rs"]
mod match_color_luminance_tests;
