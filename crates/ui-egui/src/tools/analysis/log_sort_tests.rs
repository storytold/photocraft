//! #30800: the Measurement Log sorts by a column from the header menu's Sort Ascending and Sort Descending. Numbers
//! sort by value and text as text, empty cells come last and ties keep their order. The sort stays for new rows and
//! across closing and reopening the panel, and the panel's export writes the selected rows in the sorted order. A
//! plain header click does not sort.

use egui::accesskit::{Role, SortDirection};
use egui::{Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::app::framework::BuildApp;
use crate::theme::AppTheme;
use crate::tools::analysis::log_panel;
use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The labels of the seeded log, in record order.
const LABELS: [&str; 5] = ["Measurement 1", "Measurement 2", "Measurement 3", "Ruler 1", "Count 1"];

/// Records from `source` at the given time, so Date and Time keeps the record order.
fn record(app: &mut PhotocraftApp, source: &str, second: u32) {
    app.run("image.analysis.recordMeasurements", json!({"source": source, "dateTime": format!("2026-12-31T10:00:{second:02}Z")})).unwrap();
}

/// An app whose log holds three selection rows with the areas 5000, 200 and 100, a ruler row and a count row (the
/// last two without an area).
fn app_over(services: Services) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    // The panel in front, as the menu's commands need it to be showing.
    crate::panel_docking::show_panel(&mut app, "measurementLog", Some(true)).unwrap();
    app.run(
        "image.analysis.selectDataPoints",
        json!({"selection": ["label", "dateTime", "area"], "ruler": ["label", "dateTime", "length"], "count": ["label", "dateTime", "count"]}),
    )
    .unwrap();
    for (at, (width, height)) in [(50, 100), (10, 20), (10, 10)].into_iter().enumerate() {
        app.run("select.rect", json!({"x": 5, "y": 5, "width": width, "height": height})).unwrap();
        record(&mut app, "selection", at as u32);
    }
    app.run("select.deselect", json!({})).unwrap();
    app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
    record(&mut app, "ruler", 3);
    app.run("count.add", json!({"x": 20, "y": 20})).unwrap();
    record(&mut app, "count", 4);
    let labels: Vec<&str> = app.session.analysis.log.iter().filter_map(|r| r.values.get("label").and_then(Value::as_str)).collect();
    assert_eq!(labels, LABELS);
    app
}

fn app() -> Box<PhotocraftApp> {
    app_over(Services::default())
}

/// The panel in a whole app frame, so the header menu's rows run through the panel's command source.
fn panel(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_size(vec2(900.0, 400.0)).with_step_dt(1.0 / 60.0).build_app(
        move |ui, app| {
            // A panel the test closed is not drawn, as the dock does not draw one that is closed.
            let closed = ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::unique("test.panelClosed"))).unwrap_or(false);
            if !closed && ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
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

fn header(h: &H, name: &str) -> egui::Rect {
    h.query_all_by_role(Role::ColumnHeader)
        .find(|n| n.accesskit_node().label().as_deref() == Some(name))
        .map(|n| n.rect())
        .unwrap_or_else(|| panic!("no {name} header"))
}

fn sort_mark(h: &H, name: &str) -> Option<SortDirection> {
    h.query_all_by_role(Role::ColumnHeader).find(|n| n.accesskit_node().label().as_deref() == Some(name)).and_then(|n| n.accesskit_node().sort_direction())
}

fn press(h: &mut H, pos: Pos2, button: PointerButton) {
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(4);
}

fn menu_items(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::MenuItem).filter_map(|n| n.accesskit_node().label()).collect()
}

/// Right-clicks the header `column` and picks `entry` from its menu.
fn header_menu(h: &mut H, column: &str, entry: &str) {
    let at = header(h, column).center();
    press(h, at, PointerButton::Secondary);
    h.get_by_role_and_label(Role::MenuItem, entry).click();
    h.run_steps(6);
}

/// The labels of the log as the panel draws them, top to bottom.
fn shown(h: &H) -> Vec<String> {
    let mut at: Vec<(f32, String)> = h
        .query_all(egui_kittest::kittest::by())
        .filter_map(|n| {
            let label = n.accesskit_node().label()?;
            (label.starts_with("Measurement ") || label.starts_with("Ruler ") || label.starts_with("Count ")).then(|| (n.rect().center().y, label))
        })
        .filter(|(_, label)| !label.contains('–') && label != "Measurement Log")
        .collect();
    at.sort_by(|a, b| a.0.total_cmp(&b.0));
    at.dedup_by(|a, b| a.1 == b.1);
    at.into_iter().map(|(_, label)| label).collect()
}

fn id_of(h: &H, label: &str) -> u64 {
    h.state().session.analysis.log.iter().find(|r| r.values.get("label").and_then(Value::as_str) == Some(label)).map(|r| r.id).unwrap()
}

#[test]
fn the_header_menu_starts_with_sort_ascending_and_sort_descending() {
    let mut h = panel(app());
    let at = header(&h, "Area").center();
    press(&mut h, at, PointerButton::Secondary);
    let items = menu_items(&h);
    assert_eq!(items.get(..4), Some(&["Sort Ascending", "Sort Descending", "Delete…", "Restore Deleted Columns"].map(String::from)[..]), "{items:?}");
    assert!(items.iter().any(|i| i == "Reset Columns"), "the table's own rows follow: {items:?}");
}

#[test]
fn area_ascending_puts_the_rows_without_an_area_last_in_record_order() {
    let mut h = panel(app());
    assert_eq!(shown(&h), LABELS, "record order before any sort");
    header_menu(&mut h, "Area", "Sort Ascending");
    assert_eq!(shown(&h), ["Measurement 3", "Measurement 2", "Measurement 1", "Ruler 1", "Count 1"]);
    assert_eq!(sort_mark(&h, "Area"), Some(SortDirection::Ascending), "the sorted column shows its mark");
    // Not measured: the empty cells stay last when descending too.
    header_menu(&mut h, "Area", "Sort Descending");
    assert_eq!(shown(&h), ["Measurement 1", "Measurement 2", "Measurement 3", "Ruler 1", "Count 1"]);
    assert_eq!(sort_mark(&h, "Area"), Some(SortDirection::Descending));
}

/// Numbers sort by value: 90 comes before 100 though "90" comes after "100" as text.
#[test]
fn a_number_sorts_by_value_not_by_its_text() {
    let mut h = panel(app());
    h.state_mut().run("select.rect", json!({"x": 5, "y": 5, "width": 9, "height": 10})).unwrap();
    let recorded = h.state_mut().run("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    assert_eq!(recorded["rows"][0]["values"]["area"].as_f64(), Some(90.0), "{recorded}");
    let label = recorded["rows"][0]["values"]["label"].as_str().unwrap().to_owned();
    h.run_steps(4);
    header_menu(&mut h, "Area", "Sort Ascending");
    assert_eq!(shown(&h).first().map(String::as_str), Some(label.as_str()), "90 is the smallest area");
}

#[test]
fn a_row_recorded_while_sorted_lands_at_its_sorted_place() {
    let mut h = panel(app());
    header_menu(&mut h, "Area", "Sort Ascending");
    h.state_mut().run("select.rect", json!({"x": 10, "y": 10, "width": 10, "height": 15})).unwrap();
    let recorded = h.state_mut().run("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    let labels: Vec<&str> = recorded["rows"].as_array().unwrap().iter().filter_map(|r| r["values"]["label"].as_str()).collect();
    assert!(!labels.is_empty() && recorded["rows"].as_array().unwrap().iter().all(|r| r["values"]["area"].as_f64() == Some(150.0)), "{recorded}");
    h.run_steps(4);
    let mut expected = vec!["Measurement 3", "Measurement 2", "Measurement 1", "Ruler 1", "Count 1"];
    for (at, label) in labels.iter().enumerate() {
        expected.insert(1 + at, label);
    }
    assert_eq!(shown(&h), expected);
}

#[test]
fn the_sort_survives_closing_and_reopening_the_panel() {
    let mut h = panel(app());
    header_menu(&mut h, "Area", "Sort Ascending");
    crate::panel_docking::show_panel(h.state_mut(), "measurementLog", Some(false)).unwrap();
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("test.panelClosed"), true));
    h.run_steps(6);
    crate::panel_docking::show_panel(h.state_mut(), "measurementLog", Some(true)).unwrap();
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("test.panelClosed"), false));
    h.run_steps(4);
    assert_eq!(shown(&h), ["Measurement 3", "Measurement 2", "Measurement 1", "Ruler 1", "Count 1"]);
    assert_eq!(sort_mark(&h, "Area"), Some(SortDirection::Ascending));
}

/// A file the stubbed writer was given: its path and bytes.
type Written = (String, Vec<u8>);

/// The first cell of each row of an exported text file (UTF-16, tab-delimited, every value quoted), without the header.
fn exported_labels(bytes: &[u8]) -> Vec<String> {
    let units: Vec<u16> = bytes[2..].as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    let text = String::from_utf16(&units).unwrap();
    text.lines().skip(1).filter_map(|line| line.split('\t').next()).map(|cell| cell.trim_matches('"').to_owned()).collect()
}

#[test]
fn export_writes_the_selected_rows_in_the_sorted_order() {
    use std::sync::{Arc, Mutex};
    let files = Arc::new(craft::host::ScriptedFiles::answering([craft::host::Picked::Paths(vec!["Measurements.csv".into()])]));
    let written: Arc<Mutex<Vec<Written>>> = Arc::default();
    let sink = Arc::clone(&written);
    let write: crate::services::WriteFn = Box::new(move |path, bytes| {
        sink.lock().unwrap().push((path.to_owned(), bytes.to_vec()));
        Ok(())
    });
    let mut h = panel(app_over(Services { files: Some(files), write: Some(write), ..Default::default() }));
    header_menu(&mut h, "Area", "Sort Ascending");
    let (big, small) = (id_of(&h, "Measurement 1"), id_of(&h, "Measurement 3"));
    h.state_mut().ui.analysis.log_selected = craft::behavior::Selection::new(vec![big, small], Some(small), Some(big));
    h.run_steps(2);
    h.get_by_label("Export selected measurements").click();
    h.run_steps(4);
    h.state_mut().poll_file_dialog();
    h.run_steps(2);
    let written = written.lock().unwrap();
    assert_eq!(written.len(), 1, "one file written");
    assert_eq!(exported_labels(&written[0].1), ["Measurement 3", "Measurement 1"]);
}

/// With no row selected the panel's Export button is greyed; every row goes out through Select All, in the order the
/// panel shows them.
#[test]
fn export_with_nothing_selected_writes_every_row_in_the_sorted_order() {
    use std::sync::{Arc, Mutex};
    let files = Arc::new(craft::host::ScriptedFiles::answering([craft::host::Picked::Paths(vec!["Measurements.csv".into()])]));
    let written: Arc<Mutex<Vec<Written>>> = Arc::default();
    let sink = Arc::clone(&written);
    let write: crate::services::WriteFn = Box::new(move |path, bytes| {
        sink.lock().unwrap().push((path.to_owned(), bytes.to_vec()));
        Ok(())
    });
    let mut h = panel(app_over(Services { files: Some(files), write: Some(write), ..Default::default() }));
    header_menu(&mut h, "Area", "Sort Ascending");
    h.state_mut().ui.analysis.log_selected = craft::behavior::Selection::default();
    h.run_steps(2);
    assert!(h.get_by_label("Export selected measurements").accesskit_node().is_disabled(), "nothing to export yet");
    h.get_by_label("Select All").click();
    h.run_steps(2);
    h.get_by_label("Export selected measurements").click();
    h.run_steps(4);
    h.state_mut().poll_file_dialog();
    h.run_steps(2);
    let written = written.lock().unwrap();
    assert_eq!(written.len(), 1, "one file written");
    assert_eq!(exported_labels(&written[0].1), ["Measurement 3", "Measurement 2", "Measurement 1", "Ruler 1", "Count 1"]);
}

#[test]
fn measurement_log_export_keeps_the_order_of_its_rows_param() {
    let mut app = app();
    let csv = app.run("measurementLog.export", json!({"rows": [3, 1, 99, 3, 2]})).unwrap();
    let text = csv["csv"].as_str().unwrap();
    let labels: Vec<&str> = text.lines().skip(1).filter_map(|line| line.split(',').next()).collect();
    assert_eq!(labels, ["Measurement 3", "Measurement 1", "Measurement 2"], "unknown and repeated ids are skipped: {text}");
    assert_eq!(csv["rows"], json!(3));
}

#[test]
fn text_sorts_as_text_and_a_plain_header_click_does_not_sort() {
    let mut h = panel(app());
    header_menu(&mut h, "Label", "Sort Descending");
    assert_eq!(shown(&h), ["Ruler 1", "Measurement 3", "Measurement 2", "Measurement 1", "Count 1"]);
    header_menu(&mut h, "Date and Time", "Sort Ascending");
    assert_eq!(shown(&h), LABELS, "Date and Time ascending is the record order");
    let at = header(&h, "Area").center();
    press(&mut h, at, PointerButton::Primary);
    assert_eq!(shown(&h), LABELS, "a header click leaves the order");
    assert_eq!(sort_mark(&h, "Area"), Some(SortDirection::Other), "and does not sort by its column");
}

/// The Sort entries do nothing without a column to sort by, and an empty log or a column that went away
/// sorts nothing and breaks nothing.
#[test]
fn sort_entries_without_a_column_or_rows_do_nothing() {
    let mut h = panel(app());
    let ctx = h.ctx.clone();
    let fire = |h: &mut H, id: &str| {
        assert!(crate::panels::registry::run_fired(h.state_mut(), &ctx, &craft::ui::runtime::commands::CommandRef::new(id)));
        h.run_steps(2);
    };
    fire(&mut h, "measurementLogMenu.sortAscending");
    assert_eq!(shown(&h), LABELS, "no column picked: nothing sorted");
    header_menu(&mut h, "Area", "Sort Ascending");
    assert_ne!(shown(&h), LABELS, "the sort took effect");
    h.state_mut().run("measurementLog.removeColumns", json!({"columns": ["area"]})).unwrap();
    h.run_steps(4);
    assert_eq!(shown(&h), LABELS, "the sorted column went away: record order");
    h.state_mut().run("measurementLog.delete", json!({"all": true})).unwrap();
    h.run_steps(2);
    fire(&mut h, "measurementLogMenu.sortDescending");
    fire(&mut h, "measurementLogMenu.deleteColumns");
    assert!(shown(&h).is_empty());
}

/// A sort by a column that automation deleted does not come back when the column is restored.
#[test]
fn a_sort_by_a_column_deleted_through_automation_is_forgotten() {
    let mut h = panel(app());
    header_menu(&mut h, "Area", "Sort Ascending");
    h.state_mut().run("measurementLog.removeColumns", json!({"columns": ["area"]})).unwrap();
    h.run_steps(4);
    h.state_mut().run("measurementLog.restoreColumns", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(shown(&h), LABELS, "back in record order, not sorted by Area again");
}

/// The same when the panel is not drawn between the delete and the restore: the sort was made before the column was
/// deleted, so it stays gone.
#[test]
fn a_sort_by_a_column_deleted_and_restored_between_two_frames_is_forgotten() {
    let mut h = panel(app());
    header_menu(&mut h, "Area", "Sort Ascending");
    assert_ne!(shown(&h), LABELS, "sorted by Area");
    h.state_mut().run("measurementLog.removeColumns", json!({"columns": ["area"]})).unwrap();
    h.state_mut().run("measurementLog.restoreColumns", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(shown(&h), LABELS, "back in record order, not sorted by Area again");
    // A new sort after the restore is kept.
    header_menu(&mut h, "Area", "Sort Ascending");
    assert_ne!(shown(&h), LABELS);
    // Deleting another column does not cancel the sort.
    h.state_mut().run("measurementLog.removeColumns", json!({"columns": ["height"]})).unwrap();
    h.run_steps(4);
    assert_ne!(shown(&h), LABELS, "still sorted by Area");
}
