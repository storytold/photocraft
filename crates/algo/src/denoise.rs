//! Reduce Noise: edge-preserving luminance smoothing, chroma smoothing guided
//! by the luminance, and optional detail sharpening.
//!
//! Smoothing uses the guided filter (He, Sun & Tang, "Guided Image
//! Filtering", ECCV 2010): O(1) per pixel whatever the radius, and edge-aware
//! because the local linear model follows the guide's variance.

use photocraft_color::ColorMode;
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde::{Deserialize, Serialize};

use crate::Ctx;
use crate::fxutil::{MAXC, box_blur_n, rgba, set_rgba};
use crate::image::Image;

pub(crate) struct DenoiseSpec {
    pub strength: f32,
    pub preserve: f32,
    pub color: f32,
    pub sharpen: f32,
    pub jpeg: bool,
    pub channels: NoiseChannels,
}

impl DenoiseSpec {
    /// The settings of Reduce Noise; `None` for another filter.
    pub(crate) fn of(params: &crate::FilterParams) -> Option<Self> {
        let crate::FilterParams::ReduceNoise { strength, preserve_details, reduce_color_noise, sharpen_details, remove_jpeg_artifact, channels } = params
        else {
            return None;
        };
        Some(Self {
            strength: *strength,
            preserve: *preserve_details,
            color: *reduce_color_noise,
            sharpen: *sharpen_details,
            jpeg: *remove_jpeg_artifact,
            channels: *channels,
        })
    }
}

/// What Reduce Noise does to one colour channel on its own (#30161): Strength 0–10 and Preserve Details 0–100 %.
/// Strength 0 leaves the channel alone.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelNoise {
    pub strength: f32,
    pub preserve_details: f32,
}

impl ChannelNoise {
    const OFF: Self = Self { strength: 0.0, preserve_details: 60.0 };
}

impl Default for ChannelNoise {
    fn default() -> Self {
        Self::OFF
    }
}

/// [`ChannelNoise`] for the channels of each colour mode, in the document's order. A document uses those of its own mode;
/// the other modes have none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NoiseChannels {
    /// Red, green, blue.
    pub rgb: [ChannelNoise; 3],
    /// Lightness, a, b.
    pub lab: [ChannelNoise; 3],
    /// Cyan, magenta, yellow, black.
    pub cmyk: [ChannelNoise; 4],
}

impl NoiseChannels {
    /// No channel is smoothed on its own.
    pub const NONE: Self = Self { rgb: [ChannelNoise::OFF; 3], lab: [ChannelNoise::OFF; 3], cmyk: [ChannelNoise::OFF; 4] };

    fn of(&self, mode: ColorMode) -> &[ChannelNoise] {
        match mode {
            ColorMode::Rgb => &self.rgb,
            ColorMode::Lab => &self.lab,
            ColorMode::Cmyk => &self.cmyk,
            _ => &[],
        }
    }

    /// Whether a channel of any mode is smoothed on its own.
    pub(crate) fn any(&self) -> bool {
        self.rgb.iter().chain(&self.lab).chain(&self.cmyk).any(|channel| channel.strength > 0.0)
    }
}

const MAX_LUMA_R: usize = 5;
const MAX_CHROMA_R: usize = 9;
/// Passes of Sharpen Details; each reads one pixel further.
const SHARPEN_PASSES: usize = 3;
/// Pixels Remove JPEG Artifact reads around each one.
const BLOCKS_R: usize = 8;

/// The blocks of a JPEG file are this wide and high.
const BLOCK: i32 = 8;
/// Remove JPEG Artifact spreads a step in luma at the border of a block completely up to this size, and not at all from
/// twice the size on, where it belongs to the picture.
const BLOCK_STEP: f32 = 12.0 / 255.0;
/// How much of such a step the pixels on either side take, from the border on.
const BLOCK_SPREAD: [f32; 4] = [0.5, 0.375, 0.25, 0.125];
/// A neighbour whose luma differs by this much is on the other side of an edge. Across the border of a block, a step
/// that [`is_edge_step`] is one already.
const SAME_AREA: f32 = 45.0 / 255.0;

/// Pixels read beyond an output tile (two box passes per guided filter, the neighbours that [`quietest_steps`] and
/// [`cross_gradients`] look at, sharpening and the borders of blocks).
/// The channels smoothed on their own read the result of the other settings around them as well.
pub(crate) fn reach(channels: &NoiseChannels) -> f32 {
    let alone = if channels.any() { 2 * MAX_LUMA_R } else { 0 };
    (2 * MAX_LUMA_R + 1 + 2 * MAX_CHROMA_R + SHARPEN_PASSES + BLOCKS_R + alone) as f32
}

/// Whether the step between two pixels beside each other is an edge of the picture: twice [`BLOCK_STEP`] or more. The
/// margin, far below one 16-bit level, keeps a step of just that size from falling short of it by rounding.
fn is_edge_step(a: f32, b: f32) -> bool {
    (a - b).abs() >= 2.0 * BLOCK_STEP - 1e-6
}

/// Spreads the step between the pixels before `behind` and those from there on, `stride` apart, of which `before` and `after`
/// exist. Only what the step has on top of the slopes beside it counts, so a smooth ramp stays, and never more than the step
/// itself: an edge one pixel further on is steep too, but there is nothing to spread. The [`BLOCK_STEP`] limits go by the
/// whole step, so a soft edge with steep sides is not taken for a small one. On each side the spreading stops at the first
/// pair of neighbours whose step [`is_edge_step`], so the pixels beyond an edge beside the border stay.
fn spread_step(luma: &mut [f32], behind: usize, stride: usize, before: usize, after: usize) {
    if before < 2 || after < 2 {
        return;
    }
    let ahead = |i: usize| behind - (i + 1) * stride;
    let from = |i: usize| behind + i * stride;
    let [p0, p1, q0, q1] = [ahead(0), ahead(1), behind, behind + stride].map(|at| luma[at]);
    let whole = q0 - p0;
    let extra = (whole - ((p0 - p1) + (q1 - q0)) / 2.0).clamp(whole.min(0.0), whole.max(0.0));
    let step = extra.signum() * extra.abs().min((2.0 * BLOCK_STEP - whole.abs()).max(0.0));
    let up_to_edge =
        |count: usize, at: &dyn Fn(usize) -> usize| (1..count.min(BLOCK_SPREAD.len())).find(|&i| is_edge_step(luma[at(i)], luma[at(i - 1)])).unwrap_or(count);
    let (before, after) = (up_to_edge(before, &ahead), up_to_edge(after, &from));
    for (i, share) in BLOCK_SPREAD.into_iter().enumerate() {
        if i < before {
            luma[ahead(i)] += step * share;
        }
        if i < after {
            luma[from(i)] -= step * share;
        }
    }
}

/// Which of the three rows or columns around the pixel at `at`, counted in the document, lies beyond a border of blocks.
fn across_border(at: i32) -> Option<usize> {
    match at.rem_euclid(BLOCK) {
        0 => Some(0),
        7 => Some(2),
        _ => None,
    }
}

/// The value halfway between the one at `at` and the mean of its 3 x 3 pixels of about the same luma. `across_row` and
/// `across_column` are those of the 3 x 3 pixels beyond a border of blocks: one of them does not count where the step at
/// that border is an edge.
fn soften_within_area(luma: &[f32], at: usize, width: usize, across_row: Option<usize>, across_column: Option<usize>) -> f32 {
    let own = luma[at];
    let (mut sum, mut weights) = (0.0, 0.0);
    for (i, row) in [at - width, at, at + width].into_iter().enumerate() {
        for (j, v) in luma[row - 1..=row + 1].iter().enumerate() {
            // `luma[row]` and `luma[at - 1 + j]` are the pixels on this side of a border from `v`.
            if across_column == Some(j) && is_edge_step(*v, luma[row]) || across_row == Some(i) && is_edge_step(*v, luma[at - 1 + j]) {
                continue;
            }
            let weight = (1.0 - ((v - own) / SAME_AREA).powi(2)).max(0.0);
            sum += weight * v;
            weights += weight;
        }
    }
    (own + sum / weights) / 2.0
}

/// Remove JPEG Artifact: makes the borders of the 8 x 8 blocks weaker, which are counted from the document's corner, and
/// keeps edges. `luma` holds the pixels of `win`.
fn remove_blocks(luma: &mut [f32], win: Rect) {
    let (w, h) = (win.width() as usize, win.height() as usize);
    let borders = |from: i32, to: i32| (from..to).filter(|at| at.rem_euclid(BLOCK) == 0).map(move |at| (at - from) as usize);
    for row in luma.chunks_exact_mut(w) {
        for x in borders(win.x0, win.x1) {
            spread_step(row, x, 1, x, w - x);
        }
    }
    for y in borders(win.y0, win.y1) {
        for x in 0..w {
            spread_step(luma, y * w + x, w, y, h - y);
        }
    }
    let spread = luma.to_vec();
    for y in 1..h.saturating_sub(1) {
        let across_row = across_border(win.y0 + y as i32);
        for x in 1..w.saturating_sub(1) {
            let across_column = across_border(win.x0 + x as i32);
            if across_row.is_some() || across_column.is_some() {
                luma[y * w + x] = soften_within_area(&spread, y * w + x, w, across_row, across_column);
            }
        }
    }
}

/// Sharpen Details, `amount` 0 to 1: each pass adds a share of the difference from the mean of the four neighbours.
/// The passes and the share are fitted to the noise, lines, dots and edges measured for #31741 at 10 to 100 %. The
/// effect is proportional to the contrast, so a stronger line stays stronger than a fainter one until black or white
/// cuts it off. Neighbours count by their `alpha`, so this step draws no rim from the hidden colour of transparent pixels.
fn sharpen_luma(luma: &mut [f32], alpha: Option<&[f32]>, w: usize, h: usize, amount: f32) {
    let share = 0.95 * amount.powf(2.2);
    let mut before = vec![0.0f32; luma.len()];
    for _ in 0..SHARPEN_PASSES {
        before.copy_from_slice(luma);
        for (y, row) in luma.chunks_exact_mut(w).enumerate() {
            let (here, above, below) = (y * w, y.saturating_sub(1) * w, (y + 1).min(h - 1) * w);
            for (x, v) in row.iter_mut().enumerate() {
                let middle = before[here + x];
                let weight = |at: usize| alpha.map_or(1.0, |a| a[at]);
                if weight(here + x) <= 0.0 {
                    continue;
                }
                let (mut sum, mut weights) = (0.0, 0.0);
                for at in [above + x, below + x, here + x.saturating_sub(1), here + (x + 1).min(w - 1)] {
                    let k = weight(at);
                    if k > 0.0 {
                        sum += k * (middle - before[at]);
                        weights += k;
                    }
                }
                if weights > 0.0 {
                    *v += share * sum / weights;
                }
            }
        }
    }
}

/// Shared first and second moments of a guide (two filtered channels).
fn guide_moments(g: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut moments = Vec::with_capacity(g.len() * 2);
    for &v in g {
        moments.extend_from_slice(&[v, v * v]);
    }
    box_blur_n(&mut moments, w, h, 2, r);
    moments
}

/// Local deviations, in levels, between which the extra smoothing of [`luma_fit`] fades out.
const SPECK_DEVIATION: f32 = 24.0;
const LINE_DEVIATION: f32 = 30.0;

/// Shares of the local variation that steps between neighbours account for, between which the extra smoothing of
/// [`luma_fit`] fades in: noise from pixel to pixel is about 1, a straight edge or line about 0.
const EDGE_SCATTER: f32 = 0.3;
const NOISE_SCATTER: f32 = 0.6;

/// The same for the gradients of [`cross_gradients`]: noise from pixel to pixel is above 0.07 in nearly every window, a
/// straight edge or line at any angle mostly below 0.03.
const EDGE_GRADIENT: f32 = 0.03;
const NOISE_GRADIENT: f32 = 0.07;

/// For each window of radius `r`, half the mean squared step between neighbours in the direction where that is
/// smallest: across, down or along a diagonal. Noise steps in every direction, but an edge or line that runs one of
/// these ways has one along which nothing changes; [`cross_gradients`] covers the angles between. A pair counts by the
/// product of its `alpha`.
fn quietest_steps(g: &[f32], alpha: Option<&[f32]>, w: usize, h: usize, r: usize) -> Vec<f32> {
    let weight = |at: usize| alpha.map_or(1.0, |a| if a[at] > 0.0 { a[at].min(1.0) } else { 0.0 });
    // A window without any pair has no variation either.
    let mut quietest = vec![f32::MAX; g.len()];
    let mut pairs = vec![0.0f32; g.len() * 2];
    for (dx, dy) in [(1isize, 0usize), (0, 1), (1, 1), (-1, 1)] {
        pairs.fill(0.0);
        for (i, pair) in pairs.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let (x, y) = ((i % w).checked_add_signed(dx).filter(|&x| x < w), i / w + dy);
            let Some(x) = x.filter(|_| y < h) else { continue };
            let next = y * w + x;
            let k = weight(i) * weight(next);
            *pair = [k, k * (g[next] - g[i]).powi(2)];
        }
        box_blur_n(&mut pairs, w, h, 2, r);
        for (steps, pair) in quietest.iter_mut().zip(pairs.as_chunks::<2>().0) {
            if pair[0] > 1e-6 {
                *steps = steps.min(pair[1] / pair[0] / 2.0);
            }
        }
    }
    quietest
}

/// For each window of radius `r`, the mean squared gradient across the direction in which the gradients mostly point
/// (the smaller eigenvalue of the structure tensor). Noise has gradients in every direction, but those of a straight
/// edge or line, at any angle, are nearly parallel. A pixel has a gradient (Sobel) where its whole 3 x 3 lies in the
/// buffer and is covered, and it counts by the least `alpha` there; a window without any sets no limit.
fn cross_gradients(g: &[f32], alpha: Option<&[f32]>, w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut tensor = vec![0.0f32; g.len() * 4];
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            let at = y * w + x;
            let (up, down) = (at - w, at + w);
            let k = alpha
                .map_or(1.0, |a| [up, at, down].into_iter().flat_map(|mid| &a[mid - 1..=mid + 1]).fold(1.0f32, |k, &a| if a > 0.0 { k.min(a) } else { 0.0 }));
            if k <= 0.0 {
                continue;
            }
            let gx = (g[up + 1] - g[up - 1] + 2.0 * (g[at + 1] - g[at - 1]) + g[down + 1] - g[down - 1]) / 8.0;
            let gy = (g[down - 1] - g[up - 1] + 2.0 * (g[down] - g[up]) + g[down + 1] - g[up + 1]) / 8.0;
            tensor[at * 4..at * 4 + 4].copy_from_slice(&[k, k * gx * gx, k * gy * gy, k * gx * gy]);
        }
    }
    box_blur_n(&mut tensor, w, h, 4, r);
    tensor
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[k, xx, yy, xy]| if k > 1e-6 { ((xx + yy - (xx - yy).hypot(2.0 * xy)) / 2.0 / k).max(0.0) } else { f32::MAX })
        .collect()
}

/// The two measures of scatter in each window: [`quietest_steps`] and [`cross_gradients`].
fn scatter_measures(g: &[f32], alpha: Option<&[f32]>, w: usize, h: usize, r: usize) -> Vec<(f32, f32)> {
    quietest_steps(g, alpha, w, h, r).into_iter().zip(cross_gradients(g, alpha, w, h, r)).collect()
}

/// How much of the extra smoothing a window gets, from its [`scatter_measures`] and variance: all of it where the
/// variation is scattered noise, none where it is one coherent edge or line. Both measures have to find noise.
fn scatter((steps, gradient): (f32, f32), variance: f32) -> f32 {
    let variance = variance.max(1e-12);
    let steps = crate::fxutil::smoothstep(EDGE_SCATTER, NOISE_SCATTER, steps / variance);
    steps.min(crate::fxutil::smoothstep(EDGE_GRADIENT, NOISE_GRADIENT, gradient / variance))
}

/// Slope and offset of the self-guided fit in a window of this `mean` and variance (`covariance` of the guide
/// with itself). `boost` (0 to 1) raises the noise allowance in flat regions.
fn luma_fit(mean: f32, covariance: f32, eps: f32, boost: f32) -> [f32; 2] {
    let variance = covariance.max(0.0);
    let mut denominator = variance + eps;
    if boost > 0.0 {
        // Fit to #30177: at full boost keep at most a third of the local variation.
        // A deviation of 24 levels still includes isolated specks. By 30 (a thin line
        // on grey) leave the edge response alone.
        let speck_variance = (SPECK_DEVIATION / 255.0).powi(2);
        let line_variance = (LINE_DEVIATION / 255.0).powi(2);
        if variance < line_variance {
            let edge = crate::fxutil::smoothstep(speck_variance, line_variance, variance);
            denominator += 2.0 * variance * boost * (1.0 - edge);
        }
    }
    // Keep the original unclamped numerator, including roundoff below zero.
    let a = covariance / denominator;
    [a, mean - a * mean]
}

/// Self-guided luminance: mean(p) = mean(g), mean(g*p) = mean(g*g).
/// `boost` is that of [`luma_fit`].
fn guided_luma(g: &[f32], w: usize, h: usize, r: usize, eps: f32, boost: f32) -> Vec<f32> {
    let mut ab = guide_moments(g, w, h, r);
    let measures = (boost > 0.0).then(|| scatter_measures(g, None, w, h, r));
    for (i, pair) in ab.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let mean = pair[0];
        let variance = pair[1] - mean * mean;
        let boost = measures.as_ref().map_or(0.0, |measures| boost * scatter(measures[i], variance));
        *pair = luma_fit(mean, variance, eps, boost);
    }
    box_blur_n(&mut ab, w, h, 2, r);
    g.iter().zip(ab.as_chunks::<2>().0.iter()).map(|(&v, pair)| pair[0] * v + pair[1]).collect()
}

/// What the stronger smoothing adds to each pixel of a layer with transparency: the change of a self-guided
/// filter with `boost`, mixed in by `strong`, less the change of the one without, mixed in by `mix`. Both filters
/// count pixels by their `alpha`, so the hidden colour of transparent pixels adds no dark rim. Transparent pixels
/// get nothing.
fn covered_boost(g: &[f32], alpha: &[f32], (w, h, r): (usize, usize, usize), eps: f32, boost: f32, (mix, strong): (f32, f32)) -> Vec<f32> {
    let mut moments = Vec::with_capacity(g.len() * 3);
    for (&v, &a) in g.iter().zip(alpha) {
        let a = if a > 0.0 { a.min(1.0) } else { 0.0 };
        moments.extend_from_slice(&[a, a * v, a * v * v]);
    }
    box_blur_n(&mut moments, w, h, 3, r);
    let measures = scatter_measures(g, Some(alpha), w, h, r);
    let mut ab = Vec::with_capacity(g.len() * 2);
    for (m, &measures) in moments.as_chunks::<3>().0.iter().zip(&measures) {
        // A window without coverage keeps the pixel, with or without the boost.
        let [plain, boosted] = if m[0] > 1e-6 {
            let mean = m[1] / m[0];
            let variance = (m[2] / m[0] - mean * mean).max(0.0);
            [0.0, boost * scatter(measures, variance)].map(|boost| luma_fit(mean, variance, eps, boost))
        } else {
            [[1.0, 0.0]; 2]
        };
        ab.extend_from_slice(&[strong * boosted[0] - mix * plain[0], strong * boosted[1] - mix * plain[1]]);
    }
    box_blur_n(&mut ab, w, h, 2, r);
    g.iter()
        .zip(alpha)
        .zip(ab.as_chunks::<2>().0.iter())
        .map(|((&v, &a), pair)| if a > 0.0 { pair[0] * v + pair[1] - (strong - mix) * v } else { 0.0 })
        .collect()
}

/// Chroma planes share the cleaned guide's mean and regularised variance.
/// Two guide channels plus two moments and two coefficients per chroma plane:
/// ten filtered channels, versus twelve for two independent guided filters.
fn guided_chroma(g: &[f32], planes: [&mut [f32]; 2], w: usize, h: usize, r: usize, eps: f32, amount: f32) {
    let mut stats = guide_moments(g, w, h, r);
    for pair in stats.as_chunks_mut::<2>().0.iter_mut() {
        pair[1] = (pair[1] - pair[0] * pair[0]).max(0.0) + eps;
    }
    for plane in planes {
        let mut ab = Vec::with_capacity(g.len() * 2);
        for (&guide, &p) in g.iter().zip(plane.iter()) {
            ab.extend_from_slice(&[p, guide * p]);
        }
        box_blur_n(&mut ab, w, h, 2, r);
        for (pair, guide) in ab.as_chunks_mut::<2>().0.iter_mut().zip(stats.as_chunks::<2>().0.iter()) {
            let mean = pair[0];
            let a = (pair[1] - guide[0] * mean) / guide[1];
            pair[0] = a;
            pair[1] = mean - a * guide[0];
        }
        box_blur_n(&mut ab, w, h, 2, r);
        for ((v, &guide), pair) in plane.iter_mut().zip(g).zip(ab.as_chunks::<2>().0.iter()) {
            let filtered = pair[0] * guide + pair[1];
            *v += (filtered - *v) * amount;
        }
    }
}

/// The noise, as a deviation between 0 and 1, that Strength 10 takes out of a channel at the default Preserve Details.
/// Measured for #30161: with Red alone at 10 the brightness noise of a test image drops from 17.5 to 15.7 levels, about what is
/// left of it with no noise in red at all, while a dark speck keeps more than half of its contrast.
const CHANNEL_DEVIATION: f32 = 0.2;
/// What the default Preserve Details (60 %) leaves of the smoothing, as [`reduce_overall`] counts it.
const DEFAULT_KEPT: f32 = 1.05 - 0.6;

/// Smooths one colour channel on its own, edge-preserving as the luminance is. Pixels count by their `alpha`, so the hidden
/// colour of transparent ones adds no rim, and those stay as they are.
fn smooth_channel(plane: &mut [f32], alpha: Option<&[f32]>, (w, h): (usize, usize), noise: ChannelNoise) {
    let strength = noise.strength.clamp(0.0, 10.0);
    let s = strength / 10.0;
    let keep = noise.preserve_details.clamp(0.0, 100.0) / 100.0;
    // Above 0 also for a Strength whose square is too small for a number: a flat window would divide 0 by 0.
    let eps = ((CHANNEL_DEVIATION * s).powi(2) * (1.05 - keep) / DEFAULT_KEPT).max(f32::MIN_POSITIVE);
    let r = ((1.0 + strength * 0.4).round() as usize).min(MAX_LUMA_R);
    let cover = |at: usize| alpha.map_or(1.0, |a| if a[at] > 0.0 { a[at].min(1.0) } else { 0.0 });
    let mut moments = Vec::with_capacity(plane.len() * 3);
    for (i, &v) in plane.iter().enumerate() {
        let k = cover(i);
        moments.extend_from_slice(&[k, k * v, k * v * v]);
    }
    box_blur_n(&mut moments, w, h, 3, r);
    let mut ab = Vec::with_capacity(plane.len() * 2);
    for &[k, sum, squares] in moments.as_chunks::<3>().0 {
        // A window without coverage keeps the pixel.
        ab.extend_from_slice(&if k > 1e-6 {
            let mean = sum / k;
            luma_fit(mean, (squares / k - mean * mean).max(0.0), eps, 0.0)
        } else {
            [1.0, 0.0]
        });
    }
    box_blur_n(&mut ab, w, h, 2, r);
    let mix = s.sqrt();
    for (i, (v, pair)) in plane.iter_mut().zip(ab.as_chunks::<2>().0).enumerate() {
        if cover(i) > 0.0 {
            *v += (pair[0] * *v + pair[1] - *v) * mix;
        }
    }
}

/// Reduce Noise: the settings for the whole image, then each colour channel of the document's mode that has a Strength of its
/// own, from the result. Which comes first was not measured (#30161).
pub(crate) fn reduce_noise(src: &Image, out: Rect, ctx: &Ctx, spec: &DenoiseSpec) -> Vec<f32> {
    let channels = spec.channels.of(ctx.mode);
    if channels.iter().all(|channel| channel.strength <= 0.0) {
        return reduce_overall(src, out, ctx, spec);
    }
    let n = src.ch;
    let around = out.inflate(2 * MAX_LUMA_R as i32).intersect(&src.rect);
    let (w, h) = (around.width() as usize, around.height() as usize);
    let cleaned = reduce_overall(src, around, ctx, spec);
    let plane = |c: usize| -> Vec<f32> { cleaned.chunks_exact(n).filter_map(|px| px.get(c).copied()).collect() };
    let alpha = ctx.alpha.then(|| plane(n - 1)).filter(|alpha| alpha.iter().any(|&a| a < 1.0));
    let mut res = Vec::with_capacity(out.width() as usize * out.height() as usize * n);
    for y in out.y0..out.y1 {
        let from = ((y - around.y0) as usize * w + (out.x0 - around.x0) as usize) * n;
        res.extend_from_slice(&cleaned[from..from + out.width() as usize * n]);
    }
    for (c, noise) in channels.iter().enumerate().filter(|(_, noise)| noise.strength > 0.0) {
        let mut plane = plane(c);
        smooth_channel(&mut plane, alpha.as_deref(), (w, h), *noise);
        for (i, px) in res.chunks_exact_mut(n).enumerate() {
            let (x, y) = crate::fxutil::xy(out, i);
            px[c] = plane[(y - around.y0) as usize * w + (x - around.x0) as usize];
        }
    }
    res
}

/// Reduce Noise's settings for the whole image.
fn reduce_overall(src: &Image, out: Rect, ctx: &Ctx, spec: &DenoiseSpec) -> Vec<f32> {
    let n = src.ch;
    let win = src.rect;
    let (ww, wh) = (win.width() as usize, win.height() as usize);
    let len = ww * wh;
    let s = spec.strength.clamp(0.0, 10.0) / 10.0;
    let col = spec.color.clamp(0.0, 100.0) / 100.0;
    let sh = spec.sharpen.clamp(0.0, 100.0) / 100.0;
    if (s <= 0.0 && col <= 0.0 && sh <= 0.0 && !spec.jpeg) || len == 0 {
        return src.crop(out);
    }
    // Decompose into luma + two chroma planes.
    #[derive(PartialEq)]
    enum Model {
        Gray,
        Ycc,
        Lab,
        ViaRgb,
    }
    let model = match ctx.mode {
        ColorMode::Grayscale | ColorMode::Bitmap | ColorMode::Duotone => Model::Gray,
        ColorMode::Rgb => Model::Ycc,
        ColorMode::Lab => Model::Lab,
        _ => Model::ViaRgb,
    };
    let mut yv = vec![0.0f32; len];
    let mut c1 = vec![0.0f32; if model == Model::Gray { 0 } else { len }];
    let mut c2 = vec![0.0f32; if model == Model::Gray { 0 } else { len }];
    let mut px = [0.0f32; MAXC];
    for (i, yy) in yv.iter_mut().enumerate() {
        let (x, y) = (win.x0 + (i % ww) as i32, win.y0 + (i / ww) as i32);
        for (c, v) in px.iter_mut().enumerate().take(n) {
            *v = src.get(x, y, c);
        }
        match model {
            Model::Gray => *yy = px[0],
            Model::Lab => {
                *yy = px[0];
                c1[i] = px[1];
                c2[i] = px[2];
            }
            Model::Ycc | Model::ViaRgb => {
                let c = if model == Model::Ycc { [px[0], px[1], px[2], 1.0] } else { rgba(ctx, &px[..n]) };
                let l = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
                *yy = l;
                c1[i] = c[2] - l;
                c2[i] = c[0] - l;
            }
        }
    }
    if spec.jpeg {
        remove_blocks(&mut yv, win);
    }
    let alpha: Option<Vec<f32>> =
        (ctx.alpha && (s > 0.0 || sh > 0.0)).then(|| (0..len).map(|i| src.get(win.x0 + (i % ww) as i32, win.y0 + (i / ww) as i32, n - 1)).collect());
    // Luminance: edge-preserving smoothing; Preserve Details shrinks the regularisation.
    if s > 0.0 {
        let r = (1.0 + spec.strength.clamp(0.0, 10.0) * 0.4).round() as usize;
        let keep = spec.preserve.clamp(0.0, 100.0) / 100.0;
        let eps = (0.004 + 0.05 * s).powi(2) * (1.05 - keep);
        // At low Preserve Details, suppress scattered variation in flat regions and
        // mix in more of the result even at moderate strength. Both changes fade out
        // by the default Preserve Details setting.
        let boost = (1.0 - keep / 0.6).max(0.0).powi(2);
        let r = r.min(MAX_LUMA_R);
        let mix = s.sqrt();
        let k = mix + boost * mix * (1.0 - mix);
        // With transparency among the pixels read, both changes are worked out from the covered pixels alone, on
        // top of the plain filter. Where all of them are opaque no weighting is needed.
        if let Some(alpha) = alpha.as_deref().filter(|a| boost > 0.0 && a.iter().any(|&a| a < 1.0)) {
            let d = guided_luma(&yv, ww, wh, r, eps, 0.0);
            let added = covered_boost(&yv, alpha, (ww, wh, r), eps, boost, (mix, k));
            for ((v, dv), add) in yv.iter_mut().zip(d).zip(added) {
                *v += (dv - *v) * mix + add;
            }
        } else {
            let d = guided_luma(&yv, ww, wh, r, eps, boost);
            for (v, dv) in yv.iter_mut().zip(d) {
                *v += (dv - *v) * k;
            }
        }
    }
    // Chroma: guided by the cleaned luma so colour edges stay put.
    if col > 0.0 && model != Model::Gray {
        let r = (1.0 + col * 8.0).round() as usize;
        let eps = (0.01 + 0.05 * col).powi(2);
        guided_chroma(&yv, [&mut c1, &mut c2], ww, wh, r.min(MAX_CHROMA_R), eps, col);
    }
    if sh > 0.0 {
        sharpen_luma(&mut yv, alpha.as_deref(), ww, wh, sh);
    }
    let mut res = src.crop(out);
    for (i, p) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = crate::fxutil::xy(out, i);
        let k = ((y - win.y0) as usize) * ww + (x - win.x0) as usize;
        match model {
            Model::Gray => p[0] = yv[k],
            Model::Lab => {
                p[0] = yv[k];
                p[1] = c1[k];
                p[2] = c2[k];
            }
            Model::Ycc | Model::ViaRgb => {
                let l = yv[k];
                let (b, r) = (c1[k] + l, c2[k] + l);
                let g = (l - 0.299 * r - 0.114 * b) / 0.587;
                if model == Model::Ycc {
                    p[0] = r;
                    p[1] = g;
                    p[2] = b;
                } else {
                    let a = if ctx.alpha { p[n - 1] } else { 1.0 };
                    set_rgba(ctx, p, [r, g, b, a]);
                }
            }
        }
    }
    res
}

/// In RGB, weakens the colour part of Reduce Noise's change by the strength of the selection. The mix with the source
/// that follows weakens all of it by the same strength, so along a soft edge the change of brightness follows the
/// strength and the change of colour its square, as measured (#31786). The smoothing of one channel is no change of colour in
/// this sense: it follows the strength, and the other channels stay out of it (#30161).
pub(crate) fn fade_colour_change(data: &mut [f32], t: Rect, sel: &Surface, src: &Image, ctx: &Ctx, spec: &DenoiseSpec) {
    if ctx.mode != ColorMode::Rgb {
        return;
    }
    let (w, mask, step) = (t.width() as usize, sel.read_region(t), sel.channels().max(1));
    if !mask.iter().step_by(step).any(|&k| k > 0.0 && k < 1.0) {
        return;
    }
    let smooths_channel = spec.channels.of(ctx.mode).iter().any(|channel| channel.strength > 0.0);
    let overall = smooths_channel.then(|| reduce_overall(src, t, ctx, spec));
    for (i, px) in data.chunks_exact_mut(src.ch.max(1)).enumerate() {
        let k = mask.get(i * step).copied().unwrap_or(0.0);
        let [r, g, b, ..] = px else { return };
        if k <= 0.0 || k >= 1.0 {
            continue;
        }
        let (x, y) = (t.x0 + (i % w) as i32, t.y0 + (i / w) as i32);
        let [red, green, blue] = match overall.as_ref().and_then(|overall| overall.get(i * src.ch..)) {
            Some([red, green, blue, ..]) => [*red, *green, *blue],
            _ => [*r, *g, *b],
        };
        let change = [red - src.get(x, y, 0), green - src.get(x, y, 1), blue - src.get(x, y, 2)];
        let brightness = 0.299 * change[0] + 0.587 * change[1] + 0.114 * change[2];
        for (v, change) in [r, g, b].into_iter().zip(change) {
            let faded = *v - (change - brightness) * (1.0 - k);
            if faded.is_finite() {
                *v = faded;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Guided filter of `p` with guide `g` (both `w × h`), box radius `r`.
    fn reference_guided(g: &[f32], p: &[f32], w: usize, h: usize, r: usize, eps: f32) -> Vec<f32> {
        let len = w * h;
        // Interleave the four box-filtered moments to run one pass.
        let mut m = vec![0.0f32; len * 4];
        for i in 0..len {
            m[i * 4] = g[i];
            m[i * 4 + 1] = p[i];
            m[i * 4 + 2] = g[i] * g[i];
            m[i * 4 + 3] = g[i] * p[i];
        }
        box_blur_n(&mut m, w, h, 4, r);
        let mut ab = vec![0.0f32; len * 2];
        for i in 0..len {
            let (mg, mp, mgg, mgp) = (m[i * 4], m[i * 4 + 1], m[i * 4 + 2], m[i * 4 + 3]);
            let var = (mgg - mg * mg).max(0.0);
            let a = (mgp - mg * mp) / (var + eps);
            ab[i * 2] = a;
            ab[i * 2 + 1] = mp - a * mg;
        }
        box_blur_n(&mut ab, w, h, 2, r);
        (0..len).map(|i| ab[i * 2] * g[i] + ab[i * 2 + 1]).collect()
    }

    #[test]
    fn shared_statistics_match_independent_filters_bit_for_bit() {
        for (w, h) in [(1, 1), (1, 19), (23, 1), (7, 5), (33, 17)] {
            let len = w * h;
            for flat in [false, true] {
                let g: Vec<f32> = (0..len).map(|i| if flat { 0.1 } else { ((i * 37 % 101) as f32 - 20.0) / 63.0 }).collect();
                let p: Vec<f32> = (0..len).map(|i| (i * 13 % 71) as f32 / 70.0 - 0.5).collect();
                let q: Vec<f32> = (0..len).map(|i| (i * 29 % 83) as f32 / 41.0 - 1.0).collect();
                for r in [0, 1, MAX_LUMA_R, MAX_CHROMA_R, 25] {
                    for eps in [0.000001, 0.0036] {
                        let expected = reference_guided(&g, &g, w, h, r, eps);
                        let actual = guided_luma(&g, w, h, r, eps, 0.0);
                        assert_bits(&actual, &expected);
                        for amount in [0.01, 0.45, 1.0] {
                            let mut actual_p = p.clone();
                            let mut actual_q = q.clone();
                            guided_chroma(&g, [&mut actual_p, &mut actual_q], w, h, r, eps, amount);
                            for (original, actual) in [(&p, &actual_p), (&q, &actual_q)] {
                                let filtered = reference_guided(&g, original, w, h, r, eps);
                                let expected: Vec<f32> = original.iter().zip(filtered).map(|(&v, d)| v + (d - v) * amount).collect();
                                assert_bits(actual, &expected);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn reduce_noise_guides_both_chroma_planes_by_the_cleaned_luma() {
        // Caller wiring: Lab keeps its planes as they are, so each output plane is compared with
        // the independent filters run on the planes in order (luma by itself, chroma by the
        // cleaned luma).
        let (w, h) = (19, 13);
        let rect = Rect::new(0, 0, w as i32, h as i32);
        let mut src = Image::new(rect, 3);
        for (i, px) in src.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            px[0] = (i * 37 % 101) as f32 / 100.0;
            px[1] = (i * 13 % 71) as f32 / 70.0 - 0.5;
            px[2] = (i * 29 % 83) as f32 / 41.0 - 1.0;
        }
        let ctx = Ctx { bounds: rect, mode: ColorMode::Lab, alpha: false };
        let spec = DenoiseSpec { strength: 6.0, preserve: 30.0, color: 50.0, sharpen: 0.0, jpeg: false, channels: NoiseChannels::NONE };
        let out = reduce_noise(&src, rect, &ctx, &spec);

        let plane = |c: usize| -> Vec<f32> { src.data.as_chunks::<3>().0.iter().map(|px| px[c]).collect() };
        let (luma, chroma) = (plane(0), [plane(1), plane(2)]);
        let s = spec.strength / 10.0;
        let eps = (0.004 + 0.05 * s).powi(2) * (1.05 - spec.preserve / 100.0);
        let smooth = reference_guided(&luma, &luma, w, h, (1.0 + spec.strength * 0.4).round() as usize, eps);
        // These high-contrast windows keep the original regularisation. At 30% Preserve
        // Details the stronger blend has a quarter of its weight.
        let mix = s.sqrt() + 0.25 * s.sqrt() * (1.0 - s.sqrt());
        let cleaned: Vec<f32> = luma.iter().zip(&smooth).map(|(&v, &d)| v + (d - v) * mix).collect();
        let col = spec.color / 100.0;
        let chroma_r = (1.0 + col * 8.0).round() as usize;
        let chroma_eps = (0.01 + 0.05 * col).powi(2);
        let mut expected = vec![cleaned];
        for p in &chroma {
            let filtered = reference_guided(&expected[0], p, w, h, chroma_r, chroma_eps);
            expected.push(p.iter().zip(filtered).map(|(&v, f)| v + (f - v) * col).collect());
        }
        for (c, expected) in expected.iter().enumerate() {
            let actual: Vec<f32> = out.as_chunks::<3>().0.iter().map(|px| px[c]).collect();
            assert_bits(&actual, expected);
            assert!(actual.iter().zip(&plane(c)).any(|(a, o)| (a - o).abs() > 1e-3), "plane {c} was filtered");
        }
    }

    fn assert_bits(actual: &[f32], expected: &[f32]) {
        assert_eq!(actual.len(), expected.len());
        for (i, (actual, expected)) in actual.iter().zip(expected).enumerate() {
            assert_eq!(actual.to_bits(), expected.to_bits(), "pixel {i}: {actual} != {expected}");
        }
    }
}
