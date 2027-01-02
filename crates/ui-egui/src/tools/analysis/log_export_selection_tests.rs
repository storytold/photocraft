//! #30810: exporting the Measurement Log's selection writes the selected rows, and nothing at all while none is selected.

use std::sync::{Arc, Mutex};

use craft::host::{Picked, ScriptedFiles};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::{export_log, log_panel};
use crate::app::framework::BuildApp;
use crate::theme::AppTheme;
use crate::{PhotocraftApp, Services};

/// The text files the stubbed writer was given.
type Written = Arc<Mutex<Vec<String>>>;

/// An app whose log has the rows "Ruler 1" to "Ruler 3", its save dialogs and the files it writes.
fn app() -> (Box<PhotocraftApp>, Arc<ScriptedFiles>, Written) {
    let files = Arc::new(ScriptedFiles::answering([Picked::Paths(vec!["Measurements.txt".into()])]));
    let written = Written::default();
    let sink = Arc::clone(&written);
    let write: crate::services::WriteFn = Box::new(move |_, bytes| {
        let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        sink.lock().unwrap().push(String::from_utf16(&units).unwrap());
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
    (app, files, written)
}

fn ids(app: &PhotocraftApp) -> Vec<u64> {
    app.session.analysis.log.iter().map(|row| row.id).collect()
}

#[test]
fn the_button_writes_exactly_the_selected_rows() {
    let (mut app, files, written) = app();
    let all = ids(&app);
    app.ui.analysis.log_selected = craft::behavior::Selection::new(vec![all[0], all[2]], Some(all[2]), Some(all[0]));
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
    h.get_by_role_and_label(Role::Button, "Export selected measurements").click();
    h.run_steps(4);
    h.state_mut().poll_file_dialog();
    let texts = written.lock().unwrap().clone();
    assert_eq!((files.requests().len(), texts.len()), (1, 1));
    assert_eq!(texts[0].lines().count(), 3, "the header and two rows: {}", texts[0]);
    assert!(texts[0].contains("Ruler 1") && texts[0].contains("Ruler 3") && !texts[0].contains("Ruler 2"), "{}", texts[0]);
}

/// What every caller gets, the panel's button and its menus: no rows, or only rows that are gone, ask for no file.
#[test]
fn no_row_to_export_opens_no_dialog_and_writes_no_file() {
    let (mut app, files, written) = app();
    let gone = ids(&app)[0];
    app.run("measurementLog.delete", json!({"rows": [gone]})).unwrap();
    for rows in [vec![], vec![gone]] {
        assert_eq!(export_log(&mut app, Some(rows.clone())).unwrap(), json!({"rows": 0}), "{rows:?}");
        app.poll_file_dialog();
        assert!(files.requests().is_empty() && written.lock().unwrap().is_empty(), "{rows:?}");
    }
    assert_eq!(app.run("measurementLog.export", json!({})).unwrap()["rows"], 2, "without `rows` automation gets the whole log");
    export_log(&mut app, None).unwrap();
    assert_eq!(files.requests().len(), 1, "the whole log still asks for a file");
}
