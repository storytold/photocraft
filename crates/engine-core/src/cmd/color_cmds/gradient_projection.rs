//! Bounded render-only gradient projection, with Mode's complete Fill-cache equality.

use super::{Color, ColorMode, Fill, Result, Separation, Transform, convert_color, convert_gradient_source, convert_plain_stops};
use photocraft_doc::effects::GradientInterpolation;
use photocraft_io::gradient_bake::{PreparedInterpolation, try_prepare_interpolation};

const PURPOSE: &str = "preparing native Gray brush gradients";

/// The Mode conversion a projection follows: `separation` is [`Separation::leaving`] of the document.
pub struct Conversion<'a> {
    pub from: ColorMode,
    pub to: ColorMode,
    pub transform: &'a Transform,
    pub separation: Option<Separation>,
}

/// The renderer owns only this Fill. Retained metadata was compared before its temporary
/// preparation was dropped; omitting it here must never be used to decide cache reuse.
pub struct Projection {
    pub fill: Fill,
    pub cache_matches: bool,
    /// Conservative aggregate charge: retained output plus all temporary preparation buffers.
    pub preparation_bytes: usize,
}

struct Budget {
    used: usize,
    limit: usize,
}

impl Budget {
    fn charge(&mut self, bytes: usize) -> Result<()> {
        self.used = self.used.checked_add(bytes).ok_or_else(|| crate::allocation::error(PURPOSE, "requested size overflowed"))?;
        if self.used > self.limit {
            return Err(crate::allocation::error(PURPOSE, "gradient preparation exceeds the working memory budget"));
        }
        Ok(())
    }

    fn copy<T: Copy>(&mut self, source: &[T]) -> Result<Vec<T>> {
        self.charge(source.len().checked_mul(std::mem::size_of::<T>()).ok_or_else(|| crate::allocation::error(PURPOSE, "requested size overflowed"))?)?;
        let mut result = crate::allocation::capacity(source.len(), PURPOSE)?;
        result.extend_from_slice(source);
        Ok(result)
    }

    fn interpolation(&mut self, source: &GradientInterpolation) -> Result<GradientInterpolation> {
        self.charge(source.method.len())?;
        let mut method = String::new();
        method.try_reserve_exact(source.method.len()).map_err(|_| crate::allocation::error(PURPOSE, "not enough memory for the gradient method"))?;
        method.push_str(&source.method);
        Ok(GradientInterpolation {
            method,
            smoothness: source.smoothness,
            stops: self.copy(&source.stops)?,
            midpoints: self.copy(&source.midpoints)?,
            opacity_stops: self.copy(&source.opacity_stops)?,
            opacity_midpoints: self.copy(&source.opacity_midpoints)?,
        })
    }
}

/// Bounded render-only stop projection for effect gradients (Gradient Overlay and gradient Stroke).
pub struct StopsProjection {
    pub stops: Vec<(f32, Color)>,
    /// Conservative aggregate charge: retained output plus all temporary preparation buffers.
    pub preparation_bytes: usize,
}

struct ProjectedStops {
    stops: Vec<(f32, Color)>,
    retained: Option<GradientInterpolation>,
}

fn project_stops(
    budget: &mut Budget,
    stops: &[(f32, Color)],
    opacity_stops: &[(f32, f32)],
    interpolation: Option<&GradientInterpolation>,
    conversion: &Conversion,
) -> Result<ProjectedStops> {
    let Conversion { from, to, transform, separation } = conversion;
    let (from, to) = (*from, *to);
    let mut converted = budget.copy(stops)?;
    let mut convert = |color: &mut Color| convert_color(color, from, to, transform);
    let retained = if let Some(source) = interpolation {
        let bytes = PreparedInterpolation::required_bytes(source.stops.len(), source.opacity_stops.len())
            .map_err(|e| crate::allocation::error(PURPOSE, &e.to_string()))?;
        budget.charge(bytes)?;
        let mut prepared = try_prepare_interpolation(source, stops, opacity_stops, bytes).map_err(|e| crate::allocation::error(PURPOSE, &e.to_string()))?;
        let mut retained = budget.interpolation(source)?;
        convert_gradient_source(&mut retained, prepared.matches(), stops.iter().any(|s| s.1.mode == from), from, separation.as_ref(), &mut convert);
        if prepared.matches() {
            let baked = prepared.bake_converted(&retained).map_err(|e| crate::allocation::error(PURPOSE, &e.to_string()))?;
            converted = budget.copy(baked)?;
        } else {
            converted.iter_mut().for_each(|s| convert(&mut s.1));
        }
        Some(retained)
    } else {
        convert_plain_stops(&mut converted, from, separation.as_ref(), &mut convert);
        None
    };
    Ok(ProjectedStops { stops: converted, retained })
}

/// Project gradient stops through the same transform/baking order as Mode, without mutating the
/// source effect. Used by Gradient Overlay and gradient Stroke effects.
pub fn try_project_stops(
    stops: &[(f32, Color)],
    opacity_stops: &[(f32, f32)],
    interpolation: Option<&GradientInterpolation>,
    conversion: &Conversion,
    max_bytes: usize,
) -> Result<StopsProjection> {
    let mut budget = Budget { used: 0, limit: max_bytes };
    let projected = project_stops(&mut budget, stops, opacity_stops, interpolation, conversion)?;
    Ok(StopsProjection { stops: projected.stops, preparation_bytes: budget.used })
}

/// Project a gradient through the same transform/order as Mode, without cloning its layer or
/// document. `cache` must be this source layer's current FillCache::fill. No source is changed
/// on failure. Other Fill kinds remain the caller's existing fallback.
pub fn try_project(fill: &Fill, cache: Option<&Fill>, conversion: &Conversion, max_bytes: usize) -> Result<Option<Projection>> {
    let Fill::Gradient { stops, angle, scale, aspect_ratio, style, reverse, opacity_stops, midpoints, offset, dither, align, interpolation } = fill else {
        return Ok(None);
    };
    let mut budget = Budget { used: 0, limit: max_bytes };
    let ProjectedStops { stops: converted, retained } = project_stops(&mut budget, stops, opacity_stops, interpolation.as_deref(), conversion)?;
    let opacity = budget.copy(opacity_stops)?;
    let mids = budget.copy(midpoints)?;
    let projected = Fill::Gradient {
        stops: converted,
        angle: *angle,
        scale: *scale,
        aspect_ratio: *aspect_ratio,
        style: *style,
        reverse: *reverse,
        opacity_stops: opacity,
        midpoints: mids,
        offset: *offset,
        dither: *dither,
        align: *align,
        interpolation: None,
    };
    let cache_matches = same_complete_fill(&projected, retained.as_ref(), cache);
    Ok(Some(Projection { fill: projected, cache_matches, preparation_bytes: budget.used }))
}

/// Ordinary derived PartialEq semantics, including NaN inequality and None/Some metadata.
fn same_complete_fill(projected: &Fill, retained: Option<&GradientInterpolation>, cache: Option<&Fill>) -> bool {
    let Fill::Gradient { stops, angle, scale, aspect_ratio, style, reverse, opacity_stops, midpoints, offset, dither, align, .. } = projected else {
        return false;
    };
    let Some(Fill::Gradient {
        stops: other_stops,
        angle: other_angle,
        scale: other_scale,
        aspect_ratio: other_aspect_ratio,
        style: other_style,
        reverse: other_reverse,
        opacity_stops: other_opacity,
        midpoints: other_mids,
        offset: other_offset,
        dither: other_dither,
        align: other_align,
        interpolation,
    }) = cache
    else {
        return false;
    };
    stops == other_stops
        && opacity_stops == other_opacity
        && midpoints == other_mids
        && (angle, scale, aspect_ratio, style, reverse, offset, dither, align)
            == (other_angle, other_scale, other_aspect_ratio, other_style, other_reverse, other_offset, other_dither, other_align)
        && retained == interpolation.as_deref()
}

#[cfg(test)]
mod tests;
