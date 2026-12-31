//! Smart Sharpen's Shadows and Highlights fades (#32022): how much of the sharpening a pixel keeps, by its tone.
//!
//! Fade Amount holds the sharpening back at the dark end (Shadows) or the light end (Highlights) of the tonal range,
//! and Tonal Width says how far from that end the fade reaches. The weight falls in a straight line from the end to
//! the width: a pixel of tone `t` (0 black, 1 white) keeps `1 - fade * max(0, 1 - t / width)` of its sharpening for
//! Shadows, and the same with `1 - t` for Highlights. That line meets the edges measured for #32022 (Fade Amount
//! 100 % at Tonal Width 50 % and 100 %) within 2 levels; the curve between them and Fade Amounts between 0 and 100 %
//! were not measured. The two Radius settings are kept with the filter and do not change the pixels.

use photocraft_color::ColorMode;

use crate::fxutil;
use crate::{Ctx, SharpenFade, SharpenOptions};

/// The two fades as shares: `(fade, width)`, both 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fades {
    shadows: (f32, f32),
    highlights: (f32, f32),
}

fn share(percent: f32) -> f32 {
    if percent.is_finite() { percent.clamp(0.0, 100.0) / 100.0 } else { 0.0 }
}

/// How strongly a fade of `width` holds at `distance` from its end of the tonal range.
fn weight(distance: f32, width: f32) -> f32 {
    if width > 0.0 { (1.0 - distance / width).clamp(0.0, 1.0) } else { 0.0 }
}

impl Fades {
    /// The fades of `options`; `None` when neither holds anything back.
    pub(crate) fn new(options: &SharpenOptions) -> Option<Self> {
        let of = |fade: &SharpenFade| (share(fade.amount), share(fade.width));
        let fades = Fades { shadows: of(&options.shadows), highlights: of(&options.highlights) };
        let holds = |(fade, width): (f32, f32)| fade > 0.0 && width > 0.0;
        (holds(fades.shadows) || holds(fades.highlights)).then_some(fades)
    }

    /// The share of its sharpening a pixel of `tone` keeps. A tone that is no number keeps all of it.
    pub(crate) fn keep(&self, tone: f32) -> f32 {
        if tone.is_nan() {
            return 1.0;
        }
        let tone = tone.clamp(0.0, 1.0);
        (1.0 - self.shadows.0 * weight(tone, self.shadows.1)) * (1.0 - self.highlights.0 * weight(1.0 - tone, self.highlights.1))
    }

    /// [`Fades::keep`] for every pixel of `pixels`, `channels` samples each.
    pub(crate) fn keep_all(&self, ctx: &Ctx, pixels: &[f32], channels: usize) -> Vec<f32> {
        if channels == 0 {
            return Vec::new();
        }
        pixels.chunks_exact(channels).map(|px| self.keep(tone(ctx, px))).collect()
    }

    /// Takes back what the fades hold of a sharpening: `sharpened` moves towards `original` by the share its pixel
    /// does not keep. Coverage is left alone, and so is a pixel that keeps everything.
    pub(crate) fn hold_back(&self, sharpened: &mut [f32], original: &[f32], ctx: &Ctx, channels: usize) {
        let Some(colours) = channels.checked_sub(usize::from(ctx.alpha)).filter(|c| *c > 0) else { return };
        for (after, before) in sharpened.chunks_exact_mut(channels).zip(original.chunks_exact(channels)) {
            let keep = self.keep(tone(ctx, before));
            if keep >= 1.0 {
                continue;
            }
            for (a, b) in after.iter_mut().zip(before).take(colours) {
                let faded = if keep <= 0.0 { *b } else { *b + (*a - *b) * keep };
                if faded.is_finite() {
                    *a = faded;
                }
            }
        }
    }
}

/// The tone of a pixel, 0 black to 1 white: its luma. A pixel with fewer samples than its colour model has (a filter
/// run on one channel alone) is read by its first sample, which counts ink in CMYK.
fn tone(ctx: &Ctx, px: &[f32]) -> f32 {
    let Some(first) = px.first().copied() else { return f32::NAN };
    if px.len() >= fxutil::fmt(ctx).channels() {
        return fxutil::luma(ctx, px);
    }
    match ctx.mode {
        ColorMode::Cmyk => 1.0 - first,
        _ => first,
    }
}
