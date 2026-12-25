//! #13097: the reference application lists nothing in History while a Type Mask is typed. Its
//! commit adds one state named "Type Mask Tool", and a cancelled mask adds nothing. Sessions start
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

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.tool = Tool::HorizontalTypeMask;
    app
}

/// Opens a mask session with a click and types "Mask" over its placeholder, without committing.
fn type_mask(app: &mut PhotocraftApp) {
    tool_event(app, ToolEvent::Down { x: 100.0, y: 200.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 100.0, y: 200.0 }, Modifiers::NONE);
    testing::frame(app);
    type_keys(app, "Mask"); // replaces the selected placeholder, if the tool starts with one
    assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "a mask session is open");
}

/// The states the History panel lists up to the current one (no snapshot or redo rows), by name.
fn listed(app: &PhotocraftApp) -> Vec<String> {
    shown_rows(app).iter().filter(|r| matches!(r.key, HistoryKey::State(_)) && !r.redo).map(|r| r.label.as_str().to_string()).collect()
}

/// Done when: while a Type Mask is being edited, History gains no row, and the row shown as current stays the one before the mask.
#[test]
fn a_type_mask_being_typed_lists_no_history_row() {
    let mut app = new_app();
    let (before, current) = (listed(&app), current_key(&app));
    type_mask(&mut app);
    assert!(app.session.active().unwrap().history.entries().len() > before.len(), "the session holds a state of its own");
    assert_eq!(listed(&app), before, "no row while the mask is typed");
    assert_eq!(current_key(&app), current, "the current row is still the one before the mask");
}

/// The row shown as current and the trash act on the state before the mask: a click on that row and
/// the trash leave the typed mask and its states alone.
#[test]
fn the_panel_actions_leave_a_typed_mask_alone() {
    use craft::ui::patterns::panels::HistoryEvent;
    let mut app = new_app();
    type_mask(&mut app);
    let states = app.session.active().unwrap().history.entries();
    let key = current_key(&app).unwrap();
    crate::panels::history::apply(&mut app, HistoryEvent::Select(key));
    crate::panels::history::apply(&mut app, HistoryEvent::Delete(None));
    crate::panels::history::apply(&mut app, HistoryEvent::Delete(Some(key)));
    assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "the mask session is still open");
    assert_eq!(app.session.active().unwrap().history.entries(), states, "no state changed");
}

/// The History Copy picker lists the rows the panel lists and preselects the panel's current row; confirming it copies
/// the state before the mask, without the mask's hidden working layer.
#[test]
fn the_history_copy_picker_follows_the_panel_while_a_mask_is_typed() {
    use craft::ui::patterns::panels::HistoryEvent;
    let mut app = new_app();
    let ctx = app.ctx().clone();
    let layers = app.session.active().unwrap().doc.layers.len();
    let source_id = app.session.active().unwrap().doc.id;
    type_mask(&mut app);
    let key = current_key(&app).unwrap();
    let HistoryKey::State(current) = key else { panic!("the current row is a state") };
    crate::panels::history::apply(&mut app, HistoryEvent::NewDocument);
    let dialog = app.framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref().is_some_and(crate::dialogs::history_copy::owns));
    let dialog = dialog.expect("the picker is open");
    assert_eq!(dialog.fields.unwrap().get("historyState").and_then(|v| v.as_str()), Some(current.to_string().as_str()), "the panel's current row");
    crate::dialogs::confirm(&mut app, &ctx, dialog.id).unwrap();
    assert_eq!(app.session.documents().len(), 2, "a copy opened");
    let copy = app.session.active().unwrap();
    assert_ne!(copy.doc.id, source_id, "the copy is another document");
    assert_eq!(copy.doc.layers.len(), layers, "no working layer of the mask");
}

/// Done when: committing the mask adds exactly one state, named "Type Mask Tool".
#[test]
fn a_committed_type_mask_lists_one_type_mask_tool_row() {
    let mut app = new_app();
    let before = listed(&app);
    type_mask(&mut app);
    commit_with(&mut app, Modifiers::NONE);
    assert!(app.ui.text_edit.is_none(), "the session ended");
    let after = listed(&app);
    assert_eq!(after[..before.len()], before[..], "the earlier rows stay");
    assert_eq!(after[before.len()..], ["Type Mask Tool"], "one row for the mask");
    let last = shown_rows(&app).iter().rfind(|r| !r.redo).map(|r| r.key);
    assert_eq!(current_key(&app), last, "the mask's row is the current one");
}

/// Done when: cancelling a session still adds no state.
#[test]
fn a_cancelled_type_mask_lists_no_row() {
    let mut app = new_app();
    let (before, states) = (listed(&app), app.session.active().unwrap().history.entries());
    type_mask(&mut app);
    cancel(&mut app);
    assert!(app.ui.text_edit.is_none(), "the session ended");
    assert_eq!(listed(&app), before, "no row");
    assert_eq!(app.session.active().unwrap().history.entries(), states, "no state");
}
