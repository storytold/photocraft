//! #30898: Minimum on a pixel layer with nothing on it stops with a message and changes nothing.

use std::sync::Arc;

use photocraft_color::PixelFormat;
use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::filters::MINIMUM_EMPTY;

const MINIMUM: &str = "filter.other.minimum";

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
    assert!(error.ends_with(MINIMUM_EMPTY), "{id} {params}: {error}");
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{id} {params}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "{id} {params}");
}

fn runs(s: &mut Session, params: Value) {
    let steps = s.active().unwrap().history.past_len();
    s.execute(MINIMUM, params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{params}");
}

#[test]
fn an_empty_layer_is_refused_also_when_named_and_with_a_selection() {
    let (mut s, paint, empty) = session();
    refused(&mut s, MINIMUM, json!({"radius": 1}));
    runs(&mut s, json!({"radius": 1, "layer": paint.0}));
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    runs(&mut s, json!({"radius": 1}));
    refused(&mut s, MINIMUM, json!({"radius": 1, "layer": empty.0}));
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    refused(&mut s, MINIMUM, json!({"radius": 1, "layer": empty.0}));
}

#[test]
fn last_filter_keeps_the_filter_before_and_is_refused_for_minimum() {
    let (mut s, paint, empty) = session();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 1, "layer": paint.0})).unwrap();
    refused(&mut s, MINIMUM, json!({"radius": 1}));
    assert_eq!(crate::filters::last_filter(&s).unwrap().0, "filter.blur.gaussianBlur");
    runs(&mut s, json!({"radius": 1, "layer": paint.0}));
    s.execute("layer.select", json!({"layer": empty.0})).unwrap();
    refused(&mut s, "filter.lastFilter", json!({}));
}

#[test]
fn a_mask_channel_or_quick_mask_target_and_a_smart_object_still_run() {
    let (mut s, paint, _) = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    runs(&mut s, json!({"radius": 1, "target": "mask"}));
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.saveSelection", json!({"name": "Alpha 1"})).unwrap();
    runs(&mut s, json!({"radius": 1, "target": {"channel": 0}}));
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    runs(&mut s, json!({"radius": 1, "target": "quickMask"}));
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    runs(&mut s, json!({"radius": 1}));
}

#[test]
fn a_refusal_leaves_a_floating_selection_floating() {
    let (mut s, paint, empty) = session();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 4, "height": 4})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    refused(&mut s, MINIMUM, json!({"radius": 1, "layer": empty.0}));
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
    s.execute(MINIMUM, json!({"radius": 1})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_none());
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
    runs(&mut s, json!({"radius": 1}));
}

/// Some imported backgrounds are opaque by default. With the canvas cleared, paint beside it keeps such a layer from
/// being empty; erased pixels there, colour bytes and all, do not.
#[test]
fn paint_beside_the_canvas_of_an_opaque_default_layer_is_not_empty() {
    for (alpha, painted) in [(1.0, true), (0.0, false)] {
        let (mut s, _, empty) = session();
        s.edit("beside", |doc, _| {
            let canvas = doc.bounds();
            let surface = doc.layer_mut(empty).unwrap().surface_mut().unwrap();
            *surface = photocraft_raster::Surface::with_default(surface.format(), &[1.0; 4]);
            surface.fill_rect(canvas, &[0.0; 4]);
            surface.fill_rect(Rect::new(20, 4, 28, 12), &[0.8, 0.2, 0.1, alpha]);
            Ok(())
        })
        .unwrap();
        if painted {
            runs(&mut s, json!({"radius": 1}));
        } else {
            refused(&mut s, MINIMUM, json!({"radius": 1}));
        }
    }
}

/// Runs `id` as `execute` or as `start` and checks the refusal leaves the document, history and journal as they were.
fn refused_unchanged(s: &mut Session, params: Value, start_job: bool) {
    let st = s.active().unwrap();
    let (doc, steps, revision, journal) = (st.doc.clone(), st.history.past_len(), st.revision, s.journal.clone());
    let error = if start_job { s.start(MINIMUM, params.clone()).err() } else { s.execute(MINIMUM, params.clone()).err() }.expect("the layer is empty");
    assert!(error.to_string().ends_with(MINIMUM_EMPTY), "{params}: {error}");
    let st = s.active().unwrap();
    assert!(Arc::ptr_eq(&st.doc, &doc) && (st.history.past_len(), st.revision) == (steps, revision), "{params}: nothing changed");
    assert_eq!(s.journal, journal, "{params}: Last Filter's source is unchanged");
}

/// The Eraser clears alpha and keeps the colour bytes: such a layer shows nothing, so Minimum refuses it and neither
/// adds a history step nor takes Last Filter's place.
#[test]
fn a_layer_with_colour_under_no_alpha_is_empty() {
    for start_job in [false, true] {
        let (mut s, paint, empty) = session();
        s.execute("filter.blur.gaussianBlur", json!({"radius": 1, "layer": paint.0})).unwrap();
        s.edit("erased", |doc, _| {
            doc.layer_mut(empty).unwrap().surface_mut().unwrap().fill_rect(Rect::new(4, 4, 12, 12), &[0.8, 0.2, 0.1, 0.0]);
            Ok(())
        })
        .unwrap();
        let layer = s.active().unwrap().doc.layer(empty).unwrap().surface().unwrap().clone();
        assert!(!layer.content_bounds().is_empty(), "the colour bytes are stored");
        assert_eq!(layer.rgba(5, 5)[3], 0.0);
        refused_unchanged(&mut s, json!({"radius": 1}), start_job);
        assert_eq!(crate::filters::last_filter(&s).unwrap().0, "filter.blur.gaussianBlur");
    }
}

/// A piece cut from the layer can leave it empty only once it is placed (the tiles it needs can't be allocated). The
/// refusal then takes the drop back and the piece floats again, as a command and as a background job. The piece is
/// swapped for one cut from an erased copy of the layer, which holds nothing, to stand in for that failure.
#[test]
fn a_refusal_after_the_drop_puts_the_floating_piece_back() {
    for start_job in [false, true] {
        let (mut s, paint, _) = session();
        s.edit("an imported background", |doc, _| {
            let mut surface = photocraft_raster::Surface::with_default(PixelFormat::RGBA8, &[1.0; 4]);
            surface.fill_rect(doc.bounds(), &[0.8, 0.2, 0.1, 1.0]);
            *doc.layer_mut(paint).unwrap().surface_mut().unwrap() = surface;
            Ok(())
        })
        .unwrap();
        s.execute("layer.select", json!({"layer": paint.0})).unwrap();
        s.execute("select.all", json!({})).unwrap();
        s.execute("select.float", json!({"dx": 40})).unwrap();
        let st = s.active().unwrap();
        let mut erased = (*st.doc).clone();
        let canvas = erased.bounds();
        erased.layer_mut(paint).unwrap().surface_mut().unwrap().fill_rect(canvas, &[0.0; 4]);
        let lost = crate::float_cmds::CutParts::new(&erased, paint, false, [1.0; 4], false).unwrap();
        s.active_mut().unwrap().floating.as_mut().unwrap().parts = Arc::new(crate::float_cmds::FloatingParts::Layer(Arc::new(lost)));
        refused_unchanged(&mut s, json!({"radius": 1}), start_job);
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
    }
}
