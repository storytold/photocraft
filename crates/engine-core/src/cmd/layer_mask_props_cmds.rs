//! Non-destructive pixel-mask properties: density and feather leave the mask pixels intact. Also the mask's reset to
//! white, which keeps those properties.

use photocraft_doc::LayerId;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

pub const EDIT: &str = "layer.layerMask.edit";

/// Resets the pixel mask to white (the contextual task bar's Reset layer mask, #16753).
pub const RESET: &str = "layer.layerMask.reset";

fn bad(msg: impl Into<String>) -> EngineError {
    bad_in(EDIT, msg)
}

fn bad_in(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

/// The layer `p` names (`layer`, default the active layer) in the active document, refusing a stale `document`.
fn target(s: &Session, p: &Value, cmd: &str) -> Result<LayerId> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    if let Some(document) = p.get("document")
        && document.as_u64() != Some(st.doc.id.0)
    {
        return Err(bad_in(cmd, "the target document is no longer active"));
    }
    match p.get("layer") {
        Some(v) => Ok(LayerId(v.as_u64().ok_or_else(|| bad_in(cmd, "`layer` must be an unsigned layer id"))?)),
        None => st.active_layer.ok_or_else(|| bad_in(cmd, "no layer given and no active layer")),
    }
}

fn number(p: &Value, name: &str, max: f64) -> Result<Option<f32>> {
    p.get(name)
        .map(|v| {
            v.as_f64()
                .filter(|n| n.is_finite() && (0.0..=max).contains(n))
                .map(|n| n as f32)
                .ok_or_else(|| bad(format!("`{name}` must be a finite number within 0..{max}")))
        })
        .transpose()
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    if !p.is_object() {
        return Err(bad("params must be an object"));
    }
    let density = number(p, "density", 100.0)?.map(|d| d / 100.0);
    let feather = number(p, "feather", 1000.0)?;
    if density.is_none() && feather.is_none() {
        return Err(bad("density or feather is required"));
    }
    let id = target(s, p, EDIT)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let layer = st.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let mask = layer.mask.as_ref().ok_or_else(|| bad("the target layer has no pixel mask"))?;
    let (density, feather) = (density.unwrap_or(mask.density), feather.unwrap_or(mask.feather));
    // A change of one property is named after it, as in the reference application; both at once keep the general name.
    let label = match (density != mask.density, feather != mask.feather) {
        (true, false) => "Layer Mask Density Change",
        (false, true) => "Layer Mask Feather Change",
        _ => "Edit Layer Mask",
    };
    if (density, feather) != (mask.density, mask.feather) {
        s.edit(label, |doc, _| {
            let layer = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
            let mask = layer.mask.as_mut().ok_or_else(|| bad("the target layer has no pixel mask"))?;
            (mask.density, mask.feather) = (density, feather);
            Ok(())
        })?;
    }
    Ok(json!({"layer": id.0, "density": density * 100.0, "feather": feather}))
}

/// Fills the layer's pixel mask with white, revealing the whole layer, in one step. Enabled, linked, density and
/// feather stay as they are.
fn reset(s: &mut Session, p: &Value) -> Result<Value> {
    if !(p.is_object() || p.is_null()) {
        return Err(bad_in(RESET, "params must be an object"));
    }
    let id = target(s, p, RESET)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let layer = st.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if layer.mask.is_none() {
        return Err(bad_in(RESET, "the target layer has no pixel mask"));
    }
    s.edit("Reset mask", |doc, _| {
        let layer = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        let mask = layer.mask.as_mut().ok_or_else(|| bad_in(RESET, "the target layer has no pixel mask"))?;
        mask.surface = Surface::with_default(mask.surface.format(), &[1.0]);
        Ok(())
    })?;
    Ok(json!({"layer": id.0}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: EDIT,
            label: "Edit Layer Mask",
            menu: &[],
            shortcut: None,
            params: r##"{"layer":id? (default active),"document":id? (reject a stale dialog),"density":0..100?,"feather":0..1000? (pixels)} → {layer,density,feather}; at least one property required; mask pixels are preserved"##,
            enabled: |s| s.active().map(|_| ()).ok_or_else(|| "no document open".into()),
            run: edit,
            journal: true,
        },
        CommandSpec {
            id: RESET,
            label: "Reset Layer Mask",
            menu: &[],
            shortcut: None,
            params: r##"{"layer":id? (default active),"document":id? (reject a stale request)} → {layer}; fills the pixel mask with white in one step; enabled, linked, density and feather are kept"##,
            enabled: |s| s.active().map(|_| ()).ok_or_else(|| "no document open".into()),
            run: reset,
            journal: true,
        },
    ]
}

#[cfg(test)]
mod tests;
