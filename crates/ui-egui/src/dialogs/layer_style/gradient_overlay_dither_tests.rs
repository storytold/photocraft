//! #14901: the Gradient Overlay page's Dither check, by Blend Mode and off by default.

use craft::imaging::layer_style::EffectKind;
use photocraft_doc::{Document, Effect};

use super::tests::{StyleValue, app_with_layer, draft, edit, first_of, ok, param};
use super::{blend_keys, open, preview_document, specs};
use crate::PhotocraftApp;

fn dither_of(doc: &Document) -> Option<bool> {
    let layer = doc.layers.iter().last()?;
    layer.effects.items.iter().find_map(|e| match e {
        Effect::GradientOverlay { dither, .. } => Some(*dither),
        _ => None,
    })
}

fn document(app: &PhotocraftApp) -> Document {
    (*app.session.active().unwrap().doc).clone()
}

/// Done when: the page shows Dither right after Blend Mode.
#[test]
fn the_dither_row_follows_blend_mode() {
    let spec =
        specs(&blend_keys(), &serde_json::Map::new(), 120.0).into_iter().find(|s| s.kind == EffectKind::GradientOverlay).expect("the Gradient Overlay page");
    let keys: Vec<_> = spec.fields.iter().map(|f| f.key.as_ref()).collect();
    let blend = keys.iter().position(|k| *k == "blend").expect("a Blend Mode row");
    assert_eq!(keys.get(blend + 1), Some(&"dither"), "rows: {keys:?}");
}

/// Done when: Dither is off on a new overlay, checking it shows in the preview at once while the
/// document waits for OK, and OK stores it.
#[test]
fn dither_shows_in_the_preview_and_ok_keeps_it() {
    let mut app = app_with_layer(32);
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::GradientOverlay);
    assert_eq!(param(&draft(&app, id).style, overlay, "dither"), Some(StyleValue::Bool(false)), "Dither starts off");
    edit(&mut app, id, |d| d.set_param(overlay, "dither", StyleValue::Bool(true)));
    let (preview, _) = preview_document(&app).expect("the dialog previews its draft");
    assert_eq!(dither_of(&preview), Some(true), "the preview dithers");
    assert_ne!(dither_of(&document(&app)), Some(true), "the document waits for OK");
    ok(&mut app, id);
    assert_eq!(dither_of(&document(&app)), Some(true), "OK stores Dither");
}

/// A dithered overlay opens with Dither on, so an unchanged OK keeps it.
#[test]
fn an_existing_dithered_overlay_keeps_dither_through_ok() {
    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.gradientOverlay", serde_json::json!({"dither": true})).unwrap();
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::GradientOverlay);
    assert_eq!(param(&draft(&app, id).style, overlay, "dither"), Some(StyleValue::Bool(true)), "the draft holds the layer's Dither");
    ok(&mut app, id);
    assert_eq!(dither_of(&document(&app)), Some(true), "OK keeps Dither");
}
