//! #31922: Shape Blur on a pixel layer with nothing on it stops with a message and changes nothing.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::filters::SHAPE_BLUR_EMPTY;

const SHAPE_BLUR: &str = "filter.blur.shapeBlur";

/// A layer "Paint" with a square on it, and an active empty layer above it.
fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    let paint = s.active().unwrap().active_layer.unwrap();
    s.edit("square", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(4, 4, 12, 12), &[0.5, 0.5, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
    let empty = s.active().unwrap().active_layer.unwrap();
    (s, paint, empty)
}

fn refused(s: &mut Session, id: &str, params: Value) {
    let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    let error = s.execute(id, params.clone()).unwrap_err().to_string();
    assert!(error.ends_with(SHAPE_BLUR_EMPTY), "{id} {params}: {error}");
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{id} {params}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "{id} {params}");
}

fn runs(s: &mut Session, params: Value) {
    let steps = s.active().unwrap().history.past_len();
    s.execute(SHAPE_BLUR, params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{params}");
}

#[test]
fn an_empty_layer_is_refused_also_when_named_and_with_a_selection() {
    let (mut s, paint, empty) = session();
    refused(&mut s, SHAPE_BLUR, json!({"radius": 5}));
    runs(&mut s, json!({"radius": 5, "layer": paint.0}));
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    runs(&mut s, json!({"radius": 5}));
    refused(&mut s, SHAPE_BLUR, json!({"radius": 5, "layer": empty.0}));
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    refused(&mut s, SHAPE_BLUR, json!({"radius": 5, "layer": empty.0}));
}

#[test]
fn last_filter_keeps_the_filter_before_and_is_refused_for_shape_blur() {
    let (mut s, paint, empty) = session();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 1, "layer": paint.0})).unwrap();
    refused(&mut s, SHAPE_BLUR, json!({"radius": 5}));
    assert_eq!(crate::filters::last_filter(&s).unwrap().0, "filter.blur.gaussianBlur");
    runs(&mut s, json!({"radius": 5, "layer": paint.0}));
    s.execute("layer.select", json!({"layer": empty.0})).unwrap();
    refused(&mut s, "filter.lastFilter", json!({}));
}

#[test]
fn a_mask_channel_or_quick_mask_target_and_a_smart_object_still_run() {
    let (mut s, paint, _) = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    runs(&mut s, json!({"radius": 5, "target": "mask"}));
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.saveSelection", json!({"name": "Alpha 1"})).unwrap();
    runs(&mut s, json!({"radius": 5, "target": {"channel": 0}}));
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    runs(&mut s, json!({"radius": 5, "target": "quickMask"}));
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    runs(&mut s, json!({"radius": 5}));
}

#[test]
fn a_refusal_leaves_a_floating_selection_floating() {
    let (mut s, paint, empty) = session();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 4, "height": 4})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    refused(&mut s, SHAPE_BLUR, json!({"radius": 5, "layer": empty.0}));
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
    // On a layer with pixels the piece drops first, as before.
    s.execute(SHAPE_BLUR, json!({"radius": 5})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_none());
}

/// Not measured, so as before: pixels only beside the canvas.
#[test]
fn a_layer_with_pixels_only_beside_the_canvas_still_runs() {
    let (mut s, _, empty) = session();
    s.edit("beside", |doc, _| {
        doc.layer_mut(empty).unwrap().surface_mut().unwrap().fill_rect(Rect::new(20, 4, 28, 12), &[0.5, 0.5, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    runs(&mut s, json!({"radius": 5}));
}
