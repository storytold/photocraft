//! #18294: the twelve Layer › Smart Objects › Stack Mode entries are greyed when more than one layer is selected, as
//! in the reference application, also when the active layer is a smart object. One selected smart object keeps them
//! enabled.

use photocraft_doc::{Document, LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

/// The last id segment of each entry.
const ENTRIES: [&str; 12] =
    ["entropy", "kurtosis", "maximum", "mean", "median", "minimum", "range", "skewness", "standardDeviation", "summation", "variance", "none"];

fn command(entry: &str) -> String {
    format!("layer.smartObjects.stackMode.{entry}")
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn states(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 12})).unwrap();
    s
}

fn pixel_layer(s: &mut Session) -> LayerId {
    let id = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("paint", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(2, 2, 10, 8), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    id
}

fn smart_object(s: &mut Session) -> LayerId {
    pixel_layer(s);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    assert!(matches!(doc(s).layer(id).unwrap().content, LayerContent::Smart(_)));
    id
}

/// Selects `ids`; the last one is the active layer.
fn select(s: &mut Session, ids: &[LayerId]) {
    s.execute("layer.select", json!({"layer": ids[0].0})).unwrap();
    for id in &ids[1..] {
        s.execute("layer.select", json!({"layer": id.0, "mode": "add"})).unwrap();
    }
    let state = s.active().unwrap();
    assert_eq!((state.selected_layers().len(), state.active_layer), (ids.len(), ids.last().copied()));
}

fn stack_mode_is_set(s: &Session, id: LayerId) -> bool {
    matches!(&doc(s).layer(id).unwrap().content, LayerContent::Smart(smart) if smart.stack_mode.is_some())
}

#[test]
fn two_or_more_selected_layers_grey_all_twelve_entries() {
    for other_is_smart in [true, false] {
        let mut s = document();
        let other = if other_is_smart { smart_object(&mut s) } else { pixel_layer(&mut s) };
        let smart = smart_object(&mut s);
        // The smart object is the active layer of the two.
        select(&mut s, &[other, smart]);
        let (before, states_before) = (doc(&s).clone(), states(&s));
        for entry in ENTRIES {
            let id = command(entry);
            assert!(s.disabled_reason(&id).is_some(), "{id} stays enabled, the other layer is a smart object: {other_is_smart}");
            assert!(s.execute(&id, json!({})).is_err(), "{id} runs");
            assert!(s.execute(&id, json!({"layer": smart.0})).is_err(), "{id} runs when the call names the layer");
        }
        assert!(*doc(&s) == before, "nothing changed");
        assert_eq!(states(&s), states_before, "no History state");
    }
}

#[test]
fn one_selected_smart_object_keeps_them_enabled() {
    let mut s = document();
    let pixels = pixel_layer(&mut s);
    let smart = smart_object(&mut s);
    // From two selected layers back to the smart object alone.
    select(&mut s, &[pixels, smart]);
    select(&mut s, &[smart]);
    for entry in ENTRIES {
        assert!(s.is_enabled(&command(entry)), "{entry}");
    }
    s.execute(&command("median"), json!({})).unwrap();
    assert!(stack_mode_is_set(&s, smart), "a mode still applies");
}

/// A call that names a layer is checked on that layer, so a smart object outside the selection counts alone.
#[test]
fn a_call_naming_a_smart_object_outside_the_selection_still_runs() {
    let mut s = document();
    let first = pixel_layer(&mut s);
    let second = pixel_layer(&mut s);
    let smart = smart_object(&mut s);
    select(&mut s, &[first, second]);
    s.execute(&command("median"), json!({"layer": smart.0})).unwrap();
    assert!(stack_mode_is_set(&s, smart), "the named smart object takes the mode");
    assert_eq!(s.active().unwrap().selected_layers(), [first, second], "the selection is as it was");
}
