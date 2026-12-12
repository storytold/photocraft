//! #14901: the Gradient Overlay page's Dither check, by Blend Mode and off by default.

use craft::imaging::layer_style::EffectKind;
use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_doc::{Document, Effect};

use super::tests::{app_with_layer, first_of, harness, ok};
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

/// Done when: Dither is off on a new overlay, a click turns it on in the preview at once while the
/// document waits for OK, and OK stores it.
#[test]
fn a_click_on_dither_shows_in_the_preview_and_ok_keeps_it() {
    let mut app = app_with_layer(32);
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    first_of(&app, id, EffectKind::GradientOverlay);
    let mut h = harness(app);
    h.run_steps(3);
    let toggled = |h: &egui_kittest::Harness<'static, Box<PhotocraftApp>>| h.get_by_role_and_label(Role::CheckBox, "Dither").accesskit_node().toggled();
    assert_eq!(toggled(&h), Some(Toggled::False), "Dither starts off");
    h.get_by_role_and_label(Role::CheckBox, "Dither").click();
    h.run_steps(3);
    assert_eq!(toggled(&h), Some(Toggled::True));
    let (preview, _) = preview_document(h.state()).expect("the dialog previews its draft");
    assert_eq!(dither_of(&preview), Some(true), "the preview dithers");
    assert_ne!(dither_of(&document(h.state())), Some(true), "the document waits for OK");
    ok(h.state_mut(), id);
    assert_eq!(dither_of(&document(h.state())), Some(true), "OK stores Dither");
}

/// A dithered overlay opens with Dither on, so an unchanged OK keeps it.
#[test]
fn an_existing_dithered_overlay_keeps_dither_through_ok() {
    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.gradientOverlay", serde_json::json!({"dither": true})).unwrap();
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let mut h = harness(app);
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Dither").accesskit_node().toggled(), Some(Toggled::True), "the page shows the layer's Dither");
    ok(h.state_mut(), id);
    assert_eq!(dither_of(&document(h.state())), Some(true), "OK keeps Dither");
}
