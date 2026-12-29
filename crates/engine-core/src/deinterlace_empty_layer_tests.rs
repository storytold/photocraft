//! #28016: De-Interlace on a pixel layer with nothing on it stops with a message and changes nothing.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::filters::SELECTED_AREA_EMPTY;

const DE_INTERLACE: &str = "filter.video.deInterlace";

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
    assert!(error.ends_with(SELECTED_AREA_EMPTY), "{id} {params}: {error}");
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{id} {params}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "{id} {params}");
}

fn runs(s: &mut Session, params: Value) {
    let steps = s.active().unwrap().history.past_len();
    s.execute(DE_INTERLACE, params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{params}");
}

#[test]
fn an_empty_layer_is_refused_also_when_named_and_with_a_selection() {
    let (mut s, paint, empty) = session();
    refused(&mut s, DE_INTERLACE, json!({}));
    runs(&mut s, json!({"layer": paint.0}));
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    runs(&mut s, json!({}));
    refused(&mut s, DE_INTERLACE, json!({"layer": empty.0}));
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    refused(&mut s, DE_INTERLACE, json!({"layer": empty.0}));
}

#[test]
fn a_refused_run_is_not_what_last_filter_repeats() {
    let (mut s, paint, empty) = session();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 1, "layer": paint.0})).unwrap();
    refused(&mut s, DE_INTERLACE, json!({}));
    assert_eq!(crate::filters::last_filter(&s).unwrap().0, "filter.blur.gaussianBlur");
    runs(&mut s, json!({"layer": paint.0}));
    s.execute("layer.select", json!({"layer": empty.0})).unwrap();
    refused(&mut s, "filter.lastFilter", json!({}));
}

#[test]
fn a_refused_run_leaves_a_floating_selection_floating() {
    let (mut s, paint, empty) = session();
    runs(&mut s, json!({"layer": paint.0}));
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    for id in [DE_INTERLACE, "filter.lastFilter"] {
        refused(&mut s, id, json!({"layer": empty.0}));
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "{id}");
    }
}

#[test]
fn a_mask_channel_or_quick_mask_target_and_a_smart_object_still_run() {
    let (mut s, paint, _) = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    runs(&mut s, json!({"target": "mask"}));
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.saveSelection", json!({"name": "Alpha 1"})).unwrap();
    runs(&mut s, json!({"target": {"channel": 0}}));
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    runs(&mut s, json!({"target": "quickMask"}));
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    runs(&mut s, json!({}));
}
