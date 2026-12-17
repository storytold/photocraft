//! One fallible style preparation per capture, borrowed by every compositor band.

use super::bad;
use crate::color_cmds::ColorExt;
use crate::{EngineError, Result, Session};
use photocraft_color::{Color, ColorMode};
use photocraft_compose::{
    gradient_fill::Ramp,
    gray_bands::{self, PreparedEffects, PreparedGradient, PreparedShape, PreparedStyles},
};
use photocraft_doc::{Effect, Effects, Fill, FxPaint, Gradient, Layer, LayerContent, ShapeStroke, StrokeFill, StrokeFx};

const PURPOSE: &str = "preparing native Gray brush styles";

pub(super) struct Prepared {
    pub transform: craft_cms::Transform,
    pub gradients: Vec<PreparedGradient>,
    pub effects: Vec<PreparedEffects>,
    pub shapes: Vec<PreparedShape>,
    pub default_gray: bool,
    pub preparation_bytes: usize,
}

impl Prepared {
    pub(super) fn styles(&self) -> PreparedStyles<'_> {
        PreparedStyles { gradients: &self.gradients, effects: &self.effects, shapes: &self.shapes, default_gray: self.default_gray }
    }
}

fn walk_visible(layers: &[Layer], depth: usize, visit: &mut impl FnMut(&Layer) -> Result<()>) -> Result<()> {
    if depth > 64 {
        return Err(crate::allocation::error(PURPOSE, "the layer tree is too deep"));
    }
    for layer in layers.iter().filter(|layer| layer.visible) {
        visit(layer)?;
        if let LayerContent::Group(group) = &layer.content {
            walk_visible(&group.children, depth + 1, visit)?;
        }
    }
    Ok(())
}

fn charge(used: &mut usize, bytes: usize, limit: usize) -> Result<()> {
    *used = used.checked_add(bytes).ok_or_else(|| crate::allocation::error(PURPOSE, "requested size overflowed"))?;
    if *used > limit {
        return Err(crate::allocation::error(PURPOSE, "style preparation exceeds the working memory budget"));
    }
    Ok(())
}

fn convert_color(c: &mut Color, from: ColorMode, transform: &craft_cms::Transform) {
    photocraft_color::convert::convert_color_with_transform(c, from, ColorMode::Grayscale, transform);
}

fn project_fill(fill: &Fill, from: ColorMode, transform: &craft_cms::Transform, used: &mut usize, max_bytes: usize) -> Result<Fill> {
    match fill {
        Fill::Solid(original) => {
            let mut color = *original;
            convert_color(&mut color, from, transform);
            Ok(Fill::Solid(color))
        }
        Fill::Gradient { .. } => {
            let projection =
                crate::color_cmds::gradient_projection::try_project(fill, None, from, ColorMode::Grayscale, transform, max_bytes.saturating_sub(*used))?
                    .ok_or_else(|| crate::allocation::error(PURPOSE, "expected a gradient fill"))?;
            charge(used, projection.preparation_bytes, max_bytes)?;
            Ok(projection.fill)
        }
        Fill::Pattern { name, id, scale, angle, link, phase } => {
            charge(used, name.len().saturating_add(id.len()), max_bytes)?;
            Ok(Fill::Pattern { name: name.clone(), id: id.clone(), scale: *scale, angle: *angle, link: *link, phase: *phase })
        }
    }
}

fn project_fx_paint(paint: &FxPaint, from: ColorMode, transform: &craft_cms::Transform, used: &mut usize, max_bytes: usize) -> Result<FxPaint> {
    match paint {
        FxPaint::Color(original) => {
            let mut color = *original;
            convert_color(&mut color, from, transform);
            Ok(FxPaint::Color(color))
        }
        FxPaint::Gradient(g) => {
            let bytes =
                g.stops.len().checked_mul(std::mem::size_of::<(f32, Color)>()).ok_or_else(|| crate::allocation::error(PURPOSE, "requested size overflowed"))?;
            let op_bytes = g
                .opacity_stops
                .len()
                .checked_mul(std::mem::size_of::<(f32, f32)>())
                .ok_or_else(|| crate::allocation::error(PURPOSE, "requested size overflowed"))?;
            charge(used, bytes.saturating_add(op_bytes), max_bytes)?;
            let mut copy = g.clone();
            copy.stops.iter_mut().for_each(|s| convert_color(&mut s.1, from, transform));
            Ok(FxPaint::Gradient(copy))
        }
        FxPaint::Pattern { name, id, scale } => {
            charge(used, name.len().saturating_add(id.len()), max_bytes)?;
            Ok(FxPaint::Pattern { name: name.clone(), id: id.clone(), scale: *scale })
        }
    }
}

fn project_effect(effect: &Effect, from: ColorMode, transform: &craft_cms::Transform, used: &mut usize, max_bytes: usize) -> Result<Effect> {
    Ok(match effect {
        Effect::DropShadow(s) => {
            let mut copy = s.clone();
            convert_color(&mut copy.color, from, transform);
            Effect::DropShadow(copy)
        }
        Effect::InnerShadow(s) => {
            let mut copy = s.clone();
            convert_color(&mut copy.color, from, transform);
            Effect::InnerShadow(copy)
        }
        Effect::OuterGlow(g) => {
            let mut copy = g.clone();
            copy.paint = project_fx_paint(&g.paint, from, transform, used, max_bytes)?;
            Effect::OuterGlow(copy)
        }
        Effect::InnerGlow(g) => {
            let mut copy = g.clone();
            copy.paint = project_fx_paint(&g.paint, from, transform, used, max_bytes)?;
            Effect::InnerGlow(copy)
        }
        Effect::Stroke(s) => {
            let paint = match &s.paint {
                FxPaint::Gradient(g) => {
                    let op_bytes = g
                        .opacity_stops
                        .len()
                        .checked_mul(std::mem::size_of::<(f32, f32)>())
                        .ok_or_else(|| crate::allocation::error(PURPOSE, "requested size overflowed"))?;
                    charge(used, op_bytes, max_bytes)?;
                    let proj = crate::color_cmds::gradient_projection::try_project_stops(
                        &g.stops,
                        &g.opacity_stops,
                        s.fill.interpolation.as_ref(),
                        from,
                        ColorMode::Grayscale,
                        transform,
                        max_bytes.saturating_sub(*used),
                    )?;
                    charge(used, proj.preparation_bytes, max_bytes)?;
                    let mut opacity_stops = crate::allocation::capacity(g.opacity_stops.len(), PURPOSE)?;
                    opacity_stops.extend_from_slice(&g.opacity_stops);
                    FxPaint::Gradient(Gradient { stops: proj.stops, opacity_stops, ..*g })
                }
                paint => project_fx_paint(paint, from, transform, used, max_bytes)?,
            };
            Effect::Stroke(StrokeFx {
                common: s.common.clone(),
                size: s.size,
                position: s.position,
                paint,
                overprint: s.overprint,
                fill: StrokeFill { dither: s.fill.dither, interpolation: None, link: s.fill.link, phase: s.fill.phase },
            })
        }
        Effect::ColorOverlay { common, color } => {
            let mut converted = *color;
            convert_color(&mut converted, from, transform);
            Effect::ColorOverlay { common: common.clone(), color: converted }
        }
        Effect::GradientOverlay { common, gradient, dither, interpolation } => {
            let op_bytes = gradient
                .opacity_stops
                .len()
                .checked_mul(std::mem::size_of::<(f32, f32)>())
                .ok_or_else(|| crate::allocation::error(PURPOSE, "requested size overflowed"))?;
            charge(used, op_bytes, max_bytes)?;
            let proj = crate::color_cmds::gradient_projection::try_project_stops(
                &gradient.stops,
                &gradient.opacity_stops,
                interpolation.as_ref(),
                from,
                ColorMode::Grayscale,
                transform,
                max_bytes.saturating_sub(*used),
            )?;
            charge(used, proj.preparation_bytes, max_bytes)?;
            let mut opacity_stops = crate::allocation::capacity(gradient.opacity_stops.len(), PURPOSE)?;
            opacity_stops.extend_from_slice(&gradient.opacity_stops);
            let copy = Gradient { stops: proj.stops, opacity_stops, ..*gradient };
            Effect::GradientOverlay { common: common.clone(), gradient: copy, dither: *dither, interpolation: None }
        }
        Effect::PatternOverlay { common, name, id, scale, angle, link, phase } => {
            charge(used, name.len().saturating_add(id.len()), max_bytes)?;
            Effect::PatternOverlay { common: common.clone(), name: name.clone(), id: id.clone(), scale: *scale, angle: *angle, link: *link, phase: *phase }
        }
        Effect::Satin(s) => {
            let mut copy = s.clone();
            convert_color(&mut copy.color, from, transform);
            Effect::Satin(copy)
        }
        Effect::BevelEmboss(b) => {
            let mut copy = b.clone();
            convert_color(&mut copy.highlight_color, from, transform);
            convert_color(&mut copy.shadow_color, from, transform);
            Effect::BevelEmboss(copy)
        }
    })
}

/// Prepare bounded Mode-converted gradients, effects, and stroked shapes for native CMYK/Lab
/// brush capture. `max_bytes` is the aggregate budget left after density/selection/bands.
pub(super) fn prepare(s: &Session, max_bytes: usize) -> Result<Option<Prepared>> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    if !gray_bands::supports_gradient_sources(doc) {
        return Ok(None);
    }
    let working_gray = s.color().working(ColorMode::Grayscale);
    let default_gray = craft_cms::builtin::default_for(craft_cms::ColorSpace::Gray).is_some_and(|d| working_gray.content_hash() == d.content_hash());
    let transform = craft_cms::Transform::new(&s.color().document_profile(doc), &working_gray, s.color().settings.intent(), s.color().settings.bpc)
        .map_err(|e| bad("brush.defineFromSelection", format!("cannot convert brush source to gray: {e}")))?;

    let mut gradient_count = 0usize;
    let mut effect_count = 0usize;
    let mut shape_count = 0usize;
    walk_visible(&doc.layers, 0, &mut |layer| {
        if matches!(layer.content, LayerContent::Fill(Fill::Gradient { .. })) {
            gradient_count = gradient_count.checked_add(1).ok_or_else(|| crate::allocation::error(PURPOSE, "too many gradient layers"))?;
        }
        if photocraft_compose::effects::has_effects(layer) {
            effect_count = effect_count.checked_add(1).ok_or_else(|| crate::allocation::error(PURPOSE, "too many styled layers"))?;
        }
        if matches!(&layer.content, LayerContent::Shape(sh) if sh.stroke.is_some()) {
            shape_count = shape_count.checked_add(1).ok_or_else(|| crate::allocation::error(PURPOSE, "too many stroked shapes"))?;
        }
        Ok(())
    })?;

    let mut used = 0usize;
    let table_bytes = gradient_count
        .checked_mul(std::mem::size_of::<PreparedGradient>())
        .and_then(|b| b.checked_add(effect_count.checked_mul(std::mem::size_of::<PreparedEffects>())?))
        .and_then(|b| b.checked_add(shape_count.checked_mul(std::mem::size_of::<PreparedShape>())?))
        .ok_or_else(|| crate::allocation::error(PURPOSE, "requested size overflowed"))?;
    charge(&mut used, table_bytes, max_bytes)?;

    let mut prepared_gradients = crate::allocation::capacity(gradient_count, PURPOSE)?;
    let mut prepared_effects = crate::allocation::capacity(effect_count, PURPOSE)?;
    let mut prepared_shapes = crate::allocation::capacity(shape_count, PURPOSE)?;

    walk_visible(&doc.layers, 0, &mut |layer| {
        if let LayerContent::Fill(fill @ Fill::Gradient { .. }) = &layer.content {
            let projection = crate::color_cmds::gradient_projection::try_project(
                fill,
                layer.fill_cache.as_ref().map(|cache| &cache.fill),
                doc.mode,
                ColorMode::Grayscale,
                &transform,
                max_bytes.saturating_sub(used),
            )?
            .ok_or_else(|| crate::allocation::error(PURPOSE, "expected a gradient fill"))?;
            charge(&mut used, projection.preparation_bytes, max_bytes)?;
            let ramp_bytes = Ramp::preparation_bytes(&projection.fill).map_err(|e| crate::allocation::error(PURPOSE, &e.to_string()))?;
            charge(&mut used, ramp_bytes, max_bytes)?;
            let entry = PreparedGradient::try_new(layer.id, projection.fill, projection.cache_matches, ramp_bytes)
                .map_err(|e| crate::allocation::error(PURPOSE, &e.to_string()))?
                .ok_or_else(|| crate::allocation::error(PURPOSE, "expected a gradient ramp"))?;
            prepared_gradients.push(entry);
        }
        if photocraft_compose::effects::has_effects(layer) {
            let enabled_count = layer.effects.items.iter().filter(|e| e.enabled()).count();
            let items_bytes =
                enabled_count.checked_mul(std::mem::size_of::<Effect>()).ok_or_else(|| crate::allocation::error(PURPOSE, "requested size overflowed"))?;
            charge(&mut used, items_bytes, max_bytes)?;
            let mut items = crate::allocation::capacity(enabled_count, PURPOSE)?;
            for item in layer.effects.items.iter().filter(|e| e.enabled()) {
                items.push(project_effect(item, doc.mode, &transform, &mut used, max_bytes)?);
            }
            prepared_effects.push(PreparedEffects::new(layer.id, Effects { enabled: true, items, psd_raw: None, reference: layer.effects.reference }));
        }
        if let LayerContent::Shape(sh) = &layer.content
            && let Some(stroke) = &sh.stroke
        {
            let fill = sh.fill.as_ref().map(|f| project_fill(f, doc.mode, &transform, &mut used, max_bytes)).transpose()?;
            let dash_bytes =
                stroke.dashes.len().checked_mul(std::mem::size_of::<f32>()).ok_or_else(|| crate::allocation::error(PURPOSE, "requested size overflowed"))?;
            charge(&mut used, dash_bytes, max_bytes)?;
            let mut dashes = crate::allocation::capacity(stroke.dashes.len(), PURPOSE)?;
            dashes.extend_from_slice(&stroke.dashes);
            let projected_stroke = ShapeStroke { paint: project_fill(&stroke.paint, doc.mode, &transform, &mut used, max_bytes)?, dashes, ..*stroke };
            prepared_shapes.push(PreparedShape::new(layer.id, fill, Some(projected_stroke)));
        }
        Ok(())
    })?;

    prepared_gradients.sort_unstable_by_key(PreparedGradient::layer);
    prepared_effects.sort_unstable_by_key(PreparedEffects::layer);
    prepared_shapes.sort_unstable_by_key(PreparedShape::layer);
    let result =
        Prepared { transform, gradients: prepared_gradients, effects: prepared_effects, shapes: prepared_shapes, default_gray, preparation_bytes: used };
    if !gray_bands::supports_styles(doc, &result.styles()) {
        return Err(crate::allocation::error(PURPOSE, "the prepared style set does not match the source graph"));
    }
    Ok(Some(result))
}
