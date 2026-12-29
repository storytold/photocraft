//! #30810: the Measurement Log's Export button writes the selected rows, and nothing at all while none is selected.

use std::sync::{Arc, Mutex};

use craft::host::{Picked, ScriptedFiles};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::log_panel;
use crate::app::framework::BuildApp;
use crate::theme::AppTheme;
use crate::{PhotocraftApp, Services};

/// Clicks Export with the rows `selected` of three: the save dialogs asked for, and the text of the files written.
fn export(selected: &[usize]) -> (usize, Vec<String>) {
    let files = Arc::new(ScriptedFiles::answering([Picked::Paths(vec!["Measurements.csv".into()])]));
    let written: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = Arc::clone(&written);
    let write: crate::services::WriteFn = Box::new(move |_, bytes| {
        sink.lock().unwrap().push(String::from_utf8(bytes.to_vec()).unwrap());
        Ok(())
    });
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services { files: Some(files.clone()), write: Some(write), ..Default::default() });
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("image.analysis.selectDataPoints", json!({"ruler": ["label", "length"]})).unwrap();
    app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
    app.ui.tool = crate::state::Tool::Ruler;
    let ctx = app.ctx().clone();
    for _ in 0..3 {
        crate::menus::invoke(&mut app, &ctx, "image.analysis.recordMeasurements", json!({})).unwrap();
    }
    let ids: Vec<u64> = selected.iter().map(|&row| app.session.analysis.log[row].id).collect();
    app.ui.analysis.log_selected = craft::behavior::Selection::new(ids.clone(), ids.last().copied(), ids.first().copied());

    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(900.0, 400.0)).with_step_dt(1.0 / 60.0).build_app(
        |ui: &mut egui::Ui, app: &mut PhotocraftApp| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                log_panel::body(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, AppTheme::pro());
    h.run_steps(4);
    h.get_by_role_and_label(Role::Button, "Export selected measurements (CSV)").click();
    h.run_steps(4);
    h.state_mut().poll_file_dialog();
    h.run_steps(2);
    let whole = h.state_mut().run("measurementLog.export", json!({})).unwrap();
    assert_eq!(whole["rows"], 3, "automation still gets the whole log without `rows`");
    let texts = written.lock().unwrap().clone();
    (files.requests().len(), texts)
}

#[test]
fn export_writes_the_selected_rows_and_nothing_without_a_selection() {
    assert_eq!(export(&[]), (0, vec![]), "no row selected");
    let (dialogs, texts) = export(&[0, 2]);
    assert_eq!((dialogs, texts.len()), (1, 1));
    assert_eq!(texts[0].lines().count(), 3, "the header and two rows: {}", texts[0]);
    assert!(texts[0].contains("Ruler 1") && texts[0].contains("Ruler 3") && !texts[0].contains("Ruler 2"), "{}", texts[0]);
}
