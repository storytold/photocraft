//! Bitmap documents have no histogram: the panel shows an empty plot with the Channel and Source
//! fields disabled and blank, and `ui.inspect` reports no statistics.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::*;
use crate::PhotocraftApp;

type Panel = Harness<'static, Box<PhotocraftApp>>;

fn panel() -> Panel {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(320.0, 400.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            app.frame += 1;
            show(app, ui);
        }, app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn run(h: &mut Panel, id: &str, params: Value) {
    h.state_mut().session.execute(id, params).unwrap();
    h.run_steps(4);
}

/// Waits, bounded, for the histogram counted for the active document's exact mode and
/// revision, and returns its `ui.inspect` report. A cached entry from an earlier mode or
/// revision reports `current == false` and a different `revision`, so it cannot satisfy
/// this: the caller must see the recount land before asserting any statistics.
fn current_report(h: &mut Panel, mode: ColorMode) -> Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        h.run_steps(2);
        let app = h.state();
        let active = app.session.active().unwrap();
        assert_eq!(active.doc.mode, mode, "the document mode changed under the wait");
        let reported = inspect(app);
        if app.hist_job.is_none()
            && reported["current"] == true
            && reported["revision"] == json!(active.revision)
            && reported["stats"].is_object()
        {
            return reported;
        }
        assert!(std::time::Instant::now() < deadline, "no current histogram for {mode:?} at revision {}: {reported}", active.revision);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// A 200x100 Bitmap document, half black and half white.
fn bitmap_document(h: &mut Panel) {
    run(h, "file.new", json!({"width": 200, "height": 100, "mode": "grayscale", "background": "white"}));
    run(h, "select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 100}));
    run(h, "edit.fill", json!({"color": "#000000"}));
    run(h, "select.deselect", json!({}));
    run(h, "image.mode.bitmap", json!({"method": "threshold"}));
}

#[test]
fn bitmap_shows_an_empty_histogram_and_no_statistics() {
    let mut h = panel();
    h.state_mut().ui.histogram.settings.view = craft::imaging::ui::scopes::ScopeView::Expanded;
    bitmap_document(&mut h);
    h.run_steps(8);
    let app = h.state();
    assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Bitmap);
    let reported = inspect(app);
    assert_eq!(reported["channels"], json!([]), "no channel is offered for a Bitmap document");
    assert_eq!(reported["sourceShown"], json!(true), "the disabled Source field is shown in Expanded view for a single-layer Bitmap document");
    assert_eq!(reported["stats"], Value::Null, "ui.inspect reports no statistics for a Bitmap document");
    let fields: Vec<_> = h.get_all_by_role(Role::TextInput).collect();
    assert_eq!(fields.len(), 2, "Channel and Source fields, and nothing else editable");
    let field_ids: Vec<_> = fields.iter().map(|field| field.accesskit_node().id()).collect();
    assert_ne!(field_ids[0], field_ids[1], "Channel and Source placeholders must not share a widget id");
    for field in &fields {
        assert!(field.accesskit_node().is_disabled(), "the field is disabled");
        assert_eq!(field.accesskit_node().value().as_deref(), Some(""), "the field is blank");
    }
    assert!(h.query_all_by_label("∅").next().is_some(), "the empty plot shows the empty-set symbol");
}

#[test]
fn bitmap_compact_view_omits_the_source_field() {
    let mut h = panel();
    h.state_mut().ui.histogram.settings.view = craft::imaging::ui::scopes::ScopeView::Compact;
    bitmap_document(&mut h);
    h.run_steps(8);
    let app = h.state();
    assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Bitmap);
    assert_eq!(inspect(app)["sourceShown"], json!(false), "Compact view shows no Source field for a Bitmap document");
    let fields: Vec<_> = h.get_all_by_role(Role::TextInput).collect();
    assert_eq!(fields.len(), 1, "only the disabled Channel field in Compact view");
    assert!(fields[0].accesskit_node().is_disabled(), "the Channel field is disabled");
    assert_eq!(fields[0].accesskit_node().value().as_deref(), Some(""), "the Channel field is blank");
}

#[test]
fn converting_to_grayscale_restores_the_histogram() {
    let mut h = panel();
    h.state_mut().ui.histogram.settings.view = craft::imaging::ui::scopes::ScopeView::Expanded;
    bitmap_document(&mut h);
    run(&mut h, "image.mode.grayscale", json!({}));
    let reported = current_report(&mut h, ColorMode::Grayscale);
    assert_eq!(reported["channels"], json!(["composite"]));
    assert_eq!(reported["stats"]["pixels"], 20000);
    assert!(reported["stats"]["mean"].as_f64().unwrap() > 120.0);
}

#[test]
fn duotone_keeps_its_histogram() {
    let mut h = panel();
    run(&mut h, "file.new", json!({"width": 20, "height": 10, "mode": "grayscale", "background": "white"}));
    run(&mut h, "image.mode.duotone", json!({}));
    let reported = current_report(&mut h, ColorMode::Duotone);
    assert_eq!(reported["channels"], json!(["composite"]));
    assert!(reported["stats"].is_object());
}
