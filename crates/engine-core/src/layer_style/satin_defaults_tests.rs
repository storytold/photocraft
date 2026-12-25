//! #14977: the Satin page's factory values (Multiply, black, 50 %, Angle 90, Distance 50 px,
//! Size 80 px, Linear, Anti-aliased on, Invert on), and a Satin saved to `.pcraft` keeps its own values.

use super::*;
use crate::Session;
use serde_json::json;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

/// The one Satin the active layer carries.
fn satin_of(s: &Session) -> Satin {
    let d = s.active().unwrap();
    let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
    match l.effects.items.as_slice() {
        [Effect::Satin(s)] => s.clone(),
        other => panic!("no satin: {other:?}"),
    }
}

/// #14977: Layer > Layer Style > Satin... on a layer without one starts from the reference
/// application's factory values. The dialog seeds a new instance from `effect_defaults`.
#[test]
fn a_new_satin_starts_at_the_factory_values() {
    let d = effect_defaults("satin");
    assert_eq!(d["blend"], json!("Multiply"), "blend mode");
    assert_eq!(d["color"], json!("#000000"), "colour");
    assert_eq!(d["opacity"], json!(50), "opacity");
    assert_eq!(d["angle"], json!(90), "angle");
    assert_eq!(d["distance"], json!(50), "distance");
    assert_eq!(d["size"], json!(80), "size");
    assert_eq!(d["contour"], json!("Linear"), "contour");
    assert_eq!(d["antiAlias"], json!(true), "anti-aliased");
    assert_eq!(d["invert"], json!(true), "invert");
}

/// #14977: a Satin saved to `.pcraft` is read back with its stored values, whatever the factory
/// defaults are.
#[test]
fn a_pcraft_satin_keeps_its_stored_values() {
    let mut s = session();
    s.execute("layer.layerStyle.satin", json!({"angle": 45, "distance": 7, "size": 3, "opacity": 20})).unwrap();
    let stored = satin_of(&s);
    let pc = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &Default::default()).unwrap();
    let again = photocraft_format::load_from_bytes(&pc).unwrap();
    let read = again
        .layers
        .iter()
        .find_map(|l| l.effects.items.iter().find_map(|e| if let Effect::Satin(x) = e { Some(x.clone()) } else { None }))
        .expect("the saved document still carries the satin");
    assert_eq!(read, stored, "the round trip kept the stored values");
    assert_eq!((read.angle, read.distance, read.size), (45.0, 7.0, 3.0));
}
