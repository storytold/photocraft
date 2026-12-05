//! The Properties panel menu's Reset <kind> (#19661): an adjustment layer back to its kind's defaults, as the panel's
//! Reset button does, as one history state named after the kind. Greyed while the layer already holds them.

use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::{Value, json};

use crate::cmd::{CommandSpec, EngineError, Result, Session, adjustment_kind, bad, layer_param};

const ID: &str = "layer.resetAdjustment";

pub(super) fn spec() -> CommandSpec {
    CommandSpec {
        id: ID,
        label: "Reset Adjustment",
        menu: &[],
        shortcut: None,
        params: r#"{"layer":id?} → {"layer":id,"changed":bool} (the adjustment layer's values back to its kind's defaults, one history state "Reset <kind>"; a layer already at its defaults is left as it is and records nothing)"#,
        enabled: resettable,
        run,
        journal: true,
    }
}

/// The adjustment of layer `id` and its kind's defaults in the document's mode; an error for another kind of layer or
/// an adjustment kept as imported.
fn current_and_defaults(s: &Session, id: LayerId) -> Result<(Adjustment, Adjustment)> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let layer = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let LayerContent::Adjustment(current) = &layer.content else {
        return Err(bad(ID, "the target must be an adjustment layer"));
    };
    if matches!(current, Adjustment::Unsupported { .. }) {
        return Err(bad(ID, "this adjustment can't be edited (kept as imported)"));
    }
    let defaults = crate::adjust_params::default_for(adjustment_kind(current), doc.mode)?;
    Ok((current.clone(), defaults))
}

/// Enabled while the active layer is an adjustment layer whose values differ from its kind's defaults.
fn resettable(s: &Session) -> std::result::Result<(), String> {
    let id = s.active().and_then(|d| d.active_layer).ok_or("no active layer")?;
    let (current, defaults) = current_and_defaults(s, id).map_err(|e| e.to_string())?;
    if current == defaults {
        return Err("the adjustment already holds its defaults".into());
    }
    Ok(())
}

fn run(s: &mut Session, params: &Value) -> Result<Value> {
    let id = layer_param(s, params)?;
    let (current, defaults) = current_and_defaults(s, id)?;
    if current == defaults {
        return Ok(json!({"layer": id.0, "changed": false}));
    }
    s.edit(&format!("Reset {}", current.label()), |doc, _| {
        let layer = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        layer.content = LayerContent::Adjustment(defaults);
        Ok(json!({"layer": id.0, "changed": true}))
    })
}
