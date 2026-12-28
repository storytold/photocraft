//! Selecting a guide on the canvas, as in Photoshop: a click on a guide with the Move tool selects
//! it, a press anywhere else deselects it, and right-click opens the guide menu
//! (`canvas_tool_menu`), whose Edit Selected Guides reopens New Guide on it. The framework
//! `Guides` reports the clicks and draws the selected look (`rulers::show` maps them here).
//!
//! One guide at a time. The selection is view state, not a history step: it names the guide by
//! document, orientation and position, as guide colours do, so it lapses by itself when the guide
//! moves away, is deleted or undone, and the index is looked up when it is used.

use craft::ui::canvas::GuideKey;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::rulers::GuideKinds;

/// The bit of a [`GuideKey`] that marks a vertical guide; the low bits hold the guide's index
/// among the guides of its orientation, as the engine numbers them (`view.moveGuide {orientation, index}`).
const VERTICAL_BIT: u64 = 1 << 63;

/// The key the framework `Guides` names guide `index` of an orientation by. Keys are rebuilt each
/// pass from the engine's lists, so an undo or a deletion renumbers them.
pub fn key(vertical: bool, index: usize) -> GuideKey {
    GuideKey::new(index as u64 | if vertical { VERTICAL_BIT } else { 0 })
}

/// The orientation (vertical) and index a [`key`] packs. Only keys built by [`key`] decode to a
/// guide of the document: `Guides` names a guide it creates with a key of its own.
pub fn unkey(key: GuideKey) -> (bool, usize) {
    let bits = key.get();
    (bits & VERTICAL_BIT != 0, usize::try_from(bits & !VERTICAL_BIT).unwrap_or(usize::MAX))
}

/// The selected guide's key in the active document's guides, while guides can be interacted with.
pub fn selected_key(app: &PhotocraftApp) -> Option<GuideKey> {
    selected(app).map(|(vertical, index)| key(vertical, index))
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SelectedGuide {
    /// The document's index among the open documents.
    pub doc: usize,
    pub vertical: bool,
    pub position: f64,
    /// Set once Clear Selected Guides removed the guide: it is selected again only while that step is undone (#30844).
    #[serde(default)]
    pub cleared: Option<Cleared>,
}

/// The step of Clear Selected Guides, by the ids of the history states around it, which the history never gives out twice.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cleared {
    /// The document's id.
    pub document: u64,
    /// The state with the guide.
    pub before: u64,
    /// The state the step made.
    pub after: u64,
}

/// Whether the step `cleared` of the active document is undone: the state before it is still in the history, and the
/// current document was not made from the state the step made. That is the history's account of the steps taken, not
/// the order of its rows, which in non-linear history lists a step made after an Undo behind the states Undo took back,
/// and keeps a row deleted in the History panel from reading as an Undo. When the history can't say, the guide is not
/// selected.
fn undone(app: &PhotocraftApp, cleared: Cleared) -> bool {
    app.session.active().is_some_and(|st| {
        st.doc.id.0 == cleared.document && st.history.row_of(cleared.before).is_some() && st.history.is_made_from(cleared.after) == Some(false)
    })
}

/// The selected guide's orientation and index in the active document, while guides can be
/// interacted with (shown, unlocked) and the guide itself is drawn (not of a hidden kind or hidden on an inactive artboard).
pub fn selected(app: &PhotocraftApp) -> Option<(bool, usize)> {
    let sel = app.ui.selected_guide?;
    if !interactive(app) || app.session.active_index() != Some(sel.doc) {
        return None;
    }
    if sel.cleared.is_some_and(|cleared| !undone(app, cleared)) {
        return None;
    }
    let guides = &app.session.active()?.doc.guides;
    let list = if sel.vertical { &guides.vertical } else { &guides.horizontal };
    if !crate::canvas::rulers::is_drawn(app, sel.vertical, sel.position) {
        return None;
    }
    list.iter().position(|p| *p == sel.position).map(|i| (sel.vertical, i))
}

/// Guides take clicks only while a kind of them is shown and they're unlocked.
pub(crate) fn interactive(app: &PhotocraftApp) -> bool {
    GuideKinds::shown(app, app.session.active().map(|st| st.doc.id)).any() && !app.ui.extras.lock_guides
}

/// Select guide `index` of the active document.
pub fn select(app: &mut PhotocraftApp, vertical: bool, index: usize) {
    let Some(doc) = app.session.active_index() else { return };
    let Some(guides) = app.session.active().map(|st| &st.doc.guides) else { return };
    let list = if vertical { &guides.vertical } else { &guides.horizontal };
    app.ui.selected_guide = list.get(index).map(|position| SelectedGuide { doc, vertical, position: *position, cleared: None });
}

pub fn clear(app: &mut PhotocraftApp) {
    app.ui.selected_guide = None;
}

/// Lock Guides went on or off: locking deselects the active document's guide, so unlocking doesn't bring it back
/// (#29716). A guide selected in another document stays selected there.
pub fn lock_changed(app: &mut PhotocraftApp, locked: bool) {
    if locked && app.ui.selected_guide.is_some_and(|guide| app.session.active_index() == Some(guide.doc)) {
        clear(app);
    }
}

/// View › Guides › Clear Selected Guides: delete the selected guide. False when no guide is selected. Nothing is
/// selected afterwards; Undo brings the guide back selected (#30844).
pub fn delete_selected(app: &mut PhotocraftApp) -> Result<bool, String> {
    let Some((vertical, index)) = selected(app) else { return Ok(false) };
    let state = |app: &PhotocraftApp| app.session.active().map(|st| (st.doc.id.0, st.history.current_id()));
    let before = state(app);
    app.run("view.deleteGuide", delete_params(vertical, index))?;
    match (before, state(app), &mut app.ui.selected_guide) {
        (Some((document, before)), Some((_, after)), Some(guide)) => guide.cleared = Some(Cleared { document, before, after }),
        _ => clear(app),
    }
    Ok(true)
}

pub fn delete_params(vertical: bool, index: usize) -> serde_json::Value {
    json!({"orientation": if vertical { "vertical" } else { "horizontal" }, "index": index})
}

#[cfg(test)]
#[path = "guide_undo_selection_tests.rs"]
mod guide_undo_selection_tests;
#[cfg(test)]
mod tests;
