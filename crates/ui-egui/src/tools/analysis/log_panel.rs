//! The Measurement Log panel body.

use std::collections::HashSet;

use craft::behavior::{ColumnKey, ColumnWidth, Cursor, CursorIcon, DisplayOrder, IconId, ItemSource, Selection};
use craft::ui::buttons::{Button, IconButton};
use craft::ui::contract::{
    Bind, CollectionEvent, CollectionResponse, ColumnEvent, ColumnSort, ColumnSpec, Entry, Props as _, Show as _, ShowCollection as _, ShowContainer as _,
};
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::layout::RowAlign;
use craft::ui::layout_components::Row as LayoutRow;
use craft::ui::list::ListRow;
use craft::ui::menu::{Menu, PanelRow};
use craft::ui::runtime::commands::{CommandRef, CommandState};
use craft::ui::runtime::env::Label;
use craft::ui::table::Table;
use photocraft_engine::analysis_cmds::{self, LogRow};
use serde_json::{Value, json};

use super::{AUTO_DISPLAY, DEFAULT_SCALE, MEASUREMENT_LOG, SET_SCALE, export_log};
use crate::PhotocraftApp;
use crate::app::framework::{SourceStates, derived_states};

const RECORD: &str = "image.analysis.recordMeasurements";
const SELECT_DATA_POINTS: &str = "image.analysis.selectDataPoints";
const SELECT_ALL: &str = "measurementLogMenu.selectAll";
const DESELECT_ALL: &str = "measurementLogMenu.deselectAll";
const EXPORT_SELECTED: &str = "measurementLogMenu.exportSelected";
const DELETE_SELECTED: &str = "measurementLogMenu.deleteSelected";
/// The log's own rows of the table's header menu, before the table's Reset Columns and column commands.
const SORT_ASCENDING: &str = "measurementLogMenu.sortAscending";
const SORT_DESCENDING: &str = "measurementLogMenu.sortDescending";
const DELETE_COLUMNS: &str = "measurementLogMenu.deleteColumns";
const RESTORE_COLUMNS: &str = "measurementLogMenu.restoreColumns";
const HEADER_COMMANDS: [&str; 4] = [SORT_ASCENDING, SORT_DESCENDING, DELETE_COLUMNS, RESTORE_COLUMNS];
/// The keys Edit › Menus names the two submenus by.
const SCALE_SUBMENU: &str = "measurementLogMenu.setMeasurementScale";
const DATA_POINTS_SUBMENU: &str = "measurementLogMenu.selectDataPoints";

/// The commands of the panel menu that are the menu's own; the others are the Image › Analysis commands of the same
/// name.
const OWN: [&str; 4] = [SELECT_ALL, DESELECT_ALL, EXPORT_SELECTED, DELETE_SELECTED];

/// The rows of the Measurement Log panel menu, before the dock's own rows: Set Measurement Scale and Select Data Points
/// submenus, Record Measurements, then the log's own actions. New entries go in between the separators.
pub(crate) fn panel_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    let command = |id: &str| PanelRow::Command(CommandRef::new(id));
    let own = |id: &str, label: &str| PanelRow::Labelled(Label::from(label.to_owned()), CommandRef::new(id));
    // Each submenu is greyed by the rule of the Image › Analysis submenu of the same name (#30797): a document open, and
    // for the scale the engine accepting a new scale.
    let scale_usable = crate::menus::is_enabled(app, SET_SCALE);
    let data_points_usable = crate::menus::is_enabled(app, SELECT_DATA_POINTS);
    // The engine labels these two "Set Measurement Scale…" and "Select Data Points…"; in the submenus they read Custom…,
    // as in the Image › Analysis submenus.
    let custom = |id: &str| PanelRow::Labelled(Label::from(tl!("Custom…").to_owned()), CommandRef::new(id));
    // Keyed, so Edit › Menus lists each submenu and can hide it, as it does the Character panel's.
    let submenu = |key: &str, label: &str, usable: bool, rows: Vec<PanelRow>| {
        PanelRow::keyed(key.to_owned(), PanelRow::SubmenuEnabled(label.to_owned().into(), usable, rows))
    };
    // Labelled like the Custom… rows, so the row reads Default whatever the runtime catalogue resolves the id to; the
    // mark and the enabled state still come from the id.
    let default = PanelRow::Labelled(Label::from(tl!("Default").to_owned()), CommandRef::new(DEFAULT_SCALE));
    vec![
        submenu(SCALE_SUBMENU, tl!("Set Measurement Scale"), scale_usable, vec![default, custom(SET_SCALE)]),
        submenu(DATA_POINTS_SUBMENU, tl!("Select Data Points"), data_points_usable, vec![custom(SELECT_DATA_POINTS)]),
        command(RECORD),
        PanelRow::Separator,
        own(SELECT_ALL, tl!("Select All")),
        own(DESELECT_ALL, tl!("Deselect All")),
        own(EXPORT_SELECTED, tl!("Export Selected…")),
        own(DELETE_SELECTED, tl!("Delete Selected")),
        // Also in the table's header menu, but with every column deleted the header has no text and no row to right-click.
        own(RESTORE_COLUMNS, tl!("Restore Deleted Columns")),
        PanelRow::Separator,
        // A setting, checked while Record Measurements opens the panel (#30798).
        own(AUTO_DISPLAY, tl!("Auto Display Panel")),
    ]
}

/// What the menu's states read: whether each Analysis command is enabled, the scale mark, whether the log has rows,
/// whether the panel is in the workspace and the Auto Display Panel setting.
fn menu_bits(app: &PhotocraftApp) -> u32 {
    let view = view(app.ctx());
    let shown = shown_columns(app);
    let enabled = |id: &str| crate::menus::is_enabled(app, id);
    let checked = |id: &str| crate::analysis::checked(app, id) == Some(true);
    [
        enabled(DEFAULT_SCALE),
        enabled(SET_SCALE),
        enabled(SELECT_DATA_POINTS),
        enabled(RECORD),
        checked(DEFAULT_SCALE),
        checked(SET_SCALE),
        checked(SELECT_DATA_POINTS),
        !app.session.analysis.log.is_empty(),
        sort_target(&view).is_some_and(|key| shown.contains(&key)),
        delete_targets(&view).iter().any(|key| shown.contains(key)),
        !analysis_cmds::removed_columns(app.session.prefs()).is_empty(),
        crate::panel_docking::is_front(app, MEASUREMENT_LOG),
        app.ui.analysis.log_auto_display,
    ]
    .iter()
    .enumerate()
    .fold(0, |bits, (at, on)| bits | (u32::from(*on) << at))
}

/// The state of each command of the menu. The log's own actions are enabled while the log has rows, whatever is selected
/// (as measured in the reference); the four that act on the selection and the header menu's rows (but Restore Deleted
/// Columns, which acts on no selection) also need the panel to be showing (the active tab of an expanded group, or open
/// in a flyout).
/// The header menu's rows are named here, in the interface language: Sort Ascending and Sort Descending while a column
/// is picked (the one right-clicked, else the selected one), Delete… while a column is selected, Restore Deleted
/// Columns while a column is deleted.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<SourceStates> {
    let bits = menu_bits(app);
    derived_states(app, name, &(bits, crate::i18n::current().code()), || {
        let bit = |at: u32| bits & (1 << at) != 0;
        let analysis = |id: &str, enabled: u32, checked: Option<u32>| {
            let state = CommandState::new().enabled(bit(enabled));
            (
                CommandRef::new(id),
                match checked {
                    Some(at) => state.checked(bit(at)),
                    None => state,
                },
            )
        };
        let mut states =
            vec![analysis(DEFAULT_SCALE, 0, Some(4)), analysis(SET_SCALE, 1, Some(5)), analysis(SELECT_DATA_POINTS, 2, Some(6)), analysis(RECORD, 3, None)];
        // They act on a selection that outlives a hidden panel, so they wait for the panel to show.
        states.extend(OWN.map(|id| (CommandRef::new(id), CommandState::new().enabled(bit(7) && bit(11)))));
        let header =
            |id: &str, title: &str, at: u32| (CommandRef::new(id), CommandState::new().enabled(bit(at) && (bit(11) || id == RESTORE_COLUMNS)).title(title));
        states.extend([
            header(SORT_ASCENDING, tl!("Sort Ascending"), 8),
            header(SORT_DESCENDING, tl!("Sort Descending"), 8),
            header(DELETE_COLUMNS, tl!("Delete…"), 9),
            header(RESTORE_COLUMNS, tl!("Restore Deleted Columns"), 10),
        ]);
        // A setting, so it needs no document: checked while Record Measurements opens the panel.
        states.push((CommandRef::new(AUTO_DISPLAY), CommandState::new().checked(bit(12))));
        states
    })
}

/// The selected rows that are still in the log, in the order the panel shows them.
fn selected_rows(app: &PhotocraftApp) -> Vec<u64> {
    let selected = &app.ui.analysis.log_selected.items;
    shown_order(app).into_iter().filter(|id| selected.contains(id)).collect()
}

/// Whether the panel shows, as a person sees it: the selection outlives a closed or hidden panel, so a shortcut bound to
/// an action on it must not reach rows the user cannot see.
fn panel_showing(app: &PhotocraftApp) -> bool {
    crate::panel_docking::is_front(app, MEASUREMENT_LOG)
}

/// The rows Export Selected… and Delete Selected act on: the selected rows that are still in the log, while the panel
/// shows.
fn actionable_rows(app: &PhotocraftApp) -> Vec<u64> {
    if panel_showing(app) { selected_rows(app) } else { Vec::new() }
}

/// Runs a fired command of the menu's own; `false` for any other, the Image › Analysis entries included, which run
/// through the normal dispatch as from the menu bar. Export Selected… and Delete Selected change nothing while no row is
/// selected. They, the other selection commands and the header menu's Sort and Delete… rows are greyed while the panel
/// is not showing, where a shortcut for them says so in the status line. Delete Selected asks first, as the trash button
/// does, since a delete cannot be undone ("Don't show again" on either makes both delete at once).
pub(crate) fn run_fired(app: &mut PhotocraftApp, _ctx: &egui::Context, command: &CommandRef) -> bool {
    let id = command.id.as_str();
    let result = match id {
        AUTO_DISPLAY => {
            let switched = super::set_auto_display(app, &Value::Null);
            super::status_on_err(app, switched);
            Ok(())
        }
        SELECT_ALL | DESELECT_ALL | EXPORT_SELECTED | DELETE_SELECTED | SORT_ASCENDING | SORT_DESCENDING | DELETE_COLUMNS if !panel_showing(app) => {
            Err(tl!("Show the Measurement Log first.").to_owned())
        }
        SELECT_ALL => {
            let ids = shown_order(app);
            app.ui.analysis.log_selected = Selection::new(ids.clone(), ids.last().copied(), ids.first().copied());
            Ok(())
        }
        DESELECT_ALL => {
            app.ui.analysis.log_selected = Selection::default();
            Ok(())
        }
        EXPORT_SELECTED => match actionable_rows(app) {
            rows if rows.is_empty() => Ok(()),
            rows => export_log(app, Some(rows)).map(|_| ()),
        },
        DELETE_SELECTED => {
            // Asks nothing and changes nothing while there is no row to delete.
            super::ask_delete_measurements(app, actionable_rows(app));
            Ok(())
        }
        SORT_ASCENDING | SORT_DESCENDING => {
            let ctx = app.ctx().clone();
            let shown = shown_columns(app);
            let removals = |key: &str| app.session.analysis.column_removals.get(key).copied().unwrap_or(0);
            edit_view(&ctx, |view| {
                if let Some(key) = sort_target(view).filter(|key| shown.contains(key)) {
                    view.sort = Some(ColumnSort::new(ColumnKey::new(key), id == SORT_DESCENDING));
                    view.sort_removals = removals(key);
                }
            });
            Ok(())
        }
        DELETE_COLUMNS => {
            let shown = shown_columns(app);
            let keys: Vec<&'static str> = delete_targets(&view(app.ctx())).into_iter().filter(|key| shown.contains(key)).collect();
            ask_delete_columns(app, keys);
            Ok(())
        }
        RESTORE_COLUMNS => app.run("measurementLog.restoreColumns", json!({})).and_then(|_| {
            crate::prefs_ui::save_preferences(app)
                .map_err(|error| crate::i18n::fmt(tl!("Columns restored, but the preference could not be saved: {error}"), &[("error", &error)]))
        }),
        _ => return false,
    };
    if let Err(e) = result
        && e != "cancelled"
    {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    true
}

/// What a header drag started from, kept for the undo when the drag turns out to be a resize: the selected columns, the
/// range anchor, the column clicked last and the selected rows.
type DragStart = (Vec<&'static str>, Option<&'static str>, Option<&'static str>, Selection<u64>);

/// What the panel keeps for the session besides the engine's log: the sort, and the columns selected by their
/// header. It lives with the app's context, so it outlasts closing and reopening the panel, not a restart.
#[derive(Clone, Debug, Default)]
struct LogView {
    /// The column the rows are sorted by, and the direction; `None` keeps the record order.
    sort: Option<ColumnSort>,
    /// How often the sorted column had been deleted when the sort was made: a sort from before a delete does not
    /// come back with the restored column, whether or not the panel was drawn in between.
    sort_removals: u64,
    /// The selected columns, in display order.
    columns: Vec<&'static str>,
    /// Where a Shift-click range of columns starts.
    anchor: Option<&'static str>,
    /// The column whose header was right-clicked last, which the header menu's Sort entries sort by.
    menu_column: Option<&'static str>,
    /// The column clicked (or a drag ended on) last, which Sort uses when none was right-clicked.
    clicked: Option<&'static str>,
    /// The column under the press of a drag across the headers.
    drag_from: Option<&'static str>,
    /// The selections before that drag, brought back when it turns out to resize a column.
    before_drag: Option<DragStart>,
}

fn view_id() -> egui::Id {
    egui::Id::unique("photocraft.measurementLog.view")
}

fn view(ctx: &egui::Context) -> LogView {
    ctx.data(|d| d.get_temp::<LogView>(view_id())).unwrap_or_default()
}

fn edit_view<R>(ctx: &egui::Context, f: impl FnOnce(&mut LogView) -> R) -> R {
    ctx.data_mut(|d| f(d.get_temp_mut_or_default::<LogView>(view_id())))
}

/// The columns selected by their header, in display order.
#[cfg(test)]
pub(super) fn selected_columns(ctx: &egui::Context) -> Vec<&'static str> {
    view(ctx).columns
}

/// Selects the columns `keys` as a header click would.
#[cfg(test)]
pub(super) fn select_columns_for_test(ctx: &egui::Context, keys: &[&'static str]) {
    edit_view(ctx, |view| {
        view.columns = keys.to_vec();
        view.anchor = keys.first().copied();
    });
}

/// The static key of `key`, a column of the log.
fn static_key(key: &ColumnKey) -> Option<&'static str> {
    let name = key.as_str()?;
    analysis_cmds::COLUMNS.iter().map(|c| c.0).find(|k| *k == name)
}

/// The column the header menu's Sort entries sort by: the one right-clicked, else the one clicked last while it is
/// still selected, else the last selected one.
fn sort_target(view: &LogView) -> Option<&'static str> {
    view.menu_column.or_else(|| view.clicked.filter(|key| view.columns.contains(key))).or_else(|| view.columns.last().copied())
}

/// The columns Delete… and the trash button delete: the selected ones, else the one right-clicked.
fn delete_targets(view: &LogView) -> Vec<&'static str> {
    if view.columns.is_empty() { view.menu_column.into_iter().collect() } else { view.columns.clone() }
}

/// A cell's value as the sort compares it: numbers by value, text as text, a histogram by whether it has levels. `None`
/// for an empty cell.
#[derive(PartialEq)]
enum SortValue {
    Number(f64),
    Text(String),
}

fn sort_value(key: &str, value: Option<&Value>) -> Option<SortValue> {
    if key == HISTOGRAM {
        return value.and_then(Value::as_array).is_some_and(|channels| !channels.is_empty()).then_some(SortValue::Number(1.0));
    }
    match value? {
        Value::Null => None,
        Value::Number(n) => n.as_f64().map(SortValue::Number),
        Value::Bool(b) => Some(SortValue::Number(f64::from(u8::from(*b)))),
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => Some(SortValue::Text(s.to_lowercase())),
        other => Some(SortValue::Text(other.to_string())),
    }
}

fn compare(a: &SortValue, b: &SortValue) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (SortValue::Number(a), SortValue::Number(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
        (SortValue::Text(a), SortValue::Text(b)) => a.cmp(b),
        (SortValue::Number(_), SortValue::Text(_)) => Ordering::Less,
        (SortValue::Text(_), SortValue::Number(_)) => Ordering::Greater,
    }
}

/// `log` in the order the panel shows it: sorted by `sort` on the recorded values (not the cell text), empty cells
/// last in either direction, ties in record order; the record order without a sort.
fn sorted<'a>(log: &'a [LogRow], sort: Option<&ColumnSort>) -> Vec<&'a LogRow> {
    let mut rows: Vec<&LogRow> = log.iter().collect();
    let Some(sort) = sort else { return rows };
    let Some(key) = sort.key.as_str() else { return rows };
    let mut keyed: Vec<(Option<SortValue>, &LogRow)> = rows.drain(..).map(|r| (sort_value(key, r.values.get(key)), r)).collect();
    keyed.sort_by(|(a, _), (b, _)| match (a, b) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some(a), Some(b)) if sort.descending => compare(b, a),
        (Some(a), Some(b)) => compare(a, b),
    });
    keyed.into_iter().map(|(_, r)| r).collect()
}

/// The columns the log shows: those of its data points and values, less the deleted ones.
pub(super) fn shown_columns(app: &PhotocraftApp) -> Vec<&'static str> {
    let analysis = &app.session.analysis;
    analysis_cmds::shown_log_columns(&analysis.log, &analysis.data_points, &analysis_cmds::removed_columns(app.session.prefs()))
}

/// The sort in force: the kept one while its column shows and was not deleted since the sort was made. A deleted
/// column sorts nothing, nor does a log without rows (it has no columns).
fn active_sort(app: &PhotocraftApp) -> Option<ColumnSort> {
    let shown = shown_columns(app);
    let view = view(app.ctx());
    let removals = |key: &str| app.session.analysis.column_removals.get(key).copied().unwrap_or(0);
    view.sort.filter(|sort| static_key(&sort.key).is_some_and(|key| shown.contains(&key) && removals(key) == view.sort_removals))
}

/// The ids of the log's rows in the order the panel shows them.
pub(super) fn shown_order(app: &PhotocraftApp) -> Vec<u64> {
    sorted(&app.session.analysis.log, active_sort(app).as_ref()).into_iter().map(|r| r.id).collect()
}

/// The tag of the question Delete… and the trash button ask, with the columns they would delete.
pub(crate) struct DeleteColumns(Vec<&'static str>);

/// The "Don't show again" choice of that question.
pub(crate) const DELETE_COLUMNS_PREF: &str = "measurementLog.deleteColumns.confirmation";

fn delete_columns_skipped(app: &PhotocraftApp) -> bool {
    app.session.prefs().dialogs.get(DELETE_COLUMNS_PREF).and_then(|v| v.get("skip")).and_then(Value::as_bool) == Some(true)
}

/// Deletes `columns` from the log, keeps that in the preferences and leaves no column selected, nor a sort by one of
/// them. `Err` when the columns were not deleted; `Ok(Some(message))` when they were and the preference could not be
/// saved.
fn delete_columns(app: &mut PhotocraftApp, columns: &[&'static str]) -> Result<Option<String>, String> {
    app.run("measurementLog.removeColumns", json!({"columns": columns}))?;
    let ctx = app.ctx().clone();
    edit_view(&ctx, |view| {
        view.columns.clear();
        view.anchor = None;
        view.menu_column = None;
        if view.sort.as_ref().and_then(|sort| sort.key.as_str()).is_some_and(|key| columns.contains(&key)) {
            view.sort = None;
        }
    });
    // The columns are gone from the log now; a failed write is its own message.
    Ok(crate::prefs_ui::save_preferences(app)
        .err()
        .map(|error| crate::i18n::fmt(tl!("Columns deleted, but the preference could not be saved: {error}"), &[("error", &error)])))
}

/// Says the outcome of [`delete_columns`] in the status line; whether the columns were deleted.
fn report_delete(app: &mut PhotocraftApp, result: Result<Option<String>, String>) -> bool {
    let (message, deleted) = match result {
        Ok(None) => return true,
        Ok(Some(message)) => (message, true),
        Err(message) => (message, false),
    };
    app.ui.status = message;
    app.ui.status_error = true;
    deleted
}

/// Delete… in the header menu and the trash button with columns selected: asks first, as the reference does, since the
/// delete cannot be undone from the log. Yes deletes them; No and Escape change nothing. "Don't show again" makes the
/// next delete go at once. `measurementLog.removeColumns` through automation never asks.
fn ask_delete_columns(app: &mut PhotocraftApp, columns: Vec<&'static str>) {
    if columns.is_empty() {
        return;
    }
    if delete_columns_skipped(app) {
        let result = delete_columns(app, &columns);
        report_delete(app, result);
        return;
    }
    let prompt = StandardPrompt::custom(tl!("Delete the selected columns?"))
        .title(tl!("PhotoCraft"))
        .paragraph(tl!("This cannot be undone."))
        .icon(IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("Yes"))
        .button(PromptChoice::Cancel, tl!("No"))
        .escape(PromptChoice::Cancel)
        .dont_show_again()
        .tag(DeleteColumns(columns));
    if crate::dialogs::alerts::open_prompt(app, prompt).is_err() {
        crate::dialogs::alerts::report_error(app, tl!("Answer the open question first, then delete again."));
    }
}

/// The `PROMPTS` entry of that question: Yes deletes the columns it named and keeps "Don't show again".
pub(crate) fn delete_columns_answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(DeleteColumns(columns)) = answer.take_tag::<DeleteColumns>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    let result = delete_columns(app, &columns);
    let first_save_failed = matches!(result, Ok(Some(_)));
    let deleted = report_delete(app, result);
    // "Don't show again" is kept once the columns are gone (even when the preference of the deleted columns could not be
    // saved), so a delete that failed asks again.
    if answer.skip && deleted {
        app.session.edit_prefs(|prefs| {
            prefs.dialogs.insert(DELETE_COLUMNS_PREF.into(), json!({"skip": true}));
        });
        match crate::prefs_ui::save_preferences(app) {
            Err(error) => {
                app.ui.status = crate::i18n::fmt(tl!("Columns deleted, but the preference could not be saved: {error}"), &[("error", &error)]);
                app.ui.status_error = true;
            }
            // This write saved everything, the deleted columns too: the earlier failure is over.
            Ok(()) if first_save_failed => {
                app.ui.status.clear();
                app.ui.status_error = false;
            }
            Ok(()) => {}
        }
    }
    true
}

/// The first column, which holds the row numbers (#30792). Its header has no text and no tooltip, as measured.
const NUMBER: &str = "rowNumber";

/// One log row as the table shows it: the row id, the row number and the text of each data point column.
struct Row {
    id: u64,
    number: String,
    cells: Vec<(ColumnKey, String)>,
}

/// The rows keyed by their log id.
struct Rows<'a>(&'a [Row]);

impl DisplayOrder<u64> for Rows<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn key(&self, at: usize) -> u64 {
        self.0[at].id
    }
    fn index_of(&self, key: &u64) -> Option<usize> {
        self.0.iter().position(|r| r.id == *key)
    }
    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        self.0.get(at).and_then(|r| r.cells.first()).map(|(_, text)| std::borrow::Cow::Borrowed(text.as_str()))
    }
}

impl ItemSource<u64> for Rows<'_> {}

/// The log's Histogram column: its key, and the check mark a row that recorded a histogram shows in it.
const HISTOGRAM: &str = "histogram";
const CHECK_MARK: &str = "\u{2713}";

fn cell_text(key: &str, value: Option<&Value>) -> String {
    if key == HISTOGRAM {
        // The recorded levels stay in the log; the cell only says there are some. Ruler and count rows hold none.
        return if value.and_then(Value::as_array).is_some_and(|channels| !channels.is_empty()) { CHECK_MARK.to_owned() } else { String::new() };
    }
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// The tooltip of a column header: the column's name, a dash and a sentence on what the column holds. Keys are the
/// engine's `COLUMNS`; one it does not list (none today) has no tooltip of its own.
pub(super) fn column_tip(key: &str) -> Option<String> {
    Some(
        match key {
            "label" => tl!("Label – the name of the measurement."),
            "dateTime" => tl!("Date and Time – when the measurement was made."),
            "document" => tl!("Document – the document the measurement was made in."),
            "source" => tl!("Source – what was measured: a selection, the ruler or the count."),
            "scale" => tl!("Scale – the measurement scale of the document."),
            "scaleUnits" => tl!("Scale Units – the unit of the measurement scale."),
            "scaleFactor" => tl!("Scale Factor – the pixels per scale unit of the measurement scale; empty when the scale is not valid."),
            "count" => tl!("Count – how many features, ruler lines or visible count markers were measured."),
            "area" => tl!("Area – the size of the feature, in squared scale units."),
            "perimeter" => tl!("Perimeter – the length of the feature's outline, in scale units."),
            "circularity" => tl!("Circularity – how close the shape of the feature is to a circle."),
            "height" => tl!("Height – the height of the feature, in scale units."),
            "width" => tl!("Width – the width of the feature, in scale units."),
            "grayMin" => tl!("Gray Value (Minimum) – the darkest gray value in the feature."),
            "grayMax" => tl!("Gray Value (Maximum) – the lightest gray value in the feature."),
            "grayMean" => tl!("Gray Value (Mean) – the average gray value of the feature."),
            "grayMedian" => tl!("Gray Value (Median) – the middle gray value of the feature."),
            "integratedDensity" => tl!("Integrated Density – the sum of the gray values of the feature."),
            "histogram" => tl!("Histogram – the distribution of the gray values of the feature."),
            "length" => tl!("Length – the length of the measured line, or the sum of the protractor's two lines, in scale units."),
            "angle" => tl!("Angle – the direction of the measured line, or the angle between the protractor's two lines, in degrees."),
            _ => return None,
        }
        .to_string(),
    )
}

/// What a button over the table asks for.
#[derive(Clone, Copy)]
enum Action {
    Record,
    SelectAll,
    DeselectAll,
    Export,
    Delete,
}

/// The row over the table (#30791, measured): Record Measurements at the left edge, the icon buttons for the rows `ids`
/// at the right edge. A button that has nothing to act on is greyed.
fn buttons(app: &mut PhotocraftApp, ui: &mut egui::Ui, ids: &[u64]) {
    // The Image menu's greying while type is edited is the menu's alone (#30411).
    let can_record = crate::menus::is_enabled_outside_the_menu(app, "image.analysis.recordMeasurements");
    // Sets, since a log can hold thousands of rows and this runs on every frame.
    let shown: HashSet<u64> = ids.iter().copied().collect();
    let chosen: HashSet<u64> = app.ui.analysis.log_selected.items.iter().copied().collect();
    // In the order the rows show, sorted or not.
    let selected: Vec<u64> = ids.iter().copied().filter(|id| chosen.contains(id)).collect();
    let (some, all) = (!selected.is_empty(), selected.len() == shown.len());
    // With columns selected by their header the trash button deletes those; a row selection clears them.
    let picked_columns = view(ui.ctx()).columns;
    let delete_name = if picked_columns.is_empty() { tl!("Delete selected measurements") } else { tl!("Delete selected columns") };
    let mut asked = None;
    LayoutRow::new().fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
        let record = Button::new(Label::from(tl!("Record Measurements"))).tooltip(tl!("Record measurements to the Measurement Log")).enabled(can_record);
        if record.show(ui).clicked() {
            asked = Some(Action::Record);
        }
        LayoutRow::new().show(ui, |ui, _| {
            for (action, icon, name, tip, enabled) in [
                (Action::SelectAll, "list_checks", tl!("Select All"), tl!("Select all measurements"), !all),
                (Action::DeselectAll, "list", tl!("Deselect All"), tl!("Deselect all measurements"), some),
                (Action::Export, "export", tl!("Export selected measurements"), tl!("Export selected measurements"), some),
                (Action::Delete, "trash", delete_name, delete_name, some || !picked_columns.is_empty()),
            ] {
                if IconButton::new(IconId::new(icon)).label(Label::from(name)).tooltip(tip).enabled(enabled).show(ui).clicked() {
                    asked = Some(action);
                }
            }
        });
    });
    match asked {
        Some(Action::Record) => {
            let ctx = ui.ctx().clone();
            let _ = crate::menus::invoke(app, &ctx, "image.analysis.recordMeasurements", json!({}));
        }
        Some(Action::SelectAll) => app.ui.analysis.log_selected = Selection::new(ids.to_vec(), ids.last().copied(), ids.first().copied()),
        Some(Action::DeselectAll) => app.ui.analysis.log_selected = Selection::default(),
        Some(Action::Export) => export(app, selected),
        Some(Action::Delete) if picked_columns.is_empty() => super::ask_delete_measurements(app, selected),
        Some(Action::Delete) => ask_delete_columns(app, picked_columns),
        None => {}
    }
}

/// Exports `rows`; a failure shows in the status bar, a cancelled file dialog does not.
fn export(app: &mut PhotocraftApp, rows: Vec<u64>) {
    if let Err(e) = export_log(app, Some(rows))
        && e != "cancelled"
    {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// The panel body: the actions row over the table of recorded measurements.
pub(crate) fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let sort = active_sort(app);
    let log = &app.session.analysis.log;
    // The column keys are the static ones of `COLUMNS`, which the engine's own column list names.
    let columns: Vec<(&'static str, &'static str)> =
        shown_columns(app).into_iter().filter_map(|c| analysis_cmds::COLUMNS.iter().find(|x| x.0 == c).map(|x| (x.0, x.1))).collect();
    let rows: Vec<Row> = sorted(log, sort.as_ref())
        .into_iter()
        .map(|r| Row {
            id: r.id,
            number: format!("{:04}", r.number),
            cells: columns.iter().map(|(key, _)| (ColumnKey::new(key), cell_text(key, r.values.get(*key)))).collect(),
        })
        .collect();
    let ids: Vec<u64> = rows.iter().map(|r| r.id).collect();

    buttons(app, ui, &ids);

    let data_points = columns.iter().map(|(key, name)| {
        let spec = ColumnSpec::new(ColumnKey::new(key), tl!(name), ColumnWidth::Content).resizable();
        match column_tip(key) {
            Some(tip) => spec.tip(tip),
            None => spec,
        }
    });
    // A header click selects the column (craft reports it as a sort, which the log never does on a click). The row
    // number column has no header text and is not one the log sorts or deletes.
    let mut number = ColumnSpec::new(ColumnKey::new(NUMBER), "", ColumnWidth::Content);
    number.tabular = true;
    let specs: Vec<ColumnSpec> = std::iter::once(number).chain(data_points.map(ColumnSpec::sortable)).collect();
    // PLAN: assumed `AnalysisUi::log_selected` is a `Selection<u64>`.
    // Where the tint of the selected columns goes: in the painter's list before the table's own shapes, so the text stays
    // on top of it.
    let tint_slot = ui.painter().add(egui::Shape::Noop);
    let out = Table::<u64>::new("Measurement Log", specs)
        .striped(true)
        .selection(Bind::bound(&mut app.ui.analysis.log_selected))
        .column_layout(Bind::bound(&mut app.ui.analysis.log_columns))
        .sort(sort)
        .header_commands(HEADER_COMMANDS.map(CommandRef::new).to_vec())
        .show_items(ui, &Rows(&rows), &mut |key, icx| {
            let mut row = ListRow::new(String::new()).cells(icx.cells()).striped(icx.row.striped);
            if let Some(r) = rows.iter().find(|r| r.id == *key) {
                row = row.cell(ColumnKey::new(NUMBER), r.number.clone());
                for (column, text) in &r.cells {
                    row = row.cell(column.clone(), text.clone());
                    // By column too: another cell can read the same, e.g. a document named "✓".
                    if *column == ColumnKey::new(HISTOGRAM) && text == CHECK_MARK {
                        row = row.cell_tip(column.clone(), tl!("Has a histogram"));
                    }
                }
            }
            row
        });
    row_menu(app, ui, &out);
    let keys: Vec<&'static str> = columns.iter().map(|(key, _)| *key).collect();
    header(app, ui, &out, &keys, tint_slot);
}

/// The header strip of the table this pass: from the table's top to the first row in view. `None` without rows.
fn header_strip<E>(out: &CollectionResponse<u64, E>) -> Option<egui::Rect> {
    let top = out.response.rect.top();
    let bottom = out.shown.first()?.visible_rect.top();
    (bottom > top).then(|| egui::Rect::from_x_y_ranges(out.response.rect.x_range(), top..=bottom))
}

/// The columns' spans across the table this pass, in display order, as the first row in view lays them out.
fn column_spans<E>(out: &CollectionResponse<u64, E>) -> Vec<(&'static str, egui::Rangef)> {
    let Some(row) = out.shown.first() else { return Vec::new() };
    row.cells.iter().filter_map(|(key, rect)| static_key(key).map(|key| (key, rect.x_range()))).collect()
}

/// The column at `x`; with `clamp`, past either end the column at that end (a drag that leaves the headers), else none
/// (a press or right-click on the row number header or the empty strip beside the last column).
fn column_at(spans: &[(&'static str, egui::Rangef)], x: f32, clamp: bool) -> Option<&'static str> {
    if let Some((key, _)) = spans.iter().find(|(_, span)| span.contains(x)) {
        return Some(key);
    }
    if !clamp {
        return None;
    }
    let first = spans.iter().min_by(|a, b| a.1.min.total_cmp(&b.1.min))?;
    let last = spans.iter().max_by(|a, b| a.1.max.total_cmp(&b.1.max))?;
    if x < first.1.min {
        Some(first.0)
    } else if x > last.1.max {
        Some(last.0)
    } else {
        None
    }
}

/// Where the table puts a column's resize grip along `span`: a strip of width `grip` at the column's end edge, which
/// is its left edge when the layout runs right-to-left.
pub(super) fn grip_strip(span: egui::Rangef, grip: f32, rtl: bool) -> std::ops::RangeInclusive<f32> {
    if rtl { span.min..=span.min + grip } else { span.max - grip..=span.max }
}

/// The columns from `from` to `to`, both included, in display order.
fn column_range(order: &[&'static str], from: &str, to: &str) -> Vec<&'static str> {
    let (Some(a), Some(b)) = (order.iter().position(|k| *k == from), order.iter().position(|k| *k == to)) else { return Vec::new() };
    order.get(a.min(b)..=a.max(b)).map(<[_]>::to_vec).unwrap_or_default()
}

/// The column selection: a header click selects its column (Shift selects the range from the last click, replacing the
/// selection, Cmd/Ctrl adds or removes the one column), a drag across the headers selects the columns it passes, and a right-click on a header
/// that is not selected selects it alone. Each clears the row selection; a row selection clears the columns. The
/// selected columns' header and cells are tinted, as the table has no selected-column look of its own.
fn header<E>(app: &mut PhotocraftApp, ui: &egui::Ui, out: &CollectionResponse<u64, E>, keys: &[&'static str], tint_slot: egui::layers::ShapeIdx) {
    let ctx = ui.ctx().clone();
    let mut view = view(&ctx);
    let spans = column_spans(out);
    let order: Vec<&'static str> = if spans.is_empty() { keys.to_vec() } else { spans.iter().map(|(key, _)| *key).collect() };
    view.columns.retain(|key| keys.contains(key));
    view.menu_column = view.menu_column.filter(|key| keys.contains(key));
    view.anchor = view.anchor.filter(|key| keys.contains(key));
    view.clicked = view.clicked.filter(|key| keys.contains(key));
    // A sort by a column that was deleted, from anywhere, is forgotten, so it does not return with the column.
    let removed = analysis_cmds::removed_columns(app.session.prefs());
    if view.sort.as_ref().and_then(|sort| sort.key.as_str()).is_some_and(|key| removed.contains(&key)) {
        view.sort = None;
    }
    view.columns.sort_by_key(|key| order.iter().position(|k| k == key));
    let strip = header_strip(out);
    let (pointer, modifiers) = ui.input(|i| (i.pointer.clone(), i.modifiers));
    // A press counts on the table's own layer, not on a menu or popup over it.
    let on_header = |at: Option<egui::Pos2>| at.filter(|at| strip.is_some_and(|strip| strip.contains(*at)) && ctx.layer_id_at(*at) == Some(ui.layer_id()));
    let mut picked = false;
    for event in &out.events {
        if let CollectionEvent::Column(ColumnEvent::Sort { key, .. }) = event
            && let Some(key) = static_key(key)
        {
            if modifiers.shift
                && let Some(anchor) = view.anchor
            {
                view.columns = column_range(&order, anchor, key);
            } else if modifiers.command {
                if let Some(at) = view.columns.iter().position(|k| *k == key) {
                    view.columns.remove(at);
                } else {
                    view.columns.push(key);
                    view.columns.sort_by_key(|key| order.iter().position(|k| k == key));
                }
                view.anchor = Some(key);
            } else {
                view.columns = vec![key];
                view.anchor = Some(key);
            }
            // The selection moved on: the header menu acts on it, not on a column right-clicked earlier.
            view.menu_column = None;
            view.clicked = Some(key);
            picked = true;
        }
    }
    if pointer.primary_pressed() {
        // A press on a column's resize grip resizes, it selects nothing. The grip is where the last pass settled on the
        // resize cursor (this pass's own is only decided when it ends), or, when the pointer came onto it in the
        // press's own frame and no pass saw it there, the strip at a column's end edge that the table gives the grip.
        let grip = craft::ui::runtime::env::Env::of(ui).tokens.tokens().size.handle.sm;
        let rtl = crate::direction::is_rtl();
        let on_grip = craft::ui::runtime::cursor::current(&ctx) == Some(Cursor::System(CursorIcon::ResizeHorizontal))
            || pointer.press_origin().is_some_and(|at| spans.iter().any(|(_, span)| grip_strip(*span, grip, rtl).contains(&at.x)));
        let press = on_header(pointer.press_origin()).filter(|_| !on_grip);
        view.drag_from = press.and_then(|at| column_at(&spans, at.x, false));
        view.before_drag = view.drag_from.map(|_| (view.columns.clone(), view.anchor, view.clicked, app.ui.analysis.log_selected.clone()));
        if pointer.press_origin().is_some_and(|at| out.response.rect.contains(at) && ctx.layer_id_at(at) == Some(ui.layer_id())) {
            view.menu_column = None;
        }
    }
    if let Some(from) = view.drag_from
        && pointer.primary_down()
        && pointer.is_decidedly_dragging()
        && let Some(to) = pointer.hover_pos().and_then(|at| column_at(&spans, at.x, true))
    {
        view.columns = column_range(&order, from, to);
        view.anchor = Some(from);
        view.clicked = Some(to);
        picked = true;
    }
    if !pointer.primary_down() && !pointer.primary_pressed() {
        view.drag_from = None;
        view.before_drag = None;
    }
    // A drag that resizes a column after all leaves both selections as they were.
    let resized = out.events.iter().any(|event| matches!(event, CollectionEvent::Column(ColumnEvent::Resized { .. })));
    if resized && let Some((columns, anchor, clicked, rows)) = view.before_drag.take() {
        view.clicked = clicked;
        view.drag_from = None;
        view.columns = columns;
        view.anchor = anchor;
        app.ui.analysis.log_selected = rows;
        picked = false;
    }
    if pointer.secondary_pressed()
        && let Some(at) = on_header(pointer.interact_pos())
    {
        // Off the data columns (the row number header, the strip beside the last column) it names none.
        view.menu_column = column_at(&spans, at.x, false);
        if let Some(key) = view.menu_column
            && !view.columns.contains(&key)
        {
            view.columns = vec![key];
            view.anchor = Some(key);
            view.clicked = Some(key);
            picked = true;
        }
    }
    if picked {
        app.ui.analysis.log_selected = Selection::default();
    } else if !app.ui.analysis.log_selected.items.is_empty() {
        // No column is selected, so a later Shift-click has no range to start from.
        view.columns.clear();
        view.menu_column = None;
        view.anchor = None;
        view.clicked = None;
    }
    if let Some(strip) = strip {
        let tint = crate::theme::Tokens::get(&ctx).accent.gamma_multiply(0.25);
        let painter = ui.painter().with_clip_rect(out.response.rect);
        let mut shapes = Vec::new();
        for (_, span) in spans.iter().filter(|(key, _)| view.columns.contains(key)) {
            shapes.push(egui::Shape::rect_filled(egui::Rect::from_x_y_ranges(*span, strip.y_range()), 0.0, tint));
            for row in &out.shown {
                shapes.push(egui::Shape::rect_filled(egui::Rect::from_x_y_ranges(*span, row.visible_rect.y_range()), 0.0, tint));
            }
        }
        painter.set(tint_slot, egui::Shape::Vec(shapes));
        // A line under each selected header, on top of the table's own fills: the tint alone could be hidden by them, and
        // a colour is not the only sign.
        let accent = crate::theme::Tokens::get(&ctx).text;
        for (_, span) in spans.iter().filter(|(key, _)| view.columns.contains(key)) {
            let line = egui::Rect::from_min_max(egui::pos2(span.min, strip.bottom() - 2.0), egui::pos2(span.max, strip.bottom()));
            painter.rect_filled(line, 0.0, accent);
        }
    }
    ctx.data_mut(|d| d.insert_temp(view_id(), view));
}

const MENU_EXPORT: &str = "export";
const MENU_DELETE: &str = "delete";

/// The row menu: a right-click, or the keyboard's menu key, on a row makes it the only selected row and opens Export…
/// and Delete for it. The empty area below the rows asks for no row menu.
fn row_menu<E>(app: &mut PhotocraftApp, ui: &mut egui::Ui, out: &craft::ui::contract::CollectionResponse<u64, E>) {
    for event in &out.events {
        if let CollectionEvent::ContextMenu(request) = event {
            let id = request.key;
            app.ui.analysis.log_selected = Selection::new(vec![id], Some(id), Some(id));
        }
    }
    let Some(row) = out.menu.as_ref().map(|request| request.key) else { return };
    let entries = [Entry::new(MENU_EXPORT.to_owned(), tl!("Export…").to_string()), Entry::new(MENU_DELETE.to_owned(), tl!("Delete").to_string())];
    match Menu::context(tl!("Measurement"), &out.response).pick(ui, &entries).picked.as_deref() {
        Some(MENU_EXPORT) => export(app, vec![row]),
        Some(MENU_DELETE) => delete_row(app, row),
        _ => {}
    }
}

/// Delete for one row: it goes and nothing stays selected.
fn delete_row(app: &mut PhotocraftApp, row: u64) {
    if app.run("measurementLog.delete", json!({"rows": [row]})).is_ok() {
        app.ui.analysis.log_selected = Selection::default();
    }
}
