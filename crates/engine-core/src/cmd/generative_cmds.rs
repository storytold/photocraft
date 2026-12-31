//! A generative layer's own commands. The layer shows one
//! of its variations: `layer.generative.selectVariation` shows another. Like a smart object it is
//! its own kind of layer (#17243): a transform moves every variation (`transform_cmds`), painting
//! its pixels is refused until Layer › Rasterize › Layer makes it a plain pixel layer
//! ([`PAINT_REFUSAL`]), and a PSD keeps the prompt and the variations (`photocraft_io`).

use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// Shows another variation of a generative layer.
pub const SELECT_VARIATION: &str = "layer.generative.selectVariation";

/// The refusal of a pixel edit (a brush stroke, a fill) on a generative layer: as on a smart
/// object, its pixels are only painted once it is rasterized.
pub const PAINT_REFUSAL: &str =
    "this generative layer must be rasterized before its pixels can be edited (Layer › Rasterize › Layer); its other variations will no longer be available";

/// The generative layer `p` names (`layer`: an id, or a name or other selector as every layer
/// command takes it), or the active layer when `p` names none; `None` when that layer is not a
/// generative layer. A `layer` that names no layer is an error, never the active layer.
fn generative_target(s: &Session, p: &Value) -> Result<Option<LayerId>> {
    let Some(st) = s.active() else { return Ok(None) };
    let id = match crate::commands::explicit_layer(s, p)? {
        Some(id) => id,
        None => match st.active_layer {
            Some(id) => id,
            None => return Ok(None),
        },
    };
    Ok(st.doc.layer(id).is_some_and(|l| l.generative.is_some()).then_some(id))
}

impl Session {
    /// The active layer when it is a generative layer, for the Properties panel's variations.
    pub fn generative_layer(&self) -> Option<LayerId> {
        generative_target(self, &Value::Null).ok().flatten()
    }
}

/// Showing another variation replaces the layer's pixels, so a pixel lock or Lock All on the
/// layer or a group around it refuses it, as it refuses painting.
fn check_unlocked(s: &Session, layer: LayerId) -> Result<()> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    super::enabled::check_pixels_unlocked(&st.doc, layer)
}

fn select_enabled(s: &Session) -> std::result::Result<(), String> {
    let layer = s.generative_layer().ok_or_else(|| "the active layer is not a generative layer".to_string())?;
    check_unlocked(s, layer).map_err(|e| e.to_string())
}

fn select_variation(s: &mut Session, p: &Value) -> Result<Value> {
    let bad = |msg: String| EngineError::BadParams { cmd: SELECT_VARIATION.into(), msg };
    let layer = generative_target(s, p)?.ok_or_else(|| bad("select a generative layer first".into()))?;
    let index = p.get("index").and_then(Value::as_u64).ok_or_else(|| bad("`index` must be a variation number from 0".into()))?;
    let index = usize::try_from(index).unwrap_or(usize::MAX);
    let count = s.active().and_then(|st| st.doc.layer(layer)).and_then(|l| l.generative.as_ref()).map_or(0, |g| g.variations.len());
    if index >= count {
        return Err(bad(format!("this generative layer has {count} variations")));
    }
    check_unlocked(s, layer)?;
    let gone = || EngineError::Other("the generative layer is gone".into());
    s.edit("Generative Variation", |doc, _| {
        let l = doc.layer_mut(layer).ok_or(EngineError::NoLayer(layer))?;
        let g = std::sync::Arc::make_mut(l.generative.as_mut().ok_or_else(gone)?);
        g.selected = index;
        // The variations are kept transformed with the layer, so the copy needs no placing.
        let shown = g.variations.get(index).cloned().ok_or_else(gone)?;
        *l.surface_mut().ok_or_else(|| EngineError::Other("the generative layer has no pixels".into()))? = shown;
        Ok(())
    })?;
    Ok(json!({"layer": layer.0, "index": index}))
}

/// The generative layer's commands.
pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: SELECT_VARIATION,
        label: "Generative Variation",
        menu: &[],
        shortcut: None,
        params: r#"{"index":uint,"layer":id?} makes the active generative layer (or `layer`) show variation `index` (0 = the first)."#,
        enabled: select_enabled,
        run: select_variation,
        journal: true,
    }]
}

#[cfg(test)]
#[path = "generative_pixel_edits_refused_tests.rs"]
mod generative_pixel_edits_refused_tests;
