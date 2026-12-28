//! #31939: Shear on a pixel layer with nothing on it stops with the shared empty-area message, leaves the document and
//! its history alone, and still runs where there are pixels, on a mask, an alpha channel, the Quick Mask and as a smart
//! filter.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::filters::{SELECTED_AREA_EMPTY, last_filter};

const SHEAR: &str = "filter.distort.shear";

/// A layer "Painted" with a square on it, and an active empty layer above it.
fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Painted"})).unwrap();
    let painted = s.active().unwrap().active_layer.unwrap();
    s.edit("square", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(4, 4, 12, 12), &[0.5, 0.5, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
    let empty = s.active().unwrap().active_layer.unwrap();
    (s, painted, empty)
}

fn refused(s: &mut Session, id: &str, params: Value) {
    let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    let error = s.execute(id, params.clone()).unwrap_err().to_string();
    assert!(error.ends_with(SELECTED_AREA_EMPTY), "{id} {params}: {error}");
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{id} {params}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "{id} {params}");
}

fn runs(s: &mut Session, params: Value) {
    let steps = s.active().unwrap().history.past_len();
    s.execute(SHEAR, params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{params}");
}

#[test]
fn shear_stops_on_an_empty_pixel_layer() {
    let (mut s, painted, empty) = session();
    refused(&mut s, SHEAR, json!({}));
    runs(&mut s, json!({"layer": painted.0}));
    s.execute("layer.select", json!({"layer": empty.0})).unwrap();
    refused(&mut s, SHEAR, json!({}));
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    refused(&mut s, SHEAR, json!({}));
}

#[test]
fn a_mask_channel_or_quick_mask_target_and_a_smart_object_still_run() {
    let (mut s, painted, _) = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    runs(&mut s, json!({"target": "mask"}));
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.saveSelection", json!({"name": "Alpha 1"})).unwrap();
    runs(&mut s, json!({"target": {"channel": 0}}));
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    runs(&mut s, json!({"target": "quickMask"}));
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": painted.0})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    runs(&mut s, json!({}));
}

#[test]
fn a_refusal_leaves_a_floating_selection_floating() {
    let (mut s, painted, empty) = session();
    s.execute("layer.select", json!({"layer": painted.0})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 4, "height": 4})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    refused(&mut s, SHEAR, json!({"layer": empty.0}));
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
    s.execute(SHEAR, json!({})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_none());
}

#[test]
fn last_filter_keeps_the_filter_before_and_is_refused_for_shear() {
    let (mut s, painted, empty) = session();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 1, "layer": painted.0})).unwrap();
    refused(&mut s, SHEAR, json!({}));
    assert_eq!(last_filter(&s).unwrap().0, "filter.blur.gaussianBlur");
    runs(&mut s, json!({"layer": painted.0}));
    s.execute("layer.select", json!({"layer": empty.0})).unwrap();
    refused(&mut s, "filter.lastFilter", json!({}));
}
