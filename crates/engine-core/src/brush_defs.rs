//! Brush settings checks and sampled tips, shared by the painting tools, Stroke Path and brush
//! preset imports.

use photocraft_paint::{BrushSettings, GrayTile, TipShape};

use crate::{EngineError, Result};

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

/// Smallest brush diameter in px (the `paint.stroke` `size` range, 0.5..5000).
pub const MIN_BRUSH_SIZE: f32 = 0.5;

/// Spacing range as a fraction of the tip: 1..1000 % (what a top-level `spacing` is clamped to).
pub const MIN_SPACING: f32 = 0.01;
const MAX_SPACING: f32 = 10.0;

/// Rejects brush sizes, spacing and Scatter amounts outside their documented ranges, before a brush is
/// stored or painted with.
pub fn validate_brush(brush: &BrushSettings, cmd: &str) -> Result<()> {
    let max = photocraft_paint::MAX_BRUSH_SIZE;
    if !(MIN_BRUSH_SIZE..=max).contains(&brush.size) {
        return Err(bad(cmd, format!("brush size must be between {MIN_BRUSH_SIZE} and {max} px")));
    }
    // The dual tip has no lower floor: resizing the main tip scales it proportionally, so a 1000 px
    // brush with a 5 px dual tip shrunk to 1 px has a 0.005 px one (#4809); rendering bounds it.
    let dual = brush.dual_brush.size;
    if brush.dual_brush.enabled && !(dual > 0.0 && dual <= max) {
        return Err(bad(cmd, format!("dual brush size must be between 0 (exclusive) and {max} px")));
    }
    if brush.tip.erodible().is_some_and(|e| !e.is_valid()) {
        return Err(bad(cmd, "an erodible tip needs `softness` between 0 and 1 and `wear` of 0 or more"));
    }
    if brush.dual_brush.tip.erodible().is_some() {
        return Err(bad(cmd, "an erodible tip can't be the dual brush's tip"));
    }
    // Spacing is a fraction of the tip: 1..1000 %. A huge value left dabs thousands of pixels apart.
    if !(MIN_SPACING..=MAX_SPACING).contains(&brush.spacing) {
        return Err(bad(cmd, format!("brush spacing must be between {MIN_SPACING} and {MAX_SPACING} (1 to 1000 %)")));
    }
    if brush.dual_brush.enabled && !(MIN_SPACING..=MAX_SPACING).contains(&brush.dual_brush.spacing) {
        return Err(bad(cmd, format!("dual brush spacing must be between {MIN_SPACING} and {MAX_SPACING} (1 to 1000 %)")));
    }
    // Scatter may exceed 1 (100 %) but not the 1000 % maximum: a huge amount pushed dab centres to
    // infinity (#977). `{:?}` keeps 1e38 short and shows infinity as `inf`.
    let scatter_max = photocraft_paint::MAX_SCATTER;
    let in_range = |v: f32| (0.0..=scatter_max).contains(&v);
    let sc = brush.scattering.scatter.jitter;
    if brush.scattering.enabled && !in_range(sc) {
        return Err(bad(cmd, format!("scatter amount {sc:?} is out of range: it must be between 0 and {scatter_max} (1000 %)")));
    }
    let ds = brush.dual_brush.scatter;
    if brush.dual_brush.enabled && !in_range(ds) {
        return Err(bad(cmd, format!("dual brush scatter amount {ds:?} is out of range: it must be between 0 and {scatter_max} (1000 %)")));
    }
    Ok(())
}

/// Largest tip side for an image file imported as a brush (kept smaller for preset size).
pub const MAX_TIP: u32 = 2500;

/// Largest tip side for Define Brush Preset (Photoshop's limit).
pub const MAX_DEFINED_TIP: u32 = 5000;

/// Whether this density contributes paint to the sampled tip.
pub fn sampled_paint(density: f32) -> bool {
    density > 1e-4
}

/// A sampled-tip brush from a paint-amount map (`w`×`h`, row-major, 0 = no paint, 1 = full):
/// cropped to the painted extent, at most [`MAX_DEFINED_TIP`] px a side. Shared by Define Brush
/// Preset and importing an image file as a brush (`brush.presets.importImage`), which checks the
/// smaller [`MAX_TIP`] itself.
pub fn sampled_brush(cmd: &str, v: &[f32], w: usize, h: usize) -> Result<(BrushSettings, u32, u32)> {
    let at = |x: usize, y: usize| v.get(y * w + x).copied().unwrap_or(0.0);
    // Crop to the painted extent.
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if sampled_paint(at(x, y)) {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return Err(bad(cmd, "the pixels contain no paint (all white or transparent)"));
    }
    let (tw, th) = ((x1 - x0) as u32, (y1 - y0) as u32);
    if tw.max(th) > MAX_DEFINED_TIP {
        return Err(bad(cmd, format!("too large for a brush tip ({tw}×{th}; max {MAX_DEFINED_TIP} px)")));
    }
    // A 5000 px tip is ~100 MB of f32, so reserve it fallibly.
    let mut data = crate::allocation::capacity(tw as usize * th as usize, "making a brush tip")?;
    for y in y0..y1 {
        data.extend((x0..x1).map(|x| at(x, y)));
    }
    let tip = GrayTile::from_f32(tw, th, &data);
    let brush = BrushSettings { tip: TipShape::Sampled(tip).into(), size: tw.max(th) as f32, spacing: 0.25, pressure_size: false, ..BrushSettings::default() };
    Ok((brush, tw, th))
}

#[cfg(test)]
#[path = "brush_defs_tests.rs"]
mod brush_defs_tests;
