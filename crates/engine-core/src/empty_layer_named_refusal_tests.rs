//! #27300 #30050 #30781 #31134 #31314: Add Noise, Average, Blur, Blur More, Maximum, Mosaic and Oil Paint on a pixel
//! layer with nothing on it stop with a message, and change nothing.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::filters::{ADD_NOISE_EMPTY, BLUR_EMPTY, BLUR_MORE_EMPTY, MAXIMUM_EMPTY, MOSAIC_EMPTY, OIL_PAINT_EMPTY, SELECTED_AREA_EMPTY};

const ADD_NOISE: &str = "filter.noise.addNoise";
const REFUSALS: [(&str, &str); 7] = [
    (ADD_NOISE, ADD_NOISE_EMPTY),
    ("filter.blur.average", SELECTED_AREA_EMPTY),
    ("filter.blur.blur", BLUR_EMPTY),
    ("filter.blur.blurMore", BLUR_MORE_EMPTY),
    ("filter.other.maximum", MAXIMUM_EMPTY),
    ("filter.pixelate.mosaic", MOSAIC_EMPTY),
    ("filter.stylize.oilPaint", OIL_PAINT_EMPTY),
];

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

fn refused(s: &mut Session, id: &str, params: Value, message: &str) {
    let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    for error in [s.execute(id, params.clone()).err(), s.start(id, params.clone()).err()] {
        let error = error.unwrap_or_else(|| panic!("{id} {params} ran")).to_string();
        assert!(error.ends_with(message), "{id} {params}: {error}");
    }
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{id} {params}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "{id} {params}");
}

fn runs(s: &mut Session, id: &str, params: Value) {
    let steps = s.active().unwrap().history.past_len();
    s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{id} {params}");
}

#[test]
fn an_empty_layer_is_refused_also_when_named_and_with_a_selection() {
    for (id, message) in REFUSALS {
        let (mut s, paint, empty) = session();
        refused(&mut s, id, json!({}), message);
        runs(&mut s, id, json!({"layer": paint.0}));
        s.execute("layer.select", json!({"layer": paint.0})).unwrap();
        runs(&mut s, id, json!({}));
        refused(&mut s, id, json!({"layer": empty.0}), message);
        s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
        refused(&mut s, id, json!({"layer": empty.0}), message);
    }
}

#[test]
fn last_filter_keeps_the_filter_before_and_is_refused_when_repeated() {
    for (id, message) in REFUSALS {
        let (mut s, paint, empty) = session();
        s.execute("filter.blur.gaussianBlur", json!({"radius": 1, "layer": paint.0})).unwrap();
        refused(&mut s, id, json!({}), message);
        assert_eq!(crate::filters::last_filter(&s).unwrap().0, "filter.blur.gaussianBlur");
        runs(&mut s, id, json!({"layer": paint.0}));
        s.execute("layer.select", json!({"layer": empty.0})).unwrap();
        refused(&mut s, "filter.lastFilter", json!({}), message);
    }
}

#[test]
fn a_mask_channel_or_quick_mask_target_and_a_smart_object_still_run() {
    for (id, _) in REFUSALS {
        let (mut s, paint, _) = session();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        runs(&mut s, id, json!({"target": "mask"}));
        s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
        s.execute("select.saveSelection", json!({"name": "Alpha 1"})).unwrap();
        runs(&mut s, id, json!({"target": {"channel": 0}}));
        s.execute("select.editInQuickMaskMode", json!({})).unwrap();
        runs(&mut s, id, json!({"target": "quickMask"}));
        s.execute("select.editInQuickMaskMode", json!({})).unwrap();
        s.execute("layer.select", json!({"layer": paint.0})).unwrap();
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        runs(&mut s, id, json!({}));
    }
}

#[test]
fn a_refusal_leaves_a_floating_selection_floating() {
    for (id, message) in REFUSALS {
        let (mut s, paint, empty) = session();
        s.execute("layer.select", json!({"layer": paint.0})).unwrap();
        s.execute("select.rect", json!({"x": 4, "y": 4, "width": 4, "height": 4})).unwrap();
        s.execute("select.float", json!({"dx": 1})).unwrap();
        refused(&mut s, id, json!({"layer": empty.0}), message);
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
        // On a layer with pixels the piece drops first, as before.
        s.execute(id, json!({})).unwrap();
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_none());
    }
}

#[test]
fn a_layer_its_default_pixel_covers_is_not_empty() {
    let (mut s, _, empty) = session();
    s.edit("covered", |doc, _| {
        let surface = doc.layer_mut(empty).unwrap().surface_mut().unwrap();
        *surface = photocraft_raster::Surface::with_default(surface.format(), &[0.5, 0.5, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    runs(&mut s, ADD_NOISE, json!({"amount": 20}));
}

/// The Eraser keeps the colour bytes of what it clears, so an erased layer holds tiles but shows nothing.
#[test]
fn an_erased_layer_is_empty_and_one_painted_beside_the_canvas_is_not() {
    let (mut s, _, empty) = session();
    let fill = |s: &mut Session, area: Rect, color: [f32; 4]| {
        s.edit("fill", |doc, _| {
            doc.layer_mut(empty).unwrap().surface_mut().unwrap().fill_rect(area, &color);
            Ok(())
        })
        .unwrap();
    };
    fill(&mut s, Rect::new(4, 4, 12, 12), [0.8, 0.2, 0.1, 0.0]);
    refused(&mut s, ADD_NOISE, json!({"amount": 20}), ADD_NOISE_EMPTY);
    fill(&mut s, Rect::new(20, 4, 24, 8), [0.8, 0.2, 0.1, 1.0]);
    runs(&mut s, ADD_NOISE, json!({"amount": 20}));
}

#[test]
fn a_painted_layer_runs_with_a_selection_over_its_empty_part() {
    let (mut s, paint, _) = session();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 3, "height": 3})).unwrap();
    s.execute(ADD_NOISE, json!({"amount": 20})).unwrap();
}
