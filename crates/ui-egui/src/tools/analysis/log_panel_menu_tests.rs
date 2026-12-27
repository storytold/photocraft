//! #30797: the Measurement Log panel menu lists the measurement commands, their states, and runs them.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use serde_json::json;

use super::{DEFAULT_SCALE, SET_SCALE};
use crate::PhotocraftApp;
use crate::panels::registry;
use crate::state::Tool;

const RECORD: &str = "image.analysis.recordMeasurements";
const DATA_POINTS: &str = "image.analysis.selectDataPoints";

fn app_with_ruler() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
    app.ui.tool = Tool::Ruler;
    let ctx = app.ctx().clone();
    (app, ctx)
}

fn rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    (registry::entry("measurementLog").unwrap().rows)(app)
}

/// A row as text: its label (the command's id for a catalogue row), `---` for a separator, submenus indented, a keyed
/// row's key in front as `#key`.
fn describe(row: &PanelRow, out: &mut Vec<String>, depth: usize) {
    let pad = "  ".repeat(depth);
    match row {
        PanelRow::Keyed(key, inner) => {
            let at = out.len();
            describe(inner, out, depth);
            out[at] = format!("#{key} {}", out[at]);
        }
        PanelRow::Separator => out.push(format!("{pad}---")),
        PanelRow::Command(c) => out.push(format!("{pad}{}", c.id)),
        PanelRow::Labelled(label, c) => out.push(format!("{pad}{} [{}]", label.as_str(), c.id)),
        PanelRow::SubmenuEnabled(label, enabled, children) => {
            out.push(format!("{pad}{} >{}", label.as_str(), if *enabled { "" } else { " (greyed)" }));
            children.iter().for_each(|child| describe(child, out, depth + 1));
        }
        other => panic!("unexpected row {other:?}"),
    }
}

fn menu(app: &PhotocraftApp) -> Vec<String> {
    let mut out = Vec::new();
    rows(app).iter().for_each(|row| describe(row, &mut out, 0));
    out
}

fn state(app: &PhotocraftApp, id: &str) -> CommandState {
    let entry = registry::entry("measurementLog").unwrap();
    let states = (entry.states)(app, "measurementLog");
    states.iter().find(|(command, _)| command.id == id).unwrap_or_else(|| panic!("{id} has a state")).1.clone()
}

fn enabled(app: &PhotocraftApp, id: &str) -> bool {
    state(app, id) == state(app, id).clone().enabled(true)
}

/// Runs one of the menu's own entries, which the panel takes.
fn fire(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str) {
    assert!(registry::run_fired(app, ctx, &CommandRef::new(id)), "{id} belongs to the panel");
}

/// Runs an Image › Analysis entry of the menu as a click on it does: no panel or command source takes it, so it goes
/// through the normal dispatch, as from the menu bar.
fn run_entry(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str) {
    assert!(!crate::app::framework::run_command(app, ctx, &CommandRef::new(id)), "{id} is not the panel's");
    crate::menus::invoke(app, ctx, id, json!({})).unwrap();
}

fn ids(app: &PhotocraftApp) -> Vec<u64> {
    app.session.analysis.log.iter().map(|r| r.id).collect()
}

const OWN: [&str; 4] =
    ["measurementLogMenu.selectAll", "measurementLogMenu.deselectAll", "measurementLogMenu.exportSelected", "measurementLogMenu.deleteSelected"];

#[test]
fn the_menu_lists_the_entries_in_the_measured_order() {
    let (app, _) = app_with_ruler();
    assert_eq!(
        menu(&app),
        [
            "#measurementLogMenu.setMeasurementScale Set Measurement Scale >".to_string(),
            format!("  {DEFAULT_SCALE}"),
            format!("  Custom… [{SET_SCALE}]"),
            "#measurementLogMenu.selectDataPoints Select Data Points >".to_string(),
            format!("  Custom… [{DATA_POINTS}]"),
            RECORD.to_string(),
            "---".to_string(),
            "Select All [measurementLogMenu.selectAll]".to_string(),
            "Deselect All [measurementLogMenu.deselectAll]".to_string(),
            "Export Selected… [measurementLogMenu.exportSelected]".to_string(),
            "Delete Selected [measurementLogMenu.deleteSelected]".to_string(),
            "---".to_string(),
        ]
    );
}

#[test]
fn without_a_document_the_submenus_and_every_entry_are_greyed() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let listed = menu(&app);
    assert!(listed[0].ends_with("(greyed)") && listed[3].ends_with("(greyed)"), "{listed:?}");
    for id in [DEFAULT_SCALE, SET_SCALE, DATA_POINTS, RECORD].into_iter().chain(OWN) {
        assert!(!enabled(&app, id), "{id}");
    }
}

#[test]
fn the_scale_entries_mark_default_or_custom() {
    let (mut app, _) = app_with_ruler();
    let checked = |app: &PhotocraftApp, id: &str| state(app, id) == state(app, id).clone().checked(true);
    assert!(checked(&app, DEFAULT_SCALE) && !checked(&app, SET_SCALE));
    assert!(checked(&app, DATA_POINTS), "the data point set is always Custom");
    app.run(SET_SCALE, json!({"pixelLength": 2, "logicalLength": 3, "units": "mm"})).unwrap();
    assert!(!checked(&app, DEFAULT_SCALE) && checked(&app, SET_SCALE));
}

#[test]
fn record_follows_the_menu_bar_rule_and_adds_a_row() {
    let (mut app, ctx) = app_with_ruler();
    assert!(enabled(&app, RECORD));
    app.ui.tool = Tool::RectMarquee;
    assert!(!enabled(&app, RECORD), "no selection to measure");
    app.ui.tool = Tool::Ruler;
    run_entry(&mut app, &ctx, RECORD);
    assert_eq!(ids(&app).len(), 1);
}

#[test]
fn the_log_actions_are_greyed_on_an_empty_log_and_enabled_with_rows_whatever_is_selected() {
    let (mut app, ctx) = app_with_ruler();
    for id in OWN {
        assert!(!enabled(&app, id), "{id} on an empty log");
    }
    run_entry(&mut app, &ctx, RECORD);
    fire(&mut app, &ctx, "measurementLogMenu.deselectAll");
    assert!(app.ui.analysis.log_selected.items.is_empty());
    for id in OWN {
        assert!(enabled(&app, id), "{id} with rows and nothing selected");
    }
}

#[test]
fn select_all_and_deselect_all_change_the_selection() {
    let (mut app, ctx) = app_with_ruler();
    run_entry(&mut app, &ctx, RECORD);
    run_entry(&mut app, &ctx, RECORD);
    fire(&mut app, &ctx, "measurementLogMenu.deselectAll");
    assert!(app.ui.analysis.log_selected.items.is_empty());
    fire(&mut app, &ctx, "measurementLogMenu.selectAll");
    assert_eq!(app.ui.analysis.log_selected.items, ids(&app));
}

#[test]
fn delete_selected_removes_the_selected_rows_only_and_does_nothing_without_any() {
    let (mut app, ctx) = app_with_ruler();
    run_entry(&mut app, &ctx, RECORD);
    run_entry(&mut app, &ctx, RECORD);
    let all = ids(&app);
    fire(&mut app, &ctx, "measurementLogMenu.deselectAll");
    fire(&mut app, &ctx, "measurementLogMenu.deleteSelected");
    assert_eq!(ids(&app), all, "no selected row: nothing is deleted");
    assert!(app.ui.status.is_empty() || !app.ui.status_error);
    app.ui.analysis.log_selected = craft::behavior::Selection::new(vec![all[0]], Some(all[0]), Some(all[0]));
    fire(&mut app, &ctx, "measurementLogMenu.deleteSelected");
    assert_eq!(ids(&app), vec![all[1]]);
    assert!(app.ui.analysis.log_selected.items.is_empty());
}

#[test]
fn export_selected_without_a_selected_row_does_nothing() {
    let (mut app, ctx) = app_with_ruler();
    run_entry(&mut app, &ctx, RECORD);
    fire(&mut app, &ctx, "measurementLogMenu.deselectAll");
    fire(&mut app, &ctx, "measurementLogMenu.exportSelected");
    assert!(!app.dialog_open() && !app.file_dialog_open(), "no dialog and no save picker");
    assert!(app.ui.status.is_empty() || !app.ui.status_error);
    assert_eq!(ids(&app).len(), 1);
}

#[test]
fn the_scale_entries_run_the_analysis_commands() {
    let (mut app, ctx) = app_with_ruler();
    app.run(SET_SCALE, json!({"pixelLength": 2, "logicalLength": 3, "units": "mm"})).unwrap();
    run_entry(&mut app, &ctx, DEFAULT_SCALE);
    assert!(app.session.active().unwrap().doc.measurement.scale.is_default());
    run_entry(&mut app, &ctx, SET_SCALE);
    assert!(app.dialog_open(), "Custom… opens the Measurement Scale dialog");
}

/// The panel takes only the menu's own commands: the Image › Analysis ones, from the menu bar, a shortcut or this menu,
/// go through the normal dispatch, which reports a refusal and keeps their parameters.
#[test]
fn the_panel_takes_only_its_own_commands() {
    let (mut app, ctx) = app_with_ruler();
    for id in [DEFAULT_SCALE, SET_SCALE, DATA_POINTS, RECORD] {
        assert!(!registry::run_fired(&mut app, &ctx, &CommandRef::new(id)), "{id}");
    }
    assert!(ids(&app).is_empty(), "nothing ran");
    for id in OWN {
        assert!(registry::run_fired(&mut app, &ctx, &CommandRef::new(id)), "{id}");
    }
}

/// Edit › Menus lists both submenus by their keys and hides one on request, as it does the Character panel's.
#[test]
fn edit_menus_lists_and_hides_the_two_submenus() {
    use photocraft_engine::prefs::MenuCustomization;
    let (mut app, ctx) = app_with_ruler();
    let listed = crate::prefs::prefs_ui::shortcuts::panel_menu_rows(&app, &ctx);
    let ids: Vec<String> = ["measurementLogMenu.setMeasurementScale", "measurementLogMenu.selectDataPoints"]
        .into_iter()
        .map(|key| MenuCustomization::panel_item_id("measurementLog", key))
        .collect();
    for (id, label) in ids.iter().zip(["Set Measurement Scale", "Select Data Points"]) {
        assert!(listed.iter().any(|r| r.command.id == *id && r.label.ends_with(label)), "{label} is listed as {id}");
    }
    app.run("edit.menus", json!({"hide": [ids[0].clone()]})).unwrap();
    let hidden = crate::panels::panel_docking::customized_rows(&app, "measurementLog").iter().filter(|row| is_hidden(row)).count();
    assert_eq!(hidden, 1, "the hidden submenu row is marked hidden, the other is not");
}

fn is_hidden(row: &PanelRow) -> bool {
    match row {
        PanelRow::Hidden(_) => true,
        PanelRow::Keyed(_, row) | PanelRow::Tinted(_, row) => is_hidden(row),
        _ => false,
    }
}

/// A file the stubbed writer was given: its path and bytes.
type Written = (String, Vec<u8>);

/// Not measured: the menu with a saved data point or scale preset. Today's panel body keeps its buttons: its Export
/// button with no selected row exports every row.
#[test]
fn the_panel_body_actions_keep_working_with_the_menu_present() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use std::sync::{Arc, Mutex};
    let files = Arc::new(craft::host::ScriptedFiles::answering([craft::host::Picked::Paths(vec!["Measurements.csv".into()])]));
    let written: Arc<Mutex<Vec<Written>>> = Arc::default();
    let sink = Arc::clone(&written);
    let write: crate::services::WriteFn = Box::new(move |path, bytes| {
        sink.lock().unwrap().push((path.to_owned(), bytes.to_vec()));
        Ok(())
    });
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { files: Some(files), write: Some(write), ..Default::default() });
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("image.analysis.selectDataPoints", json!({"ruler": ["label", "length"]})).unwrap();
    app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
    app.ui.tool = Tool::Ruler;
    let ctx = app.ctx().clone();
    run_entry(&mut app, &ctx, RECORD);
    run_entry(&mut app, &ctx, RECORD);
    fire(&mut app, &ctx, "measurementLogMenu.deselectAll");
    let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(700.0, 400.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                super::log_panel::body(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    assert!(h.state().ui.analysis.log_selected.items.is_empty(), "no row selected");
    h.get_by_label("Export selected measurements (CSV)").click();
    h.run_steps(4);
    h.state_mut().poll_file_dialog();
    h.run_steps(2);
    let written = written.lock().unwrap();
    assert_eq!(written.len(), 1, "one file written");
    let text = String::from_utf8(written[0].1.clone()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "the header and both rows: {text:?}");
    assert!(text.contains("Ruler 1") && text.contains("Ruler 2"), "{text:?}");
}
