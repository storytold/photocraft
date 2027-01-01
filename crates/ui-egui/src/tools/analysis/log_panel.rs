//! The Measurement Log panel body.

use craft::behavior::{ColumnKey, ColumnWidth, DisplayOrder, IconId, ItemSource, Selection};
use craft::ui::buttons::{Button, IconButton};
use craft::ui::contract::{Bind, CollectionEvent, ColumnSpec, Entry, Props as _, Show as _, ShowCollection as _, ShowContainer as _};
use craft::ui::layout_components::Row as LayoutRow;
use craft::ui::list::ListRow;
use craft::ui::menu::{Menu, PanelRow};
use craft::ui::runtime::commands::{CommandRef, CommandState};
use craft::ui::runtime::env::Label;
use craft::ui::table::Table;
use photocraft_engine::analysis_cmds;
use serde_json::{Value, json};

use super::{AUTO_DISPLAY, export_log};
use crate::PhotocraftApp;
use crate::app::framework::{SourceStates, derived_states};

/// The first column, which holds the row numbers (#30792). Its header has no text and no tooltip, as measured.
const NUMBER: &str = "rowNumber";

/// The panel menu's own row, before the dock's: Auto Display Panel (#30798).
pub(crate) fn panel_rows(_: &PhotocraftApp) -> Vec<PanelRow> {
    vec![PanelRow::Labelled(Label::from(tl!("Auto Display Panel").to_owned()), CommandRef::new(AUTO_DISPLAY))]
}

/// Auto Display Panel is checked while Record Measurements opens the panel. It is a setting, so it needs no document.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<SourceStates> {
    let on = app.ui.analysis.log_auto_display;
    derived_states(app, name, &on, || vec![(CommandRef::new(AUTO_DISPLAY), CommandState::new().checked(on))])
}

/// Runs the panel menu's own row; `false` for any other command.
pub(crate) fn run_fired(app: &mut PhotocraftApp, _: &egui::Context, command: &CommandRef) -> bool {
    let ours = command.id == AUTO_DISPLAY;
    if ours {
        let switched = super::set_auto_display(app, &Value::Null);
        super::status_on_err(app, switched);
    }
    ours
}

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
