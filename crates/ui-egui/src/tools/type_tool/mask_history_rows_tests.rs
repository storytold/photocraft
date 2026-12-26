//! #13097: the reference application lists nothing in History while a Type Mask is typed. Its
//! commit adds one state named after its tool ("Type Mask Tool", or "Vertical Type Mask Tool"
//! for the Vertical Type Mask tool, #29460), and a cancelled mask adds nothing. Sessions start
//! through the canvas's tool events and the rows are the ones the History panel lists.

use egui::Modifiers;
use serde_json::json;

use super::commit_tests::type_keys;
use super::{cancel, commit_with};
use crate::PhotocraftApp;
use crate::canvas::testing::{self, ToolEvent, tool_event};
use crate::panels::history::{current_key, shown_rows};
use crate::state::Tool;
use craft::ui::patterns::panels::HistoryKey;

const MASKS: [Tool; 2] = [Tool::HorizontalTypeMask, Tool::VerticalTypeMask];

fn new_app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.tool = tool;
    app
}

/// Opens a mask session (a click makes point text, a drag a paragraph box) and types "Mask" over
/// its placeholder, without committing.
fn type_mask(app: &mut PhotocraftApp, paragraph: bool) {
    let (from, to) = if paragraph { ((100.0, 100.0), (400.0, 300.0)) } else { ((100.0, 200.0), (100.0, 200.0)) };
    tool_event(app, ToolEvent::Down { x: from.0, y: from.1, pressure: 1.0 }, Modifiers::NONE);
    if paragraph {
        tool_event(app, ToolEvent::Move { x: to.0, y: to.1, pressure: 1.0 }, Modifiers::NONE);
    }
    tool_event(app, ToolEvent::Up { x: to.0, y: to.1 }, Modifiers::NONE);
    testing::frame(app);
    type_keys(app, "Mask"); // replaces the selected placeholder, if the tool starts with one
    assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "a mask session is open");
}

/// The states the History panel lists up to the current one (no snapshot or redo rows), by name.
fn listed(app: &PhotocraftApp) -> Vec<String> {
    shown_rows(app).iter().filter(|r| matches!(r.key, HistoryKey::State(_)) && !r.redo).map(|r| r.label.as_str().to_string()).collect()
}

fn cases() -> impl Iterator<Item = (Tool, bool)> {
    MASKS.into_iter().flat_map(|tool| [false, true].map(|paragraph| (tool, paragraph)))
}

/// Done when: while a Type Mask is being edited, History gains no row, for both Type Mask tools,
/// and the row shown as current stays the one before the mask.
#[test]
fn a_type_mask_being_typed_lists_no_history_row() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        let (before, current) = (listed(&app), current_key(&app));
        type_mask(&mut app, paragraph);
        assert!(app.session.active().unwrap().history.entries().len() > before.len(), "{what}: the session holds a state of its own");
        assert_eq!(listed(&app), before, "{what}: no row while the mask is typed");
        assert_eq!(current_key(&app), current, "{what}: the current row is still the one before the mask");
    }
}

/// The row shown as current and the trash act on the state before the mask: a click on that row and
/// the trash leave the typed mask and its states alone.
#[test]
fn the_panel_actions_leave_a_typed_mask_alone() {
    use craft::ui::patterns::panels::HistoryEvent;
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        type_mask(&mut app, paragraph);
        let states = app.session.active().unwrap().history.entries();
        let key = current_key(&app).unwrap();
        crate::panels::history::apply(&mut app, HistoryEvent::Select(key));
        crate::panels::history::apply(&mut app, HistoryEvent::Delete(None));
        crate::panels::history::apply(&mut app, HistoryEvent::Delete(Some(key)));
        assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "{what}: the mask session is still open");
        assert_eq!(app.session.active().unwrap().history.entries(), states, "{what}: no state changed");
    }
}

/// The History Copy picker lists the rows the panel lists and preselects the panel's current row; confirming it copies
/// the state before the mask, without the mask's hidden working layer.
#[test]
fn the_history_copy_picker_follows_the_panel_while_a_mask_is_typed() {
    use craft::ui::patterns::panels::HistoryEvent;
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        let ctx = app.ctx().clone();
        let layers = app.session.active().unwrap().doc.layers.len();
        let source_id = app.session.active().unwrap().doc.id;
        type_mask(&mut app, paragraph);
        let key = current_key(&app).unwrap();
        let HistoryKey::State(current) = key else { panic!("{what}: the current row is a state") };
        crate::panels::history::apply(&mut app, HistoryEvent::NewDocument);
        let dialog = app.framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref().is_some_and(crate::dialogs::history_copy::owns));
        let dialog = dialog.unwrap_or_else(|| panic!("{what}: the picker is open"));
        assert_eq!(dialog.fields.unwrap().get("historyState").and_then(|v| v.as_str()), Some(current.to_string().as_str()), "{what}: the panel's current row");
        crate::dialogs::confirm(&mut app, &ctx, dialog.id).unwrap();
        assert_eq!(app.session.documents().len(), 2, "{what}: a copy opened");
        let copy = app.session.active().unwrap();
        assert_ne!(copy.doc.id, source_id, "{what}: the copy is another document");
        assert_eq!(copy.doc.layers.len(), layers, "{what}: no working layer of the mask");
    }
}

/// Done when: committing the mask adds exactly one state, named after the tool ("Type Mask Tool",
/// or "Vertical Type Mask Tool" for the Vertical Type Mask tool, #29460).
#[test]
fn a_committed_type_mask_lists_one_type_mask_tool_row() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        let before = listed(&app);
        type_mask(&mut app, paragraph);
        commit_with(&mut app, Modifiers::NONE);
        assert!(app.ui.text_edit.is_none(), "{what}: the session ended");
        let after = listed(&app);
        assert_eq!(after[..before.len()], before[..], "{what}: the earlier rows stay");
        let want = if tool == Tool::VerticalTypeMask { "Vertical Type Mask Tool" } else { "Type Mask Tool" };
        assert_eq!(after[before.len()..], [want], "{what}: one row for the mask");
        let last = shown_rows(&app).iter().rfind(|r| !r.redo).map(|r| r.key);
        assert_eq!(current_key(&app), last, "{what}: the mask's row is the current one");
    }
}

/// Done when: cancelling a session still adds no state.
#[test]
fn a_cancelled_type_mask_lists_no_row() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        let (before, states) = (listed(&app), app.session.active().unwrap().history.entries());
        type_mask(&mut app, paragraph);
        cancel(&mut app);
        assert!(app.ui.text_edit.is_none(), "{what}: the session ended");
        assert_eq!(listed(&app), before, "{what}: no row");
        assert_eq!(app.session.active().unwrap().history.entries(), states, "{what}: no state");
    }
}
