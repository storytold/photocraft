//! #29185: the Clipping Path dialog opens at the document's stored flatness, so OK without a change
//! keeps it.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::pen_dialogs;
use super::tests::dialog_open;
use crate::PhotocraftApp;

/// A document whose saved path "Outline" is its clipping path at `flatness`.
fn app(flatness: f64) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let knots = json!([[100, 100], [300, 100], [200, 250]]);
    app.run("path.set", json!({"name": "Outline", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    app.run("path.clippingPath.set", json!({"name": "Outline", "flatness": flatness})).unwrap();
    app
}

fn draw(ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>) {
    crate::dialogs::run(app, ui);
}

/// Opens the dialog, presses OK without a change and returns the app.
fn confirm(mut app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    pen_dialogs::open(&mut app, "path.clippingPath.set", "Outline");
    assert!(dialog_open(&app), "Clipping Path… opened its dialog");
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 700.0)).with_context(ctx).build_ui_state(draw, app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(!dialog_open(h.state()), "OK closed the dialog");
    h
}

fn flatness(app: &PhotocraftApp) -> Option<f32> {
    app.session.active().unwrap().doc.clipping_path.as_ref().map(|c| c.flatness)
}

#[test]
fn ok_without_a_change_keeps_the_stored_flatness() {
    for value in [0.2, 6.0, 100.0] {
        let h = confirm(app(value));
        assert_eq!(flatness(h.state()), Some(value as f32), "{value}");
    }
}

/// Values the one-decimal field does not take from the document still open at 0.
#[test]
fn a_flatness_the_field_cannot_show_opens_at_zero() {
    for value in [0.1, 1.25] {
        let h = confirm(app(value));
        assert_eq!(flatness(h.state()), Some(0.0), "{value}");
    }
}
