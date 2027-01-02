//! #31166: Motion Blur on a pixel layer with nothing on it says so instead of adding a history
//! state that changes nothing and taking Last Filter's place.

use std::sync::Arc;

use photocraft_doc::{LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::filters::MOTION_BLUR_EMPTY;
use crate::jobs::Started;

const MOTION_BLUR: &str = "filter.blur.motionBlur";
const EMPTY: &str = "Could not complete the Motion Blur command because the selected area is empty.";

/// A 32 x 32 document with a white Background, alpha channel 0, a layer with a coloured square
/// and, on top and active, a layer with nothing on it.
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

/// Runs `id` and checks that it is refused with the message and leaves the document, its history
/// and the journal alone.
fn refused(s: &mut Session, id: &str, params: Value) {
    let (doc, steps, journal) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len(), s.journal.clone());
    let error = s.execute(id, params.clone()).expect_err("an empty layer is refused").to_string();
    assert!(error.ends_with(MOTION_BLUR_EMPTY), "{id} {params}: {error}");
    assert!(error.ends_with(EMPTY), "{id} {params}: the message names Motion Blur");
    let st = s.active().unwrap();
    assert!(Arc::ptr_eq(&st.doc, &doc) && st.history.past_len() == steps, "{id} {params}: no history state");
    assert_eq!(s.journal, journal, "{id} {params}: Last Filter's source is unchanged");
}

fn runs(s: &mut Session, params: Value) {
    let steps = s.active().unwrap().history.past_len();
    s.execute(MOTION_BLUR, params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{params}: one history state");
}

#[test]
fn an_empty_pixel_layer_is_refused_and_last_filter_keeps_the_filter_before() {
    let (mut s, painted, empty) = session();
    s.execute("layer.select", json!({"layer": painted.0})).unwrap();
    s.execute("filter.pixelate.mosaic", json!({"cellSize": 5})).unwrap();
    s.execute("layer.select", json!({"layer": empty.0})).unwrap();
    refused(&mut s, MOTION_BLUR, json!({"angle": 30, "distance": 10}));
    assert_eq!(crate::filters::last_filter(&s).map(|(id, _)| id).as_deref(), Some("filter.pixelate.mosaic"));
}

#[test]
fn last_filter_repeating_motion_blur_is_refused_on_an_empty_layer() {
    let (mut s, painted, empty) = session();
    s.execute("layer.select", json!({"layer": painted.0})).unwrap();
    runs(&mut s, json!({"angle": 30, "distance": 10}));
    s.execute("layer.select", json!({"layer": empty.0})).unwrap();
    refused(&mut s, "filter.lastFilter", json!({}));
}

#[test]
fn the_layer_the_call_names_decides_and_not_the_active_one() {
    let (mut s, painted, empty) = session();
    // The active layer has pixels while the named one is empty: refused.
    s.execute("layer.select", json!({"layer": painted.0})).unwrap();
    refused(&mut s, MOTION_BLUR, json!({"angle": 30, "distance": 10, "layer": empty.0}));
    // The other way round: the named layer has pixels, so it runs.
    s.execute("layer.select", json!({"layer": empty.0})).unwrap();
    runs(&mut s, json!({"angle": 30, "distance": 10, "layer": painted.0}));
}

/// A white Background stores no pixels of its own either, but it is covered; a layer erased to
/// nothing is empty.
#[test]
fn a_plain_background_runs_and_a_layer_of_clear_pixels_is_refused() {
    let (mut s, _, empty) = session();
    let background = s.active().unwrap().doc.layers[0].id;
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    runs(&mut s, json!({"angle": 30, "distance": 10}));
    s.execute("layer.select", json!({"layer": empty.0})).unwrap();
    paint(&mut s, &[0.8, 0.2, 0.1, 0.0]);
    refused(&mut s, MOTION_BLUR, json!({"angle": 30, "distance": 10}));
}

#[test]
fn a_mask_a_channel_or_the_quick_mask_of_an_empty_layer_still_runs() {
    let (mut s, ..) = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target.layerMask", json!({})).unwrap();
    runs(&mut s, json!({"angle": 30, "distance": 10}));
    let (mut s, ..) = session();
    s.execute("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    runs(&mut s, json!({"angle": 30, "distance": 10}));
    let (mut s, ..) = session();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    runs(&mut s, json!({"angle": 30, "distance": 10}));
    let (mut s, ..) = session();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 9, "height": 9})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    runs(&mut s, json!({"angle": 30, "distance": 10}));
}

#[test]
fn a_smart_object_takes_it_as_a_smart_filter() {
    let (mut s, painted, _) = session();
    s.execute("layer.select", json!({"layer": painted.0})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    runs(&mut s, json!({"angle": 30, "distance": 10}));
    let st = s.active().unwrap();
    let Some(LayerContent::Smart(sm)) = st.doc.layer(st.active_layer.unwrap()).map(|l| &l.content) else { panic!("a smart object") };
    assert_eq!(sm.smart_filters.len(), 1);
    assert_eq!(sm.smart_filters[0].command, MOTION_BLUR);
}

/// Runs Motion Blur while a piece floats, as a command or as a background job, and checks that the
/// refusal leaves the piece floating and the document alone.
fn refused_while_floating(s: &mut Session, call: Value, start_job: bool) {
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some(), "a piece floats");
    let (doc, steps, revision) = (st.doc.clone(), st.history.past_len(), st.revision);
    let error = if start_job { s.start(MOTION_BLUR, call).err() } else { s.execute(MOTION_BLUR, call).err() }.expect("the layer is empty");
    assert!(error.to_string().ends_with(MOTION_BLUR_EMPTY), "{error}");
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some(), "the piece still floats");
    assert!(Arc::ptr_eq(&st.doc, &doc) && (st.history.past_len(), st.revision) == (steps, revision), "nothing changed");
}

/// Refusing in the filter alone would drop the piece first: a Move in the history for a call that
/// does nothing.
#[test]
fn a_refused_call_leaves_the_floating_piece_and_the_history_alone() {
    for start_job in [false, true] {
        let (mut s, painted, empty) = session();
        s.execute("layer.select", json!({"layer": painted.0})).unwrap();
        s.execute("select.rect", json!({"x": 8, "y": 8, "width": 6, "height": 6})).unwrap();
        s.execute("select.float", json!({"dx": 1})).unwrap();
        refused_while_floating(&mut s, json!({"angle": 30, "distance": 10, "layer": empty.0}), start_job);
        let steps = s.active().unwrap().history.past_len();
        s.execute(MOTION_BLUR, json!({"angle": 30, "distance": 10})).expect("the painted layer is not empty");
        assert_eq!(s.active().unwrap().history.past_len(), steps + 2, "the piece dropped, then the filter ran");
    }
}

/// Some imported backgrounds are opaque by default. Moving all of the canvas into a piece beside
/// it leaves the canvas clear and the paint beside it, which is not an empty layer: the drop
/// happens and the filter runs, as a command and as a background job.
#[test]
fn a_piece_dropped_beside_the_canvas_on_an_opaque_default_layer_still_runs() {
    for start_job in [false, true] {
        let (mut s, painted, _) = session();
        s.edit("an imported background", |doc, _| {
            let mut surface = photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::RGBA8, &[1.0; 4]);
            surface.fill_rect(doc.bounds(), &[0.8, 0.2, 0.1, 1.0]);
            *doc.layer_mut(painted).unwrap().surface_mut().unwrap() = surface;
            Ok(())
        })
        .unwrap();
        s.execute("layer.select", json!({"layer": painted.0})).unwrap();
        s.execute("select.all", json!({})).unwrap();
        s.execute("select.float", json!({"dx": 40})).unwrap();
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "a piece floats");
        let (steps, call) = (s.active().unwrap().history.past_len(), json!({"angle": 30, "distance": 10}));
        if start_job {
            let Started::Job(job) = s.start(MOTION_BLUR, call).expect("paint beside the canvas is not empty") else { panic!("a background job") };
            s.wait_job(job).expect("the filter ran");
        } else {
            s.execute(MOTION_BLUR, call).expect("paint beside the canvas is not empty");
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
    runs(&mut s, json!({"angle": 30, "distance": 10}));
}

#[test]
fn an_empty_selected_part_and_other_filters_behave_as_before() {
    let (mut s, painted, empty) = session();
    s.execute("filter.noise.dustAndScratches", json!({"radius": 5, "layer": empty.0})).expect("Dust & Scratches is not part of this");
    s.execute("layer.select", json!({"layer": painted.0})).unwrap();
    s.execute("select.rect", json!({"x": 26, "y": 26, "width": 4, "height": 4})).unwrap();
    runs(&mut s, json!({"angle": 30, "distance": 10}));
}
