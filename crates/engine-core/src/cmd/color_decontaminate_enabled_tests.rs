//! Layer › Matting › Color Decontaminate works from the layer mask, so it is greyed, and refused,
//! on a pixel layer with no layer mask, a disabled one, or only a vector mask (#27198). It is
//! available with an enabled layer mask and the colour channels targeted. The other Matting
//! commands keep their state in all of these cases.

use serde_json::json;

use crate::Session;

const CMD: &str = "layer.matting.colorDecontaminate";
const OTHERS: [&str; 3] = ["layer.matting.defringe", "layer.matting.removeBlackMatte", "layer.matting.removeWhiteMatte"];

/// An RGB document with a pixel layer above the Background, as active layer.
fn pixel_layer() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "depth": 8})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Cutout"})).unwrap();
    s
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

/// The command is greyed with a reason, refused, and adds no history state; the other Matting
/// commands stay available.
fn assert_refused(mut s: Session, case: &str) {
    assert!(!s.is_enabled(CMD), "{case}: greyed");
    assert!(s.disabled_reason(CMD).is_some_and(|why| !why.is_empty()), "{case}: a reason");
    let before = steps(&s);
    assert!(s.execute(CMD, json!({"amount": 100})).is_err(), "{case}: refused");
    assert_eq!(steps(&s), before, "{case}: no history state");
    for other in OTHERS {
        assert!(s.is_enabled(other), "{case}: {other} keeps its state");
    }
}

#[test]
fn a_layer_without_a_mask_greys_it() {
    assert_refused(pixel_layer(), "no mask");
}

#[test]
fn a_disabled_layer_mask_greys_it() {
    let mut s = pixel_layer();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("layer.layerMask.enabled", json!({"enabled": false})).unwrap();
    s.execute("channel.target.composite", json!({})).unwrap();
    assert_refused(s, "disabled mask");
}

#[test]
fn a_vector_mask_alone_greys_it() {
    let mut s = pixel_layer();
    s.execute("layer.vectorMask.revealAll", json!({})).unwrap();
    assert_refused(s, "vector mask only");
}

#[test]
fn an_enabled_layer_mask_with_the_colour_channels_targeted_allows_it() {
    let mut s = pixel_layer();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target.composite", json!({})).unwrap();
    assert!(s.is_enabled(CMD));
    for other in OTHERS {
        assert!(s.is_enabled(other), "{other} keeps its state");
    }
}
