//! #30801: a click on a Measurement Log header selects the column and clears the row selection, and a drag across the
//! headers selects a range. Delete… in the header menu, or the trash button with columns selected, asks first; Yes
//! deletes the columns for good: also for new rows, after a restart and in the export. Select Data Points is not
//! changed. Restore Deleted Columns in the header menu brings them back.

use egui::accesskit::Role;
use egui::{Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::app::framework::BuildApp;
use crate::theme::AppTheme;
use crate::tools::analysis::log_panel::{self, DELETE_COLUMNS_PREF, DeleteColumns};
use crate::{PhotocraftApp, Services};
use craft::ui::dialog::StandardPrompt;

const RECORD: &str = "image.analysis.recordMeasurements";
/// The trash button's name while columns are selected.
const TRASH: &str = "Delete selected columns";
type H = Harness<'static, Box<PhotocraftApp>>;

/// An app with two selection rows, the first selected. Its columns: Label, Area, Perimeter, Circularity, Height, and
/// the ruler's default Length and Angle.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    // The panel in front, as the menu's commands need it to be showing.
    crate::panel_docking::show_panel(&mut app, "measurementLog", Some(true)).unwrap();
    app.run("image.analysis.selectDataPoints", json!({"selection": ["label", "area", "perimeter", "circularity", "height"]})).unwrap();
    record(&mut app);
    record(&mut app);
    let first = app.session.analysis.log[0].id;
    app.ui.analysis.log_selected = craft::behavior::Selection::new(vec![first], Some(first), Some(first));
    app
}

fn record(app: &mut PhotocraftApp) {
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 16, "height": 16})).unwrap();
    app.run(RECORD, json!({"source": "selection"})).unwrap();
}

fn panel(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_size(vec2(900.0, 500.0)).with_step_dt(1.0 / 60.0).build_app(
        move |ui, app| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                log_panel::body(app, ui);
            }
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, AppTheme::pro());
    h.run_steps(4);
    h
}

fn headers(h: &H) -> Vec<String> {
    let mut at: Vec<(f32, String)> = h.query_all_by_role(Role::ColumnHeader).filter_map(|n| Some((n.rect().min.x, n.accesskit_node().label()?))).collect();
    at.sort_by(|a, b| a.0.total_cmp(&b.0));
    at.into_iter().map(|(_, label)| label).collect()
}

fn header(h: &H, name: &str) -> egui::Rect {
    h.query_all_by_role(Role::ColumnHeader)
        .find(|n| n.accesskit_node().label().as_deref() == Some(name))
        .map(|n| n.rect())
        .unwrap_or_else(|| panic!("no {name} header"))
}

fn press(h: &mut H, pos: Pos2, button: PointerButton) {
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(4);
}

fn click_header(h: &mut H, name: &str) {
    let at = header(h, name).center();
    press(h, at, PointerButton::Primary);
}

fn open_header_menu(h: &mut H, name: &str) {
    let at = header(h, name).center();
    press(h, at, PointerButton::Secondary);
}

fn menu_item_enabled(h: &H, label: &str) -> bool {
    !h.get_by_role_and_label(Role::MenuItem, label).accesskit_node().is_disabled()
}

fn selected_columns(h: &H) -> Vec<&'static str> {
    log_panel::selected_columns(&h.ctx)
}

fn question(h: &H) -> Option<egui::Id> {
    crate::dialogs::alerts::prompt_tagged::<DeleteColumns>(h.state())
}

fn removed(app: &PhotocraftApp) -> Value {
    json!(app.session.prefs().measurement_log.removed_columns)
}

#[test]
fn a_header_click_selects_the_column_and_clears_the_row_selection() {
    let mut h = panel(app());
    assert!(!h.state().ui.analysis.log_selected.items.is_empty());
    click_header(&mut h, "Area");
    assert_eq!(selected_columns(&h), ["area"]);
    assert!(h.state().ui.analysis.log_selected.items.is_empty(), "the row selection is cleared");
    // A row selection clears the column selection again.
    let first = h.state().session.analysis.log[0].id;
    h.state_mut().ui.analysis.log_selected = craft::behavior::Selection::new(vec![first], Some(first), Some(first));
    h.run_steps(2);
    assert!(selected_columns(&h).is_empty());
}

#[test]
fn dragging_across_headers_selects_a_range() {
    let mut h = panel(app());
    let before = headers(&h);
    let (from, to) = (header(&h, "Area").center(), header(&h, "Height").center());
    h.event(egui::Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(2);
    for step in 1..=6 {
        h.event(egui::Event::PointerMoved(from + (to - from) * (step as f32 / 6.0)));
        h.run_steps(1);
    }
    h.event(egui::Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
    assert_eq!(selected_columns(&h), ["area", "perimeter", "circularity", "height"]);
    assert_eq!(headers(&h), before, "the drag moves no column");
    assert!(h.state().ui.analysis.log_selected.items.is_empty());
}

#[test]
fn delete_and_the_trash_button_ask_before_removing_the_selected_columns() {
    let mut h = panel(app());
    // The header menu's Delete…: the question, and No keeps the column.
    open_header_menu(&mut h, "Area");
    assert_eq!(selected_columns(&h), ["area"], "the right-clicked column is selected");
    assert!(menu_item_enabled(&h, "Delete…"));
    h.get_by_role_and_label(Role::MenuItem, "Delete…").click();
    h.run_steps(6);
    assert!(question(&h).is_some(), "asked first");
    let prompt = h.state().framework.dialogs.get::<StandardPrompt>().unwrap();
    let host = h.state().framework.host();
    assert_eq!(prompt.shown_message(host), "Delete the selected columns?");
    assert_eq!(prompt.shown_paragraphs(host), ["This cannot be undone."]);
    let buttons: Vec<String> = prompt.shown_buttons(host).into_iter().map(|(_, label)| label).collect();
    assert_eq!(buttons, ["Yes", "No"]);
    h.get_by_role_and_label(Role::Button, "No").click();
    h.run_steps(4);
    assert!(question(&h).is_none());
    assert!(headers(&h).contains(&"Area".to_string()), "No keeps the column");
    // Escape answers it the same way.
    open_header_menu(&mut h, "Area");
    h.get_by_role_and_label(Role::MenuItem, "Delete…").click();
    h.run_steps(6);
    let prompt = h.state().framework.dialogs.get::<StandardPrompt>().unwrap();
    assert_eq!(prompt.shown_message(h.state().framework.host()), "Delete the selected columns?");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(question(&h).is_none());
    assert!(headers(&h).contains(&"Area".to_string()), "Escape keeps the column");
    // The trash button with a column selected: enabled though no row is selected, and Yes deletes the column.
    click_header(&mut h, "Perimeter");
    assert!(h.state().ui.analysis.log_selected.items.is_empty());
    let rows = h.state().session.analysis.log.len();
    h.get_by_role_and_label(Role::Button, TRASH).click();
    h.run_steps(4);
    assert!(question(&h).is_some(), "the trash button asks too");
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(question(&h).is_none());
    assert_eq!(headers(&h), ["Label", "Area", "Circularity", "Height", "Length", "Angle"]);
    assert_eq!(h.state().session.analysis.log.len(), rows, "no row deleted");
    assert!(selected_columns(&h).is_empty());
}

#[test]
fn a_removed_column_stays_hidden_for_new_rows_after_a_restart_and_in_the_export() {
    let mut h = panel(app());
    click_header(&mut h, "Area");
    h.get_by_role_and_label(Role::Button, TRASH).click();
    h.run_steps(4);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(!headers(&h).contains(&"Area".to_string()));
    // New rows: no Area column, though the rows hold the value and Select Data Points still has it.
    record(h.state_mut());
    h.run_steps(4);
    assert!(!headers(&h).contains(&"Area".to_string()), "{:?}", headers(&h));
    assert!(h.state().session.analysis.data_points.contains("area"), "Select Data Points is not changed");
    let listed = h.state_mut().run("measurementLog.list", json!({})).unwrap();
    assert!(!listed["columns"].as_array().unwrap().contains(&json!("area")), "{listed}");
    let csv = h.state_mut().run("measurementLog.export", json!({})).unwrap();
    let text = csv["csv"].as_str().unwrap();
    assert_eq!(text.lines().next(), Some("Label,Perimeter,Circularity,Height,Length,Angle"), "left out of the export");
    // A restart: the saved preferences read back into a new app.
    let saved = serde_json::to_string(h.state().session.prefs()).unwrap();
    let mut next = app();
    let loaded: photocraft_engine::prefs::Preferences = serde_json::from_str(&saved).unwrap();
    next.session.edit_prefs(|prefs| *prefs = loaded);
    // As at startup, before the first frame: the move of the dialogs' remembered values must leave the deleted columns.
    next.framework.move_memories(&mut next.session);
    let h = panel(next);
    assert!(!headers(&h).contains(&"Area".to_string()), "still deleted after a restart: {:?}", headers(&h));
    assert_eq!(removed(h.state()), json!(["area"]));
}

#[test]
fn restore_deleted_columns_brings_them_back() {
    let mut h = panel(app());
    open_header_menu(&mut h, "Label");
    assert!(!menu_item_enabled(&h, "Restore Deleted Columns"), "greyed while nothing is deleted");
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    h.state_mut().run("measurementLog.removeColumns", json!({"columns": ["area", "height"]})).unwrap();
    h.run_steps(4);
    assert_eq!(headers(&h), ["Label", "Perimeter", "Circularity", "Length", "Angle"]);
    open_header_menu(&mut h, "Label");
    assert!(menu_item_enabled(&h, "Restore Deleted Columns"));
    h.get_by_role_and_label(Role::MenuItem, "Restore Deleted Columns").click();
    h.run_steps(6);
    assert_eq!(headers(&h), ["Label", "Area", "Perimeter", "Circularity", "Height", "Length", "Angle"]);
    assert_eq!(removed(h.state()), json!([]));
}

/// Not measured: what the checkbox does afterwards. As with the rows' question, "Don't show again" deletes at once the
/// next time.
#[test]
fn dont_show_again_skips_the_question_next_time() {
    let mut h = panel(app());
    let ctx = h.ctx.clone();
    click_header(&mut h, "Area");
    h.get_by_role_and_label(Role::Button, TRASH).click();
    h.run_steps(4);
    let id = question(&h).unwrap();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "skip", json!(true)).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().session.prefs().dialogs.get(DELETE_COLUMNS_PREF), Some(&json!({"skip": true})));
    click_header(&mut h, "Height");
    h.get_by_role_and_label(Role::Button, TRASH).click();
    h.run_steps(4);
    assert!(question(&h).is_none(), "not asked again");
    assert_eq!(headers(&h), ["Label", "Perimeter", "Circularity", "Length", "Angle"]);
}

/// The column commands refuse bad params and change nothing.
#[test]
fn remove_and_restore_columns_refuse_bad_params() {
    let mut app = app();
    for bad in [json!({}), json!({"columns": []}), json!({"columns": "area"}), json!({"columns": ["nope"]}), json!({"columns": [1]}), json!({"columns": null})]
    {
        assert!(app.run("measurementLog.removeColumns", bad.clone()).is_err(), "{bad}");
    }
    for bad in [json!({"columns": "area"}), json!({"columns": ["nope"]}), json!({"columns": [true]})] {
        assert!(app.run("measurementLog.restoreColumns", bad.clone()).is_err(), "{bad}");
    }
    assert_eq!(removed(&app), json!([]), "nothing changed");
    assert_eq!(app.run("measurementLog.removeColumns", json!({"columns": ["height", "area", "area"]})).unwrap(), json!({"removed": ["area", "height"]}));
    assert_eq!(app.run("measurementLog.restoreColumns", json!({"columns": ["area"]})).unwrap(), json!({"removed": ["height"]}));
    assert_eq!(app.run("measurementLog.restoreColumns", json!({})).unwrap(), json!({"removed": []}));
    // The param is optional: an explicit null restores every column, as leaving it out does.
    app.run("measurementLog.removeColumns", json!({"columns": ["area", "height"]})).unwrap();
    assert_eq!(app.run("measurementLog.restoreColumns", json!({"columns": null})).unwrap(), json!({"removed": []}));
}

/// Deleting or restoring columns changes a preference only: a floating selection stays floating and History gets no
/// Move step.
#[test]
fn the_column_commands_leave_a_floating_selection_floating() {
    let mut app = app();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.run("select.float", json!({"dx": 5, "dy": 0})).unwrap();
    assert!(app.session.active().unwrap().floating.is_some(), "a floating piece");
    let past = app.session.active().unwrap().history.past_len();
    for (command, params) in [("measurementLog.removeColumns", json!({"columns": ["area"]})), ("measurementLog.restoreColumns", json!({}))] {
        app.run(command, params).unwrap();
        assert!(app.session.active().unwrap().floating.is_some(), "{command}: the piece still floats");
        assert_eq!(app.session.active().unwrap().history.past_len(), past, "{command}: no Move state");
    }
}

/// Reset All Warning Dialogs brings the column question back, as it does the rows' question.
#[test]
fn reset_all_warning_dialogs_brings_the_column_question_back() {
    let mut app = app();
    app.session.edit_prefs(|prefs| {
        prefs.dialogs.insert(DELETE_COLUMNS_PREF.into(), json!({"skip": true}));
    });
    assert!(crate::dialogs::alerts::dismissed(&app, DELETE_COLUMNS_PREF));
    app.run(photocraft_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    assert!(!crate::dialogs::alerts::dismissed(&app, DELETE_COLUMNS_PREF), "no longer silenced");
}

/// Not measured: a drag on a column's resize grip resizes it; it selects no column and keeps the selected rows.
#[test]
fn resizing_a_column_selects_no_column() {
    let mut h = panel(app());
    let rows = h.state().ui.analysis.log_selected.items.clone();
    let edge = header(&h, "Area");
    let from = Pos2::new(edge.max.x, edge.center().y);
    h.hover_at(from);
    h.run_steps(2);
    h.drag_at(from);
    h.run_steps(2);
    for step in 1..=3 {
        h.hover_at(from + vec2(20.0 * step as f32, 0.0));
        h.run_steps(2);
    }
    h.drop_at(from + vec2(60.0, 0.0));
    h.run_steps(4);
    assert!(header(&h, "Area").width() > edge.width() + 40.0, "the drag resized the column");
    assert!(selected_columns(&h).is_empty());
    assert_eq!(h.state().ui.analysis.log_selected.items, rows);
}

/// Drags the grip at the right edge of the `name` header by `by` points and lets go.
fn drag_grip(h: &mut H, name: &str, by: f32) {
    let edge = header(h, name);
    let from = Pos2::new(edge.max.x, edge.center().y);
    h.hover_at(from);
    h.run_steps(2);
    h.drag_at(from);
    h.run_steps(2);
    for step in 1..=3 {
        h.hover_at(from + vec2(by * step as f32 / 3.0, 0.0));
        h.run_steps(2);
    }
    h.drop_at(from + vec2(by, 0.0));
    h.run_steps(4);
}

/// A drag on the grip of a column that is already as narrow as it gets changes no width, so the table reports no
/// resize; it still selects no column and keeps the selected rows, even into the neighbouring header.
#[test]
fn a_grip_drag_on_a_column_at_its_minimum_width_selects_no_column() {
    let mut h = panel(app());
    let rows = h.state().ui.analysis.log_selected.items.clone();
    assert!(!rows.is_empty());
    drag_grip(&mut h, "Area", -600.0);
    let narrow = header(&h, "Area").width();
    assert!(selected_columns(&h).is_empty() && h.state().ui.analysis.log_selected.items == rows, "the shrinking drag leaves both selections");
    drag_grip(&mut h, "Area", -narrow - 30.0);
    assert_eq!(header(&h, "Area").width(), narrow, "already at its minimum: nothing to resize");
    assert!(selected_columns(&h).is_empty(), "{:?}", selected_columns(&h));
    assert_eq!(h.state().ui.analysis.log_selected.items, rows);
}

/// A press that reaches the grip in the same frame as the pointer (a fast click: no frame saw the resize cursor there)
/// is still a grip press.
#[test]
fn a_press_that_lands_on_a_grip_in_its_own_frame_selects_no_column() {
    let mut h = panel(app());
    let rows = h.state().ui.analysis.log_selected.items.clone();
    drag_grip(&mut h, "Area", -600.0);
    let edge = header(&h, "Area");
    let grip = Pos2::new(edge.max.x - 1.0, edge.center().y);
    h.hover_at(Pos2::new(edge.min.x + 2.0, edge.center().y + 200.0));
    h.run_steps(2);
    h.event(egui::Event::PointerMoved(grip));
    h.event(egui::Event::PointerButton { pos: grip, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=4 {
        h.event(egui::Event::PointerMoved(grip - vec2(15.0 * step as f32, 0.0)));
        h.run_steps(1);
    }
    h.event(egui::Event::PointerButton { pos: grip - vec2(60.0, 0.0), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
    assert!(selected_columns(&h).is_empty(), "{:?}", selected_columns(&h));
    assert_eq!(h.state().ui.analysis.log_selected.items, rows);
}

/// The table puts the resize grip at a column's end edge: its right edge, or its left edge when the layout runs
/// right-to-left. A press just inside the other edge is ordinary header.
#[test]
fn the_grip_strip_is_at_the_columns_end_edge_in_either_direction() {
    let span = egui::Rangef::new(100.0, 180.0);
    let (ltr, rtl) = (log_panel::grip_strip(span, 6.0, false), log_panel::grip_strip(span, 6.0, true));
    assert!(ltr.contains(&179.0) && !ltr.contains(&101.0), "{ltr:?}");
    assert!(rtl.contains(&101.0) && !rtl.contains(&179.0), "{rtl:?}");
}

/// A row selection leaves no column range to start from: a Shift-click on a header then selects that column alone.
#[test]
fn a_shift_click_after_a_row_selection_selects_only_that_column() {
    let mut h = panel(app());
    click_header(&mut h, "Area");
    let first = h.state().session.analysis.log[0].id;
    h.state_mut().ui.analysis.log_selected = craft::behavior::Selection::new(vec![first], Some(first), Some(first));
    h.run_steps(2);
    let at = header(&h, "Height").center();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::SHIFT });
    }
    h.run_steps(4);
    assert_eq!(selected_columns(&h), ["height"]);
}

/// With every column deleted the header row is gone, so the panel menu's Restore Deleted Columns is the way back.
#[test]
fn restore_deleted_columns_is_reachable_after_every_column_is_deleted() {
    let mut h = panel(app());
    let shown = log_panel::shown_columns(h.state());
    h.state_mut().run("measurementLog.removeColumns", json!({"columns": shown})).unwrap();
    h.run_steps(4);
    assert!(headers(&h).is_empty(), "{:?}", headers(&h));
    let menu = (crate::panels::registry::entry("measurementLog").unwrap().rows)(h.state());
    assert!(menu.iter().any(|row| matches!(row, craft::ui::menu::PanelRow::Labelled(_, c) if c.id == "measurementLogMenu.restoreColumns")));
    let ctx = h.ctx.clone();
    assert!(crate::panels::registry::run_fired(h.state_mut(), &ctx, &craft::ui::runtime::commands::CommandRef::new("measurementLogMenu.restoreColumns")));
    h.run_steps(4);
    assert_eq!(headers(&h), ["Label", "Area", "Perimeter", "Circularity", "Height", "Length", "Angle"]);
}

/// The list leaves a deleted column's values out of the rows, and an export with every column deleted is refused
/// instead of reporting rows written.
#[test]
fn the_list_leaves_out_deleted_values_and_an_export_with_no_column_is_refused() {
    let mut app = app();
    app.run("measurementLog.removeColumns", json!({"columns": ["area"]})).unwrap();
    let list = app.run("measurementLog.list", json!({})).unwrap();
    let listed: Vec<u64> = list["rows"].as_array().unwrap().iter().filter_map(|row| row["id"].as_u64()).collect();
    let recorded: Vec<u64> = app.session.analysis.log.iter().map(|r| r.id).collect();
    assert_eq!(recorded.len(), 2);
    assert_eq!(listed, recorded, "every recorded row is listed");
    assert!(list["rows"].as_array().unwrap().iter().all(|row| row["values"].get("area").is_none()), "{list}");
    assert!(list["rows"].as_array().unwrap().iter().all(|row| row["values"].get("label").is_some()), "the other values stay");
    let shown: Vec<String> = list["columns"].as_array().unwrap().iter().filter_map(|c| c.as_str().map(str::to_owned)).collect();
    app.run("measurementLog.removeColumns", json!({"columns": shown})).unwrap();
    let refused = app.run("measurementLog.export", json!({}));
    assert!(refused.is_err_and(|e| e.contains("not deleted")), "an export with nothing to write says so");
}

/// The trash button keeps the keyboard focus when its name changes with what is selected (here by the selection changing
/// from rows to a column; the header click itself moves the focus to the header, as any click does).
#[test]
fn the_trash_button_keeps_focus_when_its_name_changes() {
    let mut h = panel(app());
    let ids: Vec<u64> = h.state().session.analysis.log.iter().map(|r| r.id).collect();
    h.state_mut().ui.analysis.log_selected = craft::behavior::Selection::new(ids.clone(), ids.last().copied(), ids.first().copied());
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Delete selected measurements").focus();
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::Button, "Delete selected measurements").accesskit_node().is_focused(), "focus is on the button");
    // A column selected in place of the rows renames the button.
    h.state_mut().ui.analysis.log_selected = craft::behavior::Selection::default();
    super::log_panel::select_columns_for_test(&h.ctx, &["area"]);
    h.run_steps(3);
    assert!(h.get_by_role_and_label(Role::Button, TRASH).accesskit_node().is_focused(), "the renamed button still has the focus");
}

#[test]
fn a_column_key_from_a_newer_build_stays_in_the_preferences() {
    let mut app = app();
    app.session.edit_prefs(|prefs| prefs.measurement_log.removed_columns = vec!["futureColumn".into()]);
    app.run("measurementLog.removeColumns", json!({"columns": ["area"]})).unwrap();
    assert_eq!(removed(&app), json!(["futureColumn", "area"]));
    app.run("measurementLog.restoreColumns", json!({})).unwrap();
    assert_eq!(removed(&app), json!(["futureColumn"]), "restoring brings back the columns it knows and leaves the other key");
}
