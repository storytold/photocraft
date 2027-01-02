//! #23864: style thumbnails (the Styles panel and the Layer Style preview swatch) show a Pattern
//! Overlay whose pattern is a saved library pattern larger than 128 px.

use photocraft_doc::effects::FxCommon;
use photocraft_doc::{BlendMode, Effect};
use photocraft_engine::preset_store::{MemBackend, PATTERN_PREVIEW_SIDE, PresetStoreExt, open as open_store};
use photocraft_engine::presets::styles::StylePreset;
use serde_json::json;

use super::tests::{EffectKind, StyleValue, draft, edit, first_of};
use super::*;
use crate::PhotocraftApp;
use crate::panels::preset_browser::StyleLibrary;

/// Saves a 300 × 200 pattern (left 100 px red, right 200 px blue) into an in-memory preset store,
/// then restarts an app on that store so the pattern is held as a preview in `patterns.stored`.
fn restarted_app_with_large_saved_pattern() -> (Box<PhotocraftApp>, String) {
    let backend = MemBackend::default();

    // First session: create and save the large pattern.
    let mut first = Session::new();
    let warnings = first.attach_preset_store(open_store(Box::new(backend.clone())));
    assert!(warnings.is_empty(), "{warnings:?}");
    first.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    first.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
    first.execute("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 200})).unwrap();
    first.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    first.execute("select.deselect", json!({})).unwrap();
    first.execute("edit.definePattern", json!({"name": "LargeRedBlue"})).unwrap();
    let pattern_id = first.patterns.items.iter().find(|p| p.name == "LargeRedBlue").expect("defined pattern").id.clone();
    first.sync_preset_store();

    // Second session: restarted on the same store; the large pattern is held as a <= 128 px preview.
    let mut second = Session::new();
    let warnings = second.attach_preset_store(open_store(Box::new(backend)));
    assert!(warnings.is_empty(), "{warnings:?}");
    let held = second.patterns.items.iter().find(|p| p.id == pattern_id).expect("saved pattern loaded");
    assert!(held.width <= PATTERN_PREVIEW_SIDE && held.height <= PATTERN_PREVIEW_SIDE, "restarted session holds a preview: {}x{}", held.width, held.height);
    assert_eq!(second.patterns.stored.get(&pattern_id).copied(), Some((300, 200)));

    let mut app = PhotocraftApp::new(second, crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    (app, pattern_id)
}

fn pixel(img: &egui::ColorImage, x: usize, y: usize) -> [u8; 4] {
    let c = img[(x, y)];
    [c.r(), c.g(), c.b(), c.a()]
}

#[test]
fn style_thumbnails_paint_pattern_overlay_from_large_saved_pattern() {
    let (mut app, pattern_id) = restarted_app_with_large_saved_pattern();

    // 1. Styles panel thumbnail: rendered via StyleLibrary without a preset store.
    let style_preset = StylePreset {
        name: "LargePatternStyle".into(),
        effects: vec![Effect::PatternOverlay {
            common: FxCommon::new(BlendMode::Normal, 1.0),
            name: "LargeRedBlue".into(),
            id: pattern_id.clone(),
            scale: 1.0,
            angle: 0.0,
            link: true,
            phase: (0.0, 0.0),
        }],
        blend: None,
        opacity: None,
        fill_opacity: None,
        blend_if: None,
        builtin_reset: false,
    };
    let panel_img = StyleLibrary::held(&mut app).render_thumbnail(&style_preset);
    assert_eq!(panel_img.size, [64, 64]);
    let center = pixel(&panel_img, 32, 32);
    assert!(center[0] > 200 && center[1] < 40 && center[2] < 40 && center[3] == 255, "Styles panel thumbnail must paint the red overlay, got {center:?}");
    // At scale 100%, x = 48 lies inside the full 300×200 pattern's 100 px red band (whereas the
    // unscaled 128 px preview's red band ends near x = 43 and would turn blue here).
    let right_inside = pixel(&panel_img, 48, 32);
    assert!(
        right_inside[0] > 200 && right_inside[1] < 40 && right_inside[2] < 40 && right_inside[3] == 255,
        "Styles panel thumbnail must keep the full pattern's scale, got {right_inside:?}"
    );

    // 2. Layer Style dialog preview swatch: pending_style + swatch render.
    let id = open(&mut app, Some(EffectKind::PatternOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::PatternOverlay);
    edit(&mut app, id, |d| d.set_param(overlay, "pattern", StyleValue::Text(pattern_id.clone())));
    let built = pending_style(&app.session.patterns, &draft(&app, id).style, ColorMode::Rgb).expect("pending_style must resolve a saved large pattern");
    let swatch_img = preview_swatch_image(&app.session.patterns, &draft(&app, id).style, ColorMode::Rgb);
    assert_eq!(swatch_img.size, [64, 64]);
    let swatch_center = pixel(&swatch_img, 32, 32);
    assert!(
        swatch_center[0] > 200 && swatch_center[1] < 40 && swatch_center[2] < 40 && swatch_center[3] == 255,
        "Layer Style preview swatch must paint the red overlay, got {swatch_center:?}"
    );
    assert!(
        built.effects.iter().any(|fx| matches!(fx, Effect::PatternOverlay { id, .. } if id == &pattern_id)),
        "pending_style must keep the Pattern Overlay effect"
    );
}

#[test]
fn narrow_saved_pattern_uses_longest_side_ratio_for_thumbnail_scale() {
    let backend = MemBackend::default();

    // Save a narrow 1000 × 10 pattern (left 30 px red, right 970 px blue). Its preview is 128 × 1,
    // so the short-axis ratio (10 / 1 = 10.0) overstates the true scale (1000 / 128 = 7.8125).
    let mut first = Session::new();
    let warnings = first.attach_preset_store(open_store(Box::new(backend.clone())));
    assert!(warnings.is_empty(), "{warnings:?}");
    first.execute("file.new", json!({"width": 1000, "height": 10})).unwrap();
    first.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
    first.execute("select.rect", json!({"x": 0, "y": 0, "width": 30, "height": 10})).unwrap();
    first.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    first.execute("select.deselect", json!({})).unwrap();
    first.execute("edit.definePattern", json!({"name": "NarrowStrip"})).unwrap();
    let pattern_id = first.patterns.items.iter().find(|p| p.name == "NarrowStrip").expect("defined pattern").id.clone();
    first.sync_preset_store();

    let mut second = Session::new();
    let warnings = second.attach_preset_store(open_store(Box::new(backend)));
    assert!(warnings.is_empty(), "{warnings:?}");
    let held = second.patterns.items.iter().find(|p| p.id == pattern_id).expect("saved pattern loaded");
    assert_eq!((held.width, held.height), (PATTERN_PREVIEW_SIDE, 1));
    assert_eq!(second.patterns.stored.get(&pattern_id).copied(), Some((1000, 10)));

    let mut app = PhotocraftApp::new(second, crate::Services::default());
    let style_preset = StylePreset {
        name: "NarrowPatternStyle".into(),
        effects: vec![Effect::PatternOverlay {
            common: FxCommon::new(BlendMode::Normal, 1.0),
            name: "NarrowStrip".into(),
            id: pattern_id,
            scale: 1.0,
            angle: 0.0,
            link: false,
            phase: (0.0, 0.0),
        }],
        blend: None,
        opacity: None,
        fill_opacity: None,
        blend_if: None,
        builtin_reset: false,
    };
    let panel_img = StyleLibrary::held(&mut app).render_thumbnail(&style_preset);
    let inside_red = pixel(&panel_img, 20, 32);
    assert!(inside_red[0] > 200 && inside_red[2] < 40, "x = 20 should lie inside the 30 px red band, got {inside_red:?}");
    // With longest-side ratio 1000/128 = 7.8125, x = 36 is past the 30 px red band (blue).
    // With the inflated short-side ratio 10/1 = 10.0, the red band would stretch to ~40 px.
    let past_red = pixel(&panel_img, 36, 32);
    assert!(past_red[2] > 200 && past_red[0] < 40, "x = 36 should lie in the blue band at longest-side scale, got {past_red:?}");
}
