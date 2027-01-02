//! #25679: a new Bevel & Emboss starts at the reference application's factory values (Size 7 px,
//! Highlight and Shadow Opacity 50 %, the rest unchanged), and a bevel already stored keeps its
//! own values.

use super::*;
use crate::Session;
use serde_json::json;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

/// The one bevel `doc`'s layers carry.
fn bevel_in(doc: &photocraft_doc::Document) -> Bevel {
    doc.layers
        .iter()
        .find_map(|l| l.effects.items.iter().find_map(|e| if let Effect::BevelEmboss(x) = e { Some(x.clone()) } else { None }))
        .expect("the document carries a bevel")
}

/// The one effect the active layer carries, as a bevel.
fn bevel(s: &Session) -> Bevel {
    let d = s.active().unwrap();
    let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
    match l.effects.items.as_slice() {
        [Effect::BevelEmboss(b)] => b.clone(),
        other => panic!("no bevel: {other:?}"),
    }
}

/// The dialog seeds a new instance (menu, effect row, Reset to Default) from `effect_defaults`.
#[test]
fn a_new_bevel_starts_at_the_factory_values() {
    let d = effect_defaults("bevelEmboss");
    assert_eq!(d["style"], json!("inner"), "style");
    assert_eq!(d["technique"], json!("smooth"), "technique");
    assert_eq!(d["depth"], json!(100), "depth");
    assert_eq!(d["direction"], json!("up"), "direction");
    assert_eq!(d["size"], json!(7), "size");
    assert_eq!(d["soften"], json!(0), "soften");
    assert_eq!(d["angle"], json!(120), "angle");
    assert_eq!(d["useGlobalLight"], json!(true), "use global light");
    assert_eq!(d["altitude"], json!(30), "altitude");
    assert_eq!(d["glossContour"], json!("Linear"), "gloss contour");
    assert_eq!(d["highlightBlend"], json!("Screen"), "highlight mode");
    assert_eq!(d["highlightColor"], json!("#ffffff"), "highlight colour");
    assert_eq!(d["highlightOpacity"], json!(50), "highlight opacity");
    assert_eq!(d["shadowBlend"], json!("Multiply"), "shadow mode");
    assert_eq!(d["shadowColor"], json!("#000000"), "shadow colour");
    assert_eq!(d["shadowOpacity"], json!(50), "shadow opacity");
    // The command's params help, which scripts read, names the same ones.
    let help = specs().into_iter().find(|c| c.id == "layer.layerStyle.bevelEmboss").map(|c| c.params).unwrap();
    for part in [r#""size":px=7"#, r#""highlightOpacity":0..100=50"#, r#""shadowOpacity":0..100=50"#] {
        assert!(help.contains(part), "{part}: {help}");
    }
}

/// Bevels read from `.pcraft` and PSD keep their stored values, whatever the factory ones.
#[test]
fn pcraft_and_psd_bevels_keep_their_stored_values() {
    let mut s = session();
    s.execute("layer.layerStyle.bevelEmboss", json!({"size": 5, "highlightOpacity": 75, "shadowOpacity": 75})).unwrap();
    let stored = bevel(&s);
    let doc = &s.active().unwrap().doc;
    let pc = photocraft_format::save_to_bytes(doc, &Default::default()).unwrap();
    assert_eq!(bevel_in(&photocraft_format::load_from_bytes(&pc).unwrap()), stored, "the .pcraft round trip kept the stored values");
    let psd = photocraft_io::document_to_psd(doc).unwrap();
    let from_psd = bevel_in(&photocraft_io::psd_to_document(&psd).0);
    assert_eq!(from_psd.size, 5.0, "PSD size");
    assert!((from_psd.highlight.opacity - 0.75).abs() < 0.01, "PSD highlight opacity {}", from_psd.highlight.opacity);
    assert!((from_psd.shadow.opacity - 0.75).abs() < 0.01, "PSD shadow opacity {}", from_psd.shadow.opacity);
}
