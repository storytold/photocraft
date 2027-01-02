//! Numeric analysis for PhotoCraft's ordinary Auto Tone/Contrast/Color policy.
//! Display-bin sampling and clipping are independent of document/layer models.
use photocraft_color::SampleType;
use photocraft_geom::{Rect, TILE_SIZE};
use photocraft_raster::{Interrupt, Surface};

const MAX_ROW_BYTES: usize = 64 << 20;
const MAX_SAMPLES: u64 = 16_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Tone,
    Contrast,
    Color,
    /// Find Dark & Light Colors (#28043): see [`dark_light`].
    DarkLight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Cancelled,
    InvalidGeometry,
    WorkspaceLimit,
    Allocation,
}
impl std::fmt::Display for Error {
    /// Expose bounded native automatic-analysis errors as actionable messages for calling hosts.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "native automatic tone analysis cancelled",
            Self::InvalidGeometry => "invalid native automatic tone analysis geometry",
            Self::WorkspaceLimit => "native automatic tone analysis exceeds bounded workspace",
            Self::Allocation => "native automatic tone analysis allocation unavailable",
        })
    }
}
impl std::error::Error for Error {}

/// Sample native display bins on a bounded grid, skipping transparent pixels and checking cancellation per
/// row/block.
fn each_sample(surface: &Surface, area: Rect, ctl: &Interrupt<'_>, mut visit: impl FnMut([u8; 3])) -> Result<(), Error> {
    ctl.check().map_err(|_| Error::Cancelled)?;
    let width = usize::try_from(i64::from(area.x1) - i64::from(area.x0)).map_err(|_| Error::InvalidGeometry)?;
    let height = usize::try_from(i64::from(area.y1) - i64::from(area.y0)).map_err(|_| Error::InvalidGeometry)?;
    if [area.x0, area.y0].iter().any(|n| n.checked_sub(TILE_SIZE).is_none()) || [area.x1, area.y1].iter().any(|n| n.checked_add(TILE_SIZE).is_none()) {
        return Err(Error::InvalidGeometry);
    }
    if width == 0 || height == 0 {
        return Ok(());
    }
    let pixels = (width as u64).checked_mul(height as u64).ok_or(Error::WorkspaceLimit)?;
    let step = usize::try_from((pixels / 4_000_000).max(1)).map_err(|_| Error::WorkspaceLimit)?.isqrt().max(1);
    let samples = (width.div_ceil(step) as u64).checked_mul(height.div_ceil(step) as u64).ok_or(Error::WorkspaceLimit)?;
    if width.checked_mul(4).is_none_or(|bytes| bytes > MAX_ROW_BYTES) || samples > MAX_SAMPLES {
        return Err(Error::WorkspaceLimit);
    }
    let mut row = Vec::new();
    row.try_reserve_exact(width).map_err(|_| Error::Allocation)?;
    row.resize(width, [0u8; 4]);
    for y in (area.y0..area.y1).step_by(step) {
        ctl.check().map_err(|_| Error::Cancelled)?;
        surface.read_rgba8_into(Rect::new(area.x0, y, area.x1, y + 1), &mut row);
        for (index, pixel) in row.iter().step_by(step).enumerate() {
            if index.is_multiple_of(4096) {
                ctl.check().map_err(|_| Error::Cancelled)?;
            }
            let [red, green, blue, alpha] = *pixel;
            if alpha != 0 {
                visit([red, green, blue]);
            }
        }
    }
    ctl.check().map_err(|_| Error::Cancelled)
}

/// The red, green and blue histograms of [`each_sample`]'s pixels.
fn histograms(surface: &Surface, area: Rect, ctl: &Interrupt<'_>) -> Result<[[u64; 256]; 3], Error> {
    let mut histograms = [[0; 256]; 3];
    each_sample(surface, area, ctl, |pixel| {
        for (channel, sample) in histograms.iter_mut().zip(pixel) {
            if let Some(count) = channel.get_mut(usize::from(sample)) {
                *count += 1;
            }
        }
    })?;
    Ok(histograms)
}

/// Find the native 0.1-percent histogram endpoints as bins; `None` for an empty or flat range.
fn clip_bins(histogram: &[u64; 256]) -> Option<(usize, usize)> {
    clip_bins_at(histogram, [0.001; 2])
}

/// The histogram endpoints as bins with the shares `clip` (0..=1 of the samples, at the dark and at the light end)
/// left out; `None` for an empty or flat range.
fn clip_bins_at(histogram: &[u64; 256], clip: [f64; 2]) -> Option<(usize, usize)> {
    let total: u64 = histogram.iter().sum();
    if total == 0 {
        return None;
    }
    let limit = clip.map(|share| (total as f64 * share.clamp(0., 1.)) as u64);
    let (mut accumulated, mut low) = (0u64, 0usize);
    while low < 255 && accumulated + histogram.get(low).copied().unwrap_or(0) <= limit[0] {
        accumulated += histogram.get(low).copied().unwrap_or(0);
        low += 1;
    }
    let (mut accumulated, mut high) = (0u64, 255usize);
    while high > 0 && accumulated + histogram.get(high).copied().unwrap_or(0) <= limit[1] {
        accumulated += histogram.get(high).copied().unwrap_or(0);
        high -= 1;
    }
    (low < high).then_some((low, high))
}

/// The Levels input black and white, in levels 0..=255, that stretch `histograms` counted together to their own ends
/// with the shares `clip` (0..=1 of the samples, at the dark and at the light end) left out: Enhance Monochromatic
/// Contrast over the red, green and blue histograms, Enhance Per Channel Contrast over one channel's (#25743). The
/// white stays two levels above the black, as Levels needs. `None` when there is nothing to stretch: no sample, or
/// what the clip leaves is a single level.
pub fn contrast_ends(histograms: &[[u32; 256]], clip: [f64; 2]) -> Option<(f32, f32)> {
    let mut pooled = [0u64; 256];
    for histogram in histograms {
        for (sum, &count) in pooled.iter_mut().zip(histogram) {
            *sum += u64::from(count);
        }
    }
    let (low, high) = clip_bins_at(&pooled, clip)?;
    let (black, white) = at_least_two_levels((low as f32 / 255., high as f32 / 255.));
    Some(((black * 255.).round(), (white * 255.).round()))
}
/// Find the native 0.1-percent histogram endpoints; empty or flat ranges use identity.
fn clip_points(histogram: &[u64; 256]) -> (f32, f32) {
    clip_bins(histogram).map_or((0., 1.), |(low, high)| (low as f32 / 255., high as f32 / 255.))
}

/// The composite Levels row of [`brightness_contrast`], in levels 0..=255.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrightnessContrast {
    pub in_black: f32,
    pub gamma: f32,
    pub in_white: f32,
}

impl BrightnessContrast {
    /// The row that changes nothing.
    pub const IDENTITY: Self = Self { in_black: 0., gamma: 1., in_white: 255. };
}

/// The most the black and white inputs move in from the ends: a contrast gain of 1.25.
const CONTRAST_MARGIN: f32 = 25.5;
/// The luma weights of red, green and blue.
const LUMA: [f64; 3] = [0.299, 0.587, 0.114];

/// Levels' default Auto (#25741): contrast and brightness for the composite row from the red, green and blue
/// histograms, leaving the channel rows alone, so a colour cast stays.
///
/// - Contrast: the black and white inputs move in by one margin from both ends, as far as the darkest and the
///   brightest sample of any channel allow (0.1 % of the samples aside), and at most [`CONTRAST_MARGIN`]. Each
///   input is floored on its own, so at that cap black moves in 25 levels and white 26 (25 and 229). An image
///   that already reaches either end keeps 0 and 255.
/// - Brightness: gamma moves a mean halfway (in log terms) to middle grey. The mean is the luma-weighted average
///   of each channel's own mean over its levels strictly between the two inputs. Samples at or beyond the inputs
///   don't count: gamma can't move them.
///
/// Empty histograms give [`BrightnessContrast::IDENTITY`].
pub fn brightness_contrast(channels: &[[u32; 256]; 3]) -> BrightnessContrast {
    let mut pooled = [0u64; 256];
    for channel in channels {
        for (sum, &count) in pooled.iter_mut().zip(channel) {
            *sum += u64::from(count);
        }
    }
    let margin = clip_bins(&pooled).map_or(0., |(low, high)| (low.min(255 - high) as f32).min(CONTRAST_MARGIN));
    let (in_black, in_white) = (margin.floor(), (255. - margin).floor());
    let (mut weighted, mut weights) = (0f64, 0f64);
    for (channel, weight) in channels.iter().zip(LUMA) {
        let (mut sum, mut samples) = (0f64, 0f64);
        for (level, &count) in channel.iter().enumerate() {
            if (level as f32) > in_black && (level as f32) < in_white {
                sum += level as f64 * f64::from(count);
                samples += f64::from(count);
            }
        }
        if samples > 0. {
            weighted += weight * sum / samples;
            weights += weight;
        }
    }
    if weights <= 0. {
        return BrightnessContrast { in_black, gamma: 1., in_white };
    }
    // Strictly inside (0, 1): every counted level lies between the inputs.
    let mean = (weighted / weights - f64::from(in_black)) / f64::from(in_white - in_black);
    let target = (mean * 0.5).sqrt();
    let gamma = if mean > 0. && mean < 1. { (mean.ln() / target.ln()).clamp(0.1, 9.99) } else { 1. };
    BrightnessContrast { in_black, gamma: ((gamma * 100.).round() / 100.) as f32, in_white }
}

/// Select the central occupied display bin for ordinary native Auto Color neutralization.
fn median(histogram: &[u64; 256]) -> f32 {
    let total: u64 = histogram.iter().sum();
    let mut accumulated = 0;
    for (index, value) in histogram.iter().enumerate() {
        accumulated += value;
        if accumulated * 2 >= total {
            return index as f32 / 255.;
        }
    }
    0.5
}

/// The input black and white of each channel (0..=1) for Find Dark & Light Colors.
///
/// The image's darkest and lightest colours (the mean colours of the darkest and the lightest luma level, after the clip
/// share every algorithm leaves out) become neutral: each channel's ends lie on the straight line between the two. That
/// line is lengthened at each end until it holds the clipped ends of every channel, by one factor for all three, so no
/// channel is cut and both colours stay neutral. They keep a cast where an end would lie outside 0..=255 and stops
/// there, and where a channel has no such line: the lighter colour isn't the brighter one in it, or only barely, or the
/// clip leaves it a single level. Such a channel keeps its own ends, as the factor that fits it would leave the other
/// channels hardly stretched.
///
/// Derived from the one document measured in the reference application, within 2 levels there.
fn dark_light(surface: &Surface, area: Rect, histograms: &[[u64; 256]; 3], ctl: &Interrupt<'_>) -> Result<[(f32, f32); 3], Error> {
    // Per luma level: how many samples it has, and the sum of their colours.
    let mut lumas = [(0u64, [0u64; 3]); 256];
    each_sample(surface, area, ctl, |pixel| {
        let [red, green, blue] = pixel.map(u32::from);
        let luma = (299 * red + 587 * green + 114 * blue + 500) / 1000;
        if let Some((count, sums)) = lumas.get_mut(luma as usize) {
            *count += 1;
            for (sum, sample) in sums.iter_mut().zip(pixel) {
                *sum += u64::from(sample);
            }
        }
    })?;
    let own = histograms.map(|channel| clip_points(&channel));
    // The mean colour of the samples at a luma level, in levels.
    let colour = |luma: usize| {
        let (count, sums) = lumas.get(luma).copied().unwrap_or_default();
        (count > 0).then(|| sums.map(|sum| sum as f32 / count as f32))
    };
    // Colours of one brightness, or none: nothing to stretch, or only what the channels show by themselves.
    let ends = clip_bins(&lumas.map(|(count, _)| count)).and_then(|(low, high)| Some((colour(low)?, colour(high)?)));
    let Some((dark, light)) = ends else { return Ok(own.map(at_least_two_levels)) };
    // Whether a channel follows the line: neither factor that fits its range is above `MAX_FACTOR`.
    const MAX_FACTOR: f32 = 4.;
    let mut follows = [false; 3];
    let (mut below, mut above) = (1f32, 1f32);
    for (((follows, channel), dark), light) in follows.iter_mut().zip(histograms).zip(dark).zip(light) {
        let Some((black, white)) = clip_bins(channel).map(|(low, high)| (low as f32, high as f32)) else { continue };
        let gap = light - dark;
        if gap <= 0. {
            continue;
        }
        let (down, up) = ((light - black) / gap, (white - dark) / gap);
        *follows = down.max(up) <= MAX_FACTOR;
        if *follows {
            below = below.max(down);
            above = above.max(up);
        }
    }
    let mut ends = own;
    for (((end, follows), dark), light) in ends.iter_mut().zip(follows).zip(dark).zip(light) {
        if follows {
            let level = |v: f32| v.round().clamp(0., 255.) / 255.;
            *end = (level(light - below * (light - dark)), level(dark + above * (light - dark)));
        }
    }
    Ok(ends.map(at_least_two_levels))
}

/// Levels keeps the input white two levels above the input black; a narrower range is widened, inside 0..=1.
fn at_least_two_levels((black, white): (f32, f32)) -> (f32, f32) {
    let white = white.max(black + 2. / 255.).min(1.);
    (black.min(white - 2. / 255.), white)
}

/// Maximum source RGB chroma (`max - min`, in 0..=1) for a pixel to count as near-neutral when snapping midtones.
const SNAP_MAX_CHROMA: f64 = 0.15;
/// Source chroma scale for weighting near-neutral pixels toward true grays.
const SNAP_CHROMA_SIGMA: f64 = 0.05;
/// Stretched channel bounds: pixels near the clipped ends don't drive midtone gamma.
const SNAP_MIN_T: f64 = 0.02;
const SNAP_MAX_T: f64 = 0.98;
/// Stretched mean-luma window for midtone pixels.
const SNAP_MIN_MIDTONE: f64 = 0.15;
const SNAP_MAX_MIDTONE: f64 = 0.85;
/// Minimum accumulated weight before snapping; below this, keep identity gammas.
const SNAP_MIN_WEIGHT: f64 = 1e-6;

/// Accumulates near-neutral midtone pixels after stretching through per-channel `[in_black, in_white]`
/// endpoints (in 0..=1) to compute per-channel gammas that snap those midtones to neutral gray (#28044).
struct SnapMidtoneAccum {
    ends: [(f64, f64); 3],
    weight_sum: f64,
    weighted_t: [f64; 3],
}

impl SnapMidtoneAccum {
    fn new(ends: [(f32, f32); 3]) -> Option<Self> {
        let mut norm = [(0.0, 1.0); 3];
        for (dst, (black, white)) in norm.iter_mut().zip(ends) {
            let (b, w) = (f64::from(black), f64::from(white));
            if !b.is_finite() || !w.is_finite() || w - b <= 1e-3 {
                return None;
            }
            *dst = (b, w);
        }
        Some(Self { ends: norm, weight_sum: 0.0, weighted_t: [0.0; 3] })
    }

    fn push_rgb(&mut self, rgb: [f64; 3]) {
        let lo = rgb[0].min(rgb[1]).min(rgb[2]);
        let hi = rgb[0].max(rgb[1]).max(rgb[2]);
        let chroma = hi - lo;
        if chroma > SNAP_MAX_CHROMA {
            return;
        }
        let mut t = [0.0; 3];
        for ((dst, value), (black, white)) in t.iter_mut().zip(rgb).zip(self.ends) {
            let mapped = (value - black) / (white - black);
            if mapped <= SNAP_MIN_T || mapped >= SNAP_MAX_T {
                return;
            }
            *dst = mapped;
        }
        let avg_t = (t[0] + t[1] + t[2]) / 3.0;
        if !(SNAP_MIN_MIDTONE..=SNAP_MAX_MIDTONE).contains(&avg_t) {
            return;
        }
        let ratio = chroma / SNAP_CHROMA_SIGMA;
        let w_neutral = (-(ratio * ratio)).exp();
        let w_midtone = 4.0 * avg_t * (1.0 - avg_t);
        let weight = w_neutral * w_midtone;
        self.weight_sum += weight;
        for (sum, mapped) in self.weighted_t.iter_mut().zip(t) {
            *sum += weight * mapped;
        }
    }

    fn finish(&self, depth: SampleType) -> [f32; 3] {
        if self.weight_sum <= SNAP_MIN_WEIGHT {
            return [1.0; 3];
        }
        let mean_t = self.weighted_t.map(|sum| (sum / self.weight_sum).clamp(SNAP_MIN_T, SNAP_MAX_T));
        let target = ((mean_t[0] + mean_t[1] + mean_t[2]) / 3.0).clamp(SNAP_MIN_T, SNAP_MAX_T);
        let log_target = target.ln();
        if !log_target.is_finite() || log_target.abs() < 1e-9 {
            return [1.0; 3];
        }
        const MAX_GAMMA: f32 = 9.99;
        mean_t.map(|channel| {
            let gamma = (channel.ln() / log_target) as f32;
            if !gamma.is_finite() {
                return 1.0;
            }
            let gamma = gamma.clamp(0.1, MAX_GAMMA);
            let (channel, target) = (channel as f32, target as f32);
            if depth == SampleType::F32 || gamma <= 1.0 || super::levels_gamma(channel, gamma) >= target - 1e-6 {
                return gamma;
            }
            // The integer Levels toe softens the boost at the plain-power solution. Find the
            // gamma on the same curve Levels uses, up to the existing maximum.
            let (mut low, mut high) = (gamma, MAX_GAMMA);
            for _ in 0..24 {
                let mid = (low + high) * 0.5;
                if super::levels_gamma(channel, mid) < target {
                    low = mid;
                } else {
                    high = mid;
                }
            }
            (low + high) * 0.5
        })
    }
}

/// Computes per-channel gammas for Snap Neutral Midtones (#28044) over `surface` in `area`, given the
/// already-computed `[in_black, in_white]` endpoints (in 0..=1) for red, green and blue.
///
/// Near-neutral midtone pixels (source chroma `max - min <= 0.15`, stretched channels inside `(0.02, 0.98)`
/// with mean inside `[0.15, 0.85]`) are averaged with weight `exp(-(chroma / 0.05)^2) * 4 * m * (1 - m)`.
/// Each channel's gamma aims to map its weighted mean `t_c` to the neutral target `(t_r + t_g + t_b) / 3`
/// with the Levels curve for the surface depth: the shadow toe for integers and plain power for float.
/// Returns `[1.0; 3]` when there are no near-neutral midtone pixels or any channel's range is degenerate.
pub fn snap_neutral_midtones(surface: &Surface, area: Rect, ends: [(f32, f32); 3], ctl: &Interrupt<'_>) -> Result<[f32; 3], Error> {
    let Some(mut accum) = SnapMidtoneAccum::new(ends) else {
        ctl.check().map_err(|_| Error::Cancelled)?;
        return Ok([1.0; 3]);
    };
    each_sample(surface, area, ctl, |pixel| {
        accum.push_rgb(pixel.map(|v| f64::from(v) / 255.0));
    })?;
    Ok(accum.finish(surface.format().sample))
}

/// Computes per-channel gammas for Snap Neutral Midtones (#28044) over rendered RGBA pixels (in 0..=1),
/// skipping transparent or non-finite pixels. `depth` selects the Levels curve for the rendered document.
pub fn snap_neutral_midtones_rgba(pixels: &[[f32; 4]], ends: [(f32, f32); 3], depth: SampleType) -> [f32; 3] {
    let Some(mut accum) = SnapMidtoneAccum::new(ends) else {
        return [1.0; 3];
    };
    for px in pixels {
        if !px[3].is_finite() || px[3] <= 0.0 || !px[0].is_finite() || !px[1].is_finite() || !px[2].is_finite() {
            continue;
        }
        accum.push_rgb([f64::from(px[0].clamp(0.0, 1.0)), f64::from(px[1].clamp(0.0, 1.0)), f64::from(px[2].clamp(0.0, 1.0))]);
    }
    accum.finish(depth)
}

/// Returns three native Levels rows `[in_black, in_white, gamma]` in RGB order.
/// Uses the existing 256 display bins, ordinary alpha exclusion, sampled-grid
/// policy, 0.1% end clipping, and Auto Color median neutralization unchanged.
pub fn analyze(surface: &Surface, area: Rect, kind: Kind, ctl: &Interrupt<'_>) -> Result<[[f32; 3]; 3], Error> {
    analyze_with_snap(surface, area, kind, false, ctl)
}

/// Like [`analyze`], with optional Snap Neutral Midtones (#28044).
///
/// With `snap_neutral_midtones == false`, returns the exact same rows as [`analyze`].
/// With `snap_neutral_midtones == true`, [`Kind::Tone`] and [`Kind::DarkLight`] compute per-channel gammas
/// via [`snap_neutral_midtones`]; [`Kind::Contrast`] (Enhance Monochromatic Contrast) and [`Kind::Color`]
/// keep their existing results unchanged.
pub fn analyze_with_snap(surface: &Surface, area: Rect, kind: Kind, snap_neutral_midtones_on: bool, ctl: &Interrupt<'_>) -> Result<[[f32; 3]; 3], Error> {
    let histogram = histograms(surface, area, ctl)?;
    let mut rows = [[0., 1., 1.]; 3];
    if kind == Kind::Contrast {
        let mut combined = [0u64; 256];
        for channel in &histogram {
            for (sum, value) in combined.iter_mut().zip(channel) {
                *sum += value;
            }
        }
        let (black, white) = clip_points(&combined);
        rows.fill([black, white, 1.]);
    } else if kind == Kind::DarkLight {
        let ends = dark_light(surface, area, &histogram, ctl)?;
        let gammas = if snap_neutral_midtones_on { snap_neutral_midtones(surface, area, ends, ctl)? } else { [1.0; 3] };
        for ((row, (black, white)), gamma) in rows.iter_mut().zip(ends).zip(gammas) {
            *row = [black, white, gamma];
        }
    } else {
        let mut ends = [(0., 1.); 3];
        for ((row, end), channel) in rows.iter_mut().zip(&mut ends).zip(&histogram) {
            let (black, white) = clip_points(channel);
            *end = (black, white);
            *row = [black, white, 1.];
        }
        if kind == Kind::Color {
            let medians = histogram.map(|channel| median(&channel));
            let target = medians.iter().sum::<f32>() / 3.;
            for (row, median) in rows.iter_mut().zip(medians) {
                let [black, white, gamma] = row;
                let t = ((median - *black) / (*white - *black).max(1e-3)).clamp(0.02, 0.98);
                let want = ((target - *black) / (*white - *black).max(1e-3)).clamp(0.02, 0.98);
                *gamma = (t.ln() / want.ln()).clamp(0.1, 9.99);
            }
        } else if snap_neutral_midtones_on {
            let gammas = snap_neutral_midtones(surface, area, ends, ctl)?;
            for (row, gamma) in rows.iter_mut().zip(gammas) {
                row[2] = gamma;
            }
        }
    }
    ctl.check().map_err(|_| Error::Cancelled)?;
    Ok(rows)
}

/// Maximum HSV saturation of the highlight colour that [`auto_color`] still neutralises to white.
/// Above this, the highlight is a genuinely coloured light rather than a cast on white, so the channels
/// with a measured span share its brightest level as their white point to preserve its hue without
/// clipping. Channels without a measured span (flat channels) keep their own endpoints.
const AUTO_COLOR_MAX_HIGHLIGHT_SAT: f32 = 1.0 / 3.0;

/// Half-width, in stretched 8-bit luma bins around middle grey (128), of the midtone band that
/// [`auto_color`] averages to neutralise midtones.
const AUTO_COLOR_MIDTONE_RADIUS: usize = 12;

/// Input black, input white and gamma `[in_black, in_white, gamma]` for each RGB channel of Image › Auto Color (#30432).
///
/// 1. Starts from [`dark_light`] endpoints (0.1 % clip). If the highlight white point across channels with a
///    measured span is strongly saturated (`(max - min) / max > 1/3`), those channels share `max` as their white
///    point so a coloured highlight is stretched to full brightness without bleaching to white or clipping any
///    channel.
/// 2. When at least two channels have a measured span, collects opaque pixels strictly inside `(in_black, in_white)`
///    in every measured channel (gamma cannot move clipped endpoints), bins them by stretched luma over the measured
///    channels, and averages the occupied midtone band closest to middle grey (within [`AUTO_COLOR_MIDTONE_RADIUS`]
///    bins of 128, or at the nearest occupied distance when no interior pixels fall inside that window).
/// 3. Sets each measured channel's gamma to move its average stretched midtone onto the mean of the measured
///    channels; unmeasured (flat) channels keep gamma `1.0`.
pub fn auto_color(surface: &Surface, area: Rect, ctl: &Interrupt<'_>) -> Result<[[f32; 3]; 3], Error> {
    let histogram = histograms(surface, area, ctl)?;
    let mut ends = dark_light(surface, area, &histogram, ctl)?;
    let measured = histogram.map(|channel| clip_bins(&channel).is_some());
    let (mut w_min, mut w_max) = (f32::INFINITY, 0.0f32);
    for ((_, white), has_span) in ends.into_iter().zip(measured) {
        if has_span {
            w_min = w_min.min(white);
            w_max = w_max.max(white);
        }
    }
    if w_min.is_finite() && w_max > 0.0 && (w_max - w_min) / w_max > AUTO_COLOR_MAX_HIGHLIGHT_SAT {
        for (end, has_span) in ends.iter_mut().zip(measured) {
            if has_span {
                *end = at_least_two_levels((end.0, w_max));
            }
        }
    }
    let mut rows = ends.map(|(black, white)| [black, white, 1.0]);
    let measured_count = measured.into_iter().filter(|&has_span| has_span).count();
    let luma_weight: f64 = LUMA.into_iter().zip(measured).filter(|(_, has_span)| *has_span).map(|(weight, _)| weight).sum();
    if measured_count >= 2 && luma_weight > 0.0 {
        let mut bins = [(0u64, [0.0f64; 3]); 256];
        each_sample(surface, area, ctl, |pixel| {
            let mut t = [0.0f32; 3];
            for (((dst, sample), (black, white)), has_span) in t.iter_mut().zip(pixel).zip(ends).zip(measured) {
                if !has_span {
                    continue;
                }
                let span = white - black;
                if span <= 0.0 {
                    return;
                }
                let v = (f32::from(sample) / 255.0 - black) / span;
                if v <= 1e-4 || v >= 1.0 - 1e-4 {
                    return;
                }
                *dst = v;
            }
            let luma_num: f64 = LUMA.into_iter().zip(t).zip(measured).filter(|(_, has_span)| *has_span).map(|((weight, v), _)| weight * f64::from(v)).sum();
            let luma = (luma_num / luma_weight).clamp(0.0, 1.0);
            let bin = (luma * 255.0).round() as usize;
            if let Some((count, sums)) = bins.get_mut(bin) {
                *count += 1;
                for ((sum, v), has_span) in sums.iter_mut().zip(t).zip(measured) {
                    if has_span {
                        *sum += f64::from(v);
                    }
                }
            }
        })?;
        if let Some(min_dist) = bins.iter().enumerate().filter(|(_, (count, _))| *count > 0).map(|(bin, _)| bin.abs_diff(128)).min() {
            let radius = min_dist.max(AUTO_COLOR_MIDTONE_RADIUS);
            let (mut total, mut sums) = (0u64, [0.0f64; 3]);
            for (bin, (count, bin_sums)) in bins.iter().enumerate() {
                if *count > 0 && bin.abs_diff(128) <= radius {
                    total += *count;
                    for (sum, v) in sums.iter_mut().zip(bin_sums) {
                        *sum += *v;
                    }
                }
            }
            if total > 0 {
                let mid = sums.map(|s| (s / total as f64).clamp(0.02, 0.98));
                let target_sum: f64 = mid.into_iter().zip(measured).filter(|(_, has_span)| *has_span).map(|(value, _)| value).sum();
                let target = (target_sum / measured_count as f64).clamp(0.02, 0.98);
                for ((row, value), has_span) in rows.iter_mut().zip(mid).zip(measured) {
                    if has_span {
                        row[2] = (value.ln() / target.ln()).clamp(0.1, 9.99) as f32;
                    }
                }
            }
        }
    }
    ctl.check().map_err(|_| Error::Cancelled)?;
    Ok(rows)
}

#[cfg(test)]
#[path = "levels_auto_brightness_contrast_tests.rs"]
mod levels_auto_brightness_contrast_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    #[test]
    /// Pin native per-channel, combined-contrast and color-neutralization policies against known histogram samples.
    fn known_native_bins_keep_tone_contrast_and_color_policy_at_every_depth() {
        for sample in SampleType::ALL {
            let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
            surface.write_region(Rect::new(0, 0, 3, 1), &[0.2, 0.3, 0.4, 1., 0.4, 0.5, 0.6, 1., 0.6, 0.7, 0.8, 1.]);
            let tone = analyze(&surface, Rect::new(0, 0, 3, 1), Kind::Tone, &Interrupt::NONE).unwrap();
            let contrast = analyze(&surface, Rect::new(0, 0, 3, 1), Kind::Contrast, &Interrupt::NONE).unwrap();
            assert_eq!(tone[0], [51. / 255., 153. / 255., 1.]);
            assert_eq!(contrast, [[51. / 255., 204. / 255., 1.]; 3]);
            let color = analyze(&surface, Rect::new(0, 0, 3, 1), Kind::Color, &Interrupt::NONE).unwrap();
            assert!(color[0][2] > 1. && color[2][2] < 1.);
        }
    }
    #[test]
    /// The contrast ends leave out the asked share at each end, count the given histograms together, and keep
    /// Levels' two-level gap; nothing to stretch is `None`.
    fn contrast_ends_follow_the_clip_shares_and_the_pooled_histograms() {
        let mut red = [0u32; 256];
        (red[10], red[60], red[200], red[250]) = (10, 495, 495, 10);
        let mut blue = [0u32; 256];
        (blue[30], blue[220]) = (500, 500);
        // 1 % of the red samples lies at each stray end: a 0.1 % clip keeps them, a 2 % clip leaves them out.
        assert_eq!(contrast_ends(&[red], [0.001; 2]), Some((10., 250.)));
        assert_eq!(contrast_ends(&[red], [0.02; 2]), Some((60., 200.)));
        assert_eq!(contrast_ends(&[red], [0.02, 0.001]), Some((60., 250.)), "each end has its own share");
        assert_eq!(contrast_ends(&[red, blue], [0.02; 2]), Some((30., 220.)), "together the strays are under 2 %, blue's ends are not");
        let mut narrow = [0u32; 256];
        (narrow[100], narrow[101]) = (5, 5);
        let (black, white) = contrast_ends(&[narrow], [0.001; 2]).unwrap();
        assert!(white - black >= 2., "{black}..{white}");
        let mut flat = [0u32; 256];
        flat[100] = 10;
        assert_eq!(contrast_ends(&[flat], [0.001; 2]), None);
        assert_eq!(contrast_ends(&[[0; 256]], [0.001; 2]), None);
    }
    #[test]
    /// Verify transparent/empty inputs and hostile geometry remain bounded and cancellation returns a controlled
    /// error.
    fn transparent_empty_hostile_and_cancelled_analysis_are_bounded() {
        let surface = Surface::new(PixelFormat::RGBA8);
        assert_eq!(analyze(&surface, Rect::new(0, 0, 2, 2), Kind::Tone, &Interrupt::NONE).unwrap(), [[0., 1., 1.]; 3]);
        assert!(matches!(analyze(&surface, Rect::new(2, 0, 1, 1), Kind::Tone, &Interrupt::NONE), Err(Error::InvalidGeometry)));
        assert!(matches!(analyze(&surface, Rect::new(i32::MIN, 0, i32::MAX, 1), Kind::Tone, &Interrupt::NONE), Err(Error::InvalidGeometry)));
        // One pixel near the signed-coordinate edge must fail before native
        // tile bounds can overflow; this does not require a large allocation.
        assert!(matches!(analyze(&surface, Rect::new(i32::MAX - 1, 0, i32::MAX, 1), Kind::Tone, &Interrupt::NONE), Err(Error::InvalidGeometry)));
        assert!(matches!(analyze(&surface, Rect::new(0, 0, 20_000_000, 1), Kind::Tone, &Interrupt::NONE), Err(Error::WorkspaceLimit)));
        assert!(matches!(analyze(&surface, Rect::new(0, 0, 1, 1), Kind::Tone, &Interrupt::cancel_only(&|| true)), Err(Error::Cancelled)));
    }

    #[test]
    /// Flat channels that fall back to identity must not supply `1.0` to the shared-white highlight rule.
    fn auto_color_ignores_flat_channel_identity_fallback_in_highlight_rule() {
        let area = Rect::new(0, 0, 2, 1);
        let mut surface = Surface::new(PixelFormat::RGBA8);
        surface.write_region(area, &[20.0 / 255.0, 0.0, 0.0, 1.0, 150.0 / 255.0, 0.0, 0.0, 1.0]);
        let rows = auto_color(&surface, area, &Interrupt::NONE).unwrap();
        let [r_black, r_white, r_gamma] = rows[0];
        let mapped_150 = (((150.0 / 255.0 - r_black) / (r_white - r_black)).clamp(0.0, 1.0).powf(1.0 / r_gamma) * 255.0).round() as i32;
        assert_eq!(mapped_150, 255, "red 150 should map to 255, got rows {rows:?}");
        assert_eq!(rows[1], [0.0, 1.0, 1.0], "flat green channel stays identity");
        assert_eq!(rows[2], [0.0, 1.0, 1.0], "flat blue channel stays identity");

        // When two channels have measured spans and one is flat, the shared-white rule applies only to measured channels.
        let mut two_measured = Surface::new(PixelFormat::RGBA8);
        two_measured.write_region(area, &[20.0 / 255.0, 20.0 / 255.0, 200.0 / 255.0, 1.0, 150.0 / 255.0, 80.0 / 255.0, 200.0 / 255.0, 1.0]);
        let rows = auto_color(&two_measured, area, &Interrupt::NONE).unwrap();
        assert!((rows[0][1] - 150.0 / 255.0).abs() < 1e-4, "red white stays at 150/255: {rows:?}");
        assert!((rows[1][1] - 150.0 / 255.0).abs() < 1e-4, "green shares red white 150/255: {rows:?}");
        assert_eq!(rows[2], [0.0, 1.0, 1.0], "flat blue channel stays identity: {rows:?}");
    }

    #[test]
    /// An unmeasured flat channel (e.g. blue at 0 or 255) must not drop pixels from the midtone step or pull the target mean.
    fn auto_color_midtone_step_ignores_unmeasured_flat_channel() {
        let area = Rect::new(0, 0, 3, 1);
        let make = |flat_blue: u8| {
            let b = f32::from(flat_blue) / 255.0;
            let mut surface = Surface::new(PixelFormat::RGBA8);
            surface.write_region(area, &[20.0 / 255.0, 20.0 / 255.0, b, 1.0, 140.0 / 255.0, 80.0 / 255.0, b, 1.0, 220.0 / 255.0, 220.0 / 255.0, b, 1.0]);
            auto_color(&surface, area, &Interrupt::NONE).unwrap()
        };

        let rows_zero = make(0);
        assert!(rows_zero[0][2] < 0.9, "red midtone should darken toward shared mean: {rows_zero:?}");
        assert!(rows_zero[1][2] > 1.1, "green midtone should brighten toward shared mean: {rows_zero:?}");
        assert_eq!(rows_zero[2], [0.0, 1.0, 1.0], "flat blue channel keeps identity and gamma 1: {rows_zero:?}");

        let apply = |sample: f32, [black, white, gamma]: [f32; 3]| ((sample - black) / (white - black)).clamp(0.0, 1.0).powf(1.0 / gamma);
        let mapped_r = apply(140.0 / 255.0, rows_zero[0]);
        let mapped_g = apply(80.0 / 255.0, rows_zero[1]);
        assert!((mapped_r - mapped_g).abs() < 1e-3, "varying channels should neutralise to the same midtone: r={mapped_r}, g={mapped_g}");

        // Result must not jump when the flat channel sits at a mid value or at 255 instead of 0.
        assert_eq!(rows_zero, make(100), "midtone correction should be invariant to flat channel value 0 vs 100");
        assert_eq!(rows_zero, make(255), "midtone correction should be invariant to flat channel value 0 vs 255");
    }
}

#[cfg(test)]
#[path = "auto_dark_light_tests.rs"]
mod auto_dark_light_tests;

#[cfg(test)]
#[path = "auto_snap_neutral_tests.rs"]
mod auto_snap_neutral_tests;
