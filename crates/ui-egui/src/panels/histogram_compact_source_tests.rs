//! Compact View keeps the Source chosen in the larger views (#30369), and the Channel, with no Source menu.

use craft::imaging::ui::scopes::ScopeView;
use egui::{Rect, vec2};
use serde_json::{Value, json};

use super::histogram_panel::{self, HistSourceChoice};
use crate::PhotocraftApp;

/// A white Background, an Invert adjustment layer, and a red pixel layer above it (selected).
fn app_with_invert_and_red() -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let invert = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 32})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    (app, invert)
}

fn frame(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    ctx.begin_pass(Default::default());
    let mut ui = egui::Ui::new(
        ctx.clone(),
        egui::Id::unique("hist-compact"),
        egui::UiBuilder::new().max_rect(Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 900.0))),
    );
    histogram_panel::show(app, &mut ui);
    ctx.end_pass().textures_delta.clear();
}

/// Frames until the shown histogram is the one the panel wants (the throttle skipped).
fn settle(app: &mut PhotocraftApp) {
    let t0 = std::time::Instant::now();
    loop {
        for e in [app.doc_hist.as_mut(), app.doc_hist_preview.as_mut()].into_iter().flatten() {
            e.at = -1e12;
        }
        frame(app);
        if app.hist_job.is_none() && histogram_panel::inspect(app)["current"] == true {
            return;
        }
        assert!(t0.elapsed() < std::time::Duration::from_secs(60), "the histogram never settled");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

fn set(app: &mut PhotocraftApp, view: ScopeView, source: HistSourceChoice, channel: &str) -> Value {
    app.ui.histogram.settings.view = view;
    app.ui.histogram.settings.source = source.key().into();
    app.ui.histogram.settings.channel = channel.into();
    settle(app);
    histogram_panel::inspect(app)
}

#[test]
fn compact_view_shows_the_selected_layer_like_expanded_view() {
    let (mut app, _) = app_with_invert_and_red();
    let expanded = set(&mut app, ScopeView::Expanded, HistSourceChoice::SelectedLayer, "luminosity");
    let compact = set(&mut app, ScopeView::Compact, HistSourceChoice::SelectedLayer, "luminosity");
    assert_eq!(compact["source"], "selectedLayer");
    assert_eq!(compact["stats"], expanded["stats"]);
    assert_ne!(
        compact["stats"]["mean"],
        set(&mut app, ScopeView::Compact, HistSourceChoice::EntireImage, "luminosity")["stats"]["mean"],
        "the layer alone differs from the image"
    );
}

#[test]
fn compact_view_keeps_the_channel_and_the_source_together() {
    let (mut app, _) = app_with_invert_and_red();
    let expanded = set(&mut app, ScopeView::Expanded, HistSourceChoice::SelectedLayer, "red");
    let compact = set(&mut app, ScopeView::Compact, HistSourceChoice::SelectedLayer, "red");
    assert_eq!(compact["channel"], "red");
    assert_eq!(compact["stats"], expanded["stats"]);
}

#[test]
fn compact_view_with_entire_image_is_unchanged() {
    let (mut app, _) = app_with_invert_and_red();
    let expanded = set(&mut app, ScopeView::Expanded, HistSourceChoice::EntireImage, "composite");
    let compact = set(&mut app, ScopeView::Compact, HistSourceChoice::EntireImage, "composite");
    assert_eq!(compact["source"], "entireImage");
    assert_eq!(compact["stats"], expanded["stats"]);
}

#[test]
fn compact_view_shows_no_source_menu() {
    let (mut app, _) = app_with_invert_and_red();
    assert_eq!(set(&mut app, ScopeView::Compact, HistSourceChoice::SelectedLayer, "composite")["sourceShown"], false);
    assert_eq!(set(&mut app, ScopeView::Expanded, HistSourceChoice::SelectedLayer, "composite")["sourceShown"], true);
}

#[test]
fn compact_view_counts_the_adjustment_composite_only_where_it_applies() {
    let (mut app, invert) = app_with_invert_and_red();
    let pixel_selected = set(&mut app, ScopeView::Compact, HistSourceChoice::AdjustmentComposite, "composite");
    assert_eq!(pixel_selected["source"], "entireImage", "a pixel layer can't use Adjustment Composite");
    app.run("layer.select", json!({"layer": invert})).unwrap();
    settle(&mut app);
    let compact = histogram_panel::inspect(&app);
    assert_eq!(compact["source"], "adjustmentComposite");
    let expanded = set(&mut app, ScopeView::Expanded, HistSourceChoice::AdjustmentComposite, "composite");
    assert_eq!(compact["stats"], expanded["stats"]);
}
