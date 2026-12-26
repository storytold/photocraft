//! #27159: Lock Image Pixels doesn't stop a Solid Color fill from taking another colour, as measured in the reference
//! application: the edit is one "Modify Color Fill Layer" step and the layer keeps its lock. Lock All still refuses it.

use photocraft_color::Color;
use photocraft_doc::{Fill, LayerContent, LayerId, Locks};
use serde_json::{Value, json};

use crate::Session;
use crate::solid_fill_cmds::SET;

/// A document whose active layer is a half transparent Solid Color fill, alone in a group.
fn fill_in_a_group() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let id = LayerId(s.execute("layer.newFillLayer.solidColor", json!({"color": "#33669980"})).unwrap()["layer"].as_u64().unwrap());
    let group = LayerId(s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
    (s, id, group)
}

fn lock(s: &mut Session, id: LayerId, locks: Value) {
    s.execute("layer.setProps", json!({"layer": id.0, "locks": locks})).unwrap();
}

fn color(s: &Session, id: LayerId) -> Color {
    match s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Fill(Fill::Solid(c)) => c,
        _ => panic!("not a Solid Color fill"),
    }
}

/// Sets the fill to orange and checks the one history step.
fn assert_takes_orange(case: &str, s: &mut Session, id: LayerId) {
    let steps = s.active().unwrap().history.past_len();
    let alpha = color(s, id).alpha;
    s.execute(SET, json!({"color": "#ff8800"})).unwrap_or_else(|e| panic!("{case}: {e}"));
    assert_eq!(color(s, id).to_rgba8()[..3], [255, 136, 0], "{case}");
    assert_eq!(color(s, id).alpha, alpha, "{case}: the fill keeps its opacity");
    let history = &s.active().unwrap().history;
    assert_eq!((history.past_len(), history.undo_label()), (steps + 1, Some("Modify Color Fill Layer")), "{case}");
}

#[test]
fn a_fill_with_its_pixels_locked_takes_a_new_colour_in_one_step_and_keeps_the_lock() {
    let (mut s, id, _) = fill_in_a_group();
    lock(&mut s, id, json!({"pixels": true}));
    assert_takes_orange("Lock Image Pixels", &mut s, id);
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().locks, Locks { pixels: true, ..Default::default() });
}

/// Not measured; the issue applies the same rule to them. Lock Transparent Pixels comes from the group, because Lock Image
/// Pixels switches it off on the layer itself.
#[test]
fn the_pixel_lock_of_a_group_or_beside_another_partial_lock_doesnt_stop_it_either() {
    for (case, own, groups) in [
        ("the group's Lock Image Pixels", json!({}), json!({"pixels": true})),
        ("with Lock Position", json!({"pixels": true, "position": true}), json!({})),
        ("with the group's Lock Transparent Pixels", json!({"pixels": true}), json!({"transparency": true})),
    ] {
        let (mut s, id, group) = fill_in_a_group();
        lock(&mut s, id, own);
        lock(&mut s, group, groups);
        assert_takes_orange(case, &mut s, id);
    }
}

/// Lock Image Pixels includes Lock Transparent Pixels, which holds a fill's opacity.
#[test]
fn another_opacity_is_still_refused() {
    for (case, own, groups) in [
        ("Lock Image Pixels alone", json!({"pixels": true}), json!({})),
        ("the group's Lock Image Pixels", json!({}), json!({"pixels": true})),
        ("with the group's Lock Transparent Pixels", json!({"pixels": true}), json!({"transparency": true})),
    ] {
        let (mut s, id, group) = fill_in_a_group();
        lock(&mut s, id, own);
        lock(&mut s, group, groups);
        let before = s.active().unwrap().doc.clone();
        assert!(s.execute(SET, json!({"color": "#ff8800ff"})).is_err(), "{case}");
        assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc), "{case}");
    }
}

#[test]
fn lock_all_on_the_layer_or_its_group_still_refuses() {
    for on_group in [false, true] {
        let (mut s, id, group) = fill_in_a_group();
        lock(&mut s, if on_group { group } else { id }, json!({"all": true}));
        let (before, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        let refusal = s.execute(SET, json!({"color": "#ff8800"})).unwrap_err().to_string();
        assert!(refusal.ends_with("is locked"), "{refusal}");
        assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc), "on the group: {on_group}");
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }
}
