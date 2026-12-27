//! One fallible gradient preparation per capture, borrowed by every compositor band.

use super::bad;
use crate::color_cmds::ColorExt;
use crate::{EngineError, Result, Session};
use photocraft_color::ColorMode;
use photocraft_compose::{
    gradient_fill::Ramp,
    gray_bands::{self, PreparedGradient},
};
use photocraft_doc::{Fill, Layer, LayerContent};

const PURPOSE: &str = "preparing native Gray brush gradients";

pub(super) struct Prepared {
    pub transform: craft_cms::Transform,
    pub gradients: Vec<PreparedGradient>,
    pub preparation_bytes: usize,
}

fn gradients(layers: &[Layer], depth: usize, visit: &mut impl FnMut(&Layer, &Fill) -> Result<()>) -> Result<()> {
    if depth > 64 {
        return Err(crate::allocation::error(PURPOSE, "the layer tree is too deep"));
    }
    for layer in layers.iter().filter(|layer| layer.visible) {
        match &layer.content {
            LayerContent::Group(group) => gradients(&group.children, depth + 1, visit)?,
            LayerContent::Fill(fill @ Fill::Gradient { .. }) => visit(layer, fill)?,
            _ => {}
        }
    }
    Ok(())
}

fn charge(used: &mut usize, bytes: usize, limit: usize) -> Result<()> {
    *used = used.checked_add(bytes).ok_or_else(|| crate::allocation::error(PURPOSE, "requested size overflowed"))?;
    if *used > limit {
        return Err(crate::allocation::error(PURPOSE, "gradient preparation exceeds the working memory budget"));
    }
    Ok(())
}

/// Unsupported effects, patterns and strokes keep their old capture path before any gradient
/// buffers are allocated. `max_bytes` is the aggregate budget left after density/selection/bands.
pub(super) fn prepare(s: &Session, max_bytes: usize) -> Result<Option<Prepared>> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    if !gray_bands::supports_gradient_sources(doc) {
        return Ok(None);
    }
    let transform = craft_cms::Transform::new(
        &s.color().document_profile(doc),
        &s.color().working(ColorMode::Grayscale),
        s.color().settings.intent(),
        s.color().settings.bpc,
    )
    .map_err(|e| bad("brush.defineFromSelection", format!("cannot convert brush source to gray: {e}")))?;
    let mut count = 0usize;
    gradients(&doc.layers, 0, &mut |_, _| {
        count = count.checked_add(1).ok_or_else(|| crate::allocation::error(PURPOSE, "too many gradient layers"))?;
        Ok(())
    })?;
    let mut used = 0usize;
    charge(
        &mut used,
        count.checked_mul(std::mem::size_of::<PreparedGradient>()).ok_or_else(|| crate::allocation::error(PURPOSE, "requested size overflowed"))?,
        max_bytes,
    )?;
    let mut prepared = crate::allocation::capacity(count, PURPOSE)?;
    gradients(&doc.layers, 0, &mut |layer, fill| {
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
        prepared.push(entry);
        Ok(())
    })?;
    prepared.sort_unstable_by_key(PreparedGradient::layer);
    if !gray_bands::supports_with_gradients(doc, &prepared) {
        return Err(crate::allocation::error(PURPOSE, "the prepared gradient set does not match the source graph"));
    }
    Ok(Some(Prepared { transform, gradients: prepared, preparation_bytes: used }))
}
