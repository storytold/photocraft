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
use super::{EffectKind, StyleValue, open, preview_document};
use crate::PhotocraftApp;

/// An app whose active layer holds an orange rectangle under a linked Pattern Overlay of a 20 px
/// tile with four coloured quadrants and a white origin pixel, so any shift of the tiling shows.
fn app_with_overlay(phase: (f32, f32)) -> Box<PhotocraftApp> {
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
                link: true,
                phase,
            }];
            Ok(())
        })
        .unwrap();
    app.session.patterns.items.push(pattern);
    app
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
