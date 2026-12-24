//! #29335: Stroke Path is refused on a hidden layer, with every tool, and with several layers
//! selected, as the reference application refuses it, instead of painting pixels nobody sees or
//! stroking only one of the layers. One visible layer is stroked as before, and the cases that were
//! not measured (a layer hidden by its group, a targeted mask, a call that names its layer) keep
//! today's behaviour.

use photocraft_doc::LayerId;
use serde_json::{Value, json};

use super::*;
use crate::hidden_target::HIDDEN;

/// A 100 x 100 document with layers "A" and "B" (B active) and a saved path "Path 1", a square
/// from (20, 20) to (80, 80).
fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    s.execute("layer.new.layer", json!({"name": "A"})).unwrap();
    let a = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({"name": "B"})).unwrap();
    let b = s.active().unwrap().active_layer.unwrap();
    let square = json!({"closed": true, "knots": [[20.0, 20.0], [80.0, 20.0], [80.0, 80.0], [20.0, 80.0]]});
    s.execute("path.set", json!({"name": "Path 1", "path": {"subpaths": [square]}})).unwrap();
    (s, a, b)
}

fn stroke(tool: &str) -> Value {
    json!({"name": "Path 1", "tool": tool, "size": 6, "color": "#0000ff", "opacity": 100})
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

/// Stroke Path with `params` fails with an error that ends in `why`, changes no layer and adds no
/// history state.
fn refused(s: &mut Session, params: Value, why: &str) {
    let (doc, before) = (s.active().unwrap().doc.clone(), steps(s));
    let error = s.execute("path.stroke", params.clone()).unwrap_err().to_string();
    assert!(error.ends_with(why), "{params}: {error}");
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{params} changed the document");
    assert_eq!(steps(s), before, "{params} added a history state");
}

/// A point on the left side of the saved square, which the stroke covers.
const PROBE: (i32, i32) = (20, 50);

/// The pixel of layer `id` at [`PROBE`].
fn layer_pixel(s: &Session, id: LayerId) -> [f32; 4] {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().rgba(PROBE.0, PROBE.1)
}

/// Stroke Path with `params` succeeds, adds a history state and changes the pixel `probe` reads,
/// the one of the layer that gets painted.
fn strokes(s: &mut Session, params: Value, probe: impl Fn(&Session) -> [f32; 4]) {
    let (before, pixel) = (steps(s), probe(s));
    s.execute("path.stroke", params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
    assert!(steps(s) > before, "{params} added no history state");
    assert_ne!(probe(s), pixel, "{params} painted nothing on the target");
}

#[test]
fn a_hidden_layer_is_refused_with_every_tool() {
    let (mut s, _, b) = session();
    s.execute("layer.setProps", json!({"layer": b.0, "visible": false})).unwrap();
    let tools = ["brush", "pencil", "eraser"].into_iter().chain(STROKE_PATH_TOOLS.iter().map(|(tool, _)| *tool));
    for tool in tools {
        refused(&mut s, stroke(tool), HIDDEN);
    }
}

#[test]
fn several_selected_layers_are_refused_and_one_visible_layer_is_stroked() {
    let (mut s, a, _) = session();
    s.execute("layer.select", json!({"layer": a.0, "mode": "add"})).unwrap();
    assert_eq!(s.active().unwrap().selected_layers().len(), 2);
    for tool in ["brush", "pencil", "eraser", "smudge"] {
        refused(&mut s, stroke(tool), "several layers selected; select one layer to stroke the path");
    }
    s.execute("layer.select", json!({"layer": a.0})).unwrap();
    strokes(&mut s, stroke("pencil"), |s| layer_pixel(s, a));
}

#[test]
fn the_cases_that_were_not_measured_keep_todays_behaviour() {
    // A call that names its layer strokes it whatever else is selected.
    let (mut s, a, b) = session();
    s.execute("layer.select", json!({"layer": a.0, "mode": "add"})).unwrap();
    let mut named = stroke("pencil");
    named["layer"] = json!(b.0);
    strokes(&mut s, named, |s| layer_pixel(s, b));

    // A visible layer inside a hidden group is stroked by the Brush.
    let (mut s, _, b) = session();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    assert_ne!(group, b, "the new group is active");
    s.execute("layer.setProps", json!({"layer": group.0, "visible": false})).unwrap();
    s.execute("layer.select", json!({"layer": b.0})).unwrap();
    strokes(&mut s, stroke("brush"), |s| layer_pixel(s, b));

    // A hidden layer with its mask targeted is not refused for being hidden. Today the stroke
    // paints the layer's pixels, whatever is targeted.
    let (mut s, _, b) = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target.layerMask", json!({})).unwrap();
    s.execute("layer.setProps", json!({"layer": b.0, "visible": false})).unwrap();
    strokes(&mut s, stroke("brush"), |s| layer_pixel(s, b));

    // A hidden layer with an alpha channel targeted.
    let (mut s, _, b) = session();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 80, "height": 80})).unwrap();
    s.execute("select.saveSelection", json!({"name": "Alpha 1"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    s.execute("layer.setProps", json!({"layer": b.0, "visible": false})).unwrap();
    strokes(&mut s, stroke("brush"), |s| layer_pixel(s, b));

    // A hidden layer with the Quick Mask targeted.
    let (mut s, _, b) = session();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 80, "height": 80})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("layer.setProps", json!({"layer": b.0, "visible": false})).unwrap();
    strokes(&mut s, stroke("brush"), |s| layer_pixel(s, b));
}
