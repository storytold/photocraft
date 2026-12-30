//! The Measurement Log panel body.

use std::ops::Range;

use craft::behavior::{ColumnKey, ColumnWidth, DisplayOrder, IconId, ItemSource, Selection};
use craft::i18n::{CalendarDate, DateFormat, DateLength, DateStyle, DateTime, I18n, TimeZone};
use craft::ui::buttons::{Button, IconButton};
use craft::ui::contract::{Bind, CollectionEvent, ColumnSpec, Entry, Props as _, Show as _, ShowCollection as _, ShowContainer as _};
use craft::ui::layout_components::Row as LayoutRow;
use craft::ui::list::ListRow;
use craft::ui::menu::Menu;
use craft::ui::runtime::env::Label;
use craft::ui::table::Table;
use photocraft_engine::analysis_cmds;
use serde_json::{Value, json};

use super::export_log;
use crate::PhotocraftApp;

/// One log row as the table shows it: the row id and the text of each column.
struct Row {
    id: u64,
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

/// Columns of numbers, which sit at the right edge of their cells. The others hold text.
const NUMBERS: [&str; 14] = [
    "scaleFactor",
    "count",
    "area",
    "perimeter",
    "circularity",
    "height",
    "width",
    "grayMin",
    "grayMax",
    "grayMean",
    "grayMedian",
    "integratedDensity",
    "length",
    "angle",
];

/// How the log writes a cell (#30795, measured): in local time and with the system's separators. The log itself keeps numbers
/// and ISO dates.
fn cell_text(i18n: &I18n, key: &str, value: Option<&Value>) -> String {
    if key == HISTOGRAM {
        // The recorded levels stay in the log; the cell only says there are some. Ruler and count rows hold none.
        return if value.and_then(Value::as_array).is_some_and(|channels| !channels.is_empty()) { CHECK_MARK.to_owned() } else { String::new() };
    }
    match value {
        Some(Value::String(s)) if key == "dateTime" => local_time(i18n, s).unwrap_or_else(|| s.clone()),
        Some(Value::String(s)) if key == "scale" => scale_text(i18n, s).unwrap_or_else(|| s.clone()),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) if key != "count" => n.as_f64().and_then(|v| number_text(i18n, v)).unwrap_or_else(|| n.to_string()),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// Six decimals without digit grouping. None for a very small or large value, which was not measured and is shown as it was
/// recorded: six decimals would cut a small one down to a digit or two.
fn number_text(i18n: &I18n, v: f64) -> Option<String> {
    let text = i18n.format().number_ungrouped(v, 6);
    let cut = v.abs() < 1e-3 && (v * 1e6).round() / 1e6 != v;
    (!cut && v.abs() < 1e15).then_some(text)
}

/// `1 pixel(s) = 1.0000 pixels` with the system's decimal separator in both lengths. The unit is the user's own text. None
/// for a length too large to write with all its digits, as in [`number_text`].
fn scale_text(i18n: &I18n, text: &str) -> Option<String> {
    let (pixels, rest) = text.split_once(" pixel(s) = ")?;
    let (length, unit) = rest.split_once(' ')?;
    let write = |n: &str| {
        let length = n.parse::<f64>().ok().filter(|length| length.abs() < 1e15)?;
        Some(i18n.format().number_ungrouped(length, n.split_once('.').map_or(0, |(_, decimals)| decimals.len())))
    };
    Some(format!("{} pixel(s) = {} {unit}", write(pixels)?, write(length)?))
}

/// The recorded UTC time `iso` in local time: the system's short date with all digits of the year, and a 24-hour time.
fn local_time(i18n: &I18n, iso: &str) -> Option<String> {
    let at = DateTime::from_unix(chrono::DateTime::parse_from_rfc3339(iso).ok()?.timestamp(), TimeZone::Local);
    Some(format!("{} {:02}:{:02}:{:02}", short_date(&i18n.dates(), at), at.hour, at.minute, at.second))
}

/// The system's short date, with all four digits of the year where it writes two.
fn short_date(dates: &DateFormat, at: DateTime) -> String {
    let write = |at: DateTime, length| dates.format(at, DateStyle { date: Some(length), time: None });
    let numbers = |text: &str| -> Vec<Range<usize>> {
        let mut runs: Vec<Range<usize>> = Vec::new();
        for (i, _) in text.char_indices().filter(|(_, c)| c.is_ascii_digit()) {
            match runs.last_mut().filter(|run| run.end == i) {
                Some(run) => run.end = i + 1,
                None => runs.push(i..i + 1),
            }
        }
        runs
    };
    // The long date has the whole year, of the calendar the system uses.
    let year = |at: DateTime| {
        let long = write(at, DateLength::Long);
        numbers(&long).into_iter().filter_map(|run| long.get(run)).find(|number| number.len() == 4).map(str::to_owned)
    };
    // Where the short date writes two digits of it: in a date that has these two nowhere else.
    let place = CalendarDate::new(2033, 11, 22).and_then(|date| {
        let probe = DateTime { date, ..at };
        let (short, year) = (write(probe, DateLength::Short), year(probe)?);
        numbers(&short).into_iter().position(|run| short.get(run) == year.get(2..))
    });
    let mut text = write(at, DateLength::Short);
    if let (Some(place), Some(year)) = (place, year(at))
        && let Some(run) = numbers(&text).into_iter().nth(place)
        && text.get(run.clone()) == year.get(2..)
    {
        text.replace_range(run, &year);
    }
    text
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
    let i18n = app.framework.host().i18n().unwrap_or_else(|| &**crate::i18n::framework_i18n());
    let log = &app.session.analysis.log;
    // The column keys are the static ones of `COLUMNS`, which the engine's own column list names.
    let columns: Vec<(&'static str, &'static str)> = analysis_cmds::log_columns(log, &app.session.analysis.data_points)
        .into_iter()
        .filter_map(|c| analysis_cmds::COLUMNS.iter().find(|x| x.0 == c).map(|x| (x.0, x.1)))
        .collect();
    let rows: Vec<Row> = log
        .iter()
        .map(|r| Row { id: r.id, cells: columns.iter().map(|(key, _)| (ColumnKey::new(key), cell_text(i18n, key, r.values.get(*key)))).collect() })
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

    let specs: Vec<ColumnSpec> = columns
        .iter()
        .map(|(key, name)| {
            let spec = ColumnSpec::new(ColumnKey::new(key), tl!(name), ColumnWidth::Content).resizable();
            let spec = if NUMBERS.contains(key) { spec.numeric() } else { spec };
            match column_tip(key) {
                Some(tip) => spec.tip(tip),
                None => spec,
            }
        })
        .collect();
    // PLAN: assumed `AnalysisUi::log_selected` is a `Selection<u64>`.
    let out = Table::<u64>::new("Measurement Log", specs)
        .striped(true)
        .selection(Bind::bound(&mut app.ui.analysis.log_selected))
        .column_layout(Bind::bound(&mut app.ui.analysis.log_columns))
        .show_items(ui, &Rows(&rows), &mut |key, icx| {
            let mut row = ListRow::new(String::new()).cells(icx.cells()).striped(icx.row.striped);
            if let Some(r) = rows.iter().find(|r| r.id == *key) {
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
