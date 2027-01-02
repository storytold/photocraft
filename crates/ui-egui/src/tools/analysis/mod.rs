//! Image › Analysis and Notes in the shell: the Ruler, Count, Note and Color Sampler tools, Window › Measurement Log
//! and Window › Notes, and the Set Measurement Scale / Select Data Points / Place Scale Marker dialogs.
//!
//! Every change goes through engine commands (`image.analysis.*`, `count.*`, `notes.*`, `view.colorSamplers.*`,
//! `measurementLog.*`). This module root holds the view state ([`AnalysisUi`], part of the serialisable UI state so the
//! control channel can read and drive it) and the menu front ends. The tools are in [`canvas`], the options bars in
//! [`bars`], the two panels in [`log_panel`] and [`notes_panel`], the dialogs in [`dialogs`], and the note alerts in
//! [`note_alerts`].

use std::collections::{HashMap, HashSet};

use craft::behavior::Selection;
use craft::ui::contract::ColumnLayout;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_engine::analysis_cmds;
use photocraft_engine::color_cmds::ColorExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::Tool;

pub(crate) mod bars;
pub(crate) mod canvas;
pub(crate) mod dialogs;
pub(crate) mod log_panel;
pub(crate) mod note_alerts;
pub(crate) mod notes_panel;

#[cfg(test)]
mod menu_enabled_no_doc_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod log_auto_display_tests;
#[cfg(test)]
mod log_histogram_column_tests;
#[cfg(test)]
mod log_select_new_row_tests;

#[cfg(test)]
mod log_width_reset_tests;

#[cfg(test)]
mod sampler_menu_tests;

#[cfg(test)]
mod sampler_ctrl_tests;

#[cfg(test)]
mod sampler_shift_tests;

#[cfg(test)]
mod log_row_menu_tests;
#[cfg(test)]
mod log_row_number_tests;

#[cfg(test)]
mod data_points_submenu_tests;

#[cfg(test)]
mod log_button_strip_tests;
#[cfg(test)]
mod log_columns_enabled_points_tests;

#[cfg(test)]
mod scale_submenu_tests;

#[cfg(test)]
mod log_delete_confirm_tests;

#[cfg(test)]
mod log_sort_tests;

#[cfg(test)]
mod log_column_delete_tests;

#[cfg(test)]
#[path = "../count_readout_tests.rs"]
mod count_readout_tests;

#[cfg(test)]
mod log_panel_menu_tests;

#[cfg(test)]
#[path = "../note_show_on_new_tests.rs"]
mod note_show_on_new_tests;

#[cfg(test)]
#[path = "../note_selection_per_document_tests.rs"]
mod note_selection_per_document_tests;

#[cfg(test)]
#[path = "../notes_panel_layout_tests.rs"]
mod notes_panel_layout_tests;
#[cfg(test)]
#[path = "../notes_panel_text_box_tests.rs"]
mod notes_panel_text_box_tests;

#[cfg(test)]
#[path = "../count_options_bar_tests.rs"]
mod count_options_bar_tests;

#[cfg(test)]
#[path = "../count_group_name_tests.rs"]
mod count_group_name_tests;

#[cfg(test)]
#[path = "../count_size_alert_tests.rs"]
mod count_size_alert_tests;

#[cfg(test)]
#[path = "../analysis_ruler_ctrl_move_tests.rs"]
mod analysis_ruler_ctrl_move_tests;

#[cfg(test)]
#[path = "../count_pixel_centre_tests.rs"]
mod count_pixel_centre_tests;

#[cfg(test)]
#[path = "../note_options_edit_tests.rs"]
mod note_options_edit_tests;

#[cfg(test)]
#[path = "../note_undo_selection_tests.rs"]
mod note_undo_selection_tests;

#[cfg(test)]
#[path = "../notes_panel_refresh_tests.rs"]
mod notes_panel_refresh_tests;

/// The registry ids of the two panels the menu items toggle.
pub(crate) const MEASUREMENT_LOG: &str = "measurementLog";
pub(crate) const NOTES: &str = "notes";

/// The Count tool options bar's number (#11764): with one group (or none), its markers; with two
/// or more, the markers of the visible groups, then the current group's in brackets (0 while it
/// is hidden), as "5 (2)". The single-group case counts a hidden group too (not measured, so it
/// keeps the old total). An out-of-range current index means the last group, as in the Group
/// dropdown and `count.add`.
pub(crate) fn count_readout(m: &photocraft_doc::analysis::Measurement) -> String {
    if m.count_groups.len() < 2 {
        return m.count_total().to_string();
    }
    let visible: usize = m.count_groups.iter().filter(|g| g.visible).map(|g| g.points.len()).sum();
    let gi = m.active_count_group.min(m.count_groups.len().saturating_sub(1));
    let current = m.count_groups.get(gi).filter(|g| g.visible).map_or(0, |g| g.points.len());
    format!("{visible} ({current})")
}

/// View state of the analysis tools and panels. Whether the panels are shown is the workspace's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AnalysisUi {
    /// Measurement Log rows selected (row ids). The framework selection has no serde form, so it is not saved.
    #[serde(skip)]
    pub log_selected: Selection<u64>,
    /// The Measurement Log's column arrangement: the widths the user dragged. Closing the panel forgets them
    /// ([`panels_closed`]).
    #[serde(skip)]
    pub(crate) log_columns: ColumnLayout,
    /// Notes panel: the note shown (index) in each open document. By opening, so a file opened again starts with none
    /// selected (#31272).
    #[serde(skip)]
    pub note_selected: HashMap<photocraft_engine::Opening, usize>,
    /// A note was just made with a click: the panel's text field takes the keyboard when it next shows the note.
    #[serde(skip)]
    pub focus_note_text: bool,
    /// Note tool options as the bar shows them: the selected note's author while a note is selected, else the tool
    /// default. New notes take it (#11790).
    pub note_author: String,
    /// Note tool options as the bar shows them: the selected note's colour, else the tool default (#11790).
    pub note_color: [f32; 3],
    /// The Note tool's own default author for new notes, which a selected note's never overwrites (#11790).
    pub note_default_author: String,
    /// The Note tool's own default colour for new notes, which a selected note's never overwrites (#11790).
    pub note_default_color: [f32; 3],
    /// The (document, note) whose author and colour the bar shows. When the active document or the selection has
    /// moved on, the bar, or a new note made without it, loads the note now selected (#11790).
    #[serde(skip)]
    pub note_shown: Option<(u64, usize)>,
    /// The author and colour the shown note had when the bar last read them, so a change made elsewhere (undo, redo, a
    /// recorded action) is noticed and shown (#11790).
    #[serde(skip)]
    pub note_loaded: Option<(String, [f32; 3])>,
    /// Ruler options bar: show values in the measurement scale's units.
    pub use_measurement_scale: bool,
    /// Measurement Log › Auto Display Panel: Record Measurements opens the panel (#30798).
    pub log_auto_display: bool,
    /// The Info panel and canvas hide sampler readouts and marks for this app session.
    #[serde(skip)]
    pub(crate) hide_color_samplers: bool,
    /// The last note deletions made here, newest last, so undoing one selects its note again (#31274).
    #[serde(skip)]
    pub(crate) deleted_notes: Vec<DeletedNote>,
    /// The last undo that selected a restored note, so one straight after it does not select again (#31274).
    #[serde(skip)]
    pub(crate) restored_note: Option<RestoredNote>,
    /// The openings of documents a sampler was placed in while View › Extras was off: their marks show without Extras
    /// until Extras is next turned off (#33281). Not the document ids: a file opened again keeps its id.
    #[serde(skip)]
    pub(crate) samplers_over_extras: HashSet<photocraft_engine::Opening>,
}

/// The panels the workspace just closed: the Measurement Log forgets the column widths the user dragged, so it opens at
/// the default widths again. Its rows and their selection stay.
pub(crate) fn panels_closed(app: &mut PhotocraftApp, closed: &[String]) {
    if closed.iter().any(|panel| panel == MEASUREMENT_LOG) {
        app.ui.analysis.log_columns = ColumnLayout::default();
    }
}

/// A note deletion: the document, its notes just before, the deleted note's index and the id of the History state
/// the deletion made (it names that state however its step is called).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DeletedNote {
    document: photocraft_doc::DocId,
    before: Vec<photocraft_doc::Note>,
    index: usize,
    state: u64,
}

/// An undo that restored a deleted note: the document, the History state current after it and the selection it left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RestoredNote {
    document: photocraft_doc::DocId,
    state: u64,
    selected: Option<usize>,
}

/// How many note deletions are kept for their undo; older ones are forgotten.
const DELETED_NOTES_KEPT: usize = 32;

impl AnalysisUi {
    fn restore_note_defaults(&mut self) {
        self.note_author.clone_from(&self.note_default_author);
        self.note_color = self.note_default_color;
        self.note_shown = None;
        self.note_loaded = None;
    }
}

impl Default for AnalysisUi {
    fn default() -> Self {
        Self {
            log_selected: Selection::default(),
            log_columns: ColumnLayout::default(),
            note_selected: HashMap::new(),
            focus_note_text: false,
            note_author: String::new(),
            note_color: photocraft_engine::notes_cmds::DEFAULT_NOTE_COLOR,
            note_default_author: String::new(),
            note_default_color: photocraft_engine::notes_cmds::DEFAULT_NOTE_COLOR,
            note_shown: None,
            note_loaded: None,
            use_measurement_scale: false,
            log_auto_display: true,
            hide_color_samplers: false,
            deleted_notes: Vec::new(),
            restored_note: None,
            samplers_over_extras: HashSet::new(),
        }
    }
}

const PANELS: [&str; 2] = ["window.panel.measurementLog", "window.panel.notes"];
pub(crate) use crate::menu_catalog::{DEFAULT_SCALE, SET_SCALE};
const RECORD: &str = "image.analysis.recordMeasurements";
/// Measurement Log › Auto Display Panel (#30798): `{"on": bool}` sets it, no params switch it.
pub(crate) const AUTO_DISPLAY: &str = "measurementLog.autoDisplayPanel";
/// The refusal of `measurementLog.autoDisplayPanel` for params it does not take, in the UI language.
fn auto_display_params() -> String {
    tl!("measurementLog.autoDisplayPanel takes {\"on\": true or false}, or nothing to switch it").to_string()
}

/// Menu ids implemented by this module rather than engine command specs.
pub fn handles(id: &str) -> bool {
    id == DEFAULT_SCALE || id == AUTO_DISPLAY || PANELS.contains(&id)
}

/// Menu state for the Analysis front ends that act differently from their headless commands.
pub(crate) fn enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    match id {
        // These menu items choose a tool; their engine counterparts read or edit a document.
        "image.analysis.rulerTool" | "image.analysis.countTool" => Some(true),
        "image.analysis.selectDataPoints" => Some(app.session.active().is_some()),
        // The Ruler and Count tools record their own data: with none stored there is nothing to record (#16543).
        // Every other tool measures the selection and nothing else: greyed without one, whatever ruler line or
        // Count markers the document retains (#16542, #30790). The panel button asks the same question.
        RECORD => {
            let doc = &app.session.active()?.doc;
            let measurement = &doc.measurement;
            let empty = match app.ui.tool {
                Tool::Ruler => measurement.ruler.is_none(),
                Tool::Count => measurement.count_total() == 0,
                _ => doc.selection.is_none(),
            };
            empty.then_some(false)
        }
        DEFAULT_SCALE => Some(app.session.is_enabled(SET_SCALE)),
        _ if handles(id) => Some(true),
        _ => None,
    }
}

/// The check mark of a menu item of this module.
pub fn checked(app: &PhotocraftApp, id: &str) -> Option<bool> {
    match id {
        // Ticked as every panel's Window row is: while it is the front tab of its group (#19813).
        "window.panel.measurementLog" => Some(crate::panel_docking::window_menu_checked(app, MEASUREMENT_LOG)),
        "window.panel.notes" => Some(crate::panel_docking::window_menu_checked(app, NOTES)),
        AUTO_DISPLAY => Some(app.ui.analysis.log_auto_display),
        "image.analysis.rulerTool" => Some(app.ui.tool == Tool::Ruler),
        "image.analysis.countTool" => Some(app.ui.tool == Tool::Count),
        // The data point set is always Custom until named presets are supported.
        "image.analysis.selectDataPoints" => Some(true),
        DEFAULT_SCALE | SET_SCALE => Some(app.session.active().is_some_and(|doc| doc.doc.measurement.scale.is_default() == (id == DEFAULT_SCALE))),
        _ => {
            // View › Proof Setup simulations: checked while that proof is shown.
            // A check item with no document too: an item's kind never changes (native menus).
            let kind = id.strip_prefix("view.proofSetup.").and_then(photocraft_engine::proof_sim::ProofKind::from_id)?;
            let Some(d) = app.session.active() else { return Some(false) };
            let pv = app.session.color().proof(d.doc.id);
            Some(pv.enabled && pv.setup.kind == kind)
        }
    }
}

/// [`AUTO_DISPLAY`]: switches the setting, or sets it to `on`. Any other params are refused and change nothing.
fn set_auto_display(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    let on = match params {
        Value::Null => !app.ui.analysis.log_auto_display,
        Value::Object(p) if p.is_empty() => !app.ui.analysis.log_auto_display,
        Value::Object(p) if p.len() == 1 => p.get("on").and_then(Value::as_bool).ok_or_else(auto_display_params)?,
        _ => return Err(auto_display_params()),
    };
    app.ui.analysis.log_auto_display = on;
    Ok(json!({"on": on}))
}

fn no_params(p: &Value) -> bool {
    p.as_object().is_none_or(|o| o.is_empty())
}

/// Menu front ends: panel toggles, tool selection, dialogs and pickers in front of the engine's
/// analysis commands. `None` when `id` isn't ours (or the engine should run it directly).
pub fn menu(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if let "window.panel.measurementLog" | "window.panel.notes" = id {
        let panel = if id.ends_with("measurementLog") { MEASUREMENT_LOG } else { NOTES };
        let show = params.get("show").and_then(Value::as_bool);
        return Some(crate::panel_docking::show_panel(app, panel, show).map(|visible| json!({"visible": visible})));
    }
    if id == AUTO_DISPLAY {
        return Some(set_auto_display(app, params));
    }
    if !no_params(params) {
        return None;
    }
    Some(match id {
        "image.analysis.rulerTool" => {
            crate::tool_memory::select(app, Tool::Ruler);
            Ok(json!({"tool": "Ruler"}))
        }
        "image.analysis.countTool" => {
            crate::tool_memory::select(app, Tool::Count);
            Ok(json!({"tool": "Count"}))
        }
        // PLAN: the dialog names in the reply are assumed; `dialogs::open` is `Result<DialogId, String>` (shared.md) and
        // seeds the scale and marker dialogs from the active document.
        DEFAULT_SCALE => app.run(SET_SCALE, json!({"preset": "default"})),
        SET_SCALE => {
            app.session.active()?;
            dialogs::open(app, dialogs::Kind::Scale).map(|_| json!({"dialog": "measurementScale"}))
        }
        "image.analysis.selectDataPoints" => {
            if app.session.active().is_none() {
                Err(tl!("no document open").to_string())
            } else {
                dialogs::open(app, dialogs::Kind::DataPoints).map(|_| json!({"dialog": "dataPoints"}))
            }
        }
        "image.analysis.placeScaleMarker" => {
            app.session.active()?;
            dialogs::open(app, dialogs::Kind::ScaleMarker).map(|_| json!({"dialog": "scaleMarker"}))
        }
        "image.analysis.recordMeasurements" => {
            // The current tool picks the source, as in Photoshop.
            if enabled(app, id) == Some(false) {
                return Some(Err(tl!("There is no selection to measure.").to_string()));
            }
            let source = match app.ui.tool {
                Tool::Ruler => "ruler",
                Tool::Count => "count",
                // A retained ruler line or Count markers are not what the Marquee measures (#16542).
                Tool::RectMarquee => "selection",
                _ => "auto",
            };
            let before: std::collections::HashSet<u64> = app.session.analysis.log.iter().map(|row| row.id).collect();
            let r = app.run(id, json!({"source": source}));
            match &r {
                Ok(_) => {
                    if app.ui.analysis.log_auto_display {
                        let _ = crate::panel_docking::show_panel(app, MEASUREMENT_LOG, Some(true));
                    }
                    // The rows this recording added become the selection, so Export and Delete act on them.
                    let added: Vec<u64> = app.session.analysis.log.iter().map(|row| row.id).filter(|id| !before.contains(id)).collect();
                    if !added.is_empty() {
                        app.ui.analysis.log_selected = craft::behavior::Selection::new(added.clone(), added.last().copied(), added.first().copied());
                    }
                }
                Err(e) if e.starts_with(analysis_cmds::NO_DATA_POINTS) => no_data_points_alert(app, e),
                Err(_) => {}
            }
            r
        }
        "file.import.notes" => match app.active_doc_id() {
            Ok(doc) => app.pick_file_bytes(move |app, name, bytes| {
                app.refocus(doc)?;
                let r = photocraft_engine::notes_cmds::import_notes_from(&mut app.session, &name, &bytes).map_err(|e| e.to_string());
                if let Ok(v) = &r {
                    // The imported notes show on the canvas; the Notes panel keeps its state (#13918).
                    app.ui.view.show.notes = true;
                    app.sync_views();
                    // Notes whose icon landed off the canvas stay there; the alert says so (#13914).
                    if v["outside"] == json!(true) {
                        crate::dialogs::alerts::alert(app, tl!("Some notes are placed outside the canvas."));
                    }
                }
                r
            }),
            Err(e) => Err(e),
        },
        "measurementLog.export" => export_log(app, None),
        _ => return None,
    })
}

/// The tag of the alert Record Measurements shows when no data point is enabled for the source (#17407).
pub(crate) struct NoDataPoints;

/// The reference's warning when Record Measurements has no data point to record for the source named in `error`:
/// OK, or Set Data Points… to open Select Data Points with the current set. Nothing was recorded.
fn no_data_points_alert(app: &mut PhotocraftApp, error: &str) {
    let source = error.strip_prefix(analysis_cmds::NO_DATA_POINTS).and_then(|rest| rest.split_once('.')).map_or("", |(name, _)| name);
    let name = match source {
        "Ruler Tool" => tl!("Ruler Tool"),
        "Count Tool" => tl!("Count Tool"),
        _ => tl!("Selection"),
    };
    let message = crate::i18n::fmt(tl!("There are no measurement data points currently enabled for the {source}."), &[("source", name)]);
    let prompt = StandardPrompt::custom(message)
        .title(tl!("PhotoCraft"))
        .paragraph(tl!("Data points must be set before measurements can be recorded."))
        .icon(craft::behavior::IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK"))
        .button(PromptChoice::Alternate, tl!("Set Data Points…"))
        .escape(PromptChoice::Proceed)
        .tag(NoDataPoints);
    let _ = crate::dialogs::alerts::open_prompt(app, prompt);
}

/// The "Don't show again" choice of the delete question, kept with the other dialog preferences.
pub(crate) const DELETE_MEASUREMENTS_PREF: &str = "measurementLog.delete.confirmation";

/// The tag of the question the Measurement Log's trash button asks, with the rows it would delete.
pub(crate) struct DeleteMeasurements(Vec<u64>);

fn log_delete_skipped(app: &PhotocraftApp) -> bool {
    app.session.prefs().dialogs.get(DELETE_MEASUREMENTS_PREF).and_then(|v| v.get("skip")).and_then(Value::as_bool) == Some(true)
}

/// Deletes `rows` of the log and leaves nothing selected.
fn delete_measurements(app: &mut PhotocraftApp, rows: Vec<u64>) -> Result<(), String> {
    app.run("measurementLog.delete", json!({"rows": rows}))?;
    app.ui.analysis.log_selected = Selection::default();
    Ok(())
}

/// The trash button: asks whether to delete the selected measurements, as the reference does, since a delete cannot
/// be undone. Yes deletes them; No and Escape change nothing. "Don't show again" makes the next delete go at once.
/// `measurementLog.delete` through automation never asks.
pub(crate) fn ask_delete_measurements(app: &mut PhotocraftApp, rows: Vec<u64>) {
    if rows.is_empty() {
        return;
    }
    if log_delete_skipped(app) {
        if let Err(e) = delete_measurements(app, rows) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
        return;
    }
    let prompt = StandardPrompt::custom(tl!("Delete the selected measurements?"))
        .title(tl!("PhotoCraft"))
        .paragraph(tl!("This cannot be undone."))
        .icon(craft::behavior::IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("Yes"))
        .button(PromptChoice::Cancel, tl!("No"))
        .escape(PromptChoice::Cancel)
        .dont_show_again()
        .tag(DeleteMeasurements(rows));
    let _ = crate::dialogs::alerts::open_prompt(app, prompt);
}

/// The `PROMPTS` entry of that question: Yes deletes the rows that were selected when it was asked (those still in
/// the log) and keeps "Don't show again".
pub(crate) fn delete_measurements_answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(DeleteMeasurements(rows)) = answer.take_tag::<DeleteMeasurements>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    if let Err(e) = delete_measurements(app, rows) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    if answer.skip {
        app.session.edit_prefs(|prefs| {
            prefs.dialogs.insert(DELETE_MEASUREMENTS_PREF.into(), json!({"skip": true}));
        });
        if let Err(error) = crate::prefs_ui::save_preferences(app) {
            app.ui.status = crate::i18n::fmt(tl!("Measurements deleted, but the preference could not be saved: {error}"), &[("error", &error)]);
            app.ui.status_error = true;
        }
    }
    true
}

/// The `PROMPTS` entry of that alert: Set Data Points… opens Select Data Points, whose OK only stores the set.
pub(crate) fn no_data_points_answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    if answer.take_tag::<NoDataPoints>().is_none() {
        return false;
    }
    if answer.choice == PromptChoice::Alternate
        && let Err(error) = dialogs::open(app, dialogs::Kind::DataPoints)
    {
        crate::dialogs::alerts::report_error(app, error);
    }
    true
}

/// Export the Measurement Log (or the given rows) as tab-delimited text through the save picker, with the histogram files in
/// a folder `<export name> Data` beside it (#30804).
pub(crate) fn export_log(app: &mut PhotocraftApp, rows: Option<Vec<u64>>) -> Result<Value, String> {
    // Said here in the interface language, with the entry that brings a column back.
    let chosen: Vec<analysis_cmds::LogRow> = match &rows {
        Some(ids) => {
            // Once, not a scan of the ids for each row: with no row selected the panel passes every row.
            let wanted: std::collections::HashSet<u64> = ids.iter().copied().collect();
            app.session.analysis.log.iter().filter(|r| wanted.contains(&r.id)).cloned().collect()
        }
        None => app.session.analysis.log.clone(),
    };
    let analysis = &app.session.analysis;
    let removed = analysis_cmds::removed_columns(app.session.prefs());
    if !chosen.is_empty() && analysis_cmds::shown_log_columns(&chosen, &analysis.data_points, &removed).is_empty() {
        return Err(tl!("Every column is deleted: choose Restore Deleted Columns in the Measurement Log's panel menu first.").to_owned());
    }
    let decimal = if crate::i18n::decimal_separator() == Some(',') { "," } else { "." };
    let mut p = json!({"format": "text", "decimal": decimal});
    if let Some(rows) = rows {
        p["rows"] = json!(rows);
    }
    let log = app.run("measurementLog.export", p)?;
    let mut request =
        craft::host::PickRequest::save("measurementLog").file_name(tl!("Untitled.txt")).filter(tl!("TXT (Tab delimited)"), &["txt"]).suggested_extension("txt");
    // Starts where the active document was last saved, else beside it, as the other saves do.
    let document = app.session.active().map(|document| document.doc.id);
    let folder = app.session.active().and_then(|document| {
        let saved = app.save_dirs.get(&document.doc.id).cloned();
        saved.or_else(|| std::path::Path::new(document.path.as_deref()?).parent().map(std::path::Path::to_path_buf))
    });
    if let Some(folder) = folder.filter(|folder| !folder.as_os_str().is_empty()) {
        request = request.directory(folder);
    }
    app.ask_file(request, move |app, picked| {
        let path = crate::file_dialog::path_strings(&picked).into_iter().next().ok_or("no file chosen")?;
        let chosen = std::path::Path::new(&path).parent().filter(|folder| !folder.as_os_str().is_empty());
        if let (Some(document), Some(folder)) = (document, chosen) {
            app.save_dirs.insert(document, folder.to_path_buf());
        }
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        let text = log["text"].as_str().unwrap_or_default();
        write(&path, &analysis_cmds::log_text_file(text))?;
        let mut data = std::path::PathBuf::from(&path).with_extension("").into_os_string();
        data.push(" Data");
        let data = std::path::PathBuf::from(data);
        let histograms = log["histograms"].as_array().map(Vec::as_slice).unwrap_or_default();
        // A browser downloads each file by its name alone.
        #[cfg(not(target_arch = "wasm32"))]
        let folder = if histograms.is_empty() { Ok(()) } else { std::fs::create_dir_all(&data).map_err(|e| e.to_string()) };
        #[cfg(target_arch = "wasm32")]
        let folder = Ok(());
        // The dialog asked about the text file alone: a link in the place of one of these is replaced, not written through.
        let write = app.services.write_entry.as_mut().or(app.services.write.as_mut()).ok_or("no writer configured")?;
        let files = histograms.iter().map(|file| (file["name"].as_str().unwrap_or_default(), file["csv"].as_str().unwrap_or_default()));
        folder.and_then(|()| files.into_iter().try_for_each(|(name, csv)| write(&data.join(name).to_string_lossy(), csv.as_bytes()))).map_err(|error| {
            let template = tl!("The measurements were exported, but not all of their histogram files: {error}");
            crate::i18n::fmt(template, &[("error", &error)])
        })?;
        Ok(json!({"path": path, "rows": log["rows"], "histograms": histograms.len()}))
    })
}

/// Create a note at the rounded document position using the Note tool's options.
/// After `notes.add` succeeds, select the note and open the Notes panel. Enable Show Notes
/// while leaving the master Extras switch alone.
pub(crate) fn create_note(app: &mut PhotocraftApp, x: f64, y: f64) -> Result<Value, String> {
    // With Window > Options hidden, the bar never gets a chance to drop a deselected note's values (#13164), or to load
    // the note now selected, as after a switch to another document.
    match selected_note(app) {
        Some(i) => sync_note_options(app, i),
        None if app.ui.analysis.note_shown.is_some() => app.ui.analysis.restore_note_defaults(),
        None => {}
    }
    let a = &app.ui.analysis;
    let params = json!({"x": x.round(), "y": y.round(), "author": a.note_author, "color": a.note_color});
    let result = app.run("notes.add", params)?;
    let added = result["index"].as_u64().map(|v| v as usize);
    select_note(app, added);
    app.ui.analysis.focus_note_text = added.is_some();
    let _ = crate::panel_docking::show_panel(app, NOTES, Some(true));
    app.ui.view.show.notes = true;
    Ok(result)
}

/// The note selected in the Notes panel, if it still exists in the active document.
pub(crate) fn selected_note(app: &PhotocraftApp) -> Option<usize> {
    let st = app.session.active()?;
    app.ui.analysis.note_selected.get(&st.opening).copied().filter(|&i| i < st.doc.notes.len())
}

/// Selects note `index` in the active document, or none. Other documents keep their own.
pub(crate) fn select_note(app: &mut PhotocraftApp, index: Option<usize>) {
    let Some(opening) = app.session.active().map(|st| st.opening) else { return };
    match index {
        Some(i) => app.ui.analysis.note_selected.insert(opening, i),
        None => app.ui.analysis.note_selected.remove(&opening),
    };
}

/// Remembers that note `index` of the active document was just deleted, `before` being its notes just before.
pub(crate) fn remember_deleted_note(app: &mut PhotocraftApp, before: Vec<photocraft_doc::Note>, index: usize) {
    let Some((document, state)) = app.session.active().map(|s| (s.doc.id, s.history.current_id())) else { return };
    let kept = &mut app.ui.analysis.deleted_notes;
    if kept.len() >= DELETED_NOTES_KEPT {
        kept.remove(0);
    }
    kept.push(DeletedNote { document, before, index, state });
}

/// Forgets the deletions and the restored-note record of documents that are no longer open. A document that is closed
/// and opened again can come back with the same id and a new History, whose state ids repeat the old ones (#31274).
pub(crate) fn retire_closed_note_records(app: &mut PhotocraftApp) {
    let analysis = &mut app.ui.analysis;
    if analysis.deleted_notes.is_empty() && analysis.restored_note.is_none() {
        return;
    }
    let session = &app.session;
    let open = |id: photocraft_doc::DocId| session.documents().iter().any(|d| d.doc.id == id);
    analysis.deleted_notes.retain(|d| open(d.document));
    if analysis.restored_note.is_some_and(|r| !open(r.document)) {
        analysis.restored_note = None;
    }
}

/// The active document and its number of notes, read before a command runs.
pub(crate) fn note_count(app: &PhotocraftApp) -> Option<(photocraft_doc::DocId, usize)> {
    app.session.active().map(|s| (s.doc.id, s.doc.notes.len()))
}

/// After a command that added one note to the active document: when the History state it stepped back over (the next
/// redo, or the one legacy ⌘Z holds) is a remembered deletion's, by id, and the notes are again as they were just before
/// it, the command undid that deletion, and the restored note is selected (#31274). An undo straight after one that
/// selected a restored note selects nothing, as undoing several deletions in a row did before: only the command right
/// after it counts, and a note picked in between ends it. Any other command, the undo of Clear All included,
/// leaves the selection as it is.
pub(crate) fn reselect_restored_note(app: &mut PhotocraftApp, before: Option<(photocraft_doc::DocId, usize)>) {
    retire_closed_note_records(app);
    let previous = app.ui.analysis.restored_note.take();
    let Some((document, count)) = before else { return };
    if app.ui.analysis.deleted_notes.is_empty() {
        return;
    }
    let Some(state) = app.session.active().filter(|s| s.doc.id == document && s.doc.notes.len() == count.saturating_add(1)) else { return };
    let history = &state.history;
    let Some(undone) = history.held_id().or_else(|| history.row_id(history.past_len().saturating_add(1))) else { return };
    let Some(index) =
        app.ui.analysis.deleted_notes.iter().rev().find(|d| d.document == document && d.state == undone && d.before == state.doc.notes).map(|d| d.index)
    else {
        return;
    };
    let current = history.current_id();
    let opening = state.opening;
    let selected = app.ui.analysis.note_selected.get(&opening).copied();
    let in_a_row = previous.is_some_and(|r| r.document == document && r.state == undone && r.selected == selected);
    let selected = if in_a_row { None } else { Some(index) };
    select_note(app, selected);
    app.ui.analysis.restored_note = Some(RestoredNote { document, state: current, selected });
}

/// Selecting note `i` shows its author and colour in the Note tool's options bar, as Photoshop
/// does (#7940); a new note then takes them unless they are changed. The tool's defaults stay
/// as they were (#11790).
pub(crate) fn show_note_options(app: &mut PhotocraftApp, i: usize) {
    let Some(note) = app.session.active().and_then(|d| d.doc.notes.get(i)) else { return };
    let (author, color) = (note.author.clone(), note.color.to_rgb());
    app.ui.analysis.note_loaded = Some((author.clone(), color));
    app.ui.analysis.note_author = author;
    app.ui.analysis.note_color = color;
    app.ui.analysis.note_shown = app.session.active().map(|d| (d.doc.id.0, i));
}

/// Brings the Note tool's options up to date with the selected note `i`.
pub(crate) fn sync_note_options(app: &mut PhotocraftApp, i: usize) {
    if app.ui.analysis.note_shown != app.session.active().map(|d| (d.doc.id.0, i)) {
        // Another document's note, or a note selected without loading it: show this one.
        show_note_options(app, i);
    } else {
        // The same note, changed since it was read (undo, redo): show what it holds now.
        refresh_note_options(app, i);
    }
}

/// Whether the Note tool's bar holds an Author typed over the selected note's and not committed yet (see
/// [`refresh_note_options`]). The bar reloads over it once another document is active, also when another tool is
/// selected meanwhile: the draft stays in `note_author` until the Note tool is selected again.
pub(crate) fn author_draft_open(app: &PhotocraftApp) -> bool {
    let a = &app.ui.analysis;
    let shown_here = selected_note(app).is_some_and(|i| a.note_shown == app.session.active().map(|d| (d.doc.id.0, i)));
    shown_here && a.note_loaded.as_ref().is_some_and(|(loaded, _)| *loaded != a.note_author)
}

/// Brings the bar up to date with note `i` when its author or colour changed since the bar read them (undo, redo, a
/// recorded action). An Author that differs from the one the bar loaded is a draft being typed and stays; an unchanged
/// one takes the note's author.
pub(crate) fn refresh_note_options(app: &mut PhotocraftApp, i: usize) {
    let Some(note) = app.session.active().and_then(|d| d.doc.notes.get(i)) else { return };
    let committed = (note.author.clone(), note.color.to_rgb());
    let a = &mut app.ui.analysis;
    if a.note_loaded.as_ref() == Some(&committed) {
        return;
    }
    let draft = a.note_loaded.as_ref().is_some_and(|(loaded, _)| *loaded != a.note_author);
    a.note_color = committed.1;
    if !draft {
        a.note_author.clone_from(&committed.0);
    }
    a.note_loaded = Some(committed);
}

/// The Color Sampler point under document point `at` on the active document, by the hit test a click uses (the
/// tool's reach), so the right-click menu acts on the sampler a click would grab.
pub(crate) fn sampler_at(app: &PhotocraftApp, at: [f64; 2]) -> Option<usize> {
    if !at.iter().all(|v| v.is_finite()) {
        return None;
    }
    let (samplers, _) = canvas::samplers_of(app)?;
    samplers.hit(at, app.tool_reach())
}

/// Show a command error in the status bar without treating the sample-limit message as a fault.
pub(super) fn status_on_err(app: &mut PhotocraftApp, r: Result<Value, String>) {
    if let Err(e) = r {
        app.ui.status = e;
        app.ui.status_error = false;
    }
}

#[cfg(test)]
#[path = "log_export_text_format_tests.rs"]
mod log_export_text_format_tests;
#[cfg(test)]
#[path = "../notes_panel_empty_note_tests.rs"]
mod notes_panel_empty_note_tests;
#[cfg(test)]
#[path = "../notes_panel_hint_tests.rs"]
mod notes_panel_hint_tests;
#[cfg(test)]
mod record_empty_source_tests;
#[cfg(test)]
mod record_enabled_rule_tests;
#[cfg(test)]
mod record_marquee_source_tests;
#[cfg(test)]
#[path = "record_no_data_points_alert_tests.rs"]
mod record_no_data_points_alert_tests;

#[cfg(test)]
mod log_header_tooltip_tests;
