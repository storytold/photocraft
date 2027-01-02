use craft::imaging::scopes::histogram_statistics;
use egui::{Rect, vec2};
use photocraft_color::ColorMode;
use photocraft_doc::adjust::ToneSpace;
use serde_json::json;

use super::histogram_panel::{self, HistChannel, bins, channel_level, channel_options, color_channels};
use crate::PhotocraftApp;
use crate::tone::{self, HistScope};

fn frame(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    ctx.begin_pass(Default::default());
    let mut ui =
        egui::Ui::new(ctx.clone(), egui::Id::unique("hist-lab"), egui::UiBuilder::new().max_rect(Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 900.0))));
    histogram_panel::show(app, &mut ui);
    ctx.end_pass().textures_delta.clear();
}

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

/// The test document from #30365: 200 x 100 px RGB 8-bit converted to Lab (after flattening the
/// two halves grey 64 / grey 192, a 50 x 50 red square, and an Invert adjustment layer).
fn rgb_test_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#404040"})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 0, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#c0c0c0"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 50, "height": 50})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    app.run("layer.flattenImage", json!({})).unwrap();
    app
}

fn lab_test_app() -> Box<PhotocraftApp> {
    let mut app = rgb_test_app();
    app.run("image.mode.lab", json!({})).unwrap();
    app
}

#[test]
fn lab_histogram_offers_composite_lightness_a_and_b_in_order() {
    let options = channel_options(ColorMode::Lab);
    let labels: Vec<&str> = options.iter().map(|(_, label)| *label).collect();
    let keys: Vec<&str> = options.iter().map(|(c, _)| c.key()).collect();
    assert_eq!(labels, ["Composite", "Lightness", "a", "b"]);
    assert_eq!(keys, ["composite", "lightness", "a", "b"]);

    // Single colour channels include Lightness, a and b (no Composite or Luminosity).
    let single_keys: Vec<&str> = color_channels(ColorMode::Lab).iter().map(|c| c.key()).collect();
    assert_eq!(single_keys, ["lightness", "a", "b"]);

    // Other colour modes keep their channel lists.
    let rgb_labels: Vec<&str> = channel_options(ColorMode::Rgb).iter().map(|(_, label)| *label).collect();
    assert_eq!(rgb_labels, ["RGB", "Red", "Green", "Blue", "Luminosity", "Colors"]);
    let cmyk_labels: Vec<&str> = channel_options(ColorMode::Cmyk).iter().map(|(_, label)| *label).collect();
    assert_eq!(cmyk_labels, ["CMYK", "Cyan", "Magenta", "Yellow", "Black", "Luminosity", "Colors"]);
}

#[test]
fn lab_composite_pools_lightness_a_and_b_while_editors_keep_lightness_at_slot_zero() {
    let mut app = lab_test_app();
    settle(&mut app);

    let info = histogram_panel::inspect(&app);
    assert_eq!(info["channel"], "composite");
    assert_eq!(info["channels"], json!(["composite", "lightness", "a", "b"]));

    let stats = &info["stats"];
    assert_eq!(stats["pixels"], 20_000);
    let mean = stats["mean"].as_f64().unwrap();
    let std_dev = stats["stdDev"].as_f64().unwrap();
    let median = stats["median"].as_u64().unwrap();
    assert!((mean - 128.21).abs() < 0.25, "mean={mean}");
    assert!((std_dev - 41.95).abs() < 0.25, "stdDev={std_dev}");
    assert_eq!(median, 128);

    // Selecting Lightness in the panel still inspects Lightness (`h[0]`), distinct from pooled Composite.
    let doc = &app.session.active().unwrap().doc;
    let h = tone::compute_histograms(doc, tone::IMAGE, ToneSpace::Lab, HistScope::Selection);
    assert_eq!(h.ch.len(), 3, "editors still see L, a, b in ch[0..3]");
    let lightness_stats = histogram_statistics(&h[0], None).unwrap();
    assert!((lightness_stats.mean - mean).abs() > 5.0, "Lightness alone differs from pooled Composite");
    assert_eq!(bins(&h, HistChannel::from_key("lightness")), &h[0]);
    assert_eq!(bins(&h, HistChannel::A), &h[1]);
    assert_eq!(bins(&h, HistChannel::B), &h[2]);

    // Color Sampler marker level for Composite averages L, a and b instead of returning Lightness.
    let cyan_l = channel_level(ColorMode::Lab, HistChannel::from_key("lightness"), [0.0, 1.0, 1.0, 1.0]);
    let cyan_a = channel_level(ColorMode::Lab, HistChannel::A, [0.0, 1.0, 1.0, 1.0]);
    let cyan_b = channel_level(ColorMode::Lab, HistChannel::B, [0.0, 1.0, 1.0, 1.0]);
    let cyan_comp = channel_level(ColorMode::Lab, HistChannel::Composite, [0.0, 1.0, 1.0, 1.0]);
    assert_eq!(cyan_comp, ((u16::from(cyan_l) + u16::from(cyan_a) + u16::from(cyan_b)) / 3) as u8);
    assert_ne!(cyan_comp, cyan_l);
}

#[test]
fn converting_to_lab_keeps_the_counted_composite_until_the_lab_count_lands() {
    let mut app = rgb_test_app();
    settle(&mut app);
    let rgb = histogram_panel::inspect(&app)["stats"].clone();
    assert_eq!(rgb["pixels"], 20_000);
    let rgb_mean = rgb["mean"].as_f64().unwrap();
    assert!(rgb_mean > 0.0);

    // The conversion keeps the document, so the RGB count stays on show (stale) in the new mode.
    app.run("image.mode.lab", json!({})).unwrap();
    let info = histogram_panel::inspect(&app);
    assert_eq!(info["current"], false, "the cached count is not the Lab one");
    assert_eq!(info["channel"], "composite");
    assert_eq!(info["stats"]["pixels"], 20_000);
    assert_eq!(info["stats"]["mean"].as_f64().unwrap(), rgb_mean, "the previous composite, not an empty one");
    let cached = app.doc_hist.as_ref().unwrap().hist.clone();
    assert!(!cached.has_lab_composite());
    assert!(bins(&cached, HistChannel::Composite).iter().any(|&n| n > 0));
    assert_eq!(bins(&cached, HistChannel::Composite), &cached[0]);

    // Once the Lab count lands, Composite is the pooled one.
    settle(&mut app);
    let settled = app.doc_hist.as_ref().unwrap().hist.clone();
    assert!(settled.has_lab_composite());
    let pooled = bins(&settled, HistChannel::Composite);
    assert_eq!(pooled.iter().sum::<u32>(), settled[0].iter().chain(&settled[1]).chain(&settled[2]).sum::<u32>());
    assert_ne!(pooled, &settled[0]);
    assert!(histogram_panel::inspect(&app)["stats"]["mean"].as_f64().unwrap() > 0.0);
}

#[test]
fn converting_from_lab_keeps_the_pooled_composite_until_the_recount_lands() {
    let mut app = lab_test_app();
    settle(&mut app);
    let lab = histogram_panel::inspect(&app)["stats"].clone();
    assert_eq!(lab["pixels"], 20_000);
    let lab_mean = lab["mean"].as_f64().unwrap();
    let counted = app.doc_hist.as_ref().unwrap().hist.clone();
    assert!(counted.has_lab_composite());

    // The conversion keeps the document, so the Lab count stays on show (stale) in the new mode: its pooled composite,
    // not Lightness alone, and the inspected statistics read the same bins.
    app.run("image.mode.rgb", json!({})).unwrap();
    let info = histogram_panel::inspect(&app);
    assert_eq!(info["current"], false, "the cached count is not the RGB one");
    assert_eq!(info["channel"], "composite");
    assert_eq!(info["stats"]["mean"].as_f64().unwrap(), lab_mean, "the pooled composite, not Lightness alone");
    let shown = app.doc_hist.as_ref().unwrap().hist.clone();
    assert_eq!(bins(&shown, HistChannel::Composite), &shown.lab_composite_plot);
    assert_ne!(bins(&shown, HistChannel::Composite), &shown[0]);
    // A channel the new mode has but the counted space lacks shows the composite, not another channel's bins.
    assert_eq!(bins(&shown, HistChannel::Red), &shown.lab_composite_plot);

    // Once the RGB count lands, the channels are RGB's.
    settle(&mut app);
    let settled = app.doc_hist.as_ref().unwrap().hist.clone();
    assert!(!settled.has_lab_composite());
    assert_eq!(bins(&settled, HistChannel::Composite), &settled[0]);
    assert_eq!(bins(&settled, HistChannel::Red), &settled[1]);
}
