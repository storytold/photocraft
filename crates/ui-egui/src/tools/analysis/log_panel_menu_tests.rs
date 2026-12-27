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

/// A row as text: its label (the command's id for a catalogue row), `---` for a separator, submenus indented.
fn describe(row: &PanelRow, out: &mut Vec<String>, depth: usize) {
    let pad = "  ".repeat(depth);
    match row {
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

fn fire(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str) {
    assert!(registry::run_fired(app, ctx, &CommandRef::new(id)), "{id} belongs to the panel");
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
            "Set Measurement Scale >".to_string(),
            format!("  {DEFAULT_SCALE}"),
            format!("  {SET_SCALE}"),
            "Select Data Points >".to_string(),
            format!("  {DATA_POINTS}"),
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
    for id in [DEFAULT_SCALE, SET_SCALE, DATA_POINTS].into_iter().chain(OWN) {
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
    fire(&mut app, &ctx, RECORD);
    assert_eq!(ids(&app).len(), 1);
}

#[test]
fn the_log_actions_are_greyed_on_an_empty_log_and_enabled_with_rows_whatever_is_selected() {
    let (mut app, ctx) = app_with_ruler();
    for id in OWN {
        assert!(!enabled(&app, id), "{id} on an empty log");
    }
    fire(&mut app, &ctx, RECORD);
    fire(&mut app, &ctx, "measurementLogMenu.deselectAll");
    assert!(app.ui.analysis.log_selected.items.is_empty());
    for id in OWN {
        assert!(enabled(&app, id), "{id} with rows and nothing selected");
    }
}

#[test]
fn select_all_and_deselect_all_change_the_selection() {
    let (mut app, ctx) = app_with_ruler();
    fire(&mut app, &ctx, RECORD);
    fire(&mut app, &ctx, RECORD);
    fire(&mut app, &ctx, "measurementLogMenu.deselectAll");
    assert!(app.ui.analysis.log_selected.items.is_empty());
    fire(&mut app, &ctx, "measurementLogMenu.selectAll");
    assert_eq!(app.ui.analysis.log_selected.items, ids(&app));
}

#[test]
fn delete_selected_removes_the_selected_rows_only_and_does_nothing_without_any() {
    let (mut app, ctx) = app_with_ruler();
    fire(&mut app, &ctx, RECORD);
    fire(&mut app, &ctx, RECORD);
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
    fire(&mut app, &ctx, RECORD);
    fire(&mut app, &ctx, "measurementLogMenu.deselectAll");
    fire(&mut app, &ctx, "measurementLogMenu.exportSelected");
    assert!(!app.dialog_open());
    assert!(app.ui.status.is_empty() || !app.ui.status_error);
    assert_eq!(ids(&app).len(), 1);
}

#[test]
fn the_scale_entries_run_the_analysis_commands() {
    let (mut app, ctx) = app_with_ruler();
    app.run(SET_SCALE, json!({"pixelLength": 2, "logicalLength": 3, "units": "mm"})).unwrap();
    fire(&mut app, &ctx, DEFAULT_SCALE);
    assert!(app.session.active().unwrap().doc.measurement.scale.is_default());
    fire(&mut app, &ctx, SET_SCALE);
    assert!(app.dialog_open(), "Custom… opens the Measurement Scale dialog");
}

/// Not measured: the menu with a saved data point or scale preset. Today's panel body keeps its buttons: Export with no
/// selected row exports every row, and the unfiltered log stays as recorded.
#[test]
fn the_panel_body_actions_keep_working_with_the_menu_present() {
    let (mut app, ctx) = app_with_ruler();
    crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).unwrap();
    let csv = app.run("measurementLog.export", json!({})).unwrap();
    assert_eq!(csv["rows"], json!(1));
    assert_eq!(app.ui.analysis.log_selected.items, ids(&app));
}
