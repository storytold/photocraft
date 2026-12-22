//! #27780: a layer the Layers panel filter hides does not stay selected after an action made it active (New Layer, Group,
//! Delete, undo, a click on the canvas) or took it out of the list (its eye, a rename), as in the reference application.
//! [`settle`] looks once a frame and after each control request, so the rule holds whatever ran. It acts only on a layer
//! that was not selected and hidden before: one a `layer.select` picked while the filter hid it stays selected.

use std::sync::{Arc, Weak};

use craft::layers::ui::filter::LayerFilter;
use craft::layers::ui::tree::LayerTree as _;
use photocraft_doc::{DocId, Document, LayerId};

use crate::PhotocraftApp;

/// The active document as [`settle`] last left it, and whether a command changed its layer selection since.
#[derive(Default)]
pub(crate) struct Settled {
    seen: Option<Seen>,
    selection_changed: bool,
}

struct Seen {
    id: DocId,
    /// The document's snapshot, which an edit or a history move replaces and a layer selection does not.
    doc: Weak<Document>,
    filter: LayerFilter,
    selected: Vec<LayerId>,
    active: Option<LayerId>,
    /// The selected layers the filter hides.
    hidden: Vec<LayerId>,
}

/// The layer selection a command starts with, for [`after_command`]; `None` while the filter lists every layer.
pub(crate) fn before_command(app: &PhotocraftApp) -> Option<Vec<LayerId>> {
    app.session.active().filter(|_| super::listing(&app.ui).active()).map(|st| st.selected_layers().to_vec())
}

/// Note a command that changed the layer selection. `layer.select` names its layers, so it may pick a hidden one.
pub(crate) fn after_command(app: &mut PhotocraftApp, id: &str, before: Option<&[LayerId]>) {
    if id != "layer.select"
        && let Some(before) = before
        && app.session.active().is_some_and(|st| st.selected_layers() != before)
    {
        app.layer_filter_settled.selection_changed = true;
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
    let Some(st) = app.session.active().filter(|_| filter.active()) else {
        app.layer_filter_settled = Settled::default();
        return;
    };
    let Settled { seen, selection_changed } = &app.layer_filter_settled;
    // A filter change deselects what it hides itself (`super::set`).
    let seen = seen.as_ref().filter(|seen| seen.id == st.doc.id && seen.filter == *filter);
    let changed = *selection_changed || seen.is_some_and(|seen| !std::ptr::eq(seen.doc.as_ptr(), Arc::as_ptr(&st.doc)));
    if !changed && seen.is_some_and(|seen| seen.selected == st.selected_layers() && seen.active == st.active_layer) {
        return;
    }
    if held(app, ctx) {
        return;
    }
    let newly_hidden = changed && seen.is_some_and(|seen| hidden(app).iter().any(|id| !seen.hidden.contains(id)));
    if newly_hidden {
        let _ = super::deselect_hidden(app);
        ctx.request_repaint();
    }
    let hidden = hidden(app);
    app.layer_filter_settled = Settled {
        seen: app.session.active().map(|st| Seen {
            id: st.doc.id,
            doc: Arc::downgrade(&st.doc),
            filter: super::listing(&app.ui).clone(),
            selected: st.selected_layers().to_vec(),
            active: st.active_layer,
            hidden,
        }),
        selection_changed: false,
    };
}

/// After a pick on the canvas: deselect what the filter hides at once, so the press moves no unlisted layer, and say why
/// nothing is selected. Whether the pick was taken back whole.
pub(crate) fn refuse_hidden_pick(app: &mut PhotocraftApp) -> bool {
    let selects = |app: &PhotocraftApp| app.session.active().is_some_and(|st| !st.selected_layers().is_empty());
    if !selects(app) || super::deselect_hidden(app).is_err() || selects(app) {
        return false;
    }
    app.ui.status = tl!("The Layers panel filter hides this layer, so no layer is selected.").into();
    app.ui.status_error = true;
    true
}

/// The selected layers the filter hides.
fn hidden(app: &PhotocraftApp) -> Vec<LayerId> {
    let filter = super::listing(&app.ui);
    let Some(st) = app.session.active() else { return Vec::new() };
    let tree = crate::panels::layers_tree::PhotoLayers::new(app, st, filter, false, None);
    st.selected_layers().iter().copied().filter(|id| !tree.listed(id, filter)).collect()
}
