//! #14878: the Drop Shadow page's factory values (Multiply, black, 35 %, 120 global, Distance 3,
//! Spread 0, Size 7, Linear, Anti-aliased off, Noise 0, Layer Knocks Out on) and the rule that a
//! shadow already stored keeps its own values. The measured pixels of the factory shadow sit
//! within 1 level of the reference application's on the orange test document. The Inner Shadow
//! keeps its own factory values.

use super::*;
use crate::Session;
use serde_json::json;

/// The issue's test document: 400 x 300 px at 72 ppi, RGB 8 bit, a white Background and a pixel
/// layer with an orange (255,128,0) rectangle at x 100..299, y 75..224.
fn test_document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "resolution": 72, "background": "#ffffff"})).unwrap();
    let layer = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.edit("Pixels", |doc, _| {
        let orange = [1.0, 128.0 / 255.0, 0.0, 1.0];
        doc.layer_mut(photocraft_doc::LayerId(layer)).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::from_xywh(100, 75, 200, 150), &orange);
        Ok(())
    })
    .unwrap();
    s
}

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

/// The one drop shadow `doc`'s layers carry.
fn shadow_in(doc: &photocraft_doc::Document) -> Shadow {
    doc.layers
        .iter()
        .find_map(|l| l.effects.items.iter().find_map(|e| if let Effect::DropShadow(x) = e { Some(x.clone()) } else { None }))
        .expect("the document carries a drop shadow")
}

/// The one drop shadow the active layer carries.
fn drop_shadow(s: &Session) -> Shadow {
    let d = s.active().unwrap();
    let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
    match l.effects.items.as_slice() {
        [Effect::DropShadow(x)] => x.clone(),
        other => panic!("no drop shadow: {other:?}"),
    }
}

/// Layer > Layer Style > Drop Shadow... on a layer without one starts from `effect_defaults`.
#[test]
fn a_new_drop_shadow_starts_at_the_factory_values() {
    let d = effect_defaults("dropShadow");
    assert_eq!(d["blend"], json!("Multiply"), "blend");
    assert_eq!(d["color"], json!("#000000"), "colour");
    assert_eq!(d["opacity"], json!(35), "opacity");
    assert_eq!(d["angle"], json!(120), "angle");
    assert_eq!(d["useGlobalLight"], json!(true), "use global light");
    assert_eq!(d["distance"], json!(3), "distance");
    assert_eq!(d["spread"], json!(0), "spread");
    assert_eq!(d["size"], json!(7), "size");
    assert_eq!(d["contour"], json!("Linear"), "contour");
    assert_eq!(d["antiAlias"], json!(false), "anti-aliased");
    assert_eq!(d["noise"], json!(0), "noise");
    assert_eq!(d["knocksOut"], json!(true), "layer knocks out");
}

/// `layer.layerStyle.dropShadow` without params makes the same effect the page starts at.
#[test]
fn a_drop_shadow_command_without_params_makes_the_factory_effect() {
    let mut s = session();
    s.execute("layer.layerStyle.dropShadow", json!({})).unwrap();
    let x = drop_shadow(&s);
    assert_eq!(x.common.blend, BlendMode::Multiply, "blend mode");
    assert!((x.common.opacity * 100.0 - 35.0).abs() < 1e-4, "opacity {} %", x.common.opacity * 100.0);
    assert!(x.color.to_rgb().iter().all(|v| v.abs() < 1e-4), "colour {:?} is not black", x.color.to_rgb());
    assert_eq!((x.angle, x.use_global_light), (120.0, true));
    assert_eq!((x.distance, x.spread, x.size), (3.0, 0.0, 7.0));
    assert!(matches!(x.contour, Contour::Linear), "contour {:?}", x.contour);
    assert!(!x.anti_alias, "anti-aliased");
    assert_eq!(x.noise, 0.0, "noise");
    assert!(x.knocks_out, "layer knocks out");
}

/// The Inner Shadow is not part of #14878: it keeps 75 %, Distance 5, Size 5.
#[test]
fn the_inner_shadow_keeps_its_factory_values() {
    let d = effect_defaults("innerShadow");
    assert_eq!((d["opacity"].as_f64(), d["distance"].as_f64(), d["size"].as_f64()), (Some(75.0), Some(5.0), Some(5.0)));
    let mut s = session();
    s.execute("layer.layerStyle.innerShadow", json!({})).unwrap();
    let d = s.active().unwrap();
    let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
    let [Effect::InnerShadow(x)] = l.effects.items.as_slice() else { panic!("no inner shadow: {:?}", l.effects.items) };
    assert!((x.common.opacity - 0.75).abs() < 1e-4);
    assert_eq!((x.distance, x.size), (5.0, 5.0));
}

/// Reset to Default reads these factory values through `layer.layerStyle.defaultFor` until a
/// Make Default stores other ones; the saved values keep winning (Make Default is not measured,
/// so it keeps today's behaviour).
#[test]
fn reset_to_default_restores_the_drop_shadow_factory_values() {
    let mut s = session();
    let d = s.execute("layer.layerStyle.defaultFor", json!({"kind": "dropShadow"})).unwrap();
    assert_eq!(d["user"], json!(false));
    assert_eq!((d["params"]["opacity"].as_f64(), d["params"]["distance"].as_f64(), d["params"]["size"].as_f64()), (Some(35.0), Some(3.0), Some(7.0)));
    s.execute("layer.layerStyle.makeDefault", json!({"kind": "dropShadow", "params": {"opacity": 12, "distance": 9, "size": 2}})).unwrap();
    let saved = s.execute("layer.layerStyle.defaultFor", json!({"kind": "dropShadow"})).unwrap();
    assert_eq!(saved["user"], json!(true));
    assert_eq!(
        (saved["params"]["opacity"].as_f64(), saved["params"]["distance"].as_f64(), saved["params"]["size"].as_f64()),
        (Some(12.0), Some(9.0), Some(2.0)),
        "a saved default still wins"
    );
}

/// #14878 measured: OK on the factory values over the orange test document, Global Light
/// 120 / 30. R of the flattened image below the bottom edge (x 200, y 225 down) and right of the
/// right edge (y 150, x 300 right), within 1 level of the reference application's.
#[test]
fn the_factory_drop_shadow_paints_the_measured_edges() {
    let mut s = test_document();
    s.execute("layer.layerStyle.dropShadow", json!({})).unwrap();
    let d = s.active().unwrap();
    assert_eq!((d.doc.global_light.angle, d.doc.global_light.altitude), (120.0, 30.0), "the test document's global light");
    let px = photocraft_compose::render(&d.doc, d.doc.bounds()).into_px();
    let r = |x: usize, y: usize| (px[y * 400 + x][0] * 255.0).round() as i32;
    let bottom: Vec<i32> = (225..235).map(|y| r(200, y)).collect();
    let right: Vec<i32> = (300..309).map(|x| r(x, 150)).collect();
    let near = |got: &[i32], want: &[i32]| got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1);
    let (want_bottom, want_right) = ([184, 193, 204, 217, 228, 237, 244, 249, 253, 255], [193, 204, 217, 228, 237, 244, 249, 253, 255]);
    assert!(near(&bottom, &want_bottom), "bottom edge {bottom:?}, the reference gives {want_bottom:?}");
    assert!(near(&right, &want_right), "right edge {right:?}, the reference gives {want_right:?}");
}

/// A Drop Shadow the document already carries keeps the values it was read with: the Layer Style
/// dialog's OK goes through `layer.layerStyle.replace` with the effect's own snapshot.
#[test]
fn a_stored_drop_shadow_keeps_its_own_values_through_replace() {
    let mut s = session();
    s.execute("layer.layerStyle.dropShadow", json!({"opacity": 75, "distance": 5, "size": 5})).unwrap();
    let stored = drop_shadow(&s);
    let snapshot = serde_json::to_value(Effect::DropShadow(stored.clone())).unwrap();
    s.execute("layer.layerStyle.replace", json!({"effects": [{"kind": "dropShadow", "params": {}, "fx": snapshot}]})).unwrap();
    let kept = drop_shadow(&s);
    assert_eq!(kept, stored, "an edited effect list left the shadow's values alone");
    assert!((kept.common.opacity - 0.75).abs() < 1e-4 && kept.distance == 5.0 && kept.size == 5.0, "kept {kept:?}");
}

/// Drop Shadows read from `.pcraft` and PSD keep their stored values, whatever the factory ones.
#[test]
fn pcraft_and_psd_drop_shadows_keep_their_stored_values() {
    let mut s = session();
    s.execute("layer.layerStyle.dropShadow", json!({"opacity": 75, "distance": 5, "size": 5})).unwrap();
    let stored = drop_shadow(&s);
    let doc = &s.active().unwrap().doc;
    let pc = photocraft_format::save_to_bytes(doc, &Default::default()).unwrap();
    let from_pcraft = shadow_in(&photocraft_format::load_from_bytes(&pc).unwrap());
    assert_eq!(from_pcraft, stored, "the .pcraft round trip kept the stored values");
    let psd = photocraft_io::document_to_psd(doc).unwrap();
    let from_psd = shadow_in(&photocraft_io::psd_to_document(&psd).0);
    assert!((from_psd.common.opacity - 0.75).abs() < 0.01, "PSD opacity {}", from_psd.common.opacity);
    assert_eq!((from_psd.distance, from_psd.size), (5.0, 5.0), "PSD distance and size");
}
