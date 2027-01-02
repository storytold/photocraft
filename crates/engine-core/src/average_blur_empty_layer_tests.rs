//! #30050: Average with a selection that holds only empty pixels is refused, also when the layer has content elsewhere.
//! `empty_layer_named_refusal_tests` covers the empty layer itself.

use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;
use crate::filters::SELECTED_AREA_EMPTY;

const AVERAGE: &str = "filter.blur.average";

/// A 20 x 10 px layer painted at x 0 to 9, as measured, with a selection at `x`.
fn session(x: i32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 10, "background": "transparent"})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": x, "y": 2, "width": 5, "height": 5})).unwrap();
    s
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn a_selection_of_empty_pixels_is_refused_and_changes_nothing() {
    let mut s = session(12);
    let (doc, count) = (s.active().unwrap().doc.clone(), steps(&s));
    let error = s.execute(AVERAGE, json!({})).unwrap_err().to_string();
    assert!(error.ends_with(SELECTED_AREA_EMPTY), "{error}");
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc));
    assert_eq!(steps(&s), count);
}

#[test]
fn one_visible_pixel_no_selection_and_a_mask_still_run() {
    let mut s = session(9);
    s.execute(AVERAGE, json!({})).unwrap();
    let mut s = session(12);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute(AVERAGE, json!({"target": "mask"})).unwrap();
    let mut s = session(12);
    s.execute("select.deselect", json!({})).unwrap();
    s.execute(AVERAGE, json!({})).unwrap();
}

/// Pixels far apart on a large layer: only the stored tiles are read, unless the layer is opaque where nothing is stored.
#[test]
fn only_tiles_that_can_show_paint_are_read() {
    let canvas = Rect::new(0, 0, 8192, 8192);
    let mut sparse = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
    sparse.fill_rect(Rect::new(8191, 8191, 8192, 8192), &[1.0, 0.0, 0.0, 1.0]);
    assert_eq!(crate::filters::tiles_with_alpha(&sparse, canvas).count(), 1);
    let mut opaque = photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::RGBA8, &[1.0, 1.0, 1.0, 1.0]);
    opaque.fill_rect(Rect::new(8191, 8191, 8192, 8192), &[1.0, 0.0, 0.0, 1.0]);
    assert_eq!(crate::filters::tiles_with_alpha(&opaque, canvas).count(), canvas.tiles().count());
}

/// Layers that are opaque where nothing is stored: a selection there still has pixels to average.
#[test]
fn an_opaque_default_counts_as_paint() {
    let mut s = session(12);
    s.edit("opaque", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        *surface = photocraft_raster::Surface::with_default(surface.format(), &[1.0, 1.0, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute(AVERAGE, json!({})).unwrap();
}

/// Not measured there: they can still spread colour into the selection.
#[test]
fn blur_and_blur_more_run_on_a_selection_beside_the_content() {
    for id in ["filter.blur.blur", "filter.blur.blurMore"] {
        let mut s = session(12);
        let count = steps(&s);
        s.execute(id, json!({})).unwrap();
        assert_eq!(steps(&s), count + 1, "{id}");
    }
}

/// The piece drops before the filter runs and takes the selection along, so what lies under it then decides.
#[test]
fn a_floating_piece_is_judged_where_it_drops() {
    // The mask's part is cut beside the layer's paint and dropped on it.
    let floated = |x: i32, dx: i32| {
        let mut s = session(x);
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("select.rect", json!({"x": x, "y": 2, "width": 5, "height": 5})).unwrap();
        s.execute("select.float", json!({"dx": dx, "dy": 0, "target": "mask"})).unwrap();
        s
    };
    let mut s = floated(12, -10);
    s.execute(AVERAGE, json!({"target": "pixels"})).unwrap();

    let mut s = floated(2, 10);
    let count = steps(&s);
    let error = s.execute(AVERAGE, json!({"target": "pixels"})).unwrap_err().to_string();
    assert!(error.ends_with(SELECTED_AREA_EMPTY), "{error}");
    assert_eq!(steps(&s), count);
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
}

/// A piece dropped beside the canvas is paint in the selection, so Average runs as before, though it shows nothing.
#[test]
fn a_piece_dropped_beside_the_canvas_is_not_called_empty() {
    let mut s = session(2);
    s.execute("select.float", json!({"dx": 30, "dy": 0})).unwrap();
    s.execute(AVERAGE, json!({})).unwrap();
}
