//! The Properties panel menu's Reset <kind> (#19661): an adjustment layer back to its kind's defaults, as the panel's
//! Reset button does, as one history state named after the kind. Greyed while the layer already holds them, and refused
//! there like every greyed command: dispatch checks the same precondition the menu does.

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
        params: r#"{"layer":id?} → {"layer":id} (the adjustment layer's values back to its kind's defaults, one history state "Reset <kind>"; disabled while the layer already holds its defaults)"#,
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

/// Enabled while the active layer (the `"layer"` param's, when given) is an adjustment layer whose values differ from
/// its kind's defaults. `Session::admit` refuses the command otherwise, so `run` never sees a layer at its defaults.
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
    let history_name = match current {
        Adjustment::Vibrance { .. } => "Reset Color and vibrance".to_string(),
        kind => format!("Reset {}", kind.label()),
    };
    s.edit(&history_name, |doc, _| {
        let layer = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        layer.content = LayerContent::Adjustment(defaults);
        Ok(json!({"layer": id.0}))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::EngineError;

    /// Dispatch refuses the reset while the layer holds its defaults, as the menu greys it, and records nothing; a
    /// changed layer resets as one history state.
    #[test]
    fn reset_adjustment_is_refused_at_the_defaults_and_resets_a_changed_layer_once() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
        let id = s.execute("layer.newAdjustmentLayer.vibrance", json!({})).unwrap()["layer"].clone();
        let states = |s: &crate::Session| s.active().unwrap().history.entries().len();

        let before = states(&s);
        let refused = s.execute(super::ID, json!({"layer": id}));
        assert!(matches!(&refused, Err(EngineError::Disabled(cmd, _)) if cmd == super::ID), "{refused:?}");
        assert_eq!(states(&s), before, "a refused reset records nothing");

        s.execute("layer.setAdjustment", json!({"vibrance": 40})).unwrap();
        let before = states(&s);
        s.execute(super::ID, json!({"layer": id})).unwrap();
        assert_eq!(states(&s), before + 1, "one history state");
        assert_eq!(s.active().unwrap().history.entries().last().map(String::as_str), Some("Reset Color and vibrance"));
        assert!(matches!(s.execute(super::ID, json!({})), Err(EngineError::Disabled(..))), "refused again once reset");
    }
}
