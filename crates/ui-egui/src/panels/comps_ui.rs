//! Window › Layer Comps panel (a tab of the History card).
//!
//! The rows come from the document's comps; the framework's `LayerCompsPanel` draws them and
//! reports events, and every event runs as a `layerComp.*` engine command. The selection is
//! `UiState::layer_comp_selected`.

use craft::behavior::{EditEvent, Mixed};
use craft::layers::ui::comps::{CompOption, LayerCompRow, LayerCompsEvent, LayerCompsPanel};
use craft::ui::contract::Bind;
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::CommandRef;
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// The comp footer and row actions act on, and Layer Comps to Files exports as the selected one: the panel selection if it was made on this document and is still
/// valid, else the marked comp. Comp ids are numbered per document, so a selection made on another one
/// is not this document's.
pub fn target(app: &PhotocraftApp) -> Option<u32> {
    let doc = &app.session.active()?.doc;
    let selected = app.ui.layer_comp_selected.filter(|_| app.ui.layer_comp_selected_doc == Some(doc.id));
    selected.filter(|id| doc.comp(*id).is_some()).or(doc.last_applied_comp.filter(|id| doc.comp(*id).is_some()))
}

/// The comp the panel highlights: the [`target`], but none after a Delete until one is selected or applied (#30484).
pub(crate) fn highlighted(app: &PhotocraftApp) -> Option<u32> {
    let cleared = app.session.active()?.no_comp_selected;
    target(app).filter(|_| !cleared)
}

/// Selects `comp` (or nothing) in the Layer Comps panel, for the active document.
pub fn select(app: &mut PhotocraftApp, comp: Option<u32>) {
    app.ui.layer_comp_selected_doc = app.session.active().map(|st| st.doc.id);
    app.ui.layer_comp_selected = comp;
    set_cleared(app, false);
}

/// Leaves no comp highlighted in the active document.
pub(crate) fn clear_selection(app: &mut PhotocraftApp) {
    select(app, None);
    set_cleared(app, true);
}

fn set_cleared(app: &mut PhotocraftApp, cleared: bool) {
    let changes = app.session.active().is_some_and(|st| st.no_comp_selected != cleared);
    if let Some(st) = app.session.active_mut().filter(|_| changes) {
        st.no_comp_selected = cleared;
    }
}

fn run(app: &mut PhotocraftApp, id: &str, p: Value) {
    if let Err(e) = app.run(id, p) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// Previous or Next: `command` with the comp the panel highlights, unless that is the applied one: an action then records a
/// step from the comp that is applied when it plays. The one it applies is the selected one afterwards (#30497).
fn step(app: &mut PhotocraftApp, command: &str) {
    let applied = app.session.active().and_then(|st| st.doc.last_applied_comp);
    let params = match highlighted(app).filter(|comp| Some(*comp) != applied) {
        Some(comp) => json!({ "selected": [comp] }),
        None => json!({}),
    };
    match app.run(command, params) {
        Ok(_) => {
            let applied = app.session.active().and_then(|st| st.doc.last_applied_comp);
            select(app, applied);
        }
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

/// The panel menu has no rows: Move Up and Move Down belong to the row menu.
pub(crate) fn panel_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    Vec::new()
}

/// The panel has no menu commands to run.
pub(crate) fn run_fired(_app: &mut PhotocraftApp, _ctx: &egui::Context, _command: &CommandRef) -> crate::panels::registry::PanelRun {
    crate::panels::registry::PanelRun::NotHandled
}

fn option_key(option: CompOption) -> Option<&'static str> {
    match option {
        CompOption::Visibility => Some("visibility"),
        CompOption::Position => Some("position"),
        CompOption::Appearance => Some("appearance"),
        _ => None,
    }
}

/// The commands of one option-toggle event. The events of a gesture share a coalesce key, so a
/// sweep and its restore after Escape are one undo step; a `Set` is a step of its own.
fn option_commands(comps: &[u64], option: CompOption, edit: &EditEvent<bool>) -> Vec<(&'static str, Value)> {
    let Some(key) = option_key(option) else { return Vec::new() };
    let (value, gesture) = match edit {
        EditEvent::Update { id, value, .. } => (*value, Some(id.0)),
        EditEvent::Commit { id, after, .. } => (*after, Some(id.0)),
        EditEvent::Set { after, .. } => (*after, None),
        EditEvent::Cancel { id, before: Some(Mixed::Same(v)), .. } => (*v, Some(id.0)),
        _ => return Vec::new(),
    };
    comps
        .iter()
        .map(|comp| {
            let mut p = json!({ "comp": comp, key: value });
            if let Some(g) = gesture {
                p["coalesce"] = json!(format!("comp-option-{g}"));
            }
            ("layerComp.setOptions", p)
        })
        .collect()
}

/// The Layer Comps panel.
pub fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let (rows, document, last_state_applied) = match app.session.active() {
        Some(st) => {
            let doc = &st.doc;
            let rows: Vec<LayerCompRow> = doc
                .layer_comps
                .iter()
                .map(|c| {
                    LayerCompRow::new(u64::from(c.id), c.name.clone())
                        .comment(c.comment.clone())
                        .applied(doc.last_applied_comp == Some(c.id))
                        .missing(c.missing_layers(doc).len())
                        .visibility(c.apply_visibility)
                        .position(c.apply_position)
                        .appearance(c.apply_appearance)
                })
                .collect();
            (rows, Some(doc.id.0), doc.last_applied_comp.is_none())
        }
        None => (Vec::new(), None, false),
    };
    // The panel highlights the fallback target, but only a change the user made is stored as the selection.
    let shown = highlighted(app).map(u64::from);
    let mut selected = shown;
    let mut panel = LayerCompsPanel::new(tl!("Layer Comps"), &rows, Bind::bound(&mut selected)).last_state_applied(last_state_applied);
    panel = match document {
        Some(document) => panel.document(document),
        None => panel.empty(tl!("No document")),
    };
    let events = panel.show(ui).events;
    if selected != shown {
        select(app, selected.map(|id| id as u32));
    }

    for event in events {
        match event {
            LayerCompsEvent::RestoreLastDocumentState => {
                let can = app.session.active().is_some_and(|s| s.doc.last_document_state.is_some() && s.doc.last_applied_comp.is_some());
                if can {
                    run(app, "layerComp.restoreLastDocumentState", json!({}));
                }
            }
            LayerCompsEvent::Select(id) => select(app, Some(id as u32)),
            LayerCompsEvent::Apply(comp) => run(app, "layerComp.apply", json!({ "comp": comp })),
            LayerCompsEvent::Rename { comp, name, .. } => run(app, "layerComp.rename", json!({ "comp": comp, "name": name })),
            LayerCompsEvent::Reorder { comp, index, .. } => {
                select(app, Some(comp as u32));
                run(app, "layerComp.reorder", json!({ "comp": comp, "index": index }));
            }
            LayerCompsEvent::SetOption { comps, option, edit, .. } => {
                for (id, p) in option_commands(&comps, option, &edit) {
                    run(app, id, p);
                }
            }
            LayerCompsEvent::ClearWarning(comp) => run(app, "layerComp.updateWarnings", json!({ "clear": true, "comp": comp })),
            LayerCompsEvent::Previous => step(app, "layerComp.previous"),
            LayerCompsEvent::Next => step(app, "layerComp.next"),
            LayerCompsEvent::Update(comp) => run(app, "layerComp.update", json!({ "comp": comp })),
            LayerCompsEvent::New => {
                run(app, "layerComp.new", json!({}));
                let last = app.session.active().and_then(|d| d.doc.last_applied_comp);
                select(app, last);
            }
            LayerCompsEvent::Delete(comp) => crate::dialogs::delete_layer_comp_prompt::delete(app, comp as u32),
            _ => {}
        }
    }
}

#[cfg(test)]
#[path = "comps_panel_height_tests.rs"]
mod comps_panel_height_tests;

#[cfg(test)]
#[path = "comps_step_selection_tests.rs"]
mod comps_step_selection_tests;
