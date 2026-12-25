//! #30802: recording makes the new row(s) the only selected rows of the Measurement Log; a failed recording keeps the selection.

use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

const RECORD: &str = "image.analysis.recordMeasurements";

fn app_with_ruler() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
    app.ui.tool = Tool::Ruler;
    let ctx = app.ctx().clone();
    (app, ctx)
}

fn ids(app: &PhotocraftApp) -> Vec<u64> {
    app.session.analysis.log.iter().map(|r| r.id).collect()
}

#[test]
fn recording_selects_only_the_new_row() {
    let (mut app, ctx) = app_with_ruler();
    crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).unwrap();
    let first = ids(&app);
    assert_eq!(app.ui.analysis.log_selected.items, first);
    crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).unwrap();
    let all = ids(&app);
    assert_eq!(all.len(), 2);
    assert_eq!(app.ui.analysis.log_selected.items, vec![all[1]], "the older row is no longer selected");
}

#[test]
fn a_failed_recording_keeps_the_selection() {
    let (mut app, ctx) = app_with_ruler();
    crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).unwrap();
    let kept = app.ui.analysis.log_selected.items.clone();
    assert!(!kept.is_empty());
    app.ui.tool = Tool::RectMarquee;
    assert!(crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).is_err());
    assert_eq!(app.ui.analysis.log_selected.items, kept);
}
