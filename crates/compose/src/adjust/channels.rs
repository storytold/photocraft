use super::color::{bayer4, gradient, hue_range_tables};
use super::tone::{LUT_SIZE, lut, map_rgb, modern_brightness, modern_contrast, modern_lut, posterize_in, tone_luts_depth};
use photocraft_color::convert::{lab_to_linear_srgb, linear_to_srgb};

use super::{
    Adjustment, Buffer, ColorMode, LEGACY_LAYER_PIVOT, LEGACY_PIVOT, SampleType, ToneSpace, Transfer, apply_depth, lab_to_srgb, rgb_to_gray, srgb_to_lab,
};

/// Slope of the Contrast 100 cut: steep enough that every sample off the edge saturates.
const LEGACY_CUT_SLOPE: f32 = 1e9;

/// Legacy Brightness/Contrast as `[pre, k, pivot, post]` of `(v + pre - pivot) * k + pivot + post`:
/// brightness before contrast when contrast is raised, after it when lowered, contrast at most 99.
fn legacy_linear_params(brightness: f32, contrast: f32, pivot: f32) -> [f32; 4] {
    let b = brightness / 255.0;
    let c = contrast.clamp(-100.0, 99.0);
    let k = legacy_gain(c);
    let (pre, post) = if c >= 0.0 { (b, 0.0) } else { (0.0, b) };
    [pre, k, pivot, post]
}

/// [`legacy_linear_params`] of an adjustment layer in a document of `depth`: contrast pivots at 127
/// of 255, and in 8 and 16 bit Contrast 100 is a cut, white from the pivot up (#25569).
fn legacy_layer_params(brightness: f32, contrast: f32, depth: SampleType) -> [f32; 4] {
    // The edge lies between two samples, so rounding in a sum can't move one across it: half a
    // level below the pivot in 8 bit, less than one 16-bit sample below it in 16 bit.
    let edge = match depth {
        SampleType::F32 => None,
        SampleType::U8 => Some(LEGACY_LAYER_PIVOT - 0.5 / 255.0),
        SampleType::U16 => Some(LEGACY_LAYER_PIVOT - 1e-6),
    };
    // A fraction of a level (only a command call can give one) could put an 8-bit level on the edge.
    let shift = if depth == SampleType::U8 { brightness.round() } else { brightness };
    match edge.filter(|_| contrast >= 100.0) {
        Some(edge) => [shift / 255.0, LEGACY_CUT_SLOPE, edge, 0.0],
        None => legacy_linear_params(brightness, contrast, LEGACY_LAYER_PIVOT),
    }
}

/// The `[pre, k, pivot, post]` of a legacy Brightness/Contrast layer in an RGB or Grayscale
/// document of `depth`: `(v + pre - pivot) * k + pivot + post`, clamped to 0..1 except in 32 bit.
/// The compositor and the GPU plan both use it. An 8-bit layer takes contrast in whole levels,
/// rounded down (measured, #25569: 99 is 252 of 255, a slope of 85, and 50 is 127 of 255).
pub fn legacy_brightness_contrast_params(brightness: f32, contrast: f32, depth: SampleType) -> [f32; 4] {
    let whole = |c: f32| (c.abs() * 255.0 / 100.0).floor() * 100.0 / 255.0;
    let contrast = if depth == SampleType::U8 && contrast < 100.0 { whole(contrast.max(-100.0)).copysign(contrast) } else { contrast };
    legacy_layer_params(brightness, contrast, depth)
}

/// A value through the unclipped line of [`legacy_linear_params`].
fn legacy_line([pre, k, pivot, post]: [f32; 4], v: f32) -> f32 {
    (v + pre - pivot) * k + pivot + post
}

/// Legacy Brightness/Contrast on a 32-bit document's samples: unclipped, with contrast pivoting at
/// 127 of 255 (photoshop corpus rgb32 and gray32 brightness-contrast-legacy.psd: every pixel
/// exact, negative and over-white values included).
pub(super) fn legacy_brightness_contrast_hdr(brightness: f32, contrast: f32) -> impl Fn(f32) -> f32 {
    let line = legacy_brightness_contrast_params(brightness, contrast, SampleType::F32);
    move |v: f32| legacy_line(line, v)
}

/// Legacy Brightness/Contrast as one channel's tone curve (see [`apply_depth`]): an adjustment
/// layer's in a document of `depth`, the destructive command's for `None`.
pub(super) fn legacy_brightness_contrast(brightness: f32, contrast: f32, depth: Option<SampleType>) -> impl Fn(f32) -> f32 {
    let line = match depth {
        Some(d) => legacy_brightness_contrast_params(brightness, contrast, d),
        None => legacy_linear_params(brightness, contrast, LEGACY_PIVOT),
    };
    move |v: f32| legacy_line(line, v).clamp(0.0, 1.0)
}

/// The legacy curve of the destructive command on 8-bit RGB (#14346): contrast about `pivot`,
/// the mean luma of the pixels being adjusted. Brightness is added before contrast, including
/// at the contrast 100 threshold.
pub(super) fn legacy_brightness_contrast_pivoted(brightness: f32, contrast: f32, pivot: f32) -> impl Fn(f32) -> f32 {
    let threshold = contrast >= 100.0;
    // Brightness is whole levels: a fractional one (from JSON) rounds, so the threshold and the curve agree.
    let brightness = brightness.round();
    let gain = if threshold { 0.0 } else { legacy_gain(contrast.max(-100.0)) };
    // Subtract in whole 8-bit levels. Near contrast 100 the gain would amplify even a
    // rounding error from adding the normalized brightness to a pixel exactly at the pivot.
    let pivot_level = (pivot * 255.0).round();
    move |v: f32| {
        let delta = (v * 255.0).round() + brightness - pivot_level;
        if threshold { if delta >= 0.0 { 1.0 } else { 0.0 } } else { ((delta * gain + pivot_level) / 255.0).clamp(0.0, 1.0) }
    }
}

fn legacy_gain(contrast: f32) -> f32 {
    if contrast >= 0.0 { 1.0 / (1.0 - contrast / 100.0) } else { 1.0 + contrast / 100.0 }
}

/// [`legacy_brightness_contrast`] on Lab lightness. Only the pivot and the cut of 8- and 16-bit
/// layers follow the RGB layer; the rest of Lab, 32 bit included, is not measured.
fn legacy_lightness(brightness: f32, contrast: f32, depth: Option<SampleType>) -> impl Fn(f32) -> f32 {
    let line = match depth {
        Some(d @ (SampleType::U8 | SampleType::U16)) => legacy_layer_params(brightness, contrast, d),
        _ => legacy_linear_params(brightness, contrast, LEGACY_PIVOT),
    };
    move |v: f32| legacy_line(line, v).clamp(0.0, 1.0)
}

/// One CMYK ink through a legacy Brightness/Contrast layer in a document of `depth`. Evaluated
/// directly: a lookup table would blend the two sides of the Contrast 100 cut.
pub fn legacy_layer_ink(brightness: f32, contrast: f32, depth: SampleType) -> impl Fn(f32) -> f32 {
    let line = legacy_layer_params(brightness, contrast, depth);
    move |ink: f32| 1.0 - legacy_line(line, 1.0 - ink).clamp(0.0, 1.0)
}

/// Whether Threshold at `level` turns colour `c` white in a document of `depth` (`None`: unknown,
/// treated as 8-bit). Photoshop splits on the luminosity 0.30 R + 0.59 G + 0.11 B (the blend
/// modes' `lum`), not the Rec. 601 grey, of the document's whole sample values:
/// - 8 bits: white when `(4915 R + 9667 G + 1802 B + 8192) >> 14`, that luminosity with 14-bit
///   weights rounded to a level, reaches the level;
/// - 16 bits: white when it reaches the level converted to 16 bits (128 → 16448);
/// - 32 bits: white when it reaches the level.
///
/// Exact on every pixel of psd-tools threshold_rgb.psd, threshold_16bits_rgb.psd and
/// threshold_16bits_grayscale.psd and of the photoshop corpus's rgb16 threshold-128.psd, where the
/// Rec. 601 grey split 28 and 100 pixels of the first two the other way. The weighted sums over
/// whole samples are exact in f32 (at most 4 177 920).
pub fn threshold_white(c: [f32; 3], level: f32, depth: Option<SampleType>) -> bool {
    let t = (level * 255.0).round();
    let sum = |q: f32, w: [f32; 3]| {
        let [r, g, b] = c.map(|v| (v.clamp(0.0, 1.0) * q).round());
        w[0] * r + w[1] * g + w[2] * b
    };
    match depth {
        None | Some(SampleType::U8) => sum(255.0, [4915.0, 9667.0, 1802.0]) >= 16384.0 * t - 8192.0,
        Some(SampleType::U16) => sum(32768.0, [30.0, 59.0, 11.0]) >= 100.0 * (t * 32768.0 / 255.0).round(),
        Some(SampleType::F32) => (0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]) * 255.0 >= t,
    }
}

/// Whether a Lab document evaluates `adj` on its L, a and b channels rather than on the screen
/// colour: Invert and Posterize (L, a and b alike), Brightness/Contrast (L only), Threshold
/// (split on L, neutral result), Gradient Map (driven by L) and Hue/Saturation other than
/// Colorize ([`lab_hue_saturation`]). Levels and Curves carry their own Lab records
/// ([`ToneSpace::Lab`]); everything else stays on the screen colour.
pub fn lab_channel_adjustment(adj: &Adjustment) -> bool {
    matches!(
        adj,
        Adjustment::Invert
            | Adjustment::Posterize { .. }
            | Adjustment::Threshold { .. }
            | Adjustment::BrightnessContrast { .. }
            | Adjustment::GradientMap { .. }
            | Adjustment::HueSaturation { colorize: false, .. }
    )
}

/// A colour's hue around the square `max(|a|, |b|) = r` in the a-b plane, in turns from +a
/// towards +b, with that `r`: each side of the square spans a quarter turn, so the hue moves
/// evenly along the side rather than with the angle.
fn square_hue(a: f32, b: f32) -> (f32, f32) {
    let r = a.abs().max(b.abs());
    if r <= 0.0 || !r.is_finite() {
        return (0.0, 0.0);
    }
    // Eighths of a turn: the +a side spans -1..1, then +b, -a and -b.
    let u = if a >= r && b > -r {
        b / r
    } else if b >= r {
        2.0 - a / r
    } else if a <= -r {
        4.0 - b / r
    } else {
        6.0 + a / r
    };
    ((u / 8.0).rem_euclid(1.0), r)
}

/// The square hues (turns, [`square_hue`]) of the display primaries and secondaries in D50 Lab, in
/// the order red, yellow, green, cyan, blue, magenta, which sit at 0, 60, ... 300 degrees on the
/// RGB hue wheel that the colour ranges are built on. Red is at 0.108 turns, not 0, and the
/// stretches between the anchors are unequal.
const RANGE_ANCHORS: [f32; 6] = [0.1081, 0.2710, 0.3725, 0.5366, 0.8263, 0.9226];

/// A square hue ([`square_hue`]) as the hue, in turns, the colour range tables are indexed by (the
/// RGB hue wheel: Reds on 0, Yellows on 60, Blues on 240 degrees): piecewise linear between the
/// display primaries' and secondaries' own square hues ([`RANGE_ANCHORS`]).
fn range_hue(square: f32) -> f32 {
    let n = RANGE_ANCHORS.len();
    // Turns past the red anchor, so every anchor and the wrapped red at 1 are in increasing order.
    let t = (square - RANGE_ANCHORS[0]).rem_euclid(1.0);
    let pos = |i: usize| if i == n { RANGE_ANCHORS[0] + 1.0 } else { RANGE_ANCHORS[i] } - RANGE_ANCHORS[0];
    let i = (0..n).rev().find(|&i| t >= pos(i)).unwrap_or(0);
    let (lo, hi) = (pos(i), pos(i + 1));
    (i as f32 + (t - lo) / (hi - lo)) / n as f32
}

/// The a, b point at square hue `turns` and radius `r` ([`square_hue`]'s inverse).
fn square_point(turns: f32, r: f32) -> (f32, f32) {
    let u = (turns.rem_euclid(1.0) * 8.0 + 1.0).rem_euclid(8.0) - 1.0;
    if u < 1.0 {
        (r, u * r)
    } else if u < 3.0 {
        ((2.0 - u) * r, r)
    } else if u < 5.0 {
        (-r, (4.0 - u) * r)
    } else {
        ((u - 6.0) * r, -r)
    }
}

/// Hue/Saturation (not Colorize) on one Lab pixel's stored L, a, b (normalised as Lab surfaces
/// store them) the way the reference application evaluates it in a Lab document: Lightness scales L
/// alone (towards 0 when lowered, towards 100 when raised; a 32-bit L above 100 keeps its value when
/// raised), the hue turns around the square
/// `max(|a|, |b|)` ([`square_hue`]) and Saturation scales that square's size as RGB Hue/Saturation
/// scales its saturation (raising divides by `1 - s`, lowering multiplies by `1 + s`). The
/// photoshop corpus's lab8 and lab16 hue-saturation.psd (Hue +40, Saturation +25, Lightness -10)
/// follow this: L becomes 0.9 L and a colour's angle in a-b turns by 32 to 47 degrees depending
/// on where it sits on the square, never by a plain 40. Range edits are looked up at the colour's
/// place on the RGB hue wheel ([`range_hue`]: Reds, Yellows and Blues named for the colours they
/// are, not for the square's +a axis) and add to the master's, their Lightness moving L like the
/// master's (no Lab sample of a range edit yet).
pub fn lab_hue_saturation(ch: &mut [f32; 3], hue: f32, saturation: f32, lightness: f32, table: Option<&[Vec<f32>; 3]>) {
    let (a, b) = (ch[1] * 255.0 - 128.0, ch[2] * 255.0 - 128.0);
    let (h0, r) = square_hue(a, b);
    // A pixel with no chroma has no hue, so no colour range weighs on it (its square hue of 0
    // would otherwise be the centre of the Reds range, and float noise can put a grey anywhere).
    let (dh, ds, dl) = match table {
        Some(t) if r > 0.01 => {
            let h = range_hue(h0);
            (lut(&t[0], h), lut(&t[1], h), lut(&t[2], h))
        }
        _ => (0.0, 0.0, 0.0),
    };
    // L is not clamped here, so a 32-bit L above 1 keeps its range: lowering scales it towards 0,
    // raising never pulls it back down to 1. Bounded depths clamp at the output.
    let lighten = |v: f32, l: f32| {
        let l = l.clamp(-1.0, 1.0);
        if l > 0.0 { v.max(v + (1.0 - v) * l) } else { v * (1.0 + l) }
    };
    let l = lighten(lighten(ch[0], lightness), dl);
    let scale = |v: f32, by: f32| {
        let by = by.clamp(-1.0, 1.0);
        if by > 0.0 { v / (1.0 - by).max(1.0 / 512.0) } else { v * (1.0 + by) }
    };
    // No hue or saturation change keeps a and b as stored, out-of-range 32-bit chroma included.
    if hue + dh == 0.0 && saturation == 0.0 && ds == 0.0 {
        ch[0] = l;
        return;
    }
    let r = scale(scale(r, saturation), ds).min(128.0);
    let (a, b) = square_point(h0 + (hue + dh) / 360.0, r);
    *ch = [l, (a.clamp(-128.0, 127.0) + 128.0) / 255.0, (b.clamp(-128.0, 127.0) + 128.0) / 255.0];
}

/// [`lab_hue_saturation`] for a Hue/Saturation adjustment's settings, its range tables built once.
fn lab_hue_saturation_op(adj: &Adjustment) -> Option<impl Fn(&mut [f32; 3]) + Send + Sync + use<>> {
    let Adjustment::HueSaturation { hue, saturation, lightness, colorize: false, ranges, .. } = adj else {
        return None;
    };
    let table = ranges.iter().any(|r| !r.is_neutral()).then(|| hue_range_tables(ranges, false));
    let (h, s, l) = (*hue, *saturation / 100.0, *lightness / 100.0);
    Some(move |ch: &mut [f32; 3]| lab_hue_saturation(ch, h, s, l, table.as_ref()))
}

/// Whether a CMYK document evaluates `adj` on its inks rather than on the screen colour: Invert
/// and Posterize (each ink, black included, so paper inverts to 400% ink), Threshold (paper or
/// 100% black ink alone) and Brightness/Contrast (each ink's stored value, 1 - ink, through the
/// tone curve; see [`ink_through`]), and a Channel Mixer with CMYK outputs ([`mix_inks`]).
/// Photoshop corpus cmyk8 and cmyk16 invert, posterize-4,
/// threshold-128 and brightness-contrast(-legacy) follow these rules on the files' own inks on
/// every pixel; here the inks are the screen colour separated through the document's CMYK
/// profile, so neutrals carry the black that profile generates rather than the file's.
pub fn cmyk_channel_adjustment(adj: &Adjustment) -> bool {
    stored_channel_adjustment(adj) || cmy_adjustment(adj) || cmyk_mixer(adj) || matches!(adj, Adjustment::BrightnessContrast { .. })
}

/// Whether `adj` is a Channel Mixer with CMYK outputs ([`mix_inks`]).
pub fn cmyk_mixer(adj: &Adjustment) -> bool {
    matches!(adj, Adjustment::ChannelMixer { cmyk: Some(_), .. })
}

/// A CMYK Channel Mixer on one pixel's inks (C, M, Y, K; 0 none): each output ink is its row's
/// mix of the four ink amounts plus the constant, clipped to 0..1, so a positive constant adds
/// ink. Photoshop corpus cmyk8 and cmyk16 channel-mixer.psd follow this on every pixel (within
/// 0.8 and 0.4 of a level of 255), black output included: its all-zero record leaves no black
/// ink. Mixing the stored values (1 - ink) instead misses by up to 255 levels there. With
/// `monochrome` the first row's mix goes to the black ink alone and cyan, magenta and yellow are
/// cleared (no Photoshop sample of a monochrome CMYK mixer yet).
pub fn mix_inks(rows: &[[f32; 5]; 4], monochrome: bool, ink: &mut [f32]) {
    let inks: [f32; 4] = std::array::from_fn(|i| {
        let v = ink.get(i).copied().unwrap_or(0.0);
        if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
    });
    let mix = |r: &[f32; 5]| {
        let v = r[0] * inks[0] + r[1] * inks[1] + r[2] * inks[2] + r[3] * inks[3] + r[4];
        if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
    };
    let out: [f32; 4] = if monochrome { [0.0, 0.0, 0.0, mix(&rows[0])] } else { std::array::from_fn(|j| mix(&rows[j])) };
    for (v, o) in ink.iter_mut().zip(out) {
        *v = o;
    }
}

/// Whether a CMYK document evaluates `adj` on C, M and Y as the complement of an RGB colour,
/// black kept ([`apply_cmy`]): Hue/Saturation (not Colorize, which Photoshop separates again,
/// black and all) and Color Balance (photoshop corpus cmyk16 hue-saturation.psd follows this on
/// every pixel within half a level, cmyk8 within two; color-balance within our RGB Color
/// Balance's own error).
pub fn cmy_adjustment(adj: &Adjustment) -> bool {
    matches!(adj, Adjustment::HueSaturation { colorize: false, .. } | Adjustment::ColorBalance { .. })
}

/// A [`cmy_adjustment`] on straight inks (C, M, Y, K; 0 none): the RGB adjustment on
/// `(1 - c, 1 - m, 1 - y)`, black left alone.
pub fn apply_cmy(adj: &Adjustment, inks: &mut [[f32; 4]]) {
    let width = i32::try_from(inks.len()).unwrap_or(i32::MAX);
    let mut buf = Buffer { rect: crate::Rect::new(0, 0, width, 1), px: inks.iter().map(|i| [1.0 - i[0], 1.0 - i[1], 1.0 - i[2], 1.0]).collect() };
    apply_depth(adj, &mut buf, Transfer::Srgb, None);
    for (ink, p) in inks.iter_mut().zip(&buf.px) {
        for c in 0..3 {
            ink[c] = (1.0 - p[c]).clamp(0.0, 1.0);
        }
    }
}

/// Brightness/Contrast as the lookup table (4096 samples over 0..1) a CMYK ink's stored value,
/// `1 - ink`, goes through ([`ink_through`]): [`modern_lut`], or the legacy linear curve with its
/// contrast pivoting at 128 in ink, which is 127 of 255 stored (photoshop corpus cmyk16
/// brightness-contrast-legacy.psd sits 0.43 of a level off around 128 stored, as a one-level
/// pivot shift times contrast +30's slope predicts). A legacy layer goes through
/// [`legacy_layer_ink`] instead, which cuts at Contrast 100.
pub fn ink_brightness_contrast_lut(brightness: f32, contrast: f32, legacy: bool) -> Vec<f32> {
    if !legacy {
        return modern_lut(brightness, contrast);
    }
    let line = legacy_linear_params(brightness, contrast, 1.0 - LEGACY_PIVOT);
    (0..LUT_SIZE).map(|k| legacy_line(line, k as f32 / (LUT_SIZE - 1) as f32).clamp(0.0, 1.0)).collect()
}

/// One CMYK ink (0: none) through a channel tone curve the way Photoshop applies one in CMYK: to
/// the stored value, `1 - ink`, so raising brightness takes ink away.
pub fn ink_through(table: &[f32], ink: f32) -> f32 {
    1.0 - lut(table, 1.0 - ink)
}

/// Whether [`stored_channels`] evaluates `adj`: Invert, Posterize and Threshold.
pub fn stored_channel_adjustment(adj: &Adjustment) -> bool {
    matches!(adj, Adjustment::Invert | Adjustment::Posterize { .. } | Adjustment::Threshold { .. })
}

/// Invert, Posterize or Threshold (or, in CMYK, a CMYK Channel Mixer: [`mix_inks`]) on one pixel's own channels in a Lab or CMYK document of
/// `depth` (`None`: unknown, treated as 8-bit): `ch` holds L, a, b normalised as [`lab_norm`]
/// gives them, or the C, M, Y, K inks (0: none). Lab Invert turns 8-bit bytes `v` into `255 - v`
/// (a becomes -1 - a) and mirrors a and b around neutral at 16 bits (photoshop corpus lab16
/// invert.psd: neutral stays neutral). CMYK Threshold compares [`ink_luma`].
pub fn stored_channels(adj: &Adjustment, mode: ColorMode, depth: Option<SampleType>, ch: &mut [f32]) {
    let lab = mode == ColorMode::Lab;
    match adj {
        Adjustment::Invert => {
            let mirror = if lab && depth.is_some_and(|d| d != SampleType::U8) { 256.0 / 255.0 } else { 1.0 };
            for (i, v) in ch.iter_mut().enumerate() {
                *v = if i > 0 { mirror } else { 1.0 } - v.clamp(0.0, 1.0);
            }
        }
        // CMYK posterizes the stored values (1 - ink), which its uneven levels make differ from
        // posterizing the ink: psd-tools posterize_cmyk.psd (3 to 21 levels) is exact so.
        Adjustment::Posterize { levels } if mode == ColorMode::Cmyk => ch.iter_mut().for_each(|v| *v = 1.0 - posterize_in(1.0 - *v, *levels, depth)),
        Adjustment::Posterize { levels } => ch.iter_mut().for_each(|v| *v = posterize_in(*v, *levels, depth)),
        Adjustment::Threshold { level } => {
            // On the 8-bit grid, like the RGB threshold.
            let t = (level * 255.0).round();
            let out = if lab {
                let white = ch.first().is_some_and(|l| (l.clamp(0.0, 1.0) * 255.0).round() >= t);
                [if white { 1.0 } else { 0.0 }, 128.0 / 255.0, 128.0 / 255.0, 0.0]
            } else {
                let ink = |i: usize| ch.get(i).copied().unwrap_or(0.0);
                let black = (ink_luma([ink(0), ink(1), ink(2), ink(3)]) * 255.0).round() < t;
                [0.0, 0.0, 0.0, if black { 1.0 } else { 0.0 }]
            };
            ch.iter_mut().zip(out).for_each(|(v, o)| *v = o);
        }
        Adjustment::ChannelMixer { cmyk: Some(rows), monochrome, .. } if mode == ColorMode::Cmyk => mix_inks(rows, *monochrome, ch),
        _ => {}
    }
}

/// The luma Photoshop's CMYK Threshold compares: Rec. 601 weights on the inks' plain complement,
/// `(1 - c)(1 - k)` and so on, whatever the document's profile (photoshop corpus cmyk8 and cmyk16
/// threshold-128.psd: every pixel on the right side of level 128).
pub fn ink_luma(ink: [f32; 4]) -> f32 {
    let paper = 1.0 - ink[3].clamp(0.0, 1.0);
    rgb_to_gray([0, 1, 2].map(|i| (1.0 - ink[i].clamp(0.0, 1.0)) * paper))
}

/// Encoded sRGB → Lab normalised the way Photoshop's channels hold it: L/100, (a+128)/255,
/// (b+128)/255.
fn lab_norm(c: [f32; 3]) -> [f32; 3] {
    let l = srgb_to_lab(c);
    [l[0] / 100.0, (l[1] + 128.0) / 255.0, (l[2] + 128.0) / 255.0]
}

/// The inverse of [`lab_norm`].
pub(super) fn lab_denorm(n: [f32; 3]) -> [f32; 3] {
    lab_to_srgb([n[0] * 100.0, n[1] * 255.0 - 128.0, n[2] * 255.0 - 128.0])
}

/// [`lab_denorm`] without the clip to display white and black, for 32-bit documents: the sRGB
/// encode is extended linearly below 0 and as its power curve above 1.
fn lab_denorm_unclipped(n: [f32; 3]) -> [f32; 3] {
    lab_to_linear_srgb([n[0] * 100.0, n[1] * 255.0 - 128.0, n[2] * 255.0 - 128.0]).map(linear_to_srgb)
}

/// Neutral a or b as Lab surfaces store it ((0 + 128) / 255).
pub const LAB_NEUTRAL: f32 = 128.0 / 255.0;

/// Lightness-preserving neutral gray for an sRGB Gradient Map stop colour in an 8/16-bit
/// Grayscale document: keeps the colour's CIE L* instead of Rec. 601 luma.
pub(super) fn gray_from_srgb_lightness(c: [f32; 3]) -> [f32; 3] {
    let l = srgb_to_lab(c)[0];
    [lab_to_srgb([l, 0.0, 0.0])[0]; 3]
}

/// An adjustment Photoshop evaluates on a Lab document's own channels, as an operation on one
/// pixel's stored L, a, b (normalised as Lab surfaces store them: L / 100, (a + 128) / 255,
/// (b + 128) / 255) in a document of `depth`: Invert and Posterize (each channel), Threshold
/// (split on L, neutral result), Brightness/Contrast (L), Hue/Saturation other than Colorize
/// ([`lab_hue_saturation`]) and Levels or Curves with Lab records. `None` for any other adjustment. On the stored values colours outside the display gamut keep
/// theirs, where [`apply_in`] can only round-trip them through clipped display RGB.
pub fn lab_stored_op(adj: &Adjustment, depth: Option<SampleType>) -> Option<LabOp<'_>> {
    let op: LabOp<'_> = match adj {
        Adjustment::Invert | Adjustment::Posterize { .. } => Box::new(move |ch: &mut [f32; 3]| stored_channels(adj, ColorMode::Lab, depth, ch)),
        Adjustment::Threshold { level } => {
            // Split on L on the 8-bit grid, like the display path (`apply_lab`).
            let t = (level * 255.0).round();
            Box::new(move |ch: &mut [f32; 3]| {
                let white = (ch[0].clamp(0.0, 1.0) * 255.0).round() >= t;
                *ch = [if white { 1.0 } else { 0.0 }, LAB_NEUTRAL, LAB_NEUTRAL];
            })
        }
        Adjustment::BrightnessContrast { brightness, contrast, legacy } => {
            let (b, c, legacy) = (*brightness, *contrast, *legacy);
            let legacy_curve = legacy_lightness(b, c, depth);
            Box::new(move |ch: &mut [f32; 3]| {
                ch[0] = if legacy { legacy_curve(ch[0]) } else { modern_contrast(modern_brightness(ch[0], b), c).clamp(0.0, 1.0) };
            })
        }
        Adjustment::Levels { space: ToneSpace::Lab, .. } | Adjustment::Curves { space: ToneSpace::Lab, .. } => {
            let luts = tone_luts_depth(adj, depth);
            Box::new(move |ch: &mut [f32; 3]| {
                for (v, t) in ch.iter_mut().zip(&luts) {
                    *v = lut(t, *v);
                }
            })
        }
        Adjustment::HueSaturation { colorize: false, .. } => Box::new(lab_hue_saturation_op(adj)?),
        _ => return None,
    };
    Some(op)
}

/// One pixel's stored L, a, b through an adjustment ([`lab_stored_op`]).
pub type LabOp<'a> = Box<dyn Fn(&mut [f32; 3]) + Send + Sync + 'a>;

/// The Lab evaluation of a [`lab_channel_adjustment`] in a document of `depth` (no-op for any
/// other adjustment).
pub(super) fn apply_lab(adj: &Adjustment, buf: &mut Buffer, depth: Option<SampleType>) {
    match adj {
        // L → 100 - L and a, b mirrored about neutral; each channel posterized (see `stored_channels`).
        Adjustment::Invert | Adjustment::Posterize { .. } => map_rgb(buf, |c| {
            let mut n = lab_norm(c);
            stored_channels(adj, ColorMode::Lab, depth, &mut n);
            lab_denorm(n)
        }),
        Adjustment::Threshold { level } => {
            // Split on L alone (on the 8-bit grid); the result is neutral black or white.
            let t = (level * 255.0).round();
            map_rgb(buf, |c| [if (lab_norm(c)[0].clamp(0.0, 1.0) * 255.0).round() >= t { 1.0 } else { 0.0 }; 3])
        }
        Adjustment::BrightnessContrast { brightness, contrast, legacy } => {
            let legacy_curve = legacy_lightness(*brightness, *contrast, depth);
            let modern = (!*legacy).then(|| modern_lut(*brightness, *contrast));
            let curve = |v: f32| match &modern {
                Some(table) => lut(table, v),
                None => legacy_curve(v),
            };
            // The tone curve on L only. Added as the difference of two round trips (like
            // `tone_in_space`) so a and b, and colours a round trip moves, stay put.
            map_rgb(buf, |c| {
                let n = lab_norm(c);
                let l = curve(n[0]);
                if l == n[0] {
                    return c;
                }
                let (before, after) = (lab_denorm(n), lab_denorm([l, n[1], n[2]]));
                std::array::from_fn(|i| (c[i] + after[i] - before[i]).clamp(0.0, 1.0))
            })
        }
        Adjustment::HueSaturation { colorize: false, .. } => {
            // Added as the difference of two round trips (like Brightness/Contrast above). A
            // 32-bit document takes them unclipped, so highlights above 1 keep their value and
            // still turn, saturate and darken.
            let float = depth == Some(SampleType::F32);
            let denorm = if float { lab_denorm_unclipped } else { lab_denorm };
            if let Some(op) = lab_hue_saturation_op(adj) {
                map_rgb(buf, |c| {
                    let n = lab_norm(c);
                    let mut m = n;
                    op(&mut m);
                    if m == n {
                        return c;
                    }
                    let (before, after) = (denorm(n), denorm(m));
                    std::array::from_fn(|i| {
                        let v = c[i] + after[i] - before[i];
                        if float { v } else { v.clamp(0.0, 1.0) }
                    })
                });
            }
        }
        Adjustment::GradientMap { stops, reverse, dither, .. } => {
            let (w, x0, y0) = (buf.rect.width().max(1) as usize, buf.rect.x0, buf.rect.y0);
            for (i, p) in buf.px.iter_mut().enumerate() {
                if p[3] <= 0.0 {
                    continue;
                }
                // Driven by L: equal lightness maps to the same stop colour whatever the chroma.
                let l = lab_norm([p[0], p[1], p[2]])[0].clamp(0.0, 1.0);
                let mut o = gradient(stops, if *reverse { 1.0 - l } else { l });
                if *dither {
                    let d = bayer4(x0 + (i % w) as i32, y0 + (i / w) as i32) / 255.0;
                    o = o.map(|v| (v + d).clamp(0.0, 1.0));
                }
                p[..3].copy_from_slice(&o);
            }
        }
        _ => {}
    }
}
