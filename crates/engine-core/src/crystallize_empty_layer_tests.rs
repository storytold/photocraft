//! #27719: Crystallize on a pixel layer with nothing on it stops with a message, as in the reference application,
//! instead of adding a history state that changes nothing and taking Last Filter's place. #30223: Facet and Fragment
//! stop the same way.

use std::sync::Arc;

use photocraft_color::PixelFormat;
use photocraft_doc::{LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;
use crate::adjust_cmds::{BLACK_WHITE_EMPTY, BLACK_WHITE_ID};
use crate::jobs::Started;

const CRYSTALLIZE: &str = "filter.pixelate.crystallize";
const FILTERS: [&str; 3] = [CRYSTALLIZE, "filter.pixelate.facet", "filter.pixelate.fragment"];
const EMPTY: &str = "Could not complete the command because the selected area is empty.";

/// A 32 x 32 document with a white Background, alpha channel 0, a layer with a coloured square and, on top and active,
/// a layer with nothing on it.
fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 9, "height": 9})).unwrap();
    s.execute("select.saveSelection", json!({"name": "Alpha 1"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Painted"})).unwrap();
    let painted = active(&s);
    paint(&mut s, &[0.8, 0.2, 0.1, 1.0]);
    s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
    let empty = active(&s);
    (s, painted, empty)
}

fn active(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

/// Fills a square of the active layer directly: Edit > Fill lives in another engine crate.
fn paint(s: &mut Session, colour: &[f32]) {
    s.edit("square", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(6, 6, 23, 23), colour);
        Ok(())
    })
    .unwrap();
}

/// Runs `id` and checks that it is refused with the message and leaves the document, its history and the journal alone.
fn refused(s: &mut Session, id: &str, params: Value) {
    let (doc, steps, journal) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len(), s.journal.clone());
    let error = s.execute(id, params.clone()).expect_err("an empty layer is refused").to_string();
    assert!(error.ends_with(EMPTY), "{id} {params}: {error}");
    let st = s.active().unwrap();
    assert!(Arc::ptr_eq(&st.doc, &doc) && st.history.past_len() == steps, "{id} {params}: no history state");
    assert_eq!(s.journal, journal, "{id} {params}: Last Filter's source is unchanged");
}

fn runs(s: &mut Session, params: Value) {
    let steps = s.active().unwrap().history.past_len();
    s.execute(CRYSTALLIZE, params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{params}: one history state");
}

#[test]
fn an_empty_pixel_layer_is_refused_and_last_filter_keeps_the_filter_before() {
    for id in FILTERS {
        let (mut s, painted, empty) = session();
        s.execute("layer.select", json!({"layer": painted.0})).unwrap();
        s.execute("filter.pixelate.mosaic", json!({"cellSize": 5})).unwrap();
        s.execute("layer.select", json!({"layer": empty.0})).unwrap();
        refused(&mut s, id, json!({}));
        assert_eq!(crate::filters::last_filter(&s).map(|(id, _)| id).as_deref(), Some("filter.pixelate.mosaic"));
    }
}

#[test]
fn last_filter_repeating_the_filter_is_refused_on_an_empty_layer() {
    for id in FILTERS {
        let (mut s, painted, empty) = session();
        s.execute("layer.select", json!({"layer": painted.0})).unwrap();
        s.execute(id, json!({})).expect("the painted layer is not empty");
        s.execute("layer.select", json!({"layer": empty.0})).unwrap();
        refused(&mut s, "filter.lastFilter", json!({}));
    }
}

#[test]
fn the_layer_the_call_names_decides_and_not_the_active_one() {
    let (mut s, painted, empty) = session();
    runs(&mut s, json!({"cellSize": 5, "layer": painted.0}));
    s.execute("layer.select", json!({"layer": painted.0})).unwrap();
    refused(&mut s, CRYSTALLIZE, json!({"cellSize": 5, "layer": empty.0}));
}

/// The menu offers to rasterize a type layer first. Without text that leaves nothing to filter, and the refusal takes
/// the rasterize step back (#30223).
#[test]
fn a_type_layer_without_text_is_refused_after_the_rasterize_answer() {
    for id in FILTERS {
        let (mut s, ..) = session();
        s.execute("type.create", json!({"x": 2, "y": 20, "text": "", "size": 12})).unwrap();
        refused(&mut s, id, json!({"rasterize": true}));
    }
}

/// A white Background stores no pixels of its own either, but it is covered; a layer erased to nothing is empty.
#[test]
fn a_plain_background_runs_and_a_layer_of_clear_pixels_is_refused() {
    let (mut s, _, empty) = session();
    let background = s.active().unwrap().doc.layers[0].id;
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    runs(&mut s, json!({"cellSize": 5}));
    s.execute("layer.select", json!({"layer": empty.0})).unwrap();
    paint(&mut s, &[0.8, 0.2, 0.1, 0.0]);
    refused(&mut s, CRYSTALLIZE, json!({"cellSize": 5}));
}

#[test]
fn a_mask_a_channel_or_the_quick_mask_of_an_empty_layer_still_runs() {
    let (mut s, ..) = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target.layerMask", json!({})).unwrap();
    runs(&mut s, json!({"cellSize": 5}));
    let (mut s, ..) = session();
    s.execute("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    runs(&mut s, json!({"cellSize": 5}));
    let (mut s, ..) = session();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    runs(&mut s, json!({"cellSize": 5}));
    let (mut s, ..) = session();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 9, "height": 9})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    runs(&mut s, json!({"cellSize": 5}));
}

#[test]
fn a_smart_object_takes_it_as_a_smart_filter() {
    let (mut s, painted, _) = session();
    s.execute("layer.select", json!({"layer": painted.0})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    runs(&mut s, json!({"cellSize": 5}));
    let st = s.active().unwrap();
    let Some(LayerContent::Smart(sm)) = st.doc.layer(st.active_layer.unwrap()).map(|l| &l.content) else { panic!("a smart object") };
    assert_eq!(sm.smart_filters.len(), 1);
}

/// Runs `id` while a piece floats, as a command or as a background job, and checks that the refusal leaves the
/// piece floating and the document alone.
fn refused_while_floating(s: &mut Session, id: &str, call: Value, start_job: bool) {
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some(), "a piece floats");
    let (doc, steps, revision) = (st.doc.clone(), st.history.past_len(), st.revision);
    let error = if start_job { s.start(id, call).err() } else { s.execute(id, call).err() }.expect("the layer is empty");
    assert!(error.to_string().ends_with(EMPTY), "{error}");
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some(), "the piece still floats");
    assert!(Arc::ptr_eq(&st.doc, &doc) && (st.history.past_len(), st.revision) == (steps, revision), "nothing changed");
}

/// Refusing in the filter alone would drop the piece first: a Move in the history for a call that does nothing.
#[test]
fn a_refused_call_leaves_the_floating_piece_and_the_history_alone() {
    for (id, start_job) in FILTERS.into_iter().flat_map(|id| [(id, false), (id, true)]) {
        let (mut s, painted, empty) = session();
        s.execute("layer.select", json!({"layer": painted.0})).unwrap();
        s.execute("select.rect", json!({"x": 8, "y": 8, "width": 6, "height": 6})).unwrap();
        s.execute("select.float", json!({"dx": 1})).unwrap();
        refused_while_floating(&mut s, id, json!({"layer": empty.0}), start_job);
        let steps = s.active().unwrap().history.past_len();
        s.execute(id, json!({})).expect("the painted layer is not empty");
        assert_eq!(s.active().unwrap().history.past_len(), steps + 2, "the piece dropped, then the filter ran");
    }
}

/// The layer can be empty only after the drop when the drop loses its piece, as when the tiles it needs can't be
/// allocated: the refusal takes the drop back and the piece floats again. The piece is swapped for one cut from an
/// erased copy of the layer, which holds nothing, to stand in for that failure.
#[test]
fn a_refusal_after_the_drop_puts_the_floating_piece_back() {
    for (id, start_job) in FILTERS.into_iter().flat_map(|id| [(id, false), (id, true)]) {
        let (mut s, painted, _) = session();
        s.edit("an imported background", |doc, _| {
            let mut surface = Surface::with_default(PixelFormat::RGBA8, &[1.0; 4]);
            surface.fill_rect(doc.bounds(), &[0.8, 0.2, 0.1, 1.0]);
            *doc.layer_mut(painted).unwrap().surface_mut().unwrap() = surface;
            Ok(())
        })
        .unwrap();
        s.execute("layer.select", json!({"layer": painted.0})).unwrap();
        s.execute("select.all", json!({})).unwrap();
        s.execute("select.float", json!({"dx": 40})).unwrap();
        let st = s.active().unwrap();
        let mut erased = (*st.doc).clone();
        let canvas = erased.bounds();
        erased.layer_mut(painted).unwrap().surface_mut().unwrap().fill_rect(canvas, &[0.0; 4]);
        let lost = crate::float_cmds::CutParts::new(&erased, painted, false, [1.0; 4], false).unwrap();
        s.active_mut().unwrap().floating.as_mut().unwrap().parts = Arc::new(crate::float_cmds::FloatingParts::Layer(Arc::new(lost)));
        refused_while_floating(&mut s, id, json!({}), start_job);
    }
}

/// Some imported backgrounds are opaque by default. Moving all of the canvas into a piece beside it leaves the canvas
/// clear and the paint beside it, which is not an empty layer: the drop happens and the filter runs, as a command and as
/// a background job.
#[test]
fn a_piece_dropped_beside_the_canvas_on_an_opaque_default_layer_still_runs() {
    for start_job in [false, true] {
        let (mut s, painted, _) = session();
        s.edit("an imported background", |doc, _| {
            let mut surface = Surface::with_default(PixelFormat::RGBA8, &[1.0; 4]);
            surface.fill_rect(doc.bounds(), &[0.8, 0.2, 0.1, 1.0]);
            *doc.layer_mut(painted).unwrap().surface_mut().unwrap() = surface;
            Ok(())
        })
        .unwrap();
        s.execute("layer.select", json!({"layer": painted.0})).unwrap();
        s.execute("select.all", json!({})).unwrap();
        s.execute("select.float", json!({"dx": 40})).unwrap();
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "a piece floats");
        let (steps, call) = (s.active().unwrap().history.past_len(), json!({"cellSize": 5}));
        if start_job {
            let Started::Job(job) = s.start(CRYSTALLIZE, call).expect("paint beside the canvas is not empty") else { panic!("a background job") };
            s.wait_job(job).expect("the filter ran");
        } else {
            s.execute(CRYSTALLIZE, call).expect("paint beside the canvas is not empty");
        }
        let st = s.active().unwrap();
        assert!(crate::float_cmds::floating(st).is_none(), "the piece dropped");
        assert_eq!(st.history.past_len(), steps + 2, "the piece dropped, then the filter ran");
    }
}

#[test]
fn a_layer_with_pixels_only_outside_the_canvas_runs() {
    let (mut s, _, empty) = session();
    s.edit("off canvas", |doc, _| {
        doc.layer_mut(empty).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 40, 50, 50), &[0.8, 0.2, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
    runs(&mut s, json!({"cellSize": 5}));
}

/// An opaque default shows wherever nothing is stored, but a layer erased over the canvas still runs when it has paint
/// beside the canvas; the default colour there is only fill. Black & White looks at the canvas of such a layer alone and
/// refuses it, as before.
#[test]
fn an_opaque_default_layer_with_pixels_only_outside_the_canvas_runs() {
    let (mut s, _, empty) = session();
    s.edit("erased, with paint beside the canvas", |doc, _| {
        let mut surface = Surface::with_default(PixelFormat::RGBA8, &[1.0; 4]);
        surface.fill_rect(doc.bounds(), &[0.0; 4]);
        *doc.layer_mut(empty).unwrap().surface_mut().unwrap() = surface;
        Ok(())
    })
    .unwrap();
    refused(&mut s, CRYSTALLIZE, json!({"cellSize": 5}));
    s.edit("paint beside the canvas", |doc, _| {
        doc.layer_mut(empty).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 40, 50, 50), &[0.8, 0.2, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
    let error = s.execute(BLACK_WHITE_ID, json!({})).expect_err("the canvas is empty");
    assert_eq!(error.to_string(), BLACK_WHITE_EMPTY);
    runs(&mut s, json!({"cellSize": 5}));
}

/// Not measured, so they stay as they are: a selection over an empty part of a layer that has pixels elsewhere, and
/// other filters on an empty layer.
#[test]
fn an_empty_selected_part_and_other_filters_behave_as_before() {
    let (mut s, painted, empty) = session();
    s.execute("filter.pixelate.mosaic", json!({"cellSize": 5, "layer": empty.0})).expect("Mosaic is not part of this");
    s.execute("layer.select", json!({"layer": painted.0})).unwrap();
    s.execute("select.rect", json!({"x": 26, "y": 26, "width": 4, "height": 4})).unwrap();
    s.execute(CRYSTALLIZE, json!({"cellSize": 5})).expect("the layer has pixels");
}
