//! #14917: the Inner Glow page's factory values (Screen, 35 %, Noise 0, white, Softer, Edge,
//! Choke 0, Size 7, Linear, Anti-aliased off, Range 50). The measured pixels of the factory glow sit within 1 level of the
//! reference application's on the white test document.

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

/// #14917: Layer > Layer Style > Inner Glow... on a layer without one starts from the reference
/// application's factory values; the dialog seeds a new instance from `effect_defaults`.
#[test]
fn a_new_inner_glow_starts_at_the_factory_values() {
    let d = effect_defaults("innerGlow");
    assert_eq!(d["blend"], json!("Screen"), "blend");
    assert_eq!(d["opacity"], json!(35), "opacity");
    assert_eq!(d["noise"], json!(0), "noise");
    assert_eq!(d["color"], json!("#ffffff"), "colour");
    assert_eq!(d["technique"], json!("softer"), "technique");
    assert_eq!(d["source"], json!("edge"), "source");
    assert_eq!(d["choke"], json!(0), "choke");
    assert_eq!(d["size"], json!(7), "size");
    assert_eq!(d["contour"], json!("Linear"), "contour");
    assert_eq!(d["antiAlias"], json!(false), "anti-aliased");
    assert_eq!(d["range"], json!(50), "range");
}

/// #14917 measured: OK on the factory values over the white test document. Top edge of the
/// flattened image at x 200, y 75 inwards to 81, R.G.B; the reference application's are
/// 255.166.76 255.155.54 255.146.36 255.139.22 255.133.11 255.129.3 255.128.0, within 1 level.
#[test]
fn the_factory_inner_glow_paints_the_measured_edge() {
    let mut s = test_document();
    s.execute("layer.layerStyle.innerGlow", json!({})).unwrap();
    let d = s.active().unwrap();
    let px = photocraft_compose::render(&d.doc, d.doc.bounds()).into_px();
    let rgb = |x: usize, y: usize| px[y * 400 + x].map(|v| (v * 255.0).round() as i32);
    for (y, want) in
        [(75, [255, 166, 76]), (76, [255, 155, 54]), (77, [255, 146, 36]), (78, [255, 139, 22]), (79, [255, 133, 11]), (80, [255, 129, 3]), (81, [255, 128, 0])]
    {
        let got = rgb(200, y);
        assert!(got[..3].iter().zip(want).all(|(g, w)| (g - w).abs() <= 1), "top edge at (200, {y}): {:?}, the reference gives {want:?}", &got[..3]);
    }
}
