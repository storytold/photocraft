use super::tone::LUT_SIZE;
use super::{D50, HueRange, SRGB_TO_XYZ_D50, SampleType, Transfer, XYZ_D50_TO_SRGB, mat3_mul, srgb_to_linear};

/// Hue/Saturation's range edits as three hue-indexed tables (hue shift in degrees, saturation and
/// lightness as fractions), sampled at hue `k / (len - 1)` turns. Ranges add up where they overlap.
/// Saturations add as the changes they make to the saturation's factor, not as amounts: two
/// ranges over the same hues at +89 and -92 scale a dull blue's saturation about 8 times in
/// Photoshop's merged image of psd-tools' huesaturation_saturation_rgb.psd, where adding the
/// amounts gave -3. The sum is stored as the one saturation with that factor.
///
/// At 8 bits the ranges take the reference's measured edges ([`HueRange::weight_8bit`]) and a hard
/// edge takes in the table step it falls in, at the weight just inside the edge, so the lookup's
/// interpolation doesn't fade the hues just inside it: hue 15.06 is fully in 345/345/15/15 (#14744),
/// and 345.85 is at 0.97 in 345/345/345/15, where the inner sliders meet. Other depths were not
/// measured and keep the sliders' ramp.
///
/// At 32 bits the saturations add as amounts, as before: that depth scales a range's saturation
/// in its own steps ([`hdr_saturation_factor`]), and no reference image shows how overlapping
/// ranges combine there.
pub fn hue_range_tables(ranges: &[HueRange; 6], depth: Option<SampleType>) -> [Vec<f32>; 3] {
    let step = 360.0 / (LUT_SIZE - 1) as f32;
    let weight = |r: &HueRange, deg: f32| {
        if depth != Some(SampleType::U8) {
            return r.weight(deg);
        }
        let [a, b, c, d] = r.bounds;
        // A hard edge is a jump from 0 to the weight just inside it, which is 1 unless the inner
        // sliders meet the edge (345/345/345/15 jumps to 0.97). The sample just outside it, within
        // one step, takes that weight, so the lookup's interpolation doesn't fade the hues inside.
        let across = |toward: f32| {
            let (mut outside, mut inside) = (deg, deg + toward);
            for _ in 0..24 {
                let mid = (outside + inside) / 2.0;
                if r.weight_8bit(mid) > 0.0 { inside = mid } else { outside = mid }
            }
            r.weight_8bit(inside)
        };
        let w = r.weight_8bit(deg);
        if w == 0.0 {
            if a == b && r.weight_8bit(deg + step) > 0.0 {
                return across(step);
            }
            if c == d && r.weight_8bit(deg - step) > 0.0 {
                return across(-step);
            }
        }
        // A range narrower than a step can lie between two samples: both take it, or it does nothing.
        let around = |middle: f32| (middle - deg + 180.0).rem_euclid(360.0) - 180.0;
        if r.hard_middle_8bit().is_some_and(|m| around(m).abs() < step) { 1.0 } else { w }
    };
    // What a range adds to the saturation's factor where it covers a hue by `w`, and the factor's
    // inverse, which the compositor reads back. It depends only on the range's own setting and
    // coverage, so raising one range never lowers another's. Where it covers the hue fully the
    // factor is the compositor's own (up to 512, as a master of the same value); in its fade +100
    // counts as 128 times: a +100 range fading in over a -61 one raises a pale green only slightly
    // in huesaturation_rgb.psd's merged image, where a larger factor saturated it fully. Past 0.9
    // coverage the limit eases up to 512, so +99.3 and up don't step at the range's full edge. No
    // reference image shows that stretch. In f64, so the fades stay smooth.
    const FULL_MAX: f64 = 512.0;
    const FADE_MAX: f64 = 128.0;
    const EASE_FROM: f64 = 0.9;
    let change = |s: f64, w: f64| {
        if s > 0.0 {
            let factor = |max: f64| 1.0 / (1.0 - s).max(1.0 / max);
            let ease = ((w - EASE_FROM) / (1.0 - EASE_FROM)).max(0.0);
            w * (factor(FADE_MAX) - 1.0) + ease * (factor(FULL_MAX) - factor(FADE_MAX))
        } else {
            w * s
        }
    };
    let amount = |f: f64| if f > 1.0 { 1.0 - 1.0 / f } else { f - 1.0 };
    let at = |k: usize| {
        let deg = k as f32 / (LUT_SIZE - 1) as f32 * 360.0;
        let covering = || ranges.iter().filter(|r| !r.is_neutral()).map(move |r| (r, weight(r, deg))).filter(|&(_, w)| w > 0.0);
        let (hue, factor_change, lightness) = covering().fold((0.0f32, 0.0f64, 0.0f32), |acc, (r, w)| {
            let added = change(f64::from((r.saturation / 100.0).clamp(-1.0, 1.0)), f64::from(w));
            (acc.0 + w * r.hue, acc.1 + added, acc.2 + w * r.lightness / 100.0)
        });
        // Only ranges that change saturation count here: a hue or lightness edit leaves it alone.
        let saturating = || covering().filter(|(r, _)| r.saturation != 0.0);
        // A hue one range covers fully, and no other that changes saturation, keeps that range's
        // saturation exactly as set, bit for bit what a master of the same value gives.
        let mut it = saturating();
        let saturation = match (it.next(), it.next()) {
            _ if depth == Some(SampleType::F32) => saturating().map(|(r, w)| w * r.saturation / 100.0).sum(),
            (Some((r, w)), None) if w >= 1.0 => (r.saturation / 100.0).clamp(-1.0, 1.0),
            _ => amount(1.0 + factor_change) as f32,
        };
        [hue, saturation, lightness]
    };
    let rows: Vec<[f32; 3]> = (0..LUT_SIZE).map(at).collect();
    std::array::from_fn(|i| rows.iter().map(|r| r[i]).collect())
}

/// Hue/Saturation's saturation `s` (-1..1) as [`hue_saturation`] takes it in a document of
/// `depth`. A 32-bit Colorize builds its colour with the saturation times `1 - |lightness|`:
/// the photoshop corpus's rgb32 hue-saturation-colorize.psd (Saturation 40, Lightness +5) has 0.95
/// of the chroma at every lightness, and is exact so, where 8 and 16 bits keep the full saturation
/// (their oracles are exact without it). Only a raised Lightness is measured; a lowered one is
/// taken to scale the same way.
pub fn colorize_saturation(s: f32, lightness: f32, colorize: bool, depth: Option<SampleType>) -> f32 {
    // Clamped here too: a PSD can store a saturation beyond ±100, and the GPU scales it unclamped.
    if colorize && depth == Some(SampleType::F32) { s.clamp(-1.0, 1.0) * (1.0 - lightness.abs().min(1.0)) } else { s }
}

pub use photocraft_algo::tone::hue_saturation::{hdr_saturation_factor, hsl_to_rgb, hue_saturation, hue_saturation_in, range_lightness, rgb_to_hsl};

/// Black & White grey value. Each colour is the sum of a grey part (its smallest channel), a
/// secondary-colour part (yellow, cyan or magenta: middle − smallest) and a primary part (red,
/// green or blue: largest − middle); the sliders (percent, Photoshop defaults 40 60 40 60 20 80 for
/// reds, yellows, greens, cyans, blues, magentas) weight the two colour parts. Unclipped: the
/// document's depth decides the range.
pub fn black_white_gray(c: [f32; 3], weights: &[f32; 6]) -> f32 {
    let (r, g, b) = (c[0], c[1], c[2]);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let mid = r + g + b - max - min;
    // Primary: the largest channel; secondary: the two largest channels together.
    let primary = if r >= g && r >= b {
        0
    } else if g >= b {
        2
    } else {
        4
    };
    let secondary = if b <= r && b <= g {
        1 // red + green = yellow
    } else if r <= g {
        3 // green + blue = cyan
    } else {
        5 // red + blue = magenta
    };
    min + (mid - min) * weights[secondary] / 100.0 + (max - mid) * weights[primary] / 100.0
}

/// Ordered-dither offset in -0.5..0.5 (4×4 Bayer matrix) for document pixel (x, y).
pub fn bayer4(x: i32, y: i32) -> f32 {
    const M: [f32; 16] = [0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0];
    (M[((y & 3) * 4 + (x & 3)) as usize] + 0.5) / 16.0 - 0.5
}

/// Deterministic per-pixel dither value in -0.69..0.69 for Gradient Map at document pixel (x, y).
pub fn gradient_dither(x: i32, y: i32) -> (f32, f32) {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ 0x9e37_79b9;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    let a = (h & 0xffff) as f32 / 65536.0 - 0.5;
    let b = ((h >> 16) & 0xffff) as f32 / 65536.0 - 0.5;
    (a + 0.38 * b, 0.0)
}

/// Gradient Map dither amplitude, in 8-bit levels, for a gradient whose steepest channel changes
/// `slope` levels per input level. Piecewise linear through fitted knots and flat past the last,
/// so neighbouring pixels on either side of a knot get the same grain (#14700).
pub fn gradient_dither_amp(slope: f32) -> f32 {
    const KNOTS: [(f32, f32); 8] = [(0.0, 0.50), (0.50, 1.425), (1.00, 2.12), (1.45, 2.39), (1.75, 3.60), (2.20, 3.70), (2.454, 3.70), (4.05, 8.29)];
    let s = slope.max(0.0);
    for w in KNOTS.windows(2) {
        let ((s0, a0), (s1, a1)) = (w[0], w[1]);
        if s < s1 {
            return a0 + (a1 - a0) * (s - s0) / (s1 - s0);
        }
    }
    KNOTS[KNOTS.len() - 1].1
}

/// Samples a 3D LUT (`n`³ RGB triplets, red fastest) at `c`, trilinear or tetrahedral.
pub fn lut3d_sample(lut: &[f32], n: usize, c: [f32; 3], tetrahedral: bool) -> [f32; 3] {
    // A degenerate or short table can't be sampled: leave the colour alone.
    if n < 2 || n.checked_pow(3).and_then(|c| c.checked_mul(3)).is_none_or(|len| lut.len() < len) {
        return c;
    }
    let m = (n - 1) as f32;
    let pos = c.map(|v| v.clamp(0.0, 1.0) * m);
    let i0 = pos.map(|p| (p.floor() as usize).min(n - 2));
    let f: [f32; 3] = std::array::from_fn(|k| pos[k] - i0[k] as f32);
    let at = |dr: usize, dg: usize, db: usize| -> [f32; 3] {
        let idx = (((i0[2] + db) * n + i0[1] + dg) * n + i0[0] + dr) * 3;
        [lut[idx], lut[idx + 1], lut[idx + 2]]
    };
    let mix = |w: &[(f32, [f32; 3])]| -> [f32; 3] { std::array::from_fn(|k| w.iter().map(|(a, v)| a * v[k]).sum()) };
    let (fr, fg, fb) = (f[0], f[1], f[2]);
    if tetrahedral {
        let (c000, c111) = (at(0, 0, 0), at(1, 1, 1));
        if fr > fg {
            if fg > fb {
                mix(&[(1.0 - fr, c000), (fr - fg, at(1, 0, 0)), (fg - fb, at(1, 1, 0)), (fb, c111)])
            } else if fr > fb {
                mix(&[(1.0 - fr, c000), (fr - fb, at(1, 0, 0)), (fb - fg, at(1, 0, 1)), (fg, c111)])
            } else {
                mix(&[(1.0 - fb, c000), (fb - fr, at(0, 0, 1)), (fr - fg, at(1, 0, 1)), (fg, c111)])
            }
        } else if fb > fg {
            mix(&[(1.0 - fb, c000), (fb - fg, at(0, 0, 1)), (fg - fr, at(0, 1, 1)), (fr, c111)])
        } else if fb > fr {
            mix(&[(1.0 - fg, c000), (fg - fb, at(0, 1, 0)), (fb - fr, at(0, 1, 1)), (fr, c111)])
        } else {
            mix(&[(1.0 - fg, c000), (fg - fr, at(0, 1, 0)), (fr - fb, at(1, 1, 0)), (fb, c111)])
        }
    } else {
        let lerp = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] { std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t) };
        let c00 = lerp(at(0, 0, 0), at(1, 0, 0), fr);
        let c10 = lerp(at(0, 1, 0), at(1, 1, 0), fr);
        let c01 = lerp(at(0, 0, 1), at(1, 0, 1), fr);
        let c11 = lerp(at(0, 1, 1), at(1, 1, 1), fr);
        lerp(lerp(c00, c10, fg), lerp(c01, c11, fg), fb)
    }
}

/// Color Balance on channel `ch` (0 red, 1 green, 2 blue) of `v` (0..1); `tones` are the
/// shadows, midtones and highlights slider triples (cyan–red, magenta–green, yellow–blue,
/// −100..100).
///
/// Reverse-engineered from Photoshop (a 16-bit gray ramp through every tone at ±10..±100, pairs of
/// tones, and random settings of all nine sliders, Preserve Luminosity on and off): the three
/// tones fold into one Levels per channel (input black point, input white point, midtone gamma),
/// within 0.8 of 255 everywhere. Folding matters: a lowered shadows and a raised highlights
/// slider cancel each other's gamma, which applying the tones one after another doesn't (#3423).
/// - Preserve Luminosity off: a slider only moves its own channel. Lowered shadows set the black
///   point to |shadows| levels, raised highlights set the white point to 255 − highlights levels,
///   and the gamma is 2^(m / 100) with m = midtones + (shadows + highlights) / 2.
/// - Preserve Luminosity on: each channel's black point is (max − own) shadows levels, its white
///   point 255 − (own − min) highlights levels, and m = own − (max + min) / 2 midtones.
///
/// A gamma > 1 starts with slope 2^gamma at black (up to 18 of 255 brighter
/// near black without it). When the black point reaches the white point, input
/// at or above the white point is white and the rest black.
pub fn color_balance_channel(tones: [[f32; 3]; 3], preserve_luminosity: bool, ch: usize, v: f32) -> f32 {
    BalanceCurve::new(tones, preserve_luminosity, ch).eval(v)
}

/// One channel's Color Balance curve (see [`color_balance_channel`]), with the terms that don't
/// depend on the sample worked out once rather than per pixel.
pub struct BalanceCurve {
    /// Input black and white points.
    b: f32,
    w: f32,
    /// The power curve's exponent, 1 / gamma.
    e: f32,
    /// The Hermite join of a gamma > 1.
    knee: Option<Knee>,
}

/// Where a gamma > 1 curve's Hermite join ends (`u0`), its starting slope 2^gamma (`s0`), and the
/// power curve's value (`p`) and slope (`d`) at `u0`.
#[derive(Clone, Copy)]
struct Knee {
    u0: f32,
    s0: f32,
    p: f32,
    d: f32,
}

impl BalanceCurve {
    /// The red, green and blue curves.
    pub fn rgb(tones: [[f32; 3]; 3], preserve_luminosity: bool) -> [Self; 3] {
        std::array::from_fn(|ch| Self::new(tones, preserve_luminosity, ch))
    }

    /// The curve of channel `ch` (0 red, 1 green, 2 blue) for the shadows, midtones and
    /// highlights slider triples `tones`.
    pub fn new(tones: [[f32; 3]; 3], preserve_luminosity: bool, ch: usize) -> Self {
        let [shadows, midtones, highlights] = tones.map(|t| t.map(|s| if s.is_finite() { s.clamp(-100.0, 100.0) } else { 0.0 }));
        let own = |t: [f32; 3]| t.get(ch).copied().unwrap_or(0.0);
        let max = |t: [f32; 3]| t[0].max(t[1]).max(t[2]);
        let min = |t: [f32; 3]| t[0].min(t[1]).min(t[2]);
        let (black, white, m) = if preserve_luminosity {
            (max(shadows) - own(shadows), own(highlights) - min(highlights), own(midtones) - (max(midtones) + min(midtones)) / 2.0)
        } else {
            ((-own(shadows)).max(0.0), own(highlights).max(0.0), own(midtones) + (own(shadows) + own(highlights)) / 2.0)
        };
        // The midtone gamma of the channel's Levels: `u^(1/gamma)`, except that a gamma > 1
        // (which would start with infinite slope) starts at slope 2^gamma and joins the power
        // curve in a cubic Hermite at twice the input where that line meets it (Photoshop,
        // measured on a 16-bit ramp at gamma 1.07..2: within 0.02 of 255).
        let gamma = 2f32.powf(m / 100.0);
        let e = 1.0 / gamma.max(0.01);
        let knee = if gamma > 1.0 {
            let s0 = 2f32.powf(gamma);
            let u0 = (2.0 * s0.powf(1.0 / (e - 1.0))).min(1.0);
            (!u0.is_nan() && u0 > 0.0).then(|| Knee { u0, s0, p: u0.powf(e), d: e * u0.powf(e - 1.0) })
        } else {
            None
        };
        Self { b: black / 255.0, w: 1.0 - white / 255.0, e, knee }
    }

    /// The curve at `v` (0..1).
    pub fn eval(&self, v: f32) -> f32 {
        let (b, w) = (self.b, self.w);
        let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        if v >= w {
            return 1.0;
        }
        if v <= b {
            return 0.0;
        }
        let u = (v - b) / (w - b);
        match self.knee {
            Some(Knee { u0, s0, p, d }) if u < u0 => {
                let t = u / u0;
                let (t2, t3) = (t * t, t * t * t);
                ((t3 - 2.0 * t2 + t) * u0 * s0 + (3.0 * t2 - 2.0 * t3) * p + (t3 - t2) * u0 * d).clamp(0.0, 1.0)
            }
            _ => u.powf(self.e),
        }
    }
}

/// How much a colour belongs to each Selective Color range: reds, yellows, greens, cyans,
/// blues, magentas (by chroma within the hue sector), whites, neutrals and blacks (by lightness).
pub fn selective_color_weights(c: [f32; 3]) -> [f32; 9] {
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    let mid = c[0] + c[1] + c[2] - max - min;
    let top = |i: usize| if c[i] >= max { max - mid } else { 0.0 };
    let bottom = |i: usize| if c[i] <= min { mid - min } else { 0.0 };
    [
        top(0),
        bottom(2),
        top(1),
        bottom(0),
        top(2),
        bottom(1),
        ((min - 0.5) * 2.0).max(0.0),
        (1.0 - (max - 0.5).abs() - (min - 0.5).abs()).clamp(0.0, 1.0),
        ((0.5 - max) * 2.0).max(0.0),
    ]
}

/// Photoshop Selective Color: each range shifts the cyan, magenta and yellow ink (1 − R, G, B) by
/// its percentage `a` combined with its black percentage `k` as a + k + a·k (Black compounds with
/// the ink: Cyan +50 with Black +50 acts as +125 %), weighted by how much the colour belongs to the
/// range. Relative mode scales the shift by the ink already present (so it can't tint pure white).
/// Either way the shift is then clamped to what the ink can take, −ink … 1 − ink, so Neutrals Cyan
/// +50 darkens red 64 by 32, not 64, and +100 by 64 rather than to black (measured on Photoshop
/// 27.11 and 22.4.3, #13448).
pub fn selective_color(c: [f32; 3], relative: bool, adj: &[[f32; 4]; 9]) -> [f32; 3] {
    let w = selective_color_weights(c);
    let mut delta = [0.0f32; 3];
    for (r, wr) in w.iter().enumerate() {
        if *wr <= 0.0 {
            continue;
        }
        let a = adj[r].map(|v| v / 100.0);
        for i in 0..3 {
            let ink = 1.0 - c[i];
            let d = a[i] + a[3] + a[i] * a[3];
            let d = if relative { d * ink } else { d };
            // `max` then `min` rather than `clamp`: never panics, even on an out-of-range pixel.
            // The bounds always contain 0, so a superwhite or negative (32-bit) pixel with
            // all sliders at 0 is left alone.
            let d = d.max((-ink).min(0.0)).min((1.0 - ink).max(0.0));
            delta[i] += d * wr;
        }
    }
    std::array::from_fn(|i| (c[i] - delta[i]).clamp(0.0, 1.0))
}

/// Photo Filter's linear-light RGB matrix. Photoshop multiplies the pixel's D50 XYZ, relative to
/// white, by the filter colour's (mixed in by `density`): a fixed linear map, so it is folded into
/// one matrix. With `normalize_y` the map keeps luminance Y (32-bit Preserve Luminosity; 8/16-bit
/// documents instead restore the encoded luminosity like the Luminosity blend mode). Fitted on the
/// photoshop corpus `photo-filter.psd`: rgb16 within 0.6/255 everywhere.
pub fn photo_filter_matrix(color: [f32; 3], density: f32, normalize_y: bool) -> [[f32; 3]; 3] {
    let d = if density.is_finite() { density.clamp(0.0, 1.0) } else { 0.0 };
    let xyz = mat3_mul(&SRGB_TO_XYZ_D50, color.map(|v| srgb_to_linear(v.clamp(0.0, 1.0))));
    let mut s: [f32; 3] = std::array::from_fn(|i| 1.0 - d + d * xyz[i] / D50[i]);
    if normalize_y && s[1] > 1e-6 {
        let y = s[1];
        s = s.map(|v| v / y);
    }
    // XYZ_D50_TO_SRGB · diag(s) · SRGB_TO_XYZ_D50
    std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|k| XYZ_D50_TO_SRGB[r][k] * s[k] * SRGB_TO_XYZ_D50[k][c]).sum()))
}

/// Photoshop's Vibrance on one pixel (`v`, `s`: the sliders / 100; `hi`: the sample ceiling).
///
/// Measured black-box against Photoshop 25.4 on 7,400-colour charts (8- and 16-bit; sRGB, Adobe RGB
/// and ProPhoto documents). Both sliders work in linear light through the document's tone curve,
/// Vibrance first, then Saturation:
/// - Saturation moves each colour away from (or towards) the grey `0.288 R + 0.712 G` (blue has no
///   weight, in every profile) by `1 + s`, clipping each channel: within 0.07/255 at every `s`.
/// - Vibrance is an HSV change in linear light that keeps the hue: see [`vibrance_lin`].
pub fn vibrance_px(c: [f32; 3], v: f32, s: f32, transfer: Transfer, hi: f32) -> [f32; 3] {
    let mut l = c.map(|x| transfer.decode(x));
    if v != 0.0 {
        l = vibrance_lin(l, v);
    }
    if s != 0.0 {
        let g = VIBRANCE_GREY[0] * l[0] + VIBRANCE_GREY[1] * l[1];
        l = l.map(|x| (g + (1.0 + s) * (x - g)).clamp(0.0, hi));
    }
    l.map(|x| transfer.encode(x.clamp(0.0, hi)))
}

/// Weights of the grey Photoshop's Vibrance › Saturation desaturates to (R, G; blue has none).
pub const VIBRANCE_GREY: [f32; 2] = [0.288, 0.712];

/// Positive Vibrance fit from the colour and slider sweeps in #26731. The shader receives
/// the three ordinary shadow coefficients followed by the four skin coefficients.
pub const VIBRANCE_BOOST: [f32; 7] = [1.87, 1.59, 0.42, 1.459, 1.826, 0.626, 0.299];

/// Legacy Vibrance (`v` in [-1, 1]) keeps linear-light HSV hue. The saturation fit (#26731)
/// tapers the boost at both grey and full saturation, blending in a gentler curve for skin.
/// Negative Vibrance rolls off the remaining saturation in the deepest shadows (V < 1/16).
pub fn vibrance_lin(c: [f32; 3], v: f32) -> [f32; 3] {
    let mx = c[0].max(c[1]).max(c[2]);
    let mn = c[0].min(c[1]).min(c[2]);
    if mx <= 0.0 || mx - mn <= 1e-9 {
        return c;
    }
    let t = 1.0 - mn / mx;
    let x = 1.0 - t;
    let z = (1.0 - mx).max(0.0);
    let shape = t * x * (2.0 - t + t * t) * mx * z;
    let (t2, v2) = if v < 0.0 {
        let a = -v;
        let shadow = (1.0 - mx * 16.0).max(0.0);
        let reduced = t * (1.0 - a / 4.0) * (1.0 - a + a * t * (1.0 + t) / 2.0);
        (reduced * (1.0 + v * shadow * shadow), mx - a * shape)
    } else {
        let [gain, falloff, depth, skin_gain, skin_bias, skin_depth, skin_chroma] = VIBRANCE_BOOST;
        let w = vibrance_skin(hsv_hue(c, mx, mn));
        let ordinary = 0.85 * t + x * (0.14 + z * (0.17 + v * (gain - falloff * t + depth * z)));
        let skin = 0.83 * t + x * (t * (skin_gain * v - skin_bias) + z * (skin_depth * v + skin_chroma * t));
        let boost = (ordinary + w * (skin - ordinary)).max(0.0);
        ((t + v * t * x * boost).min(1.0), mx + v / 4.0 * shape)
    };
    let m2 = v2 * (1.0 - t2);
    let k = (v2 - m2) / (mx - mn);
    c.map(|x| m2 + (x - mn) * k)
}

/// How much positive Vibrance treats a hue (degrees) as skin: 1 on 0–30°, fading to 0 by 45° and
/// in again from 300°.
fn vibrance_skin(h: f32) -> f32 {
    if h <= 30.0 {
        1.0
    } else if h < 45.0 {
        (45.0 - h) / 15.0
    } else if h < 300.0 {
        0.0
    } else {
        (h - 300.0) / 60.0
    }
}

/// HSV hue in degrees of `c` (its max `mx` and min `mn` given, `mx > mn`).
fn hsv_hue(c: [f32; 3], mx: f32, mn: f32) -> f32 {
    let d = mx - mn;
    let h = if mx == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if mx == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    h * 60.0
}

#[inline]
fn lerp_stop(w0: &(f32, [f32; 3]), w1: &(f32, [f32; 3]), t: f32) -> [f32; 3] {
    let k = if w1.0 > w0.0 { (t - w0.0) / (w1.0 - w0.0) } else { 0.0 };
    std::array::from_fn(|i| w0.1[i] + (w1.1[i] - w0.1[i]) * k)
}

/// Pre-classified gradient stop table for fast repeated per-pixel evaluation without linear scans.
///
/// Uniformly spaced `0..=1` ramps (such as 256-stop Duotone display maps) use O(1) indexed lookup;
/// general non-decreasing stop lists use O(log N) binary search; unsorted stops fall back to the
/// original linear scan so output is bit-for-bit identical in every case.
pub(super) enum PreparedGradient<'a> {
    Empty,
    Single([f32; 3]),
    Uniform { stops: &'a [(f32, [f32; 3])], scale: f32 },
    Sorted(&'a [(f32, [f32; 3])]),
    Unsorted(&'a [(f32, [f32; 3])]),
}

impl<'a> PreparedGradient<'a> {
    pub(super) fn new(stops: &'a [(f32, [f32; 3])]) -> Self {
        match stops {
            [] => Self::Empty,
            [s] => Self::Single(s.1),
            _ => {
                let n = stops.len();
                let scale = (n - 1) as f32;
                let strictly_increasing = stops.windows(2).all(|w| w[0].0 < w[1].0);
                if strictly_increasing && stops.iter().enumerate().all(|(i, &(p, _))| p == i as f32 / scale) {
                    Self::Uniform { stops, scale }
                } else if stops.windows(2).all(|w| w[0].0 <= w[1].0) {
                    Self::Sorted(stops)
                } else {
                    Self::Unsorted(stops)
                }
            }
        }
    }

    #[inline]
    pub(super) fn sample(&self, t: f32) -> [f32; 3] {
        match self {
            Self::Empty => [t; 3],
            Self::Single(c) => *c,
            Self::Uniform { stops, scale } => {
                let last = stops.len() - 1;
                if t.is_nan() || t > stops[last].0 {
                    return stops[last].1;
                }
                if t <= stops[0].0 {
                    return stops[0].1;
                }
                let max_seg = last - 1;
                let mut i = ((t * *scale) as usize).min(max_seg);
                while i > 0 && t <= stops[i].0 {
                    i -= 1;
                }
                while i < max_seg && t > stops[i + 1].0 {
                    i += 1;
                }
                lerp_stop(&stops[i], &stops[i + 1], t)
            }
            Self::Sorted(stops) => {
                let last = stops.len() - 1;
                if t.is_nan() || t > stops[last].0 {
                    return stops[last].1;
                }
                if t <= stops[0].0 {
                    return stops[0].1;
                }
                let j = stops.partition_point(|s| s.0 < t);
                let i = j.saturating_sub(1).min(last - 1);
                lerp_stop(&stops[i], &stops[i + 1], t)
            }
            Self::Unsorted(stops) => gradient(stops, t),
        }
    }

    #[inline]
    pub(super) fn sample3(&self, ts: [f32; 3]) -> [[f32; 3]; 3] {
        match self {
            Self::Unsorted(stops) => gradient3(stops, ts),
            _ => ts.map(|t| self.sample(t)),
        }
    }
}

pub(super) fn gradient(stops: &[(f32, [f32; 3])], t: f32) -> [f32; 3] {
    match stops {
        [] => [t; 3],
        [s] => s.1,
        _ => {
            if t <= stops[0].0 {
                return stops[0].1;
            }
            for w in stops.windows(2) {
                if t <= w[1].0 {
                    return lerp_stop(&w[0], &w[1], t);
                }
            }
            stops[stops.len() - 1].1
        }
    }
}

/// [`gradient`] at three positions in one scan of the stops: each result is exactly what
/// `gradient(stops, ts[i])` returns, but the stops are walked once, not three times.
pub(super) fn gradient3(stops: &[(f32, [f32; 3])], ts: [f32; 3]) -> [[f32; 3]; 3] {
    match stops {
        [] => ts.map(|t| [t; 3]),
        [s] => [s.1; 3],
        _ => {
            let mut out: [Option<[f32; 3]>; 3] = ts.map(|t| (t <= stops[0].0).then_some(stops[0].1));
            for w in stops.windows(2) {
                if out.iter().all(Option::is_some) {
                    break;
                }
                for (o, &t) in out.iter_mut().zip(&ts) {
                    if o.is_none() && t <= w[1].0 {
                        *o = Some(lerp_stop(&w[0], &w[1], t));
                    }
                }
            }
            let last = stops[stops.len() - 1].1;
            out.map(|o| o.unwrap_or(last))
        }
    }
}

#[cfg(test)]
#[path = "vibrance_positive_results_tests.rs"]
mod vibrance_positive_results_tests;
