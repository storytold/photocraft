//! Selecting a guide on the canvas, as in Photoshop: a click on a guide with the Move tool selects
//! it, a press anywhere else deselects it, and right-click opens the guide menu
//! (`canvas_tool_menu`), whose Edit Selected Guides reopens New Guide on it. The framework
//! `Guides` reports the clicks and draws the selected look (`rulers::show` maps them here).
//!
//! One guide at a time. The selection is view state, not a history step: it names the guide by
//! document, orientation, index and position, so it lapses by itself when the guide is deleted or
//! undone, and the index is looked up when it is used. A guide that moved while every other guide
//! of its orientation stayed (an Undo or Redo of its move) stays selected, also when another guide
//! is where it was (#29709).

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
    /// The guide's index among the guides of its orientation when it was selected.
    #[serde(default)]
    pub index: usize,
    /// [`others`] of its orientation's guides when it was selected.
    #[serde(default)]
    pub others: u64,
    /// Which of the guides at its position it was, counted from 0 in list order.
    #[serde(default)]
    pub nth: usize,
}

/// A fingerprint of every guide of `list` but `index`: their count and positions in order.
fn others(list: &[f64], index: usize) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    list.len().hash(&mut h);
    for (i, p) in list.iter().enumerate().filter(|(i, _)| *i != index) {
        (i, p.to_bits()).hash(&mut h);
    }
    h.finish()
}

/// The selected guide's orientation and index in the active document, while guides can be
/// interacted with (shown, unlocked) and the guide itself is drawn (not of a hidden kind or hidden on an inactive artboard).
pub fn selected(app: &PhotocraftApp) -> Option<(bool, usize)> {
    let sel = app.ui.selected_guide?;
    if !interactive(app) || app.session.active_index() != Some(sel.doc) {
        return None;
    }
    let guides = &app.session.active()?.doc.guides;
    let list = if sel.vertical { &guides.vertical } else { &guides.horizontal };
    // The guide at its index while every other guide is where it was (nothing changed, or it moved by itself: an Undo
    // or Redo of its move); else the same one of the guides at its place (the first if there are fewer now).
    let at_place = || list.iter().enumerate().filter(|(_, p)| **p == sel.position).map(|(i, _)| i);
    let index =
        if sel.index < list.len() && others(list, sel.index) == sel.others { sel.index } else { at_place().nth(sel.nth).or_else(|| at_place().next())? };
    let position = *list.get(index)?;
    if !crate::canvas::rulers::is_drawn(app, sel.vertical, position) {
        return None;
    }
    Some((sel.vertical, index))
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
    app.ui.selected_guide = list.get(index).map(|&position| {
        let nth = list.iter().take(index).filter(|p| **p == position).count();
        SelectedGuide { doc, vertical, position, index, others: others(list, index), nth }
    });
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

/// View › Guides › Clear Selected Guides: delete the selected guide. False when no guide is selected. The Delete key
/// deletes through the rulers and keeps the step name Delete Guide (#30843).
pub fn delete_selected(app: &mut PhotocraftApp) -> Result<bool, String> {
    let Some((vertical, index)) = selected(app) else { return Ok(false) };
    let mut params = delete_params(vertical, index);
    params["selected"] = json!(true);
    app.run("view.deleteGuide", params)?;
    clear(app);
    Ok(true)
}

pub fn delete_params(vertical: bool, index: usize) -> serde_json::Value {
    json!({"orientation": if vertical { "vertical" } else { "horizontal" }, "index": index})
}

#[cfg(test)]
#[path = "guide_clear_history_names_tests.rs"]
mod guide_clear_history_names_tests;
#[cfg(test)]
#[path = "guide_select_identity_tests.rs"]
mod guide_select_identity_tests;
#[cfg(test)]
mod tests;
