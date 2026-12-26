//! #10882: the Layers panel filter's Selected type, and Select › Isolate Layers, which is that type, as in the
//! reference application. Selected lists the layers selected when it was picked, each without the groups and
//! artboards that hold them: a snapshot, so a click on one listed row or a layer added to the selection later doesn't
//! change the list; a layer made meanwhile joins it (#27799), and picking the type again takes a new one. With nothing selected nothing is listed ("No layers
//! match the filter."). The set is the active document's `DocState::isolated_layers`, which `select.isolateLayers`
//! takes and drops; Isolate Layers is the filter's Selected type with the switch on (#18186, [`isolating`]), the panel's
//! filter and that set kept in step here ([`sync`] when the type or the switch changes, [`follow`] when the command
//! runs). Turning the switch off and on again takes a new snapshot.

use craft::layers::ui::filter::{FilterBy, LayerFilter};
use photocraft_doc::{Document, LayerId};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::UiState;

/// The command that takes (`{"on": true}`) and drops (`{"on": false}`) the Selected set.
pub(crate) const ISOLATE: &str = "select.isolateLayers";

/// Whether the active document's filter is Selected and switched on: Select › Isolate Layers is on.
pub(crate) fn isolating(ui: &UiState) -> bool {
    !ui.layer_filter_off && ui.layer_filter.by == FilterBy::Selected
}

/// Whether the Selected type lists `id`: it, or a group or artboard that holds it (#27796), is in the set. `stored` is
/// the panel's filter as stored when the model was built: while it is Selected the snapshot `set` decides; while it is
/// another type, the Selected the panel is being switched to in this pass lists the selection it is about to take, so
/// the switch deselects nothing.
pub(crate) fn lists(stored: &LayerFilter, set: &[LayerId], selected: &[LayerId], doc: &Document, id: &LayerId) -> bool {
    let set = if stored.by == FilterBy::Selected { set } else { selected };
    let index = doc.layers.index();
    std::iter::successors(Some(*id), |at| index.parent(*at)).any(|at| set.contains(&at))
}

/// The params Isolate Layers runs with in the app: without `on` it toggles the panel's Selected type, so the
/// menu item, the canvas pickers, an action step and `engine.execute` turn it off while the panel filters by Selected.
pub(crate) fn params_for_run(app: &PhotocraftApp, params: Value) -> Value {
    if params.get("on").is_some_and(|on| !on.is_null()) {
        return params;
    }
    let mut params = if params.is_object() { params } else { json!({}) };
    params["on"] = json!(!isolating(&app.ui));
    params
}

/// Follow an Isolate Layers reply in the panel: turned on, the filter type becomes Selected and the switch turns on;
/// turned off, a Selected filter is switched off and keeps its type, as in the reference application (#18186).
/// [`crate::PhotocraftApp::run`] calls it after every Isolate Layers.
pub(crate) fn follow(app: &mut PhotocraftApp, reply: &Value) {
    let on = reply["isolated"].as_bool().unwrap_or(false);
    match (on, isolating(&app.ui)) {
        (true, false) => {
            app.ui.layer_filter.by = FilterBy::Selected;
            app.ui.layer_filter_off = false;
        }
        (false, true) => app.ui.layer_filter_off = true,
        _ => return,
    }
    // Selected lists the selection it just took and off lists every layer, so nothing is hidden; a refused deselection keeps
    // the filter as the command left it and says why in the status bar.
    if let Err(error) = super::deselect_hidden(app) {
        app.ui.status = error;
        app.ui.status_error = true;
    }
}

/// After the panel's filter or its switch changed (the type select, the switch, `ui.set {layerFilter}`), `was` telling
/// whether it was [`isolating`] before: starting Selected (picking it, or switching it on) takes the selected layers as
/// its set and ending it drops the set, through `select.isolateLayers`, so Select › Isolate Layers, `ui.inspect` and
/// automation see the same state. With no active layer, taking a set is unavailable: the snapshot is then the empty
/// selection, so the old set is dropped and the filter stays Selected and on, listing nothing.
pub(crate) fn sync(app: &mut PhotocraftApp, was: bool) -> Result<(), String> {
    let now = isolating(&app.ui);
    if now == was || app.session.active().is_none() {
        return Ok(());
    }
    if !now || app.session.is_enabled_with(ISOLATE, &json!({"on": true})) {
        return app.run(ISOLATE, json!({"on": now})).map(drop);
    }
    // Dropping the set reads as Isolate Layers turned off, which [`follow`] answers by switching the filter off: the
    // filter this sync stores stays as it is.
    let reply = app.run(ISOLATE, json!({"on": false}));
    app.ui.layer_filter_off = false;
    reply.map(drop)
}
