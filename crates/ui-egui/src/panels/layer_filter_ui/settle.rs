//! #27780: a layer the Layers panel filter hides does not stay selected after an action made it active (New Layer, Group,
//! Delete, undo, a click on the canvas) or took it out of the list (its eye, a rename), as in the reference application.
//! [`settle`] looks once a frame and after each control request, so the rule holds whatever ran. It acts only on a layer
//! that was not selected and hidden before: one a `layer.select` picked while the filter hid it stays selected.
//! The Selected type (Isolate Layers) is left out: there the reference application keeps a new layer, a copy, a group and a
//! canvas pick selected.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use craft::layers::ui::filter::{FilterBy, LayerFilter};
use craft::layers::ui::tree::LayerTree as _;
use craft::ui::contract::Revision;
use photocraft_doc::{DocId, Document, LayerId};
use photocraft_engine::link_watch::LinkWatchExt as _;

use crate::PhotocraftApp;

/// The open documents with a filter on, as [`settle`] last left each, and what commands did to the active one's layer
/// selection since.
#[derive(Default)]
pub(crate) struct Settled {
    seen: HashMap<DocId, Seen>,
    selection_changed: bool,
    /// The hidden layers a `layer.select` picked since: they stay selected.
    picked: Vec<LayerId>,
}

struct Seen {
    /// The document's snapshot, which an edit or a history move replaces and a layer selection does not.
    doc: Weak<Document>,
    filter: LayerFilter,
    /// The missing and the out-of-date linked files, which the Smart Object filter reads.
    links: [Revision; 2],
    selected: Vec<LayerId>,
    active: Option<LayerId>,
    /// The selected layers the filter hides.
    hidden: Vec<LayerId>,
}

/// Whether `filter` deselects what it hides.
fn deselects(filter: &LayerFilter) -> bool {
    filter.active() && filter.by != FilterBy::Selected
}

/// The document and layer selection a command starts with, for [`after_command`]; `None` while the filter deselects
/// nothing.
pub(crate) fn before_command(app: &PhotocraftApp) -> Option<(DocId, Vec<LayerId>)> {
    app.session.active().filter(|_| deselects(super::listing(&app.ui))).map(|st| (st.doc.id, st.selected_layers().to_vec()))
}

/// Note a command that changed the layer selection. `layer.select` names its layers, so it may pick a hidden one.
pub(crate) fn after_command(app: &mut PhotocraftApp, id: &str, before: Option<(DocId, Vec<LayerId>)>) {
    let Some((doc, selected)) = before else { return };
    if id == "layer.select" {
        app.layer_filter_settled.picked = hidden(app);
    } else if app.session.active().is_some_and(|st| st.doc.id == doc && st.selected_layers() != selected) {
        app.layer_filter_settled.selection_changed = true;
        app.layer_filter_settled.picked.clear();
    }
}

/// Whether something still works on the active layer: a press, a text edit, Free Transform, a dialog, an action between
/// two steps or a background job. The selection settles once it is over.
fn held(app: &PhotocraftApp, ctx: &egui::Context) -> bool {
    ctx.input(|i| i.pointer.any_down())
        || app.live_stroke.is_some()
        || app.ui.text_edit.is_some()
        || app.ui.transform.is_some()
        || app.dialog_open()
        || app.paused_playbacks.any()
        || app.session.active_job().is_some()
}

/// Deselect the layers the filter hides when a selected one became hidden, or a hidden one selected, since the last call.
/// A refused deselection (an automation policy) leaves the selection as it is.
pub(crate) fn settle(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let filter = super::listing(&app.ui);
    let Some(st) = app.session.active() else {
        app.layer_filter_settled = Settled::default();
        return;
    };
    let id = st.doc.id;
    if !deselects(filter) {
        app.layer_filter_settled.seen.remove(&id);
        app.layer_filter_settled.selection_changed = false;
        app.layer_filter_settled.picked.clear();
        return;
    }
    let links = [app.session.missing_links_revision(), app.session.out_of_date_links_revision()];
    let Settled { seen, selection_changed, picked } = &app.layer_filter_settled;
    // A filter change deselects what it hides itself (`super::set`).
    let seen = seen.get(&id).filter(|seen| seen.filter == *filter);
    let changed = *selection_changed || seen.is_some_and(|seen| seen.links != links || !std::ptr::eq(seen.doc.as_ptr(), Arc::as_ptr(&st.doc)));
    if !changed && seen.is_some_and(|seen| seen.selected == st.selected_layers() && seen.active == st.active_layer) {
        return;
    }
    if held(app, ctx) {
        return;
    }
    let known = |layer: &LayerId| picked.contains(layer) || seen.is_some_and(|seen| seen.hidden.contains(layer));
    if changed && hidden(app).iter().any(|layer| !known(layer)) {
        let _ = deselect_hidden(app);
        ctx.request_repaint();
    }
    let hidden = hidden(app);
    let filter = super::listing(&app.ui).clone();
    let settled = &mut app.layer_filter_settled;
    settled.selection_changed = false;
    settled.picked.clear();
    settled.seen.retain(|id, _| app.session.documents().iter().any(|st| st.doc.id == *id));
    if let Some(st) = app.session.active() {
        let (selected, active) = (st.selected_layers().to_vec(), st.active_layer);
        settled.seen.insert(id, Seen { doc: Arc::downgrade(&st.doc), filter, links, selected, active, hidden });
    }
}

/// After a pick on the canvas: deselect what the filter hides at once, so the press moves no unlisted layer, and say so.
/// Whether nothing is selected then.
pub(crate) fn refuse_hidden_pick(app: &mut PhotocraftApp) -> bool {
    if !deselects(super::listing(&app.ui)) || hidden(app).is_empty() || deselect_hidden(app).is_err() {
        return false;
    }
    app.ui.status = tl!("The Layers panel filter hides this layer, so it is not selected.").into();
    app.ui.status_error = true;
    app.session.active().is_some_and(|st| st.selected_layers().is_empty())
}

/// [`super::deselect_hidden`] without a step in the action being recorded: the filter does it, not the user, and the
/// action may play without the filter.
fn deselect_hidden(app: &mut PhotocraftApp) -> Result<(), String> {
    let Some(recording) = app.session.recording.target.take() else { return super::deselect_hidden(app) };
    let steps = app.session.journal.len();
    let done = super::deselect_hidden(app);
    app.session.journal.truncate(steps);
    app.session.recording.target = Some(recording);
    done
}

/// The selected layers the filter hides.
fn hidden(app: &PhotocraftApp) -> Vec<LayerId> {
    let filter = super::listing(&app.ui);
    let Some(st) = app.session.active() else { return Vec::new() };
    let tree = crate::panels::layers_tree::PhotoLayers::new(app, st, filter, false, None);
    st.selected_layers().iter().copied().filter(|id| !tree.listed(id, filter)).collect()
}
