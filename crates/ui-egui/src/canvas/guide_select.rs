//! Selecting a guide on the canvas, as in Photoshop: a click on a guide with the Move tool selects
//! it, a press anywhere else deselects it, and right-click opens the guide menu
//! (`canvas_tool_menu`), whose Edit Selected Guides reopens New Guide on it. The framework
//! `Guides` reports the clicks and draws the selected look (`rulers::show` maps them here).
//!
//! Alt+Shift+click (Ctrl+Alt+Shift too) adds a guide to the selection, so several can be selected at once (#30846);
//! a plain or Shift click selects only the clicked one. The selection is view state, not a history step: it names
//! each guide by document, orientation and position, as guide colours do, so it lapses by itself when the guide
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
}

/// The selected guide's orientation and index in the active document, while guides can be
/// interacted with (shown, unlocked) and the guide itself is drawn (not of a hidden kind or hidden on an inactive artboard).
/// With several selected, the first-selected one that is still there.
pub fn selected(app: &PhotocraftApp) -> Option<(bool, usize)> {
    selected_all(app).into_iter().next()
}

/// Every selected guide's orientation and index in the active document, the first-selected one first, each under
/// the rules of [`selected`]; a guide that lapsed is left out, and two entries that name the same guide count once.
pub fn selected_all(app: &PhotocraftApp) -> Vec<(bool, usize)> {
    let mut all = Vec::new();
    for sel in app.ui.selected_guide.iter().chain(&app.ui.more_guides) {
        if let Some(found) = resolve(app, sel)
            && !all.contains(&found)
        {
            all.push(found);
        }
    }
    all
}

/// A selected guide's orientation and index in the active document, if it is still there and drawn.
fn resolve(app: &PhotocraftApp, sel: &SelectedGuide) -> Option<(bool, usize)> {
    if !interactive(app) || app.session.active_index() != Some(sel.doc) {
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

/// Select guide `index` of the active document, and only it.
pub fn select(app: &mut PhotocraftApp, vertical: bool, index: usize) {
    app.ui.selected_guide = guide_at(app, vertical, index);
    app.ui.more_guides.clear();
}

/// Alt+Shift+click: add guide `index` of the active document to the selection. A guide already selected stays
/// selected; guides selected in another document, or gone, are dropped, as a click there would drop them. A guide
/// that is only hidden for now (on an inactive artboard) stays, so it comes back selected as with one guide.
pub fn add(app: &mut PhotocraftApp, vertical: bool, index: usize) {
    let Some(guide) = guide_at(app, vertical, index) else { return };
    let mut kept: Vec<SelectedGuide> = app.ui.selected_guide.iter().chain(&app.ui.more_guides).copied().filter(|sel| exists(app, sel)).collect();
    if !kept.iter().any(|sel| sel.vertical == vertical && sel.position == guide.position) {
        kept.push(guide);
    }
    let mut kept = kept.into_iter();
    app.ui.selected_guide = kept.next();
    app.ui.more_guides = kept.collect();
}

/// Whether a selected guide is still in the active document, drawn or not.
fn exists(app: &PhotocraftApp, sel: &SelectedGuide) -> bool {
    app.session.active_index() == Some(sel.doc)
        && app.session.active().is_some_and(|st| {
            let list = if sel.vertical { &st.doc.guides.vertical } else { &st.doc.guides.horizontal };
            list.contains(&sel.position)
        })
}

/// Whether guide `index` of the active document is one of several selected guides.
pub(crate) fn is_one_of_several(app: &PhotocraftApp, vertical: bool, index: usize) -> bool {
    let all = selected_all(app);
    all.len() > 1 && all.contains(&(vertical, index))
}

fn guide_at(app: &PhotocraftApp, vertical: bool, index: usize) -> Option<SelectedGuide> {
    let doc = app.session.active_index()?;
    let guides = &app.session.active()?.doc.guides;
    let list = if vertical { &guides.vertical } else { &guides.horizontal };
    list.get(index).map(|position| SelectedGuide { doc, vertical, position: *position })
}

pub fn clear(app: &mut PhotocraftApp) {
    app.ui.selected_guide = None;
    app.ui.more_guides.clear();
}

/// Lock Guides went on or off: locking deselects the active document's guide, so unlocking doesn't bring it back
/// (#29716). A guide selected in another document stays selected there.
pub fn lock_changed(app: &mut PhotocraftApp, locked: bool) {
    if locked && app.ui.selected_guide.is_some_and(|guide| app.session.active_index() == Some(guide.doc)) {
        clear(app);
    }
}

/// View › Guides › Clear Selected Guides: delete the selected guides, several in one history step. False when no
/// guide is selected. The Delete key deletes through the rulers and keeps the step name Delete Guide (#30843).
pub fn delete_selected(app: &mut PhotocraftApp) -> Result<bool, String> {
    let Some(params) = clear_selected_params(app) else { return Ok(false) };
    app.run("view.deleteGuide", params)?;
    clear(app);
    Ok(true)
}

/// The `view.deleteGuide` call Clear Selected Guides makes: one guide by its orientation and index, several as a
/// `guides` list. None when no guide is selected.
pub fn clear_selected_params(app: &PhotocraftApp) -> Option<serde_json::Value> {
    let all = selected_all(app);
    let mut params = match all.as_slice() {
        [] => return None,
        [(vertical, index)] => delete_params(*vertical, *index),
        several => json!({"guides": several.iter().map(|(vertical, index)| delete_params(*vertical, *index)).collect::<Vec<_>>()}),
    };
    params["selected"] = json!(true);
    Some(params)
}

pub fn delete_params(vertical: bool, index: usize) -> serde_json::Value {
    json!({"orientation": if vertical { "vertical" } else { "horizontal" }, "index": index})
}

#[cfg(test)]
#[path = "guide_clear_history_names_tests.rs"]
mod guide_clear_history_names_tests;
#[cfg(test)]
#[path = "guide_multi_select_tests.rs"]
mod guide_multi_select_tests;
#[cfg(test)]
mod tests;
