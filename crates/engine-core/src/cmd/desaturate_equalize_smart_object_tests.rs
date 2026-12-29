//! Desaturate and Equalize are greyed on a smart object, as in the reference application; Invert
//! still records a smart filter, and filters that a document already holds keep rendering (#30386).

use photocraft_doc::LayerContent;
use serde_json::{Value, json};

use crate::Session;

const DESATURATE: &str = "image.adjustments.desaturate";
const EQUALIZE: &str = "image.adjustments.equalize";

/// A green (0, 200, 0) document whose Background became a smart object, with an empty pixel layer
/// above it; the smart object is active.
fn smart_session() -> (Session, photocraft_doc::LayerId, photocraft_doc::LayerId) {
    let mut s = crate::session();
    let green = [0.0, 200.0 / 255.0, 0.0];
    s.execute("file.new", json!({"width": 8, "height": 6, "background": "backgroundColor", "backgroundColor": green})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let smart = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let pixel = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.select", json!({"layer": smart.0})).unwrap();
    assert_eq!(s.active().unwrap().active_layer, Some(smart));
    (s, smart, pixel)
}

fn smart_filters(s: &Session, id: photocraft_doc::LayerId) -> Vec<photocraft_doc::SmartFilter> {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Smart(sm) => sm.smart_filters.clone(),
        other => panic!("not a smart object: {}", other.kind_name()),
    }
}

fn composite(s: &Session) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&s.active().unwrap().doc).into_px()
}

fn to_u8(px: [f32; 4]) -> [u8; 3] {
    [0, 1, 2].map(|c| (px[c] * 255.0).round() as u8)
}

#[test]
fn desaturate_and_equalize_are_greyed_and_refused_on_a_smart_object() {
    let (mut s, smart, _) = smart_session();
    for id in [DESATURATE, EQUALIZE] {
        assert!(!s.is_enabled(id), "{id} is greyed on a smart object");
        let why = s.disabled_reason(id).unwrap_or_default();
        assert!(why.contains("smart object"), "{id}: the reason names the smart object: {why:?}");
        let steps = s.active().unwrap().history.past_len();
        let before = composite(&s);
        let e = s.execute(id, json!({})).unwrap_err();
        assert!(e.to_string().contains("smart object"), "{id}: {e}");
        assert!(smart_filters(&s, smart).is_empty(), "{id}: no smart filter recorded");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{id}: no history state");
        assert_eq!(composite(&s), before, "{id}: pixels unchanged");
    }
}

#[test]
fn equalize_is_refused_on_a_smart_object_with_a_selection_either_way() {
    let (mut s, smart, _) = smart_session();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 6})).unwrap();
    for only in [true, false] {
        let steps = s.active().unwrap().history.past_len();
        let e = s.execute(EQUALIZE, json!({"selectedAreaOnly": only})).unwrap_err();
        assert!(e.to_string().contains("smart object"), "selectedAreaOnly {only}: {e}");
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }
    assert!(smart_filters(&s, smart).is_empty());
}

#[test]
fn a_call_naming_the_smart_object_is_refused_and_one_naming_a_pixel_layer_is_not() {
    let (mut s, smart, pixel) = smart_session();
    s.execute("layer.select", json!({"layer": pixel.0})).unwrap();
    for id in [DESATURATE, EQUALIZE] {
        assert!(s.is_enabled(id), "{id}: a pixel layer is active");
        assert!(!s.is_enabled_with(id, &json!({"layer": smart.0})), "{id} naming the smart object");
        assert!(s.execute(id, json!({"layer": smart.0})).is_err(), "{id} naming the smart object");
    }
    assert!(smart_filters(&s, smart).is_empty());
    s.execute("layer.select", json!({"layer": smart.0})).unwrap();
    for id in [DESATURATE, EQUALIZE] {
        let named = json!({"layer": pixel.0});
        assert!(s.is_enabled_with(id, &named), "{id} naming the pixel layer: {:?}", s.disabled_reason_with(id, &named));
        s.execute(id, json!({"layer": pixel.0})).unwrap();
    }
}

#[test]
fn invert_and_replace_color_still_record_smart_filters() {
    let (mut s, smart, _) = smart_session();
    assert!(s.is_enabled("image.adjustments.invert"));
    s.execute("image.adjustments.invert", json!({})).unwrap();
    let filters = smart_filters(&s, smart);
    assert_eq!(filters.len(), 1);
    assert_eq!(filters[0].command, "image.adjustments.invert");
    assert_eq!(to_u8(composite(&s)[0]), [255, 55, 255], "inverted green");
    assert!(s.is_enabled("image.adjustments.replaceColor"));
    s.execute("image.adjustments.replaceColor", json!({"color": "#00c800", "fuzziness": 120, "hue": 90})).unwrap();
    assert_eq!(smart_filters(&s, smart).len(), 2, "Replace Color keeps recording a smart filter");
}

/// A document that already holds Desaturate and Equalize smart filters (recorded before this
/// change, or written by another build) still renders them, and saves and reopens them unchanged.
#[test]
fn stored_desaturate_and_equalize_filters_still_render_and_round_trip() {
    let (mut s, smart, _) = smart_session();
    for (kind, label) in [("desaturate", "Desaturate"), ("equalize", "Equalize")] {
        assert!(crate::adjust_cmds::adjust_as_smart_filter(&mut s, kind, label, &Value::Null).unwrap());
    }
    let filters = smart_filters(&s, smart);
    assert_eq!(filters.iter().map(|f| f.command.as_str()).collect::<Vec<_>>(), [DESATURATE, EQUALIZE]);
    let shown = composite(&s);
    let px = to_u8(shown[0]);
    assert!(px[0] == px[1] && px[1] == px[2], "the stored Desaturate renders grey: {px:?}");

    let bytes = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &Default::default()).unwrap();
    s.add_document(photocraft_format::load_from_bytes(&bytes).unwrap(), None);
    assert_eq!(smart_filters(&s, smart), filters, "the filters reopen unchanged");
    assert_eq!(composite(&s), shown, "and render the same");
}

#[test]
fn a_layer_mask_the_call_names_on_a_smart_object_is_still_adjusted() {
    for id in [DESATURATE, EQUALIZE] {
        let (mut s, smart, _) = smart_session();
        // A soft-edged mask: grey levels between hidden and shown, so Equalize has levels to spread.
        s.execute("select.rect", json!({"x": 2, "y": 1, "width": 4, "height": 4})).unwrap();
        s.execute("select.modify.feather", json!({"radius": 1})).unwrap();
        // Reveal Selection turns the selection into the mask and leaves none, so Equalize asks nothing.
        s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
        assert!(s.active().unwrap().doc.selection.is_none());
        let mask = |s: &Session| {
            let m = s.active().unwrap().doc.layer(smart).unwrap().mask.clone().unwrap();
            let mut v = Vec::new();
            for y in 0..6 {
                for x in 0..8 {
                    v.push(m.value(x, y));
                }
            }
            v
        };
        let before = mask(&s);
        assert!(before.iter().any(|v| *v > 0.01 && *v < 0.99), "premise: the mask has grey levels: {before:?}");
        s.execute("channel.target", json!({"channel": "composite"})).unwrap();
        let past = s.active().unwrap().history.past_len();
        s.execute(id, json!({"target": "mask"})).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(s.active().unwrap().history.past_len(), past + 1, "{id}");
        assert!(smart_filters(&s, smart).is_empty(), "{id}: the mask was adjusted, no smart filter added");
        let after = mask(&s);
        if id == EQUALIZE {
            assert_ne!(after, before, "Equalize spreads the mask's levels");
        } else {
            assert_eq!(after, before, "the mask is grey already: Desaturate keeps it");
        }
    }
}
