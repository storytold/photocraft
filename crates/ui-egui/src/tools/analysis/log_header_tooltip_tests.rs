//! #30796: every data point header of the Measurement Log has a tooltip: the column's name, a dash and a sentence. It is
//! also the header's accessible description.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::theme::AppTheme;
use crate::tools::analysis::log_panel;
use crate::{PhotocraftApp, Services};

const RECORD: &str = "image.analysis.recordMeasurements";
type H = Harness<'static, Box<PhotocraftApp>>;

const SELECTION: [&str; 19] = [
    "label",
    "dateTime",
    "document",
    "source",
    "scale",
    "scaleUnits",
    "scaleFactor",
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
    "histogram",
    "count",
];

/// An app whose log has a selection, a ruler and a count row, with every data point of each source enabled, so the log
/// has all 21 columns.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    let ruler = ["label", "dateTime", "document", "source", "scale", "scaleUnits", "scaleFactor", "length", "angle"];
    let count = ["label", "dateTime", "document", "source", "scale", "scaleUnits", "scaleFactor", "count"];
    app.run("image.analysis.selectDataPoints", json!({"selection": &SELECTION[..18], "ruler": ruler, "count": count})).unwrap();
    let ctx = app.ctx().clone();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 16, "height": 16})).unwrap();
    app.ui.tool = crate::state::Tool::RectMarquee;
    crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
    app.ui.tool = crate::state::Tool::Ruler;
    crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).unwrap();
    for x in [20, 40, 60] {
        app.run("count.add", json!({"x": x, "y": 30})).unwrap();
    }
    app.ui.tool = crate::state::Tool::Count;
    crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).unwrap();
    app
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

/// The headers as (name, accessible description).
fn headers(h: &H) -> Vec<(String, Option<String>)> {
    h.query_all_by_role(Role::ColumnHeader).filter_map(|n| Some((n.accesskit_node().label()?, n.accesskit_node().description()))).collect()
}

/// Asserts that `tip` reads `name – sentence`.
fn check(name: &str, tip: Option<&str>) {
    let tip = tip.unwrap_or_else(|| panic!("{name} has no tooltip"));
    let sentence = tip.strip_prefix(&format!("{name} \u{2013} ")).unwrap_or_else(|| panic!("{tip:?} is not `{name} \u{2013} …`"));
    assert!(sentence.split_whitespace().count() >= 3, "{tip:?} says what the column holds");
}

/// Every header the panel shows has its tooltip as the accessible description. (The Histogram column is the panel's
/// to show or not: see `column_tip_covers_every_column`.)
#[test]
fn every_shown_header_has_a_tooltip_with_its_name_and_a_description() {
    let h = panel(app());
    let found = headers(&h);
    assert!(found.len() >= photocraft_engine::analysis_cmds::COLUMNS.len() - 1, "the log's columns are shown: {found:?}");
    for (name, tip) in &found {
        check(name, tip.as_deref());
    }
}

#[test]
fn the_shown_tooltips_differ_per_column() {
    let h = panel(app());
    let found = headers(&h);
    assert!(found.len() >= photocraft_engine::analysis_cmds::COLUMNS.len() - 1, "the log's columns are shown: {found:?}");
    let mut tips: Vec<String> = found.iter().filter_map(|(_, tip)| tip.clone()).collect();
    tips.sort();
    tips.dedup();
    assert_eq!(tips.len(), found.len());
}

/// Each of the 21 data points has its own tooltip text, the Histogram's included.
#[test]
fn column_tip_covers_every_column() {
    let mut seen = Vec::new();
    for (key, name) in photocraft_engine::analysis_cmds::COLUMNS {
        let tip = log_panel::column_tip(key);
        check(name, tip.as_deref());
        seen.push(tip);
    }
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), photocraft_engine::analysis_cmds::COLUMNS.len());
}

/// A protractor's summary row holds the angle between its two lines, not a direction, so the Angle tip names both.
#[test]
fn the_angle_tip_covers_the_protractor_s_angle_in_degrees() {
    let tip = log_panel::column_tip("angle").unwrap_or_default();
    assert!(tip.contains("direction") && tip.contains("protractor") && tip.contains("degrees"), "{tip:?}");
}

/// Count, Length and Scale Factor say what the cells hold for every source: ruler lines and count markers too, the
/// protractor's summed lines, and the ratio's direction.
#[test]
fn the_count_length_and_scale_factor_tips_say_what_the_cells_hold() {
    let tip = |key| log_panel::column_tip(key).unwrap_or_default();
    let count = tip("count");
    assert!(count.contains("features") && count.contains("ruler") && count.contains("count markers"), "{count:?}");
    let length = tip("length");
    assert!(length.contains("protractor") && length.contains("sum") && length.contains("scale units"), "{length:?}");
    let factor = tip("scaleFactor");
    assert!(factor.contains("pixels per scale unit"), "{factor:?}");
}

/// Not measured: a log with fewer columns shows just those headers, in the engine's order, as today.
#[test]
fn a_log_with_fewer_columns_shows_just_those_headers() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("image.analysis.selectDataPoints", json!({"selection": [], "ruler": ["label", "length"], "count": []})).unwrap();
    let ctx = app.ctx().clone();
    app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
    app.ui.tool = crate::state::Tool::Ruler;
    crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).unwrap();
    let h = panel(app);
    let found = headers(&h);
    let names: Vec<&str> = found.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["Label", "Length"]);
}
