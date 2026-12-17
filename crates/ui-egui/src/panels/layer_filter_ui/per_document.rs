//! One Layers panel filter per open document, as in the reference application (#10877): `UiState::layer_filter` is
//! the active document's. When another document becomes active the filter stays with the one it belongs to and the
//! new active document's comes back, each with its on/off switch (#18186); a new or opened document starts with Kind
//! and nothing on, switched on. The filters are
//! session only: not saved with the document or the workspace, and closing a document drops its filter.

use std::collections::HashMap;

use craft::layers::ui::filter::LayerFilter;
use photocraft_doc::DocId;

use crate::PhotocraftApp;

/// The filters of the open documents that are not active, and the document `UiState::layer_filter` belongs to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DocumentFilters {
    /// The document `UiState::layer_filter` belongs to; `None` while no document is open.
    active: Option<DocId>,
    /// The session's document list this was last kept for ([`photocraft_engine::Session::documents_generation`]).
    generation: u64,
    /// The other open documents' filters and whether each one's switch is off, by document.
    others: HashMap<DocId, (LayerFilter, bool)>,
}

/// Keep `UiState::layer_filter` the active document's filter: [`PhotocraftApp::sync_views`] calls it each frame and
/// after each command, before anything reads the filter. A filter set while no document is tracked yet (the first
/// document of the session) stays with the document that becomes active.
pub(crate) fn follow_document(app: &mut PhotocraftApp) {
    let active = app.session.active().map(|st| st.doc.id);
    let generation = app.session.documents_generation();
    let ui = &mut app.ui;
    let kept = &mut ui.layer_filters;
    if kept.active == active && kept.generation == generation {
        return;
    }
    if kept.active != active {
        if let Some(previous) = kept.active {
            kept.others.insert(previous, (std::mem::take(&mut ui.layer_filter), std::mem::take(&mut ui.layer_filter_off)));
            (ui.layer_filter, ui.layer_filter_off) = active.and_then(|id| kept.others.remove(&id)).unwrap_or_default();
        }
        kept.active = active;
    }
    let documents = app.session.documents();
    kept.others.retain(|id, _| documents.iter().any(|st| st.doc.id == *id));
    kept.generation = generation;
}
