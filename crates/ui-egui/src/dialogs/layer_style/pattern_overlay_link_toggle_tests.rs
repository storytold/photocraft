//! #14963: Toggling `Link with Layer` in the Layer Style dialog's Pattern Overlay page must keep
//! the pattern in place on the canvas instead of jumping between the layer-relative grid and the
//! document grid.
use photocraft_color::PixelFormat;
use photocraft_doc::pattern::Pattern;
use photocraft_doc::{Effect, FxCommon, LayerContent};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use super::tests::{app_with_layer, edit, first_of, layer_effects, ok};
use super::{EffectKind, StyleValue, open, preview_document, reset_to_default};
use crate::PhotocraftApp;

/// An app whose active layer holds an orange rectangle under a Pattern Overlay of a 20 px tile
/// with four coloured quadrants and a white origin pixel, so any shift of the tiling shows.
fn app_with_overlay_state(link: bool, phase: (f32, f32)) -> Box<PhotocraftApp> {
    let mut app = app_with_layer(300);
    let mut tile = Surface::new(PixelFormat::RGBA8);
    tile.fill_rect(Rect::new(0, 0, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
    tile.fill_rect(Rect::new(10, 0, 20, 10), &[0.0, 1.0, 0.0, 1.0]);
    tile.fill_rect(Rect::new(0, 10, 10, 20), &[0.0, 0.0, 1.0, 1.0]);
    tile.fill_rect(Rect::new(10, 10, 20, 20), &[0.0, 0.0, 0.0, 1.0]);
    tile.fill_rect(Rect::new(0, 0, 1, 1), &[1.0, 1.0, 1.0, 1.0]);
    let pattern = Pattern::new("Test Quadrant", tile, 20, 20);
    let mut shape = Surface::new(PixelFormat::RGBA8);
    shape.fill_rect(Rect::new(100, 75, 250, 225), &[1.0, 0.5, 0.0, 1.0]);
    app.session
        .edit("Shape", |doc, active| {
            doc.patterns.push(pattern.clone());
            let layer = doc.layer_mut(active.unwrap()).unwrap();
            layer.content = LayerContent::Raster(shape);
            layer.effects.items = vec![Effect::PatternOverlay {
                common: FxCommon::new(photocraft_color::BlendMode::Normal, 1.0),
                name: pattern.name.clone(),
                id: pattern.id.clone(),
                scale: 1.0,
                angle: 0.0,
                link,
                phase,
            }];
            Ok(())
        })
        .unwrap();
    app.session.patterns.items.push(pattern);
    app
}

/// An app whose active layer holds the test rectangle under a linked Pattern Overlay at `phase`.
fn app_with_overlay(phase: (f32, f32)) -> Box<PhotocraftApp> {
    app_with_overlay_state(true, phase)
}

fn save_pattern_default(app: &mut PhotocraftApp, params: serde_json::Value) {
    app.run("layer.layerStyle.makeDefault", json!({"kind": "patternOverlay", "params": params})).unwrap();
}

fn pixels(doc: &photocraft_doc::Document) -> Vec<f32> {
    photocraft_compose::composite_to_surface(doc, doc.bounds(), PixelFormat::RGBA8, None).try_read_region(doc.bounds()).unwrap()
}

fn shown(app: &PhotocraftApp) -> Vec<f32> {
    pixels(&app.session.active().unwrap().doc)
}

/// Sets the Link with Layer check of the open dialog's Pattern Overlay.
fn set_link(app: &mut PhotocraftApp, id: craft::ui::dialog::DialogId, on: bool) {
    let overlay = first_of(app, id, EffectKind::PatternOverlay);
    edit(app, id, |d| d.set_param(overlay, "link", StyleValue::Bool(on)));
}

#[test]
fn unticking_link_with_layer_after_a_move_keeps_the_pattern_in_place() {
    let mut app = app_with_overlay((0.0, 0.0));
    app.run("layer.translate", json!({"dx": 7, "dy": 4})).unwrap();
    let before = shown(&app);

    let id = open(&mut app, Some(EffectKind::PatternOverlay.key())).unwrap();
    set_link(&mut app, id, false);
    let preview = preview_document(&app).expect("the dialog previews").0;
    assert!(pixels(&preview) == before, "the preview must not move the pattern");
    ok(&mut app, id);

    let Some(Effect::PatternOverlay { link, .. }) = layer_effects(&app.session).first().cloned() else { panic!("a Pattern Overlay") };
    assert!(!link, "the overlay is unlinked");
    assert!(shown(&app) == before, "unticking Link with Layer must leave every pixel unchanged");
}

#[test]
fn unticking_and_reticking_link_keeps_phase_and_pixels() {
    let mut app = app_with_overlay((5.0, 3.0));
    let before = shown(&app);

    let id = open(&mut app, Some(EffectKind::PatternOverlay.key())).unwrap();
    set_link(&mut app, id, false);
    set_link(&mut app, id, true);
    ok(&mut app, id);

    let Some(Effect::PatternOverlay { link, phase, .. }) = layer_effects(&app.session).first().cloned() else { panic!("a Pattern Overlay") };
    assert!(link);
    assert_eq!(phase, (5.0, 3.0), "the phase comes back unchanged");
    assert!(shown(&app) == before);
}

#[test]
fn command_link_false_without_phase_keeps_the_stored_phase() {
    let mut app = app_with_overlay((0.0, 0.0));
    app.run("layer.translate", json!({"dx": 7, "dy": 4})).unwrap();
    app.run("layer.layerStyle.patternOverlay", json!({"link": false})).unwrap();

    let Some(Effect::PatternOverlay { link, phase, .. }) = layer_effects(&app.session).first().cloned() else { panic!("a Pattern Overlay") };
    assert!(!link);
    assert_eq!(phase, (0.0, 0.0));
}

#[test]
fn reset_to_default_with_saved_phase_preserves_phase_in_preview_and_ok() {
    let mut app = app_with_overlay_state(false, (20.0, 10.0));
    let pattern_id = app.session.patterns.items.last().unwrap().id.clone();
    save_pattern_default(
        &mut app,
        json!({"blend": "Normal", "opacity": 100.0, "pattern": pattern_id, "scale": 100.0, "angle": 0.0, "link": true, "phaseX": 5.0, "phaseY": 3.0}),
    );
    let expected_pixels = shown(&app_with_overlay((5.0, 3.0)));

    let id = open(&mut app, Some(EffectKind::PatternOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::PatternOverlay);
    reset_to_default(&mut app, id, overlay);

    let preview = preview_document(&app).expect("the dialog previews").0;
    let preview_layer = preview.layer(app.session.active().unwrap().active_layer.unwrap()).unwrap();
    let Some(Effect::PatternOverlay { link, phase, .. }) = preview_layer.effects.items.first().cloned() else { panic!("a Pattern Overlay") };
    assert!(link);
    assert_eq!(phase, (5.0, 3.0), "preview must preserve the saved default phase");
    assert!(pixels(&preview) == expected_pixels, "preview pixels must match the saved default phase");

    ok(&mut app, id);
    let Some(Effect::PatternOverlay { link, phase, .. }) = layer_effects(&app.session).first().cloned() else { panic!("a Pattern Overlay") };
    assert!(link);
    assert_eq!(phase, (5.0, 3.0), "OK must preserve the saved default phase");
    assert!(shown(&app) == expected_pixels, "committed pixels must match the saved default phase");
}

#[test]
fn unticking_link_after_reset_to_default_keeps_pattern_in_place() {
    let mut app = app_with_overlay_state(false, (20.0, 10.0));
    let pattern_id = app.session.patterns.items.last().unwrap().id.clone();
    save_pattern_default(
        &mut app,
        json!({"blend": "Normal", "opacity": 100.0, "pattern": pattern_id, "scale": 100.0, "angle": 0.0, "link": true, "phaseX": 5.0, "phaseY": 3.0}),
    );

    let id = open(&mut app, Some(EffectKind::PatternOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::PatternOverlay);
    reset_to_default(&mut app, id, overlay);
    let after_reset = pixels(&preview_document(&app).expect("the dialog previews").0);

    set_link(&mut app, id, false);
    let preview = preview_document(&app).expect("the dialog previews").0;
    assert!(pixels(&preview) == after_reset, "unticking Link after reset must keep preview in place");
    ok(&mut app, id);

    let Some(Effect::PatternOverlay { link, phase, .. }) = layer_effects(&app.session).first().cloned() else { panic!("a Pattern Overlay") };
    assert!(!link);
    // The unlinked conversion runs against the renderer's overlay origin (#14960): on this pixel
    // layer with no reference point and no recorded move that is the document origin, so the
    // saved default's phase (5, 3) is already in place and the toggle leaves it.
    assert_eq!(phase, (5.0, 3.0));
    assert!(shown(&app) == after_reset);
}

#[test]
fn reset_to_default_with_only_one_saved_phase_axis_converts_the_other() {
    let mut app = app_with_overlay_state(false, (20.0, 10.0));
    save_pattern_default(&mut app, json!({"link": true, "phaseX": 5.0}));

    let id = open(&mut app, Some(EffectKind::PatternOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::PatternOverlay);
    reset_to_default(&mut app, id, overlay);
    ok(&mut app, id);

    let Some(Effect::PatternOverlay { link, phase, .. }) = layer_effects(&app.session).first().cloned() else { panic!("a Pattern Overlay") };
    assert!(link);
    // The unsupplied axis converts by the renderer's overlay origin (#14960): the document origin
    // on this pixel layer, so the snapshot's phase y (10) stays as it was and the pattern keeps
    // its place, as the old effects-frame anchor (y 75) produced (5, -65).
    assert_eq!(phase, (5.0, 10.0), "explicit phaseX is preserved while unsupplied phaseY converts by the anchor");
}
