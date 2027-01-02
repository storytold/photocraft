//! #30799: a right-click on a Measurement Log row selects that row alone and opens a menu with Export… and Delete for it.
//! Export… writes that row alone (save picker and writer stubbed). The menu opens from the keyboard too; the empty area below the rows opens none.

use egui::accesskit::Role;
use egui::{Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::theme::AppTheme;
use crate::tools::analysis::log_panel;
use crate::{PhotocraftApp, Services};

const RECORD: &str = "image.analysis.recordMeasurements";
type H = Harness<'static, Box<PhotocraftApp>>;

/// An app whose log has three ruler rows, "Ruler 1" to "Ruler 3", all selected.
fn app() -> Box<PhotocraftApp> {
    app_over(Services::default())
}

fn app_over(services: Services) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("image.analysis.selectDataPoints", json!({"ruler": ["label", "length"]})).unwrap();
    let ctx = app.ctx().clone();
    app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
    app.ui.tool = crate::state::Tool::Ruler;
    for _ in 0..3 {
        crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).unwrap();
    }
    let ids: Vec<u64> = app.session.analysis.log.iter().map(|r| r.id).collect();
    app.ui.analysis.log_selected = craft::behavior::Selection::new(ids.clone(), ids.last().copied(), ids.first().copied());
    app
}

fn panel(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(700.0, 400.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                log_panel::body(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, AppTheme::pro());
    h.run_steps(4);
    h
}

fn ids(h: &H) -> Vec<u64> {
    h.state().session.analysis.log.iter().map(|r| r.id).collect()
}

fn row_at(h: &H, name: &str) -> Pos2 {
    h.query_all_by_label(name).next().unwrap_or_else(|| panic!("no row {name}")).rect().center()
}

fn right_click(h: &mut H, pos: Pos2) {
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(4);
}

fn menu_items(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::MenuItem).filter_map(|n| n.accesskit_node().label()).collect()
}

#[test]
fn a_right_click_on_one_of_several_selected_rows_leaves_only_that_row_selected() {
    let mut h = panel(app());
    let all = ids(&h);
    let at = row_at(&h, "Ruler 2");
    right_click(&mut h, at);
    assert_eq!(h.state().ui.analysis.log_selected.items, vec![all[1]]);
}

#[test]
fn the_menu_holds_export_and_delete() {
    let mut h = panel(app());
    let at = row_at(&h, "Ruler 2");
    right_click(&mut h, at);
    let items = menu_items(&h);
    assert!(items.iter().any(|i| i == "Export…"), "{items:?}");
    assert!(items.iter().any(|i| i == "Delete"), "{items:?}");
}

#[test]
fn delete_removes_that_row_alone_and_leaves_nothing_selected() {
    let mut h = panel(app());
    let all = ids(&h);
    let at = row_at(&h, "Ruler 2");
    right_click(&mut h, at);
    h.get_by_role_and_label(Role::MenuItem, "Delete").click();
    h.run_steps(4);
    assert_eq!(ids(&h), vec![all[0], all[2]]);
    assert!(h.state().ui.analysis.log_selected.items.is_empty());
}

#[test]
fn a_right_click_below_the_rows_opens_no_menu_and_keeps_the_selection() {
    let mut h = panel(app());
    let all = ids(&h);
    let last = row_at(&h, "Ruler 3");
    right_click(&mut h, Pos2::new(last.x, last.y + 120.0));
    assert!(menu_items(&h).is_empty());
    assert_eq!(h.state().ui.analysis.log_selected.items, all);
}

#[test]
fn the_menu_opens_from_the_keyboard_on_the_focused_row() {
    let mut h = panel(app());
    let at = row_at(&h, "Ruler 2");
    // A primary click focuses the row; the menu key then asks for its menu.
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(4);
    h.key_press_modifiers(Modifiers::SHIFT, egui::Key::F10);
    h.run_steps(4);
    let items = menu_items(&h);
    assert!(items.iter().any(|i| i == "Delete"), "{items:?}");
}

/// A file the stubbed writer was given: its path and bytes.
type Written = (String, Vec<u8>);

/// Export… from the second row's menu writes the header and that row alone.
#[test]
fn export_writes_that_row_alone() {
    use std::sync::{Arc, Mutex};
    let files = Arc::new(craft::host::ScriptedFiles::answering([craft::host::Picked::Paths(vec!["Untitled.txt".into()])]));
    let written: Arc<Mutex<Vec<Written>>> = Arc::default();
    let sink = Arc::clone(&written);
    let write: crate::services::WriteFn = Box::new(move |path, bytes| {
        sink.lock().unwrap().push((path.to_owned(), bytes.to_vec()));
        Ok(())
    });
    let services = Services { files: Some(files), write: Some(write), ..Default::default() };
    let mut h = panel(app_over(services));
    let at = row_at(&h, "Ruler 2");
    right_click(&mut h, at);
    h.get_by_role_and_label(Role::MenuItem, "Export…").click();
    h.run_steps(4);
    h.state_mut().poll_file_dialog();
    h.run_steps(2);
    let written = written.lock().unwrap();
    assert_eq!(written.len(), 1, "one file written");
    assert_eq!(written[0].0, "Untitled.txt");
    let units: Vec<u16> = written[0].1.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    let text = String::from_utf16(&units).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "header and one row: {text:?}");
    assert!(lines[1].contains("Ruler 2"), "{text:?}");
    assert!(!text.contains("Ruler 1") && !text.contains("Ruler 3"), "{text:?}");
}

/// An app with a save picker already waiting for an answer, so the next Export fails before a picker opens.
fn app_with_a_file_dialog_open() -> Box<PhotocraftApp> {
    let files = std::sync::Arc::new(craft::host::ScriptedFiles::answering([craft::host::Picked::Paths(vec!["Untitled.txt".into()])]));
    let mut app = app_over(Services { files: Some(files), ..Default::default() });
    crate::tools::analysis::export_log(&mut app, None).unwrap();
    assert!(app.file_dialog_open());
    app
}

/// Export… that fails before the picker opens shows its reason as an error, as other failed actions do.
#[test]
fn a_failed_export_from_the_row_menu_shows_an_error() {
    let mut h = panel(app_with_a_file_dialog_open());
    let at = row_at(&h, "Ruler 2");
    right_click(&mut h, at);
    h.get_by_role_and_label(Role::MenuItem, "Export…").click();
    h.run_steps(4);
    let ui = &h.state().ui;
    assert_eq!(ui.status, "a file dialog is already open");
    assert!(ui.status_error, "shown as an error");
}

/// The panel's Export button reports the same failure as an error too.
#[test]
fn a_failed_export_from_the_panel_button_shows_an_error() {
    let mut h = panel(app_with_a_file_dialog_open());
    h.get_by_label("Export selected measurements").click();
    h.run_steps(4);
    let ui = &h.state().ui;
    assert_eq!(ui.status, "a file dialog is already open");
    assert!(ui.status_error, "shown as an error");
}
