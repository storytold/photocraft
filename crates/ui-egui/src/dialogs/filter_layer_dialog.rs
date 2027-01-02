//! Re-editing a filter layer (#11408): double-clicking its thumbnail reopens its filter's dialog on
//! the layer's parameters. The dialog captures the document and the layer; its preview and OK run
//! `layer.setFilterLayer` on that layer instead of the filter command, as a smart filter's editor
//! runs `layer.smartFilter.setParams`.

use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// Whether `captured` is a filter layer target made by [`open`].
pub(crate) fn is_target(captured: &Value) -> bool {
    captured.get("filterLayer").is_some_and(Value::is_u64) && captured.get("doc").is_some_and(Value::is_u64)
}

/// The command a filter layer editor's preview and OK run on the captured layer: `layer.setFilterLayer`
/// with the dialog's `params`. Refused when the active document is no longer the one the editor
/// opened on, or the layer is gone or no longer a filter layer.
pub(crate) fn params_command(app: &PhotocraftApp, target: &Value, mut params: Value) -> Result<(String, Value), String> {
    let invalid = || tl!("The filter layer's dialog lost its target. Reopen its dialog.").to_string();
    let layer = target.get("filterLayer").and_then(Value::as_u64).ok_or_else(invalid)?;
    let doc = target.get("doc").and_then(Value::as_u64).ok_or_else(invalid)?;
    let st = app.session.active().ok_or_else(|| tl!("No document is open.").to_string())?;
    let Some(LayerContent::Filter(filter)) = st.doc.layer(LayerId(layer)).map(|l| &l.content).filter(|_| st.doc.id.0 == doc) else {
        return Err(tl!("The document or filter layer changed. Reopen its dialog.").into());
    };
    if filter.command == crate::filter_dialog::reduce_noise_rows::COMMAND {
        crate::filter_dialog::reduce_noise_rows::switch_off_left_out(&filter.params, &mut params);
    }
    Ok((photocraft_engine::filter_layer::SET.into(), json!({"layer": layer, "params": params})))
}

/// Reopen the dialog of filter layer `layer`'s filter on the layer's parameters (a double-click on
/// its thumbnail, or Layer › Layer Content Options…). A filter without parameters (Blur, Find
/// Edges…) has no dialog: there is nothing to edit, and no dialog opens (`None`).
pub fn open(app: &mut PhotocraftApp, layer: LayerId) -> Result<Option<craft::ui::dialog::DialogId>, String> {
    let st = app.session.active().ok_or_else(|| tl!("No document is open.").to_string())?;
    let Some(LayerContent::Filter(f)) = st.doc.layer(layer).map(|l| &l.content) else { return Err(tl!("The layer is not a filter layer.").to_string()) };
    let command = f.command.clone();
    let params = f.params.as_object().cloned().unwrap_or_default();
    let target = json!({"doc": st.doc.id.0, "filterLayer": layer.0});
    if !crate::filter_dialog::has_dialog(&command) {
        return Ok(None);
    }
    app.filter_preview = None;
    crate::filter_dialog::open_smart_edit(app, &command, &params, target).map(Some)
}

#[cfg(test)]
mod tests;
