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
fn confirm(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 700.0)).with_context(ctx).build_ui_state(draw, app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    reopen(&mut h);
    h
}

/// Opens the dialog again on the running app and presses OK without a change.
fn reopen(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    pen_dialogs::open(h.state_mut(), "path.clippingPath.set", "Outline");
    assert!(dialog_open(h.state()), "Clipping Path… opened its dialog");
    h.run_steps(4);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(!dialog_open(h.state()), "OK closed the dialog");
}

fn flatness(app: &PhotocraftApp) -> Option<f32> {
    app.session.active().unwrap().doc.clipping_path.as_ref().map(|c| c.flatness)
}

#[test]
fn ok_without_a_change_keeps_the_stored_flatness() {
    // The largest value the field takes.
    let h = confirm(app(100.0));
    assert_eq!(flatness(h.state()), Some(100.0));
}

fn set_flatness(app: &mut PhotocraftApp, flatness: f64) {
    app.run("path.clippingPath.set", json!({"name": "Outline", "flatness": flatness})).unwrap();
}

/// The dialog reads the document each time it opens: a later edit and an Undo show up on the next open.
#[test]
fn reopening_follows_an_edit_and_an_undo() {
    let mut h = confirm(app(6.0));
    assert_eq!(flatness(h.state()), Some(6.0));
    set_flatness(h.state_mut(), 3.0);
    reopen(&mut h);
    assert_eq!(flatness(h.state()), Some(3.0), "the edited value");
    set_flatness(h.state_mut(), 9.0);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(flatness(h.state()), Some(3.0), "Undo restored the value");
    reopen(&mut h);
    assert_eq!(flatness(h.state()), Some(3.0), "the value after Undo");
}

/// Another document opens at its own flatness, and the first keeps its own.
#[test]
fn reopening_in_another_document_uses_its_own_flatness() {
    let mut app = app(6.0);
    let knots = json!([[100, 100], [300, 100], [200, 250]]);
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("path.set", json!({"name": "Outline", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    set_flatness(&mut app, 3.0);
    let mut h = confirm(app);
    assert_eq!(flatness(h.state()), Some(3.0), "the second document");
    assert!(h.state_mut().session.set_active(0));
    assert_eq!(flatness(h.state()), Some(6.0), "the first document before the dialog");
    reopen(&mut h);
    assert_eq!(flatness(h.state()), Some(6.0), "the first document");
}

/// A PSD stores flatness as truncated 16.16 fixed point, so a reopened value is a little off its decimal. The
/// field still opens at that decimal.
#[test]
fn a_flatness_read_back_from_a_psd_is_kept() {
    // 0.2, the smallest value the field takes, as import reads it: a little under the minimum.
    let h = confirm(app(13_107.0 / 65536.0));
    assert_eq!(flatness(h.state()), Some(0.2));
}

/// A value exactly one 16.16 step below or above its decimal is still within the step.
#[test]
fn a_flatness_one_psd_step_from_its_decimal_is_kept() {
    for value in [0.5 - 1.0 / 65536.0, 0.5 + 1.0 / 65536.0] {
        let h = confirm(app(value));
        assert_eq!(flatness(h.state()), Some(0.5), "{value}");
    }
}

/// Values the one-decimal field does not take from the document still open at 0.
#[test]
fn a_flatness_the_field_cannot_show_opens_at_zero() {
    let mut h = confirm(app(1.25));
    assert_eq!(flatness(h.state()), Some(0.0), "two decimals");
    set_flatness(h.state_mut(), 0.1);
    reopen(&mut h);
    assert_eq!(flatness(h.state()), Some(0.0), "under the minimum");
}
