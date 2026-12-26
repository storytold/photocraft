//! #25370: `edit.transform.warp` refuses, with no History step, a smart object, type or shape layer selected with a
//! pixel layer, and a layer whose linked partner is hidden or locked. Each of those layers alone still warps.

use super::*;

const WARP: &str = "edit.transform.warp";

fn arc() -> Value {
    json!({"style": "arc", "bend": 50})
}

fn document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 160})).unwrap();
    s
}

fn layer_of(reply: Value) -> LayerId {
    LayerId(reply["layer"].as_u64().unwrap())
}

/// A new pixel layer with a filled rectangle.
fn pixel_layer(s: &mut Session, r: Rect) -> LayerId {
    let id = layer_of(s.execute("layer.new.layer", json!({})).unwrap());
    s.edit("fill", |doc, _| {
        let surface = doc.layer_mut(id).unwrap().surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surface.format(), [1.0, 0.0, 0.0, 1.0]);
        surface.fill_rect(r, &px);
        Ok(())
    })
    .unwrap();
    id
}

/// Selects `ids`; the last one is the active layer.
fn select(s: &mut Session, ids: &[LayerId]) {
    s.execute("layer.select", json!({"layer": ids[0].0})).unwrap();
    for id in &ids[1..] {
        s.execute("layer.select", json!({"layer": id.0, "mode": "add"})).unwrap();
    }
}

/// The three kinds the menu rule did not cover: a smart object, a type layer and a shape layer.
fn special_layers(s: &mut Session) -> Vec<(&'static str, LayerId)> {
    let source = pixel_layer(s, Rect::new(100, 100, 160, 150));
    select(s, &[source]);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let smart = s.active().unwrap().active_layer.unwrap();
    let text = layer_of(s.execute("type.create", json!({"x": 20, "y": 120, "text": "Hi", "size": 20})).unwrap());
    let shape = layer_of(s.execute("shape.create", json!({"rect": [130, 100, 40, 30], "fill": "#00ff00"})).unwrap());
    vec![("a smart object", smart), ("a type layer", text), ("a shape layer", shape)]
}

fn refuses(s: &mut Session, case: &str) {
    let (before, states) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    assert!(s.disabled_reason(WARP).is_some(), "{case}: the command stays enabled");
    let reply = s.execute(WARP, arc());
    assert!(reply.is_err(), "{case}: the warp ran, {reply:?}");
    assert!(s.active().unwrap().doc == before, "{case}: nothing changed");
    assert_eq!(s.active().unwrap().history.past_len(), states, "{case}: no History state");
}

#[test]
fn a_smart_type_or_shape_layer_with_a_pixel_layer_is_refused() {
    let mut s = document();
    let pixel = pixel_layer(&mut s, Rect::new(10, 10, 70, 60));
    for (name, special) in special_layers(&mut s) {
        select(&mut s, &[special, pixel]);
        refuses(&mut s, &format!("{name} and a pixel layer, the pixel layer active"));
        select(&mut s, &[pixel, special]);
        refuses(&mut s, &format!("{name} and a pixel layer, {name} active"));
    }
}

#[test]
fn a_hidden_or_locked_linked_partner_is_refused() {
    let cases = [
        ("a hidden linked partner", false, Locks::default()),
        ("a fully locked linked partner", true, Locks { all: true, ..Locks::default() }),
        ("a position-locked linked partner", true, Locks { position: true, ..Locks::default() }),
    ];
    for (case, visible, locks) in cases {
        let mut s = document();
        let a = pixel_layer(&mut s, Rect::new(10, 10, 70, 60));
        let b = pixel_layer(&mut s, Rect::new(80, 20, 150, 70));
        select(&mut s, &[a, b]);
        s.execute("layer.linkLayers", json!({})).unwrap();
        s.edit("partner", |doc, _| {
            let partner = doc.layer_mut(b).unwrap();
            partner.visible = visible;
            partner.locks = locks;
            Ok(())
        })
        .unwrap();
        select(&mut s, &[a]);
        refuses(&mut s, case);
    }
}

#[test]
fn a_smart_type_or_shape_layer_alone_keeps_warping() {
    let mut s = document();
    for (name, layer) in special_layers(&mut s) {
        select(&mut s, &[layer]);
        let states = s.active().unwrap().history.past_len();
        s.execute(WARP, arc()).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(s.active().unwrap().history.past_len(), states + 1, "{name}: one History state");
    }
}
