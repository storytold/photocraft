//! #30794: the Measurement Log shows a Histogram column between Integrated Density and Length. A row that recorded a
//! histogram has a check mark in it with an accessible text; ruler and count rows have an empty cell.

use egui::accesskit::Role;
use egui::{Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::theme::AppTheme;
use crate::tools::analysis::log_panel;
use crate::{PhotocraftApp, Services};

const RECORD: &str = "image.analysis.recordMeasurements";
type H = Harness<'static, Box<PhotocraftApp>>;

/// A document with a selection, a ruler line and Count markers; `histogram` says whether the selection's data points
/// include the Histogram.
fn app(histogram: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    let mut selection = vec!["label", "source", "grayMean", "integratedDensity"];
    if histogram {
        selection.push("histogram");
    }
    app.run("image.analysis.selectDataPoints", json!({"selection": selection, "ruler": ["label", "source", "length"], "count": ["label", "source", "count"]}))
        .unwrap();
    app
}

fn record(app: &mut PhotocraftApp, source: &str) {
    let ctx = app.ctx().clone();
    match source {
        "selection" => {
            app.run("select.rect", json!({"x": 10, "y": 10, "width": 16, "height": 16})).unwrap();
            app.ui.tool = crate::state::Tool::RectMarquee;
        }
        "ruler" => {
            app.run("select.deselect", json!({})).unwrap();
            app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
            app.ui.tool = crate::state::Tool::Ruler;
        }
        _ => {
            for x in [20, 40, 60] {
                app.run("count.add", json!({"x": x, "y": 30})).unwrap();
            }
            app.ui.tool = crate::state::Tool::Count;
        }
    }
    crate::menus::invoke(app, &ctx, RECORD, json!({})).unwrap();
}

fn panel(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1800.0, 400.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                log_panel::body(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, AppTheme::pro());
    h.run_steps(4);
    h
}

fn headers(h: &H) -> Vec<String> {
    let mut found: Vec<(f32, String)> = h.query_all_by_role(Role::ColumnHeader).filter_map(|n| Some((n.rect().min.x, n.accesskit_node().label()?))).collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, label)| label).collect()
}

/// Every cell that reads as a check mark: where it is and its accessible description.
fn check_marks(h: &H) -> Vec<(Rect, Option<String>)> {
    h.query_all_by_role(Role::Cell)
        .filter(|n| n.accesskit_node().label().as_deref() == Some("\u{2713}"))
        .map(|n| (n.rect(), n.accesskit_node().description()))
        .collect()
}

/// Asserts that `mark` is in the Histogram column, on the selection's row (the one whose Source reads "Selection").
fn assert_on_the_selection_rows_histogram(h: &H, mark: Rect) {
    let column = h.query_all_by_role(Role::ColumnHeader).find(|n| n.accesskit_node().label().as_deref() == Some("Histogram")).unwrap().rect();
    let row = h.query_all_by_role(Role::Cell).find(|n| n.accesskit_node().label().as_deref() == Some("Selection")).unwrap().rect();
    assert!(column.x_range().contains(mark.center().x), "mark {mark:?} outside the Histogram column {column:?}");
    assert!(row.y_range().contains(mark.center().y), "mark {mark:?} off the selection row {row:?}");
}

#[test]
fn the_histogram_column_sits_between_integrated_density_and_length() {
    let mut app = app(true);
    record(&mut app, "selection");
    record(&mut app, "ruler");
    let h = panel(app);
    let heads = headers(&h);
    let at = |name: &str| heads.iter().position(|h| h == name).unwrap_or_else(|| panic!("no {name} header in {heads:?}"));
    assert_eq!(at("Histogram"), at("Integrated Density") + 1, "{heads:?}");
    assert_eq!(at("Length"), at("Histogram") + 1, "{heads:?}");
}

#[test]
fn only_the_selection_row_has_a_check_mark_with_an_accessible_text() {
    let mut app = app(true);
    record(&mut app, "selection");
    record(&mut app, "ruler");
    record(&mut app, "count");
    let h = panel(app);
    let marks = check_marks(&h);
    let [(mark, description)] = marks.as_slice() else { panic!("one check mark, for the selection row: {marks:?}") };
    assert_eq!(description.as_deref(), Some("Has a histogram"));
    assert_on_the_selection_rows_histogram(&h, *mark);
}

/// A document named "✓" puts the same text in the Document cells, which say nothing about a histogram.
#[test]
fn a_document_named_like_the_check_mark_has_no_histogram_description() {
    let mut app = app(true);
    app.run("file.new", json!({"name": "\u{2713}", "width": 160, "height": 120})).unwrap();
    app.run("image.analysis.selectDataPoints", json!({"selection": ["document", "source", "histogram"], "ruler": ["document", "source", "length"]})).unwrap();
    record(&mut app, "selection");
    record(&mut app, "ruler");
    let h = panel(app);
    let marks = check_marks(&h);
    assert_eq!(marks.len(), 3, "two Document cells and one Histogram cell: {marks:?}");
    let described: Vec<_> = marks.iter().filter(|(_, description)| description.is_some()).collect();
    let [(mark, _)] = described.as_slice() else { panic!("one described check mark: {marks:?}") };
    assert_on_the_selection_rows_histogram(&h, *mark);
}

/// Not measured: today's behaviour. With the Histogram data point off no row recorded one, so the log has no column.
#[test]
fn without_the_histogram_data_point_there_is_no_column_and_no_check_mark() {
    let mut app = app(false);
    record(&mut app, "selection");
    record(&mut app, "ruler");
    let h = panel(app);
    assert!(!headers(&h).iter().any(|h| h == "Histogram"));
    assert!(check_marks(&h).is_empty());
}

/// Not measured: today's behaviour. The panel only shows the histogram; the engine's log and CSV are the same.
#[test]
fn the_logged_histogram_stays_in_the_log_rows() {
    let mut app = app(true);
    record(&mut app, "selection");
    let log = app.run("measurementLog.list", json!({})).unwrap();
    assert!(log["rows"][0]["values"]["histogram"].as_array().is_some_and(|c| !c.is_empty()), "{log}");
    assert!(log["columns"].as_array().unwrap().iter().any(|c| c == "histogram"), "{log}");
}
