//! The Measurement Log panel body.

use craft::behavior::{ColumnKey, ColumnWidth, DisplayOrder, IconId, ItemSource, Selection};
use craft::ui::buttons::{Button, IconButton};
use craft::ui::contract::{Bind, CollectionEvent, ColumnSpec, Entry, Props as _, Show as _, ShowCollection as _, ShowContainer as _};
use craft::ui::layout_components::Row as LayoutRow;
use craft::ui::list::ListRow;
use craft::ui::menu::Menu;
use craft::ui::runtime::env::Label;
use craft::ui::table::Table;
use photocraft_engine::analysis_cmds;
use serde_json::{Value, json};

use super::{DEFAULT_SCALE, MEASUREMENT_LOG, SET_SCALE, export_log};
use crate::PhotocraftApp;
use crate::app::framework::{SourceStates, derived_states};
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};

const RECORD: &str = "image.analysis.recordMeasurements";
const SELECT_DATA_POINTS: &str = "image.analysis.selectDataPoints";
const SELECT_ALL: &str = "measurementLogMenu.selectAll";
const DESELECT_ALL: &str = "measurementLogMenu.deselectAll";
const EXPORT_SELECTED: &str = "measurementLogMenu.exportSelected";
const DELETE_SELECTED: &str = "measurementLogMenu.deleteSelected";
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
        PanelRow::Separator,
    ]
}

/// What the menu's states read: whether each Analysis command is enabled, the scale mark, whether the log has rows and
/// whether the panel is in the workspace.
fn menu_bits(app: &PhotocraftApp) -> u32 {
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
        crate::panel_docking::is_front(app, MEASUREMENT_LOG),
    ]
    .iter()
    .enumerate()
    .fold(0, |bits, (at, on)| bits | (u32::from(*on) << at))
}

/// The state of each command of the menu. The log's own actions are enabled while the log has rows, whatever is selected
/// (as measured in the reference); the four that act on the selection also need the panel to be showing (the active tab of
/// an expanded group, or open in a flyout).
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<SourceStates> {
    let bits = menu_bits(app);
    derived_states(app, name, &bits, || {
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
        states.extend(OWN.map(|id| (CommandRef::new(id), CommandState::new().enabled(bit(7) && bit(8)))));
        states
    })
}

/// The selected rows that are still in the log.
fn selected_rows(app: &PhotocraftApp) -> Vec<u64> {
    app.ui.analysis.log_selected.items.iter().copied().filter(|id| app.session.analysis.log.iter().any(|row| row.id == *id)).collect()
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
/// selected, and are greyed and do nothing while the panel is closed. Delete Selected asks first, as the trash button
/// does, since a delete cannot be undone ("Don't show again" on either makes both delete at once).
pub(crate) fn run_fired(app: &mut PhotocraftApp, _ctx: &egui::Context, command: &CommandRef) -> bool {
    let id = command.id.as_str();
    let result = match id {
        SELECT_ALL | DESELECT_ALL if !panel_showing(app) => Ok(()),
        SELECT_ALL => {
            let ids: Vec<u64> = app.session.analysis.log.iter().map(|row| row.id).collect();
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

/// The panel body: the actions row over the table of recorded measurements.
pub(crate) fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let log = &app.session.analysis.log;
    // The column keys are the static ones of `COLUMNS`, which the engine's own column list names.
    let columns: Vec<(&'static str, &'static str)> = analysis_cmds::log_columns(log, &app.session.analysis.data_points)
        .into_iter()
        .filter_map(|c| analysis_cmds::COLUMNS.iter().find(|x| x.0 == c).map(|x| (x.0, x.1)))
        .collect();
    let rows: Vec<Row> = log
        .iter()
        .map(|r| Row {
            id: r.id,
            number: format!("{:04}", r.number),
            cells: columns.iter().map(|(key, _)| (ColumnKey::new(key), cell_text(key, r.values.get(*key)))).collect(),
        })
        .collect();
    let ids: Vec<u64> = rows.iter().map(|r| r.id).collect();

    LayoutRow::new().show(ui, |ui, _| {
        // The Image menu's greying while type is edited is the menu's alone (#30411).
        let can_record = crate::menus::is_enabled_outside_the_menu(app, "image.analysis.recordMeasurements");
        if Button::new(Label::from(tl!("Record Measurements"))).enabled(can_record).show(ui).clicked() {
            let ctx = ui.ctx().clone();
            let _ = crate::menus::invoke(app, &ctx, "image.analysis.recordMeasurements", json!({}));
        }
        if Button::new(Label::from(tl!("Select All"))).show(ui).clicked() {
            app.ui.analysis.log_selected = Selection::new(ids.clone(), ids.last().copied(), ids.first().copied());
        }
        if Button::new(Label::from(tl!("Deselect All"))).show(ui).clicked() {
            app.ui.analysis.log_selected = Selection::default();
        }
        let selected = app.ui.analysis.log_selected.items.clone();
        if IconButton::new(IconId::new("trash")).label(Label::from(tl!("Delete selected measurements"))).enabled(!selected.is_empty()).show(ui).clicked() {
            super::ask_delete_measurements(app, selected);
        }
        if IconButton::new(IconId::new("file")).label(Label::from(tl!("Export selected measurements (CSV)"))).show(ui).clicked() {
            // PLAN: assumed `export_log(app, rows: Option<Vec<u64>>) -> Result<Value, String>`.
            let chosen = app.ui.analysis.log_selected.items.clone();
            if let Err(e) = export_log(app, (!chosen.is_empty()).then_some(chosen))
                && e != "cancelled"
            {
                app.ui.status = e;
                app.ui.status_error = true;
            }
        }
    });

    let data_points = columns.iter().map(|(key, name)| {
        let spec = ColumnSpec::new(ColumnKey::new(key), tl!(name), ColumnWidth::Content).resizable();
        match column_tip(key) {
            Some(tip) => spec.tip(tip),
            None => spec,
        }
    });
    let mut number = ColumnSpec::new(ColumnKey::new(NUMBER), "", ColumnWidth::Content);
    number.tabular = true;
    let specs: Vec<ColumnSpec> = std::iter::once(number).chain(data_points).collect();
    // PLAN: assumed `AnalysisUi::log_selected` is a `Selection<u64>`.
    let out = Table::<u64>::new("Measurement Log", specs)
        .striped(true)
        .selection(Bind::bound(&mut app.ui.analysis.log_selected))
        .column_layout(Bind::bound(&mut app.ui.analysis.log_columns))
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
        Some(MENU_EXPORT) => {
            if let Err(e) = export_log(app, Some(vec![row]))
                && e != "cancelled"
            {
                app.ui.status = e;
                app.ui.status_error = true;
            }
        }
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
