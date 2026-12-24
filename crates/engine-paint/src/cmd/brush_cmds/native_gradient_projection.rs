//! One fallible style preparation per capture, borrowed by every compositor band.

use super::bad;
use crate::color_cmds::ColorExt;
use crate::{EngineError, Result, Session};
use photocraft_color::{Color, ColorMode};
use photocraft_compose::{
    gradient_fill::Ramp,
    gray_bands::{self, PreparedEffects, PreparedGradient, PreparedShape, PreparedStyles},
};
use photocraft_doc::{
    Bevel, Contour, Effect, Effects, Fill, FxPaint, Glow, Gradient, Layer, LayerContent, Satin, Shadow, ShapeStroke, StrokeFill, StrokeFx,
    effects::{BevelContour, BevelTexture},
};

const PURPOSE: &str = "preparing native Gray brush styles";

pub(super) struct Prepared {
    pub transform: craft_cms::Transform,
    pub gradients: Vec<PreparedGradient>,
    pub effects: Vec<PreparedEffects>,
    pub shapes: Vec<PreparedShape>,
    pub preparation_bytes: usize,
    /// What the working budget leaves for the layer effects' maps.
    pub max_effect_bytes: u64,
}

impl Prepared {
    pub(super) fn styles(&self) -> PreparedStyles<'_> {
        PreparedStyles { gradients: &self.gradients, effects: &self.effects, shapes: &self.shapes, max_effect_bytes: Some(self.max_effect_bytes) }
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

/// A copy of `source`, charged before it is allocated and refused instead of aborting.
fn copy_slice<T: Clone>(source: &[T], used: &mut usize, limit: usize) -> Result<Vec<T>> {
    charge(used, std::mem::size_of_val(source), limit)?;
    let mut copy = crate::allocation::capacity(source.len(), PURPOSE)?;
    copy.extend_from_slice(source);
    Ok(copy)
}

/// [`copy_slice`] for a string.
fn copy_str(source: &str, used: &mut usize, limit: usize) -> Result<String> {
    charge(used, source.len(), limit)?;
    let mut copy = String::new();
    copy.try_reserve_exact(source.len()).map_err(|_| crate::allocation::error(PURPOSE, "not enough memory"))?;
    copy.push_str(source);
    Ok(copy)
}

fn copy_contour(contour: &Contour, used: &mut usize, limit: usize) -> Result<Contour> {
    Ok(match contour {
        Contour::Linear => Contour::Linear,
        Contour::Custom { name, points, corners } => {
            Contour::Custom { name: copy_str(name, used, limit)?, points: copy_slice(points, used, limit)?, corners: copy_slice(corners, used, limit)? }
        }
    })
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
            let (name, id) = (copy_str(name, used, max_bytes)?, copy_str(id, used, max_bytes)?);
            Ok(Fill::Pattern { name, id, scale: *scale, angle: *angle, link: *link, phase: *phase })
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
            let mut stops = copy_slice(&g.stops, used, max_bytes)?;
            stops.iter_mut().for_each(|s| convert_color(&mut s.1, from, transform));
            let opacity_stops = copy_slice(&g.opacity_stops, used, max_bytes)?;
            Ok(FxPaint::Gradient(Gradient { stops, opacity_stops, ..*g }))
        }
        FxPaint::Pattern { name, id, scale } => {
            Ok(FxPaint::Pattern { name: copy_str(name, used, max_bytes)?, id: copy_str(id, used, max_bytes)?, scale: *scale })
        }
    }
}

fn project_shadow(s: &Shadow, from: ColorMode, transform: &craft_cms::Transform, used: &mut usize, max_bytes: usize) -> Result<Shadow> {
    let mut color = s.color;
    convert_color(&mut color, from, transform);
    Ok(Shadow { common: s.common.clone(), color, contour: copy_contour(&s.contour, used, max_bytes)?, ..*s })
}

fn project_glow(g: &Glow, from: ColorMode, transform: &craft_cms::Transform, used: &mut usize, max_bytes: usize) -> Result<Glow> {
    let paint = project_fx_paint(&g.paint, from, transform, used, max_bytes)?;
    Ok(Glow { common: g.common.clone(), paint, contour: copy_contour(&g.contour, used, max_bytes)?, ..*g })
}

fn project_effect(effect: &Effect, from: ColorMode, transform: &craft_cms::Transform, used: &mut usize, max_bytes: usize) -> Result<Effect> {
    Ok(match effect {
        Effect::DropShadow(s) => Effect::DropShadow(project_shadow(s, from, transform, used, max_bytes)?),
        Effect::InnerShadow(s) => Effect::InnerShadow(project_shadow(s, from, transform, used, max_bytes)?),
        Effect::OuterGlow(g) => Effect::OuterGlow(project_glow(g, from, transform, used, max_bytes)?),
        Effect::InnerGlow(g) => Effect::InnerGlow(project_glow(g, from, transform, used, max_bytes)?),
        Effect::Stroke(s) => {
            let paint = match &s.paint {
                FxPaint::Gradient(g) => {
                    let opacity_stops = copy_slice(&g.opacity_stops, used, max_bytes)?;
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
            let opacity_stops = copy_slice(&gradient.opacity_stops, used, max_bytes)?;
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
            let copy = Gradient { stops: proj.stops, opacity_stops, ..*gradient };
            Effect::GradientOverlay { common: common.clone(), gradient: copy, dither: *dither, interpolation: None }
        }
        Effect::PatternOverlay { common, name, id, scale, angle, link, phase } => {
            let (name, id) = (copy_str(name, used, max_bytes)?, copy_str(id, used, max_bytes)?);
            Effect::PatternOverlay { common: common.clone(), name, id, scale: *scale, angle: *angle, link: *link, phase: *phase }
        }
        Effect::Satin(s) => {
            let mut color = s.color;
            convert_color(&mut color, from, transform);
            Effect::Satin(Satin { common: s.common.clone(), color, contour: copy_contour(&s.contour, used, max_bytes)?, ..*s })
        }
        Effect::BevelEmboss(b) => {
            let (mut highlight_color, mut shadow_color) = (b.highlight_color, b.shadow_color);
            convert_color(&mut highlight_color, from, transform);
            convert_color(&mut shadow_color, from, transform);
            let contour = match &b.contour {
                Some(c) => Some(BevelContour { contour: copy_contour(&c.contour, used, max_bytes)?, ..*c }),
                None => None,
            };
            let texture = match &b.texture {
                Some(t) => Some(BevelTexture { name: copy_str(&t.name, used, max_bytes)?, id: copy_str(&t.id, used, max_bytes)?, ..*t }),
                None => None,
            };
            Effect::BevelEmboss(Bevel {
                gloss_contour: copy_contour(&b.gloss_contour, used, max_bytes)?,
                highlight: b.highlight.clone(),
                highlight_color,
                shadow: b.shadow.clone(),
                shadow_color,
                contour,
                texture,
                ..*b
            })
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

    let mut project = |layer: &Layer| {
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
            let dashes = copy_slice(&stroke.dashes, &mut used, max_bytes)?;
            let projected_stroke = ShapeStroke { paint: project_fill(&stroke.paint, doc.mode, &transform, &mut used, max_bytes)?, dashes, ..*stroke };
            prepared_shapes.push(PreparedShape::new(layer.id, fill, Some(projected_stroke)));
        }
        Ok(())
    };
    // RGB gradient stops are separated with the document's own profile, as Mode does (#28530).
    photocraft_color::convert::with_cmyk_space(photocraft_compose::cmyk_space(doc).as_ref(), || walk_visible(&doc.layers, 0, &mut project))?;

    prepared_gradients.sort_unstable_by_key(PreparedGradient::layer);
    prepared_effects.sort_unstable_by_key(PreparedEffects::layer);
    prepared_shapes.sort_unstable_by_key(PreparedShape::layer);
    let result = Prepared {
        transform,
        gradients: prepared_gradients,
        effects: prepared_effects,
        shapes: prepared_shapes,
        preparation_bytes: used,
        max_effect_bytes: max_bytes.saturating_sub(used) as u64,
    };
    if !gray_bands::supports_styles(doc, &result.styles()) {
        return Err(crate::allocation::error(PURPOSE, "the prepared style set does not match the source graph"));
    }
    Ok(Some(result))
}
