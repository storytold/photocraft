//! Slice and Slice Select: a right-click on a slice selects it and opens its menu. Off every slice
//! the pasteboard and layer routes stay, and the click never creates or moves a slice.

use egui::Modifiers;
use photocraft_doc::SliceOrigin;
use serde_json::{Value, json};

use super::tests::any_dialog;
use super::{MenuKind, SLICE_MENU, applies};
use crate::PhotocraftApp;
use crate::canvas::testing::{self, control};
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80, "background": "white"})).unwrap();
    app
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn ids(app: &PhotocraftApp) -> Vec<u32> {
    app.session.active().unwrap().doc.slices.list.iter().map(|s| s.id).collect()
}

fn origins(app: &PhotocraftApp) -> Vec<SliceOrigin> {
    app.session.active().unwrap().doc.slices.list.iter().map(|s| s.origin).collect()
}

/// The display number of stored slice `id`.
fn number_of(app: &PhotocraftApp, id: u32) -> u32 {
    let doc = &app.session.active().unwrap().doc;
    let n = photocraft_doc::slices::resolve(doc).into_iter().find(|r| r.id == Some(id)).expect("the slice resolves").number;
    u32::try_from(n).unwrap()
}

fn right_click(app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers) {
    testing::secondary_click(app, at, mods);
}

fn rows(app: &mut PhotocraftApp) -> Vec<Value> {
    let inspected = control(app, "ui.inspect", json!({}));
    inspected.pointer("/result/canvasToolMenu/entries").and_then(Value::as_array).cloned().unwrap_or_default()
}

fn choose(app: &mut PhotocraftApp, id: &str) -> Value {
    control(app, "ui.context.choose", json!({"id": id}))
}

fn order(rows: &[Value]) -> Vec<Option<&str>> {
    rows.iter().map(|row| if row["separator"] == true { None } else { row["id"].as_str() }).collect()
}

fn enabled(rows: &[Value], id: &str) -> bool {
    rows.iter().find(|row| row["id"] == id).unwrap_or_else(|| panic!("{id} is listed"))["enabled"] == true
}

const MENU_ORDER: [Option<&str>; 5] = [Some("slice.set"), Some("slice.promote"), Some("slice.divide"), None, Some("slice.delete")];

/// Two user slices that do not overlap, and the document point inside each.
fn two_slices(tool: Tool) -> (Box<PhotocraftApp>, u32, u32) {
    let mut app = app();
    let a = app.run("slice.new", json!({"rect": [0, 0, 30, 30]})).unwrap()["slice"].as_u64().unwrap() as u32;
    let b = app.run("slice.new", json!({"rect": [40, 0, 30, 30]})).unwrap()["slice"].as_u64().unwrap() as u32;
    app.ui.slices.selected = Some(number_of(&app, a) as usize);
    app.ui.tool = tool;
    (app, a, b)
}

#[test]
fn every_slice_menu_row_runs_a_known_command() {
    assert!(applies(Tool::Slice) && applies(Tool::SliceSelect));
    for (label, id) in SLICE_MENU.iter().flatten() {
        assert!(photocraft_engine::commands::find(id).is_some(), "{label}: unknown command {id}");
    }
}

/// A right-click inside a user slice opens Delete, and choosing it removes that slice only, as one
/// history step. The click selects an unselected slice before the row runs, and adds no history of
/// its own. Undo restores the slice.
#[test]
fn deleting_the_slice_under_the_pointer_is_one_history_step() {
    for tool in [Tool::Slice, Tool::SliceSelect] {
        let (mut app, a, b) = two_slices(tool);
        let (before, b_number) = (steps(&app), number_of(&app, b));
        assert_ne!(app.ui.slices.selected, Some(b_number as usize), "the second slice starts unselected");
        right_click(&mut app, [50.0, 10.0], Modifiers::NONE);
        assert_eq!(steps(&app), before, "{tool:?}: a right-click adds no history step");
        assert_eq!(ids(&app), vec![a, b], "{tool:?}: a right-click creates no slice");
        assert_eq!(app.ui.slices.selected, Some(b_number as usize), "{tool:?}: the click selects the slice under the pointer");
        assert_eq!(app.ui.canvas_tool_menu.as_ref().map(|m| m.in_slice), Some(Some(b_number)));
        let rows = rows(&mut app);
        assert_eq!(order(&rows).as_slice(), MENU_ORDER.as_slice());
        assert_eq!(rows.iter().find(|r| r["id"] == "slice.delete").unwrap()["label"], "Delete Slice");
        assert!(enabled(&rows, "slice.delete"), "{tool:?}: Delete is live on a user slice");
        assert!(!enabled(&rows, "slice.promote"), "{tool:?}: a user slice is already a user slice");
        assert_eq!(choose(&mut app, "slice.delete")["ok"], true, "{tool:?}");
        assert!(app.ui.canvas_tool_menu.is_none(), "choosing closes the menu");
        assert_eq!(ids(&app), vec![a], "{tool:?}: only the slice under the pointer is removed");
        assert_eq!(steps(&app), before + 1, "{tool:?}: one history step");
        assert_eq!(app.ui.slices.selected, None, "the deleted slice is no longer selected");
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(ids(&app), vec![a, b], "{tool:?}: undo restores the slice");
    }
}

/// An auto slice can be promoted and cannot be deleted. The right-click itself stores nothing.
#[test]
fn an_auto_slice_promotes_and_its_delete_row_is_disabled() {
    for tool in [Tool::Slice, Tool::SliceSelect] {
        let mut app = app();
        app.ui.tool = tool;
        let before = steps(&app);
        right_click(&mut app, [10.0, 10.0], Modifiers::NONE);
        assert_eq!(steps(&app), before, "{tool:?}: a right-click stores no slice");
        assert!(ids(&app).is_empty(), "{tool:?}: an auto slice is not stored by the click");
        assert_eq!(app.ui.slices.selected, Some(1), "{tool:?}: the auto slice is selected");
        let rows = rows(&mut app);
        assert_eq!(order(&rows).as_slice(), MENU_ORDER.as_slice());
        assert!(enabled(&rows, "slice.promote"), "{tool:?}: Promote is live on an auto slice");
        assert!(enabled(&rows, "slice.set") && enabled(&rows, "slice.divide"));
        assert!(!enabled(&rows, "slice.delete"), "{tool:?}: Delete is off for an auto slice");
        let refused = choose(&mut app, "slice.delete");
        assert_eq!(refused["ok"], false, "{tool:?}: {refused}");
        assert_eq!((steps(&app), ids(&app).len()), (before, 0), "{tool:?}: a disabled Delete changes nothing");
        assert!(app.ui.canvas_tool_menu.is_some(), "a disabled row stays in the menu");
        assert_eq!(choose(&mut app, "slice.promote")["ok"], true, "{tool:?}");
        assert_eq!(origins(&app), vec![SliceOrigin::User], "{tool:?}: Promote makes a user slice");
        assert_eq!(steps(&app), before + 1, "{tool:?}: one history step");
    }
}

/// Off the image the pasteboard menu stays, and the click adds no slice and no history step.
#[test]
fn a_right_click_outside_every_slice_opens_no_slice_menu() {
    for tool in [Tool::Slice, Tool::SliceSelect] {
        let mut app = app();
        let kept = app.run("slice.new", json!({"rect": [0, 0, 30, 30]})).unwrap()["slice"].as_u64().unwrap() as u32;
        app.ui.tool = tool;
        let before = steps(&app);
        right_click(&mut app, [-8.0, 10.0], Modifiers::NONE);
        let menu = app.ui.canvas_tool_menu.as_ref().expect("the pasteboard menu");
        assert!(matches!(menu.kind, MenuKind::Pasteboard), "{tool:?}: off the image the pasteboard menu stays");
        assert_eq!(menu.in_slice, None);
        assert_eq!(steps(&app), before, "{tool:?}: a right-click adds no history step");
        assert_eq!(ids(&app), vec![kept], "{tool:?}: a right-click creates no slice");
    }
}

/// Command-click keeps the layer list, and does not retarget the slice selection.
#[test]
fn a_command_right_click_keeps_the_layer_list() {
    let (mut app, a, b) = two_slices(Tool::Slice);
    let selected = app.ui.slices.selected;
    let before = steps(&app);
    right_click(&mut app, [50.0, 10.0], Modifiers::COMMAND);
    assert!(matches!(app.ui.canvas_tool_menu.as_ref().map(|m| &m.kind), Some(MenuKind::Layers { .. })), "the layer list stays");
    assert_eq!(app.ui.slices.selected, selected, "the layer list does not select a slice");
    assert_eq!(steps(&app), before);
    assert_eq!(ids(&app), vec![a, b]);
}

/// Esc closes the menu and leaves the document alone.
#[test]
fn escape_closes_only_the_menu() {
    let (mut app, a, b) = two_slices(Tool::SliceSelect);
    let before = steps(&app);
    right_click(&mut app, [10.0, 10.0], Modifiers::NONE);
    assert!(app.ui.canvas_tool_menu.is_some());
    testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);
    assert!(app.ui.canvas_tool_menu.is_none(), "Esc closes the menu");
    assert_eq!(steps(&app), before, "Esc edits nothing");
    assert_eq!(ids(&app), vec![a, b]);
}

/// Edit Slice Options… and Divide Slice… open their dialogs and add no history step.
#[test]
fn the_dialog_rows_open_dialogs_without_a_history_step() {
    let (mut app, _, _) = two_slices(Tool::Slice);
    let before = steps(&app);
    right_click(&mut app, [10.0, 10.0], Modifiers::NONE);
    assert_eq!(choose(&mut app, "slice.set")["ok"], true);
    assert!(any_dialog(&app), "Slice Options opens");
    assert_eq!(steps(&app), before, "opening Slice Options adds no history step");
    app.framework.dialogs = craft::ui::dialog::DialogHost::new();
    right_click(&mut app, [10.0, 10.0], Modifiers::NONE);
    assert_eq!(choose(&mut app, "slice.divide")["ok"], true);
    assert!(any_dialog(&app), "Divide Slice opens");
    assert_eq!(steps(&app), before, "opening Divide Slice adds no history step");
}

/// A layer-based slice promotes to a user slice, and Delete is live because the slice is stored.
#[test]
fn a_layer_based_slice_promotes_and_can_be_deleted() {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 12, "width": 20, "height": 16})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let made = app.run("layer.newLayerBasedSlice", json!({})).unwrap();
    let id = made["slice"].as_u64().unwrap() as u32;
    let rect = made["rect"].as_array().expect("the slice's rectangle");
    let at = [rect[0].as_f64().unwrap() + rect[2].as_f64().unwrap() / 2.0, rect[1].as_f64().unwrap() + rect[3].as_f64().unwrap() / 2.0];
    app.ui.tool = Tool::SliceSelect;
    let before = steps(&app);
    right_click(&mut app, at, Modifiers::NONE);
    assert_eq!(origins(&app), vec![SliceOrigin::Layer]);
    let rows = rows(&mut app);
    assert!(enabled(&rows, "slice.promote") && enabled(&rows, "slice.delete"), "a layer-based slice promotes and deletes");
    assert_eq!(choose(&mut app, "slice.promote")["ok"], true);
    assert_eq!(origins(&app), vec![SliceOrigin::User]);
    assert_eq!(ids(&app), vec![id]);
    assert_eq!(steps(&app), before + 1);
}

/// Lock Slices greys every row, and a hidden auto slice opens no menu.
#[test]
fn a_locked_document_greys_the_rows_and_a_hidden_auto_slice_opens_nothing() {
    let (mut app, a, _) = two_slices(Tool::Slice);
    app.run("view.lockSlices", json!({"on": true})).unwrap();
    assert!(app.session.file_menu.slices_locked);
    right_click(&mut app, [10.0, 10.0], Modifiers::NONE);
    let rows = rows(&mut app);
    assert!(rows.iter().filter(|row| row["separator"] != true).all(|row| row["enabled"] == false), "Lock Slices greys every row");
    let before = (steps(&app), ids(&app));
    assert_eq!(choose(&mut app, "slice.delete")["ok"], false);
    assert_eq!((steps(&app), ids(&app)), before);
    app.ui.canvas_tool_menu = None;
    app.ui.slices.hide_auto = true;
    right_click(&mut app, [70.0, 70.0], Modifiers::NONE);
    assert!(app.ui.canvas_tool_menu.is_none(), "a hidden auto slice opens no menu");
    assert_eq!(ids(&app), vec![a, before.1[1]]);
}
