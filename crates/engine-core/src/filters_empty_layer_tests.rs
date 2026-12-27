//! #32197 and the issues like it: a filter that only changes the pixels it finds stops with a message on a pixel layer
//! with nothing on it, instead of adding a history state that changes nothing and taking Last Filter's place.
//! `crystallize_empty_layer_tests` covers what counts as an empty layer.

use std::sync::Arc;

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const FILTERS: [&str; 19] = [
    "filter.blur.radialBlur",
    "filter.blur.smartBlur",
    "filter.blur.surfaceBlur",
    "filter.distort.pinch",
    "filter.distort.shear",
    "filter.distort.ripple",
    "filter.distort.spherize",
    "filter.distort.twirl",
    "filter.distort.wave",
    "filter.distort.zigZag",
    "filter.noise.median",
    "filter.other.hsbHsl",
    "filter.pixelate.mezzotint",
    "filter.pixelate.pointillize",
    "filter.render.differenceClouds",
    "filter.render.lensFlare",
    "filter.sharpen.unsharpMask",
    "filter.stylize.tiles",
    "filter.stylize.wind",
    "filter.video.ntscColors",
];

/// A document with a layer that holds a coloured square and, on top and active, a layer with nothing on it. Last Filter
/// is Mosaic.
fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Painted"})).unwrap();
    let painted = active(&s);
    s.edit("square", |doc, _| {
        doc.layer_mut(painted).unwrap().surface_mut().unwrap().fill_rect(Rect::new(6, 6, 23, 23), &[0.8, 0.2, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("filter.pixelate.mosaic", json!({"cellSize": 5})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
    let empty = active(&s);
    (s, painted, empty)
}

fn active(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

/// `command` stops with the message and leaves the document, its history, a floating piece and Last Filter alone.
fn refused(s: &mut Session, id: &str, command: &str, params: Value) {
    let st = s.active().unwrap();
    let (doc, steps, floats) = (st.doc.clone(), st.history.past_len(), crate::float_cmds::floating(st).is_some());
    let (journal, last) = (s.journal.clone(), crate::filters::last_filter(s));
    let error = s.execute(command, params).expect_err(id).to_string();
    let message = if id == "filter.blur.surfaceBlur" { crate::filters::SURFACE_BLUR_EMPTY } else { crate::filters::SELECTED_AREA_EMPTY };
    assert!(error.ends_with(message), "{id}: {error}");
    let st = s.active().unwrap();
    assert!(Arc::ptr_eq(&st.doc, &doc) && st.history.past_len() == steps, "{id}: no history state");
    assert_eq!(crate::float_cmds::floating(st).is_some(), floats, "{id}: the piece still floats");
    assert_eq!((&s.journal, crate::filters::last_filter(s)), (&journal, last), "{id}: Last Filter keeps the filter before");
}

fn runs(s: &mut Session, id: &str, params: Value) {
    let steps = s.active().unwrap().history.past_len();
    s.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{id}: one history state");
}

#[test]
fn filters_that_need_pixels_stop_on_an_empty_layer() {
    for id in FILTERS {
        let (mut s, painted, empty) = session();
        refused(&mut s, id, id, json!({}));
        // The layer the call names decides, and Last Filter follows the same rule.
        runs(&mut s, id, json!({"layer": painted.0}));
        refused(&mut s, id, "filter.lastFilter", json!({}));
        s.execute("layer.select", json!({"layer": painted.0})).unwrap();
        s.execute("select.rect", json!({"x": 8, "y": 8, "width": 6, "height": 6})).unwrap();
        s.execute("select.float", json!({"dx": 1})).unwrap();
        refused(&mut s, id, id, json!({"layer": empty.0}));
    }
}

#[test]
fn filters_that_need_pixels_still_run_as_smart_filters() {
    for id in FILTERS {
        let (mut s, painted, _) = session();
        s.execute("layer.select", json!({"layer": painted.0})).unwrap();
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        runs(&mut s, id, json!({}));
    }
}

/// A locked empty layer gets Surface Blur's lock alert, not the empty-area one, also with a piece floating on another layer.
#[test]
fn surface_blur_on_a_locked_empty_layer_reports_the_lock() {
    let (mut s, painted, empty) = session();
    s.edit("lock", |doc, _| {
        doc.layer_mut(empty).unwrap().locks.pixels = true;
        Ok(())
    })
    .unwrap();
    let id = "filter.blur.surfaceBlur";
    let error = s.execute(id, json!({})).expect_err("locked").to_string();
    assert!(error.contains("locked") && !error.contains("empty"), "{error}");
    s.execute("layer.select", json!({"layer": painted.0})).unwrap();
    s.execute("select.rect", json!({"x": 8, "y": 8, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    let error = s.execute(id, json!({"layer": empty.0})).expect_err("locked").to_string();
    assert!(error.contains("locked") && !error.contains("empty"), "{error}");
    let st = s.active().unwrap();
    assert!(st.history.past_len() == steps && crate::float_cmds::floating(st).is_some(), "the piece still floats");
}
