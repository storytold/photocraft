//! #30793: the Measurement Log has one column for every data point enabled in Select Data Points, not only for points
//! some row has a value for. The export writes the same columns; a log with no rows has no columns and no header row.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::analysis_cmds::COLUMNS;
use serde_json::json;

use crate::theme::AppTheme;
use crate::tools::analysis::log_panel;
use crate::{PhotocraftApp, Services};

const RECORD: &str = "image.analysis.recordMeasurements";
type H = Harness<'static, Box<PhotocraftApp>>;

/// An app with a document, a selection, and the factory data points.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 16, "height": 16})).unwrap();
    app.ui.tool = crate::state::Tool::RectMarquee;
    app
}

fn record(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, RECORD, json!({})).unwrap();
}

fn columns(app: &mut PhotocraftApp) -> Vec<String> {
    let log = app.run("measurementLog.list", json!({})).unwrap();
    log["columns"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_owned()).collect()
}

fn panel(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(4000.0, 400.0)).with_step_dt(1.0 / 60.0).build_ui_state(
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
    h.query_all_by_role(Role::ColumnHeader).filter_map(|n| n.accesskit_node().label()).collect()
}

fn csv_header(app: &mut PhotocraftApp) -> Vec<String> {
    let csv = app.run("measurementLog.export", json!({})).unwrap();
    csv["csv"].as_str().unwrap().lines().next().unwrap_or_default().split(',').map(str::to_owned).collect()
}

fn all_names() -> Vec<String> {
    COLUMNS.iter().map(|c| c.1.to_owned()).collect()
}

#[test]
fn with_the_factory_data_points_one_selection_row_has_every_data_point_column() {
    let mut app = app();
    record(&mut app);
    let keys: Vec<&str> = COLUMNS.iter().map(|c| c.0).collect();
    assert_eq!(columns(&mut app), keys, "all 21 data points, Length and Angle included");
    let log = app.run("measurementLog.list", json!({})).unwrap();
    assert!(log["rows"][0]["values"].get("length").is_none(), "their cells are empty: the row holds no value");
}

#[test]
fn the_panel_shows_those_columns_with_empty_cells() {
    let mut app = app();
    record(&mut app);
    let h = panel(app);
    let shown = headers(&h);
    for name in ["Length", "Angle", "Count", "Integrated Density"] {
        assert!(shown.iter().any(|h| h == name), "{name} in {shown:?}");
    }
    // The Histogram column is the panel's own item: it leaves that one out.
    assert!(shown.len() >= COLUMNS.len() - 1, "{shown:?}");
}

#[test]
fn the_export_writes_the_same_columns() {
    let mut app = app();
    record(&mut app);
    assert_eq!(csv_header(&mut app), all_names());
}

/// A point switched off for every source before recording has no column.
#[test]
fn a_data_point_switched_off_before_recording_has_no_column() {
    let mut app = app();
    app.run("image.analysis.selectDataPoints", json!({"ruler": {"angle": false}})).unwrap();
    record(&mut app);
    let cols = columns(&mut app);
    assert!(!cols.iter().any(|c| c == "angle"), "{cols:?}");
    assert!(!csv_header(&mut app).iter().any(|c| c == "Angle"));
    let h = panel(app);
    assert!(!headers(&h).iter().any(|h| h == "Angle"));
}

/// Not changed: an empty log has no columns and the panel draws no header row.
#[test]
fn an_empty_log_has_no_columns_and_no_header_row() {
    let mut app = app();
    assert!(columns(&mut app).is_empty());
    let h = panel(app);
    assert!(headers(&h).is_empty());
}

/// Not measured, so as today: a point switched off after recording keeps its column while a row has a value for it.
#[test]
fn a_point_switched_off_after_recording_keeps_its_column_while_a_row_has_a_value() {
    let mut app = app();
    record(&mut app);
    app.run("image.analysis.selectDataPoints", json!({"selection": {"area": false}})).unwrap();
    let cols = columns(&mut app);
    assert!(cols.iter().any(|c| c == "area"), "{cols:?}");
}
