//! The Histogram panel keeps the fallback to Entire Image (#30368): with Adjustment Composite chosen, selecting a
//! layer that can't use it sets the source to Entire Image, and selecting the adjustment layer again leaves it there.
//! Not measured (today's behaviour, pinned here): switching to another document and back, and the first start with a
//! stored Adjustment Composite.

use craft::imaging::ui::scopes::ScopeView;
use egui::{Rect, vec2};
use serde_json::json;

use super::histogram_panel::{self, HistSourceChoice};
use crate::PhotocraftApp;

/// A white Background, an Invert adjustment layer and a pixel layer above it (selected).
fn app_with_invert() -> (Box<PhotocraftApp>, u64, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let invert = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("layer.new.layer", json!({})).unwrap();
    let pixel = app.session.active().unwrap().active_layer.unwrap().0;
    // Compact View always counts the entire image (until #30369), so the larger view shows the source.
    app.ui.histogram.settings.view = ScopeView::Expanded;
    (app, invert, pixel)
}

fn frame(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    ctx.begin_pass(Default::default());
    let mut ui = egui::Ui::new(
        ctx.clone(),
        egui::Id::unique("hist-fallback"),
        egui::UiBuilder::new().max_rect(Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 900.0))),
    );
    histogram_panel::show(app, &mut ui);
    ctx.end_pass().textures_delta.clear();
}

fn select(app: &mut PhotocraftApp, layer: u64) {
    app.run("layer.select", json!({"layer": layer})).unwrap();
    frame(app);
}

fn stored(app: &PhotocraftApp) -> &str {
    &app.ui.histogram.settings.source
}

fn shown(app: &PhotocraftApp) -> String {
    histogram_panel::inspect(app)["source"].as_str().unwrap().to_owned()
}

#[test]
fn a_layer_that_cannot_use_adjustment_composite_sets_entire_image_and_it_stays() {
    let (mut app, invert, pixel) = app_with_invert();
    select(&mut app, invert);
    app.ui.histogram.settings.source = HistSourceChoice::AdjustmentComposite.key().into();
    frame(&mut app);
    assert_eq!(shown(&app), "adjustmentComposite");
    select(&mut app, pixel);
    assert_eq!(stored(&app), "entireImage");
    select(&mut app, invert);
    assert_eq!(stored(&app), "entireImage", "the adjustment layer doesn't bring Adjustment Composite back");
    assert_eq!(shown(&app), "entireImage");
}

#[test]
fn the_fallback_is_saved_with_the_panel_options() {
    let (mut app, invert, pixel) = app_with_invert();
    select(&mut app, invert);
    app.ui.histogram.settings.source = HistSourceChoice::AdjustmentComposite.key().into();
    frame(&mut app);
    select(&mut app, pixel);
    assert_eq!(app.session.prefs().dialogs.get("histogramPanel").unwrap()["source"], "entireImage");
}

#[test]
fn selected_layer_stays_chosen_when_another_pixel_layer_is_selected() {
    let (mut app, _invert, pixel) = app_with_invert();
    app.ui.histogram.settings.source = HistSourceChoice::SelectedLayer.key().into();
    frame(&mut app);
    let background = app.session.active().unwrap().doc.layers[0].id.0;
    select(&mut app, background);
    assert_eq!(stored(&app), "selectedLayer");
    select(&mut app, pixel);
    assert_eq!(stored(&app), "selectedLayer");
    assert_eq!(shown(&app), "selectedLayer");
}

#[test]
fn switching_to_another_document_and_back_keeps_adjustment_composite() {
    let (mut app, invert, _pixel) = app_with_invert();
    select(&mut app, invert);
    app.ui.histogram.settings.source = HistSourceChoice::AdjustmentComposite.key().into();
    frame(&mut app);
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    frame(&mut app);
    assert!(app.session.set_active(0));
    frame(&mut app);
    assert_eq!(app.session.active().unwrap().active_layer.unwrap().0, invert);
    assert_eq!(stored(&app), "adjustmentComposite");
    assert_eq!(shown(&app), "adjustmentComposite");
}

#[test]
fn reopening_a_closed_document_with_the_same_id_is_not_a_layer_change() {
    let (mut app, invert, _pixel) = app_with_invert();
    select(&mut app, invert);
    app.ui.histogram.settings.source = HistSourceChoice::AdjustmentComposite.key().into();
    frame(&mut app);
    let reopened = (*app.session.active().unwrap().doc).clone();
    assert!(app.session.close_and_release(0));
    frame(&mut app); // no document open
    app.session.add_document(reopened, None);
    assert_eq!(app.session.active().unwrap().active_layer, app.session.active().unwrap().doc.top_layer());
    assert_ne!(app.session.active().unwrap().active_layer.unwrap().0, invert);
    frame(&mut app);
    assert_eq!(stored(&app), "adjustmentComposite", "the reopened document's first frame isn't a layer change");
    assert_eq!(shown(&app), "entireImage");
    select(&mut app, invert);
    assert_eq!(shown(&app), "adjustmentComposite");
}

#[test]
fn reopening_while_the_panel_was_not_drawn_is_not_a_layer_change() {
    let (mut app, invert, _pixel) = app_with_invert();
    select(&mut app, invert);
    app.ui.histogram.settings.source = HistSourceChoice::AdjustmentComposite.key().into();
    frame(&mut app);
    let reopened = (*app.session.active().unwrap().doc).clone();
    // Closed and reopened with the same id between two drawn frames: no frame sees the empty session.
    assert!(app.session.close_and_release(0));
    app.session.add_document(reopened, None);
    assert_ne!(app.session.active().unwrap().active_layer.unwrap().0, invert);
    frame(&mut app);
    assert_eq!(stored(&app), "adjustmentComposite");
    assert_eq!(shown(&app), "entireImage");
    select(&mut app, invert);
    assert_eq!(shown(&app), "adjustmentComposite");
}

#[test]
fn reopening_beside_another_open_document_is_not_a_layer_change() {
    let (mut app, invert, _pixel) = app_with_invert();
    select(&mut app, invert);
    app.ui.histogram.settings.source = HistSourceChoice::AdjustmentComposite.key().into();
    frame(&mut app);
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    assert!(app.session.set_active(0));
    let reopened = (*app.session.active().unwrap().doc).clone();
    assert!(app.session.close_and_release(0));
    app.session.add_document(reopened, None);
    frame(&mut app);
    assert_eq!(stored(&app), "adjustmentComposite");
}

#[test]
fn a_stored_adjustment_composite_at_first_start_is_kept_until_an_adjustment_layer_is_selected() {
    let (mut app, invert, _pixel) = app_with_invert();
    app.ui.histogram.settings.source = HistSourceChoice::AdjustmentComposite.key().into();
    frame(&mut app); // first frame, the pixel layer is selected
    assert_eq!(stored(&app), "adjustmentComposite");
    assert_eq!(shown(&app), "entireImage");
    select(&mut app, invert);
    assert_eq!(shown(&app), "adjustmentComposite");
    assert_eq!(stored(&app), "adjustmentComposite");
}
