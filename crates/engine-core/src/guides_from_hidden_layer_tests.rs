//! #30853: View › Guides › New Guides From Shape is greyed while the selected shape layer is hidden.

use photocraft_doc::LayerId;
use serde_json::json;

use crate::Session;

const NEW_GUIDES: &str = "view.newGuidesFromShape";

/// A document with one shape layer, selected.
fn session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 20]})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    (s, id)
}

fn set_visible(s: &mut Session, id: LayerId, visible: bool) {
    s.execute("layer.setProps", json!({"layer": id.0, "visible": visible})).unwrap();
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().visible, visible);
}

fn guide_count(s: &Session) -> usize {
    let guides = &s.active().unwrap().doc.guides;
    guides.vertical.len() + guides.horizontal.len()
}

#[test]
fn a_hidden_shape_layer_greys_the_command_until_it_shows_again() {
    let (mut s, shape) = session();
    assert!(s.is_enabled(NEW_GUIDES));

    set_visible(&mut s, shape, false);
    let reason = s.disabled_reason(NEW_GUIDES).expect("greyed on the hidden layer");
    assert!(reason.contains("hidden"), "the reason names the cause: {reason}");
    assert!(s.execute(NEW_GUIDES, json!({})).is_err());
    assert_eq!(guide_count(&s), 0, "no guides from a hidden layer");

    set_visible(&mut s, shape, true);
    assert!(s.is_enabled(NEW_GUIDES));
    s.execute(NEW_GUIDES, json!({})).unwrap();
    assert!(guide_count(&s) > 0);
}

#[test]
fn a_visible_shape_layer_in_a_hidden_group_stays_available() {
    let (mut s, shape) = session();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    set_visible(&mut s, group, false);
    s.execute("layer.select", json!({"layer": shape.0})).unwrap();
    assert!(s.active().unwrap().doc.layer(shape).unwrap().visible);
    assert!(s.is_enabled(NEW_GUIDES));
}

#[test]
fn a_hidden_pixel_layer_is_still_refused_for_its_kind() {
    let (mut s, _) = session();
    s.execute("layer.new.layer", json!({})).unwrap();
    let pixels = s.active().unwrap().active_layer.unwrap();
    let before = s.disabled_reason(NEW_GUIDES);
    assert!(before.is_some());
    set_visible(&mut s, pixels, false);
    assert_eq!(s.disabled_reason(NEW_GUIDES), before);
}
