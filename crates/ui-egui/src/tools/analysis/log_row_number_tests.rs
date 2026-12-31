//! #30792: the first column of the Measurement Log shows each row's number, which stays with the row.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::theme::AppTheme;
use crate::tools::analysis::log_panel;
use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

fn panel() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("image.analysis.selectDataPoints", json!({"ruler": ["label", "length"], "count": ["label", "count"]})).unwrap();
    app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
    app.run("count.add", json!({"x": 20, "y": 30})).unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(700.0, 400.0)).with_step_dt(1.0 / 60.0).build_ui_state(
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

fn record(h: &mut H, source: &str) {
    h.state_mut().run("image.analysis.recordMeasurements", json!({"source": source})).unwrap();
}

fn delete(h: &mut H, at: usize) {
    let id = h.state().session.analysis.log[at].id;
    h.state_mut().run("measurementLog.delete", json!({"rows": [id]})).unwrap();
}

/// The texts of the first column, from top to bottom, with the label beside each.
fn shown(h: &mut H) -> Vec<(String, String)> {
    h.run_steps(4);
    let mut cells: Vec<_> = h.query_all_by_role(Role::Cell).filter_map(|n| Some((n.rect().min, n.accesskit_node().label()?))).collect();
    cells.sort_by(|(a, _), (b, _)| (a.y, a.x).partial_cmp(&(b.y, b.x)).unwrap());
    let rows = cells.chunk_by(|(a, _), (b, _)| a.y == b.y);
    rows.map(|row| (row[0].1.clone(), row[1].1.clone())).collect()
}

fn row(number: &str, label: &str) -> (String, String) {
    (number.to_owned(), label.to_owned())
}

#[test]
fn a_number_stays_with_its_row_and_an_emptied_log_starts_again() {
    let mut h = panel();
    for source in ["ruler", "count", "ruler", "ruler", "count"] {
        record(&mut h, source);
    }
    delete(&mut h, 2);
    record(&mut h, "count");
    let gap = [row("0001", "Ruler 1"), row("0002", "Count 1"), row("0004", "Ruler 3"), row("0005", "Count 2"), row("0006", "Count 3")];
    assert_eq!(shown(&mut h), gap);

    let ids: Vec<u64> = h.state().session.analysis.log.iter().map(|row| row.id).collect();
    while !h.state().session.analysis.log.is_empty() {
        delete(&mut h, 0);
    }
    record(&mut h, "ruler");
    // The label counter goes on, and the id is a new one.
    assert_eq!(shown(&mut h), [row("0001", "Ruler 4")]);
    assert!(!ids.contains(&h.state().session.analysis.log[0].id));
}

#[test]
fn the_column_has_no_header_text_and_is_not_exported() {
    let mut h = panel();
    record(&mut h, "ruler");
    h.run_steps(4);
    let named = h.query_all_by_role(Role::ColumnHeader).filter_map(|n| n.accesskit_node().label()).filter(|name| !name.is_empty()).count();
    let columns = photocraft_engine::analysis_cmds::log_columns(&h.state().session.analysis.log, &h.state().session.analysis.data_points);
    assert_eq!(named, columns.len());
    let csv = h.state_mut().run("measurementLog.export", json!({})).unwrap()["csv"].as_str().unwrap().to_owned();
    // As many fields as measured columns in the header and in the row: the number is not among them. No field here holds a comma.
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines.iter().map(|line| line.split(',').count()).collect::<Vec<_>>(), [columns.len(); 2], "{csv}");
}
