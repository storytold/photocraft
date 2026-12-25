//! #27606: a clone source's W/H link starts on and makes W and H equal; it no longer keeps their ratio.

use serde_json::{Value, json};

use crate::Session;
use crate::presets::PresetsExt;

fn set(s: &mut Session, params: Value) -> Value {
    s.execute("cloneSource.set", params).unwrap()
}

/// W, H and the link of the current slot.
fn size(s: &Session) -> ([f64; 2], bool) {
    let slot = s.presets().clone.active();
    (slot.scale, slot.linked)
}

#[test]
fn every_source_starts_linked_and_clear_links_it_again() {
    let mut s = crate::session();
    let slots = s.execute("cloneSource.list", json!({})).unwrap()["sources"].clone();
    assert_eq!(slots.as_array().unwrap().iter().map(|slot| slot["linked"].clone()).collect::<Vec<_>>(), vec![json!(true); 5]);
    set(&mut s, json!({"linked": false, "width": 70}));
    assert_eq!(set(&mut s, json!({"clear": true}))["linked"], json!(true));
    assert_eq!(size(&s), ([100.0, 100.0], true));
}

#[test]
fn unlinked_width_and_height_are_independent() {
    let mut s = crate::session();
    set(&mut s, json!({"linked": false}));
    set(&mut s, json!({"width": 70}));
    set(&mut s, json!({"height": 120}));
    assert_eq!(size(&s), ([70.0, 120.0], false));
}

#[test]
fn turning_the_link_on_sets_the_height_to_the_width() {
    let mut s = crate::session();
    set(&mut s, json!({"linked": false, "width": 70, "height": 120}));
    let reply = set(&mut s, json!({"linked": true}));
    assert_eq!((&reply["width"], &reply["height"], &reply["linked"]), (&json!(70.0), &json!(70.0), &json!(true)));
}

#[test]
fn turning_the_link_on_with_scale_stores_the_scale_as_given() {
    let mut s = crate::session();
    set(&mut s, json!({"linked": false, "width": 40, "height": 90}));
    set(&mut s, json!({"linked": true, "scale": [70, 120]}));
    assert_eq!(size(&s), ([70.0, 120.0], true));
}

#[test]
fn a_linked_width_or_height_sets_the_other_to_the_same_value() {
    let mut s = crate::session();
    set(&mut s, json!({"width": 50}));
    assert_eq!(size(&s).0, [50.0, 50.0]);
    set(&mut s, json!({"height": 200}));
    assert_eq!(size(&s).0, [200.0, 200.0]);
    // Also from two different values, which a command that gives both can leave under the link.
    for (one, both) in [(json!({"width": 50}), 50.0), (json!({"height": 60}), 60.0)] {
        set(&mut s, json!({"width": 70, "height": 120}));
        set(&mut s, one);
        assert_eq!(size(&s).0, [both, both]);
    }
}

/// Not measured, so kept: a call that gives both values stores them as given, and the link stays on.
#[test]
fn both_values_given_to_a_linked_source_are_stored_as_given() {
    for params in [json!({"width": 70, "height": 120}), json!({"scale": [70, 120]}), json!({"scale": [70, 120], "linked": true})] {
        let mut s = crate::session();
        set(&mut s, params.clone());
        assert_eq!(size(&s), ([70.0, 120.0], true), "{params}");
        // Saying "linked" again on a linked source is no change either.
        set(&mut s, json!({"linked": true, "rotation": 10}));
        assert_eq!(size(&s), ([70.0, 120.0], true), "{params}, then linked again");
    }
}

#[test]
fn reset_transform_leaves_the_link_as_it_is() {
    for linked in [false, true] {
        let mut s = crate::session();
        set(&mut s, json!({"linked": linked, "width": 70, "height": 120}));
        s.execute("cloneSource.resetTransform", json!({})).unwrap();
        assert_eq!(size(&s), ([100.0, 100.0], linked));
    }
}
