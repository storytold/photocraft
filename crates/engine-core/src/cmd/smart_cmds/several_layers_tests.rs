//! #30609: Layer › Smart Filter is greyed with several layers selected. A call that names its layer still works, and so
//! do the commands of single filters.

use photocraft_doc::{LayerContent, LayerId, SmartObject};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::{EngineError, Session};

/// The entries of the submenu, the one that removes the filters last.
const ENTRIES: [&str; 5] = [
    "layer.smartFilter.blendingOptions",
    "layer.smartFilter.disableFilterMask",
    "layer.smartFilter.deleteFilterMask",
    "layer.smartFilter.disableSmartFilters",
    "layer.smartFilter.clearSmartFilters",
];

/// A Background and two smart objects with a filter and a filter mask above it.
fn session() -> (Session, LayerId, [LayerId; 2]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    let background = s.active().unwrap().active_layer.unwrap();
    let smart = [0, 1].map(|_| {
        s.execute("layer.new.layer", json!({})).unwrap();
        s.edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(4, 4, 28, 28), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 32})).unwrap();
        s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        assert!(so(&s, id).filter_mask.is_some() && so(&s, id).smart_filters.len() == 1);
        id
    });
    (s, background, smart)
}

fn so(s: &Session, id: LayerId) -> &SmartObject {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Smart(sm) => sm,
        _ => panic!("a smart object"),
    }
}

/// Selects both layers, `active` as the active one.
fn select(s: &mut Session, first: LayerId, active: LayerId) {
    s.execute("layer.select", json!({"layer": first.0, "mode": "replace"})).unwrap();
    s.execute("layer.select", json!({"layer": active.0, "mode": "add"})).unwrap();
    assert_eq!(s.active().unwrap().selected_layers().len(), 2);
}

/// Params that make every entry change something.
fn params(id: &str, layer: Option<LayerId>) -> Value {
    let mut p = if id.ends_with("blendingOptions") { json!({"opacity": 0.5}) } else { json!({}) };
    if let Some(layer) = layer {
        p["layer"] = json!(layer.0);
    }
    p
}

#[test]
fn several_selected_layers_grey_the_entries_and_refuse_calls_without_a_layer() {
    let (mut s, background, [a, b]) = session();
    for first in [background, a] {
        select(&mut s, first, b);
        let steps = s.active().unwrap().history.past_len();
        for id in ENTRIES {
            assert!(s.disabled_reason(id).is_some_and(|why| why.contains("several layers")), "{id}: {:?}", s.disabled_reason(id));
            assert!(matches!(s.execute(id, params(id, None)), Err(EngineError::Disabled(..))), "{id}");
        }
        assert_eq!(s.active().unwrap().history.past_len(), steps, "nothing changed");
    }
    s.execute("layer.select", json!({"layer": b.0, "mode": "replace"})).unwrap();
    for id in ENTRIES {
        assert!(s.is_enabled(id), "{id}: one smart object with filters");
        s.execute(id, params(id, None)).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    assert!(so(&s, b).smart_filters.is_empty() && so(&s, a).smart_filters.len() == 1);
}

#[test]
fn a_named_layer_and_single_filters_work_with_several_layers_selected() {
    let (mut s, background, [a, b]) = session();
    select(&mut s, background, b);
    // The eye and the settings dialog of one filter.
    s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": false})).unwrap();
    s.execute("layer.smartFilter.setParams", json!({"layer": b.0, "index": 0, "params": {"radius": 4}})).unwrap();
    // `b` is one of the selected layers, `a` isn't.
    for layer in [b, a] {
        for id in ENTRIES {
            s.execute(id, params(id, Some(layer))).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        assert!(so(&s, layer).smart_filters.is_empty());
    }
    let refused = s.execute("layer.smartFilter.clearSmartFilters", json!({"layer": background.0}));
    assert!(refused.is_err(), "a named layer without filters");
}

/// A loaded action's Blending Options step targets the active layer: with `activeLayer` it runs with several layers
/// selected and changes only that one, where the same call without it is refused.
#[test]
fn an_action_step_for_the_active_layer_works_with_several_layers_selected() {
    let (mut s, background, [a, b]) = session();
    select(&mut s, a, b);
    let step = json!({"index": 0, "opacity": 0.5, "activeLayer": true});
    assert!(s.is_enabled_with("layer.smartFilter.blendingOptions", &step));
    assert!(matches!(s.execute("layer.smartFilter.blendingOptions", json!({"index": 0, "opacity": 0.5})), Err(EngineError::Disabled(..))));
    s.execute("layer.smartFilter.blendingOptions", step.clone()).unwrap();
    assert_eq!(so(&s, b).smart_filters[0].opacity, 0.5);
    assert_eq!(so(&s, a).smart_filters[0].opacity, 1.0, "the other selected layer is left as it is");
    // Still a smart object with filters is needed.
    select(&mut s, a, background);
    assert!(!s.is_enabled_with("layer.smartFilter.blendingOptions", &step));
    assert!(s.execute("layer.smartFilter.blendingOptions", step).is_err());
}
