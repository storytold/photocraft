//! #10882: the Layers panel filter's Selected type, and Select › Isolate Layers, which is that type, as in the
//! reference application. Selected lists the layers selected when it was picked, each without the groups and
//! artboards that hold them: a snapshot, so a click on one listed row or a layer added to the selection later doesn't
//! change the list, and picking the type again takes a new one. With nothing selected nothing is listed ("No layers
//! match the filter."). The set is the active document's `DocState::isolated_layers`, which `select.isolateLayers`
//! takes and drops; the type and Isolate Layers are one state, the panel's filter type and that set kept in step
//! here ([`sync`] when the type changes, [`follow`] when the command runs).

use craft::layers::ui::filter::{FilterBy, LayerFilter};
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// The command that takes (`{"on": true}`) and drops (`{"on": false}`) the Selected set.
pub(crate) const ISOLATE: &str = "select.isolateLayers";

/// Whether the Selected type lists `id`. `stored` is the panel's filter as stored when the model was built: while it
/// is Selected the snapshot `set` decides; while it is another type, the Selected the panel is being switched to in
/// this pass lists the selection it is about to take, so the switch deselects nothing.
pub(crate) fn lists(stored: &LayerFilter, set: &[LayerId], selected: &[LayerId], id: &LayerId) -> bool {
    if stored.by == FilterBy::Selected { set.contains(id) } else { selected.contains(id) }
}

/// The params Isolate Layers runs with in the app: without `on` it toggles the panel's Selected type, so the menu
/// item, the canvas pickers, an action step and `engine.execute` turn it off while the panel lists Selected.
pub(crate) fn params_for_run(app: &PhotocraftApp, params: Value) -> Value {
    if params.get("on").is_some_and(|on| !on.is_null()) {
        return params;
    }
    let mut params = if params.is_object() { params } else { json!({}) };
    params["on"] = json!(app.ui.layer_filter.by != FilterBy::Selected);
    params
}

/// Follow an Isolate Layers reply in the panel: turned on, the filter type becomes Selected; turned off, a Selected
/// filter goes back to Kind with no toggle on, which lists every layer (PhotoCraft's filter row has no on/off switch).
/// [`crate::PhotocraftApp::run`] calls it after every Isolate Layers.
pub(crate) fn follow(app: &mut PhotocraftApp, reply: &Value) {
    let on = reply["isolated"].as_bool().unwrap_or(false);
    let mut filter = app.ui.layer_filter.clone();
    match (on, filter.by == FilterBy::Selected) {
        (true, false) => filter.by = FilterBy::Selected,
        (false, true) => {
            filter.by = FilterBy::Kind;
            filter.kinds.clear();
        }
        _ => return,
    }
    app.ui.layer_filter = filter;
    // Selected lists the selection it just took and Kind with no toggle lists every layer, so this deselects nothing
    // today; it keeps the rule that a filter change deselects what it hides. A refused deselection keeps the filter as
    // the command left it and says why in the status bar.
    if let Err(error) = super::deselect_hidden(app) {
        app.ui.status = error;
        app.ui.status_error = true;
    }
}

/// After the panel's filter changed from `before` (the type select, `ui.set {layerFilter}`): picking Selected takes
/// the selected layers as its set and leaving it drops the set, through `select.isolateLayers`, so Select › Isolate
/// Layers, `ui.inspect` and automation see the same state. With no layer selected the command is unavailable and the
/// set stays as it is.
pub(crate) fn sync(app: &mut PhotocraftApp, before: &LayerFilter) -> Result<(), String> {
    let selected = app.ui.layer_filter.by == FilterBy::Selected;
    if selected == (before.by == FilterBy::Selected) || !app.session.is_enabled(ISOLATE) {
        return Ok(());
    }
    app.run(ISOLATE, json!({"on": selected})).map(drop)
}
