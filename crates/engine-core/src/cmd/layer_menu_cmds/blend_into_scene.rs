//! Layer › AI Blend into Scene (#19634): blends the active layer into the layers below it (colour,
//! light, shadows) through the suite's shared AI layer, never through a model or service of its own.
//!
//! The enable rule is the reference application's, measured row by row: exactly one layer is
//! targeted, and it is a visible, non-empty pixel layer or smart object (not the Background) whose
//! bounds do not cover the whole canvas in both directions, in an RGB, CMYK or Lab document at
//! 8 or 16 bits per channel.
//!
//! PhotoCraft has no bridge to the shared AI layer yet, so no provider can take the job: running
//! the command says so and leaves the document as it was. It never reports success.

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::LayerContent;
use serde_json::Value;

use crate::{EngineError, Result, Session};

/// The command id.
pub const ID: &str = "layer.blendIntoScene";

/// The capability a provider of the shared AI layer offers for this blend.
pub const CAPABILITY: &str = "image.harmonize";

/// Why the command cannot run its job: no AI service of the shared layer is set up for it.
pub const NO_PROVIDER: &str = "no AI service is set up for blending a layer into the scene (capability image.harmonize); the document is unchanged";

pub(super) fn enabled(s: &Session) -> std::result::Result<(), String> {
    let st = s.active().ok_or("no document open")?;
    let doc = &st.doc;
    if !matches!(doc.mode, ColorMode::Rgb | ColorMode::Cmyk | ColorMode::Lab) {
        return Err("works in RGB, CMYK and Lab documents only".into());
    }
    if doc.depth == SampleType::F32 {
        return Err("works at 8 and 16 bits per channel only".into());
    }
    let id = st.active_layer.ok_or("no active layer")?;
    if st.selected_layers().len() > 1 {
        return Err("works on one layer at a time".into());
    }
    let l = doc.layer(id).ok_or("no active layer")?;
    if doc.is_background(id) {
        return Err("the Background cannot be blended into the layers below it".into());
    }
    if !matches!(l.content, LayerContent::Raster(_) | LayerContent::Smart(_)) {
        return Err(format!("active layer is {} {} layer, not a pixel layer or smart object", l.content.article(), l.content.kind_name()));
    }
    if !l.visible {
        return Err("the layer is hidden".into());
    }
    // Clear pixels are empty whatever colour they keep (the Eraser leaves it at zero alpha), so an erased layer is
    // empty and clear margins don't make a layer span the canvas.
    let b = l.surface().map(|s| s.covered_bounds()).filter(|b| !b.is_empty()).ok_or("the layer is empty")?;
    let canvas = doc.bounds();
    if b.x0 <= canvas.x0 && b.y0 <= canvas.y0 && b.x1 >= canvas.x1 && b.y1 >= canvas.y1 {
        return Err("the layer covers the whole canvas: nothing shows below it to blend into".into());
    }
    Ok(())
}

pub(super) fn run(_: &mut Session, _: &Value) -> Result<Value> {
    Err(EngineError::Other(NO_PROVIDER.into()))
}
