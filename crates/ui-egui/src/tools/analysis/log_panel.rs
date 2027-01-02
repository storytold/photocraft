//! The Measurement Log panel body.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use craft::behavior::{ColumnKey, ColumnWidth, DisplayOrder, IconId, ItemSource, Selection};
use craft::i18n::{CalendarDate, DateFormat, DateLength, DateStyle, DateTime, Format, I18n, TimeZone, decimal_digit};
use craft::ui::buttons::{Button, IconButton};
use craft::ui::contract::{Bind, CollectionEvent, ColumnSpec, Entry, Props as _, Show as _, ShowCollection as _, ShowContainer as _};
use craft::ui::layout::RowAlign;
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

/// How the log writes its cells (#30795, measured): in local time and with the system's separators. The log itself keeps
/// numbers and ISO dates.
struct Cells {
    numbers: Arc<Format>,
    dates: Arc<DateFormat>,
    /// Which number of the short date is the year, where that has two digits of it.
    year_place: Option<usize>,
}

impl Cells {
    fn new(i18n: &I18n) -> Self {
        let dates = i18n.dates();
        // Read from a date that has the last two digits of its year nowhere else.
        let year_place = CalendarDate::new(2033, 11, 22).and_then(|date| {
            let probe = DateTime { date, ..DateTime::from_unix(0, TimeZone::Local) };
            let (short, year) = (write_date(&dates, probe, DateLength::Short), year(&dates, probe)?);
            number_runs(&short).into_iter().position(|run| short.get(run) == two_digits(&year))
        });
        Cells { numbers: i18n.format(), dates, year_place }
    }

    fn text(&self, key: &str, value: Option<&Value>) -> String {
        if key == HISTOGRAM {
            // The recorded levels stay in the log; the cell only says there are some. Ruler and count rows hold none.
            return if value.and_then(Value::as_array).is_some_and(|channels| !channels.is_empty()) { CHECK_MARK.to_owned() } else { String::new() };
        }
        match value {
            Some(Value::String(s)) if key == "dateTime" => self.local_time(s).unwrap_or_else(|| s.clone()),
            Some(Value::String(s)) if key == "scale" => self.scale_text(s).unwrap_or_else(|| s.clone()),
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) if key != "count" => n.as_f64().map_or_else(|| self.as_recorded(&n.to_string()), |v| self.number_text(v)),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        }
    }

    /// Six decimals without digit grouping. A value below 0.1, where six decimals hold fewer than six digits of it, keeps
    /// all the decimals it was recorded with (at least six). A value of 1e15 or more, which is not measured, is the
    /// number's plain text as recorded, which never has an exponent, with only the decimal separator swapped.
    fn number_text(&self, v: f64) -> String {
        let plain = format!("{v}");
        let written = plain.split_once('.').map_or(0, |(_, decimals)| decimals.len());
        match v.abs() {
            a if a < 0.1 => self.numbers.number_ungrouped(v, written.max(6)),
            a if a < 1e15 => self.numbers.number_ungrouped(v, 6),
            _ => self.as_recorded(&plain),
        }
    }

    /// A length too large to write with all its digits, as it was recorded but for the decimal separator.
    fn as_recorded(&self, number: &str) -> String {
        number.replace('.', self.numbers.separators().0.encode_utf8(&mut [0; 4]))
    }

    /// `1 pixel(s) = 1.0000 pixels` with the system's decimal separator in both lengths. The unit is the user's own text.
    fn scale_text(&self, text: &str) -> Option<String> {
        let (pixels, rest) = text.split_once(" pixel(s) = ")?;
        let (length, unit) = rest.split_once(' ')?;
        let write = |n: &str| {
            let length = n.parse::<f64>().ok()?;
            let decimals = n.split_once('.').map_or(0, |(_, decimals)| decimals.len());
            Some(if length.abs() < 1e15 { self.numbers.number_ungrouped(length, decimals) } else { self.as_recorded(n) })
        };
        Some(format!("{} pixel(s) = {} {unit}", write(pixels)?, write(length)?))
    }

    /// The recorded UTC time `iso` in local time: the system's short date with all digits of the year, and a 24-hour time in
    /// the date's digits.
    fn local_time(&self, iso: &str) -> Option<String> {
        let at = DateTime::from_unix(chrono::DateTime::parse_from_rfc3339(iso).ok()?.timestamp(), TimeZone::Local);
        let date = self.short_date(at);
        let zero = date.chars().find_map(decimal_digit).map_or('0', |digit| digit.set);
        let digit = |c: char| c.to_digit(10).and_then(|value| char::from_u32(u32::from(zero) + value)).unwrap_or(c);
        let time: String = format!("{:02}:{:02}:{:02}", at.hour, at.minute, at.second).chars().map(digit).collect();
        Some(format!("{date} {time}"))
    }

    /// The system's short date, with all four digits of the year where it writes two.
    fn short_date(&self, at: DateTime) -> String {
        let mut text = write_date(&self.dates, at, DateLength::Short);
        if let (Some(place), Some(year)) = (self.year_place, year(&self.dates, at))
            && let Some(run) = number_runs(&text).into_iter().nth(place)
            && text.get(run.clone()) == two_digits(&year)
        {
            text.replace_range(run, &year);
        }
        text
    }
}

/// The text of the date column's cell for the recorded time `iso`.
#[cfg(test)]
pub(super) fn date_cell(i18n: &I18n, iso: &str) -> String {
    Cells::new(i18n).text("dateTime", Some(&json!(iso)))
}

/// The text of the cell of column `key` for the recorded `value`.
#[cfg(test)]
pub(super) fn cell(i18n: &I18n, key: &str, value: &Value) -> String {
    Cells::new(i18n).text(key, Some(value))
}

fn write_date(dates: &DateFormat, at: DateTime, length: DateLength) -> String {
    dates.format(at, DateStyle { date: Some(length), time: None })
}

/// Where the numbers of `text` are, in the digits of any script.
fn number_runs(text: &str) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    for (i, c) in text.char_indices().filter(|(_, c)| decimal_digit(*c).is_some()) {
        let end = i + c.len_utf8();
        match runs.last_mut().filter(|run| run.end == i) {
            Some(run) => run.end = end,
            None => runs.push(i..end),
        }
    }
    runs
}

/// The whole year of `at`, from the long date, in the calendar the system uses.
fn year(dates: &DateFormat, at: DateTime) -> Option<String> {
    let long = write_date(dates, at, DateLength::Long);
    number_runs(&long).into_iter().filter_map(|run| long.get(run)).find(|number| number.chars().count() == 4).map(str::to_owned)
}

/// The last two digits of a year of four.
fn two_digits(year: &str) -> Option<&str> {
    let (at, _) = year.char_indices().nth(2)?;
    year.get(at..)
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
    let selected: Vec<u64> = app.ui.analysis.log_selected.items.iter().copied().filter(|id| shown.contains(id)).collect();
    let (some, all) = (!selected.is_empty(), selected.iter().copied().collect::<HashSet<u64>>().len() == shown.len());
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
                (Action::Delete, "trash", tl!("Delete selected measurements"), tl!("Delete selected measurements"), some),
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
        Some(Action::Delete) => super::ask_delete_measurements(app, selected),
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
    let i18n = app.framework.host().i18n().unwrap_or_else(|| &**crate::i18n::framework_i18n());
    let log = &app.session.analysis.log;
    // The column keys are the static ones of `COLUMNS`, which the engine's own column list names.
    let columns: Vec<(&'static str, &'static str)> = analysis_cmds::log_columns(log, &app.session.analysis.data_points)
        .into_iter()
        .filter_map(|c| analysis_cmds::COLUMNS.iter().find(|x| x.0 == c).map(|x| (x.0, x.1)))
        .collect();
    let texts = Cells::new(i18n);
    let rows: Vec<Row> = log
        .iter()
        .map(|r| Row {
            id: r.id,
            number: format!("{:04}", r.number),
            cells: columns.iter().map(|(key, _)| (ColumnKey::new(key), texts.text(key, r.values.get(*key)))).collect(),
        })
        .collect();
    let ids: Vec<u64> = rows.iter().map(|r| r.id).collect();

    buttons(app, ui, &ids);

    let data_points = columns.iter().map(|(key, name)| {
        let spec = ColumnSpec::new(ColumnKey::new(key), tl!(name), ColumnWidth::Content).resizable();
        let spec = if NUMBERS.contains(key) { spec.numeric() } else { spec };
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
