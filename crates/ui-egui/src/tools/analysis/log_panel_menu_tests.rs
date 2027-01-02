//! #30797: the Measurement Log panel menu lists the measurement commands, their states, and runs them.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use photocraft_engine::analysis_cmds;
use serde_json::json;

use super::{DEFAULT_SCALE, MEASUREMENT_LOG, SET_SCALE};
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
            format!("  Default [{DEFAULT_SCALE}]"),
            format!("  Custom… [{SET_SCALE}]"),
            "#measurementLogMenu.selectDataPoints Select Data Points >".to_string(),
            format!("  Custom… [{DATA_POINTS}]"),
            RECORD.to_string(),
            "---".to_string(),
            "Select All [measurementLogMenu.selectAll]".to_string(),
            "Deselect All [measurementLogMenu.deselectAll]".to_string(),
            "Export Selected… [measurementLogMenu.exportSelected]".to_string(),
            "Delete Selected [measurementLogMenu.deleteSelected]".to_string(),
            "Restore Deleted Columns [measurementLogMenu.restoreColumns]".to_string(),
            "---".to_string(),
            "Auto Display Panel [measurementLog.autoDisplayPanel]".to_string(),
        ]
    );
}

#[test]
fn without_a_document_and_with_an_empty_log_the_submenus_and_every_entry_are_greyed() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let listed = menu(&app);
    assert!(listed[0].ends_with("(greyed)") && listed[3].ends_with("(greyed)"), "{listed:?}");
    for id in [DEFAULT_SCALE, SET_SCALE, DATA_POINTS, RECORD].into_iter().chain(OWN) {
        assert!(!enabled(&app, id), "{id}");
    }
}

#[test]
fn with_a_document_the_scale_and_data_point_entries_are_enabled_and_their_submenus_not_greyed() {
    let (app, _) = app_with_ruler();
    for id in [DEFAULT_SCALE, SET_SCALE, DATA_POINTS, RECORD] {
        assert!(enabled(&app, id), "{id}");
    }
    let listed = menu(&app);
    assert!(!listed[0].ends_with("(greyed)") && !listed[3].ends_with("(greyed)"), "{listed:?}");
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

/// The selection outlives the panel; a shortcut bound to Export Selected… or Delete Selected must not reach rows the
/// user cannot see.
#[test]
fn the_selection_actions_are_greyed_and_do_nothing_while_the_panel_is_closed() {
    let (mut app, ctx) = app_with_ruler();
    run_entry(&mut app, &ctx, RECORD);
    let all = ids(&app);
    assert!(!app.ui.analysis.log_selected.items.is_empty());
    crate::panel_docking::show_panel(&mut app, MEASUREMENT_LOG, Some(false)).unwrap();
    assert!(!crate::panel_docking::is_shown(&app, MEASUREMENT_LOG));
    assert!(!app.ui.analysis.log_selected.items.is_empty(), "the selection stays");
    assert!(OWN[..4].iter().all(|id| !enabled(&app, id)), "the four actions on the selection are greyed");
    fire(&mut app, &ctx, "measurementLogMenu.deselectAll");
    assert!(!app.ui.analysis.log_selected.items.is_empty(), "Deselect All does nothing while the panel is closed");
    fire(&mut app, &ctx, "measurementLogMenu.deleteSelected");
    fire(&mut app, &ctx, "measurementLogMenu.exportSelected");
    assert!(delete_question(&app).is_none(), "nothing is asked");
    assert!(!app.dialog_open() && !app.file_dialog_open(), "no dialog and no save picker");
    assert_eq!(ids(&app), all);
}

/// The column selection outlives the panel too: the header menu's Sort and Delete… rows are greyed and do nothing while
/// the panel is closed, even with "Don't show again" set on the question.
#[test]
fn the_header_commands_are_greyed_and_do_nothing_while_the_panel_is_closed() {
    let (mut app, ctx) = app_with_ruler();
    run_entry(&mut app, &ctx, RECORD);
    super::log_panel::select_columns_for_test(&ctx, &["length"]);
    app.session.edit_prefs(|prefs| {
        prefs.dialogs.insert(super::log_panel::DELETE_COLUMNS_PREF.into(), json!({"skip": true}));
    });
    let header = ["measurementLogMenu.sortAscending", "measurementLogMenu.sortDescending", "measurementLogMenu.deleteColumns"];
    assert!(header.iter().all(|id| enabled(&app, id)), "enabled while the panel shows a selected column");
    crate::panel_docking::show_panel(&mut app, MEASUREMENT_LOG, Some(false)).unwrap();
    assert!(header.iter().all(|id| !enabled(&app, id)), "greyed while the panel is closed");
    for id in header {
        app.ui.status.clear();
        fire(&mut app, &ctx, id);
        assert_eq!(app.ui.status, "Show the Measurement Log first.", "{id}");
    }
    assert!(delete_question(&app).is_none(), "nothing is asked");
    assert!(analysis_cmds::removed_columns(app.session.prefs()).is_empty(), "no column is deleted");
    assert_eq!(super::log_panel::selected_columns(&ctx), ["length"], "the column selection stays");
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

fn delete_question(app: &PhotocraftApp) -> Option<egui::Id> {
    crate::dialogs::alerts::prompt_tagged::<super::DeleteMeasurements>(app)
}

fn select(app: &mut PhotocraftApp, rows: &[u64]) {
    app.ui.analysis.log_selected = craft::behavior::Selection::new(rows.to_vec(), rows.last().copied(), rows.first().copied());
}

#[test]
fn delete_selected_asks_first_and_yes_removes_the_selected_rows_only() {
    let (mut app, ctx) = app_with_ruler();
    run_entry(&mut app, &ctx, RECORD);
    run_entry(&mut app, &ctx, RECORD);
    let all = ids(&app);
    fire(&mut app, &ctx, "measurementLogMenu.deselectAll");
    let status = (app.ui.status.clone(), app.ui.status_error);
    fire(&mut app, &ctx, "measurementLogMenu.deleteSelected");
    assert!(delete_question(&app).is_none(), "no selected row: nothing is asked");
    assert_eq!(ids(&app), all, "no selected row: nothing is deleted");
    assert_eq!((app.ui.status.clone(), app.ui.status_error), status, "no selected row: nothing is said");
    select(&mut app, &all[..1]);
    fire(&mut app, &ctx, "measurementLogMenu.deleteSelected");
    let question = delete_question(&app).expect("asked first, as the trash button does");
    assert_eq!(ids(&app), all, "nothing is deleted before the answer");
    crate::dialogs::testing::confirm(&mut app, question).unwrap();
    assert_eq!(ids(&app), vec![all[1]]);
    assert!(app.ui.analysis.log_selected.items.is_empty());
}

#[test]
fn no_to_delete_selected_keeps_the_rows_and_their_selection() {
    let (mut app, ctx) = app_with_ruler();
    run_entry(&mut app, &ctx, RECORD);
    run_entry(&mut app, &ctx, RECORD);
    let all = ids(&app);
    select(&mut app, &all[..1]);
    fire(&mut app, &ctx, "measurementLogMenu.deleteSelected");
    let question = delete_question(&app).expect("asked first");
    crate::dialogs::testing::cancel(&mut app, question).unwrap();
    assert!(delete_question(&app).is_none());
    assert_eq!(ids(&app), all, "No deletes nothing");
    assert_eq!(app.ui.analysis.log_selected.items, vec![all[0]], "the selection stays");
}

#[test]
fn delete_selected_goes_at_once_after_dont_show_again() {
    let (mut app, ctx) = app_with_ruler();
    run_entry(&mut app, &ctx, RECORD);
    run_entry(&mut app, &ctx, RECORD);
    let all = ids(&app);
    app.session.edit_prefs(|prefs| {
        prefs.dialogs.insert(super::DELETE_MEASUREMENTS_PREF.into(), json!({"skip": true}));
    });
    select(&mut app, &all[..1]);
    fire(&mut app, &ctx, "measurementLogMenu.deleteSelected");
    assert!(delete_question(&app).is_none(), "the trash button's Don't show again covers the menu too");
    assert_eq!(ids(&app), vec![all[1]]);
    assert!(app.ui.analysis.log_selected.items.is_empty(), "nothing stays selected");
}

#[test]
fn export_selected_without_a_selected_row_does_nothing() {
    let (mut app, ctx) = app_with_ruler();
    run_entry(&mut app, &ctx, RECORD);
    fire(&mut app, &ctx, "measurementLogMenu.deselectAll");
    let status = (app.ui.status.clone(), app.ui.status_error);
    fire(&mut app, &ctx, "measurementLogMenu.exportSelected");
    assert!(!app.dialog_open() && !app.file_dialog_open(), "no dialog and no save picker");
    assert_eq!((app.ui.status.clone(), app.ui.status_error), status, "nothing is said");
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

/// An app with a scripted save picker and a stubbed writer, and two ruler rows in the log. The files the writer was
/// given are collected in the second value.
fn app_with_two_rows_and_a_writer() -> (Box<PhotocraftApp>, std::sync::Arc<std::sync::Mutex<Vec<Written>>>) {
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
    (app, written)
}

/// Export Selected… writes the selected rows and no others.
#[test]
fn export_selected_writes_the_selected_rows_only() {
    let (mut app, written) = app_with_two_rows_and_a_writer();
    let ctx = app.ctx().clone();
    let all = ids(&app);
    select(&mut app, &all[1..]);
    fire(&mut app, &ctx, "measurementLogMenu.exportSelected");
    app.poll_file_dialog();
    let written = written.lock().unwrap();
    assert_eq!(written.len(), 1, "one file written");
    let units: Vec<u16> = written[0].1[2..].as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    let text = String::from_utf16(&units).unwrap();
    assert_eq!(text.lines().count(), 2, "the header and the one selected row: {text:?}");
    assert!(text.contains("Ruler 2") && !text.contains("Ruler 1"), "{text:?}");
}
