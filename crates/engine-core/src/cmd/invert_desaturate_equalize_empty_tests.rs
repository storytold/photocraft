//! #30385: Invert, Desaturate and Equalize refuse to run where they have nothing to change, without a history state.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const INVERT: &str = "image.adjustments.invert";
const DESATURATE: &str = "image.adjustments.desaturate";
const EQUALIZE: &str = "image.adjustments.equalize";
const ALL: [&str; 3] = [INVERT, DESATURATE, EQUALIZE];

/// The white Background and an empty layer above it, which is active.
fn empty_layer(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

/// Two coloured squares at 4,4 to 12,12 and 12,4 to 20,12 on the layer.
fn painted(depth: u32) -> Session {
    let mut s = empty_layer(depth);
    crate::tests::fill_active(&mut s, Some(Rect::new(4, 4, 12, 12)), "#c04020");
    crate::tests::fill_active(&mut s, Some(Rect::new(12, 4, 20, 12)), "#305070");
    s
}

fn select(s: &mut Session, x: i32, y: i32, side: i32) {
    s.execute("select.rect", json!({"x": x, "y": y, "width": side, "height": side})).unwrap();
}

fn layer_pixels(s: &Session) -> Vec<f32> {
    let state = s.active().unwrap();
    state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap().read_region(state.doc.bounds())
}

fn assert_refused(s: &mut Session, id: &str, params: Value, why: &str) {
    let state = s.active_mut().unwrap();
    state.saved_revision = state.revision;
    let (steps, pixels) = (state.history.past_len(), layer_pixels(s));
    let error = s.execute(id, params).expect_err(id).to_string();
    assert!(error.contains(why), "{id}: {error}");
    let state = s.active().unwrap();
    assert_eq!(state.history.past_len(), steps, "{id}: no history state");
    assert!(!state.is_dirty(), "{id}: the document is not changed");
    assert_eq!(layer_pixels(s), pixels, "{id}");
}

fn assert_runs(s: &mut Session, id: &str) {
    let steps = s.active().unwrap().history.past_len();
    s.execute(id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{id}");
}

#[test]
fn invert_and_equalize_refuse_an_empty_layer() {
    for depth in [8, 16] {
        for id in [INVERT, EQUALIZE] {
            assert_refused(&mut empty_layer(depth), id, json!({}), "layer is empty");
        }
    }
}

#[test]
fn a_selection_beside_the_pixels_is_refused() {
    for depth in [8, 16] {
        for id in ALL {
            let mut s = painted(depth);
            select(&mut s, 22, 22, 6);
            assert_refused(&mut s, id, json!({}), "area is empty");
        }
    }
}

/// Erased pixels keep their colour, but they are as empty as pixels that were never painted.
#[test]
fn pixels_with_alpha_0_count_as_empty() {
    for id in [INVERT, EQUALIZE] {
        let mut s = empty_layer(8);
        s.edit("erased", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(4, 4, 12, 12), &[1.0, 0.5, 0.0, 0.0]);
            Ok(())
        })
        .unwrap();
        assert_refused(&mut s, id, json!({}), "layer is empty");
    }
}

#[test]
fn equalize_refuses_a_single_brightness_value() {
    let mut s = empty_layer(8);
    crate::tests::fill_active(&mut s, None, "#5a5a5a");
    assert_refused(&mut s, EQUALIZE, json!({}), "one brightness value");
    // Another value outside the selection does not count, whichever area Equalize then changes.
    crate::tests::fill_active(&mut s, Some(Rect::new(20, 20, 30, 30)), "#a0a0a0");
    select(&mut s, 2, 2, 8);
    for only in [true, false] {
        assert_refused(&mut s, EQUALIZE, json!({"selectedAreaOnly": only}), "one brightness value");
    }
    s.execute("select.deselect", json!({})).unwrap();
    assert_runs(&mut s, EQUALIZE);
}

/// Passes without the fix too, like the tests below it.
#[test]
fn all_three_still_run_where_they_find_pixels() {
    for id in ALL {
        assert_runs(&mut painted(8), id);
        let mut s = painted(8);
        // One corner of the selection reaches one pixel of each square.
        select(&mut s, 11, 11, 10);
        assert_runs(&mut s, id);
        // The Background has no transparency, so black there is no empty area.
        let mut s = painted(8);
        s.execute("layer.select", json!({"layer": s.active().unwrap().doc.layers[0].id.0})).unwrap();
        crate::tests::fill_active(&mut s, Some(Rect::new(0, 0, 8, 8)), "#000000");
        select(&mut s, 4, 4, 8);
        assert_runs(&mut s, id);
    }
}

/// Such a selection stores only the part that is not selected.
#[test]
fn a_selection_with_everything_but_a_hole_covers_the_pixels() {
    for id in ALL {
        let mut s = painted(8);
        s.edit("everything but a corner", |doc, _| {
            let mut mask = photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[1.0]);
            mask.fill_rect(Rect::new(0, 0, 3, 3), &[0.0]);
            doc.selection = Some(mask);
            Ok(())
        })
        .unwrap();
        assert_runs(&mut s, id);
    }
}

/// Not measured, so unchanged.
#[test]
fn desaturate_still_runs_on_an_empty_layer() {
    assert_runs(&mut empty_layer(8), DESATURATE);
}

#[test]
fn a_layer_mask_is_not_checked() {
    let mut s = empty_layer(8);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target.layerMask", json!({})).unwrap();
    assert_runs(&mut s, INVERT);
}

fn floats(s: &Session) -> bool {
    crate::float_cmds::floating(s.active().unwrap()).is_some()
}

/// A floating mask takes the selection with it, here from an empty area onto the squares. The commands then name the
/// pixels, since the mask is the target.
#[test]
fn a_selection_that_drops_on_the_pixels_is_not_refused() {
    for id in ALL {
        let mut s = painted(8);
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        select(&mut s, 20, 20, 8);
        s.execute("select.float", json!({"dx": -12, "dy": -12, "target": "mask"})).unwrap();
        assert!(floats(&s));
        let before = layer_pixels(&s);
        s.execute(id, json!({"target": "pixels"})).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_ne!(layer_pixels(&s), before, "{id}");
    }
}

/// Only one of the two brightness values is left on the canvas once the piece drops.
#[test]
fn a_piece_that_drops_with_one_brightness_value_stays_floating() {
    let mut s = empty_layer(8);
    crate::tests::fill_active(&mut s, Some(Rect::new(0, 4, 8, 12)), "#404040");
    crate::tests::fill_active(&mut s, Some(Rect::new(8, 4, 16, 12)), "#a0a0a0");
    s.execute("select.rect", json!({"x": 0, "y": 4, "width": 16, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": -8})).unwrap();
    assert_refused(&mut s, EQUALIZE, json!({}), "one brightness value");
    assert!(floats(&s), "the piece still floats");
}
