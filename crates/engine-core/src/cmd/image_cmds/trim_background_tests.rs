//! #26687: Trim based on Transparent pixels is refused while a Background layer is visible, as in the reference
//! application: an opaque Background leaves nothing to trim, so the command changes nothing and adds no step. With
//! the Background hidden, or none, it trims to the visible content as before.

use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

/// 400 x 300 px, white Background, a layer with a red 100 x 80 rectangle at (50,40) and a green 60 x 50 one at (200,150).
fn doc() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    for (rect, color) in [(Rect::new(50, 40, 150, 120), [1.0, 0.0, 0.0, 1.0]), (Rect::new(200, 150, 260, 200), [0.0, 1.0, 0.0, 1.0])] {
        paint(&mut s, rect, color);
    }
    s
}

/// Paints `rect` of the active layer in `rgba`.
pub(super) fn paint(s: &mut Session, rect: Rect, rgba: [f32; 4]) {
    s.edit("Paint", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let format = surface.format();
        let pixel = photocraft_raster::from_rgba(&format, rgba);
        let count = usize::try_from(rect.width() * rect.height()).unwrap();
        let pixels: Vec<_> = std::iter::repeat_n(pixel, count).flatten().collect();
        surface.write_region(rect, &pixels);
        Ok(())
    })
    .unwrap();
}

/// The bottom layer locked as a Background is: transparency and position, and its own mark.
fn lock_as_background(s: &mut Session) {
    s.execute("layer.lockLayers", json!({"transparency": true, "position": true})).unwrap();
    s.edit("Mark the Background", |doc, _| {
        doc.layers[0].background = true;
        Ok(())
    })
    .unwrap();
}

fn size(s: &Session) -> (u32, u32) {
    let d = &s.active().unwrap().doc;
    (d.size.width, d.size.height)
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

fn background_id(s: &Session) -> u64 {
    s.active().unwrap().doc.background().expect("a Background").id.0
}

#[test]
fn transparent_pixels_is_refused_while_a_background_is_visible() {
    let mut s = doc();
    let before = steps(&s);
    let err = s.execute("image.trim", json!({"basedOn": "transparent"})).unwrap_err().to_string();
    assert!(err.contains("the parameters are not valid at this time"), "{err}");
    assert_eq!(size(&s), (400, 300), "nothing trimmed");
    assert_eq!(steps(&s), before, "no History step");
    // The default is Transparent pixels, so an empty call is refused too.
    assert!(s.execute("image.trim", json!({})).is_err());
    assert_eq!(size(&s), (400, 300));
}

#[test]
fn the_pixel_colour_choices_still_trim_with_a_background() {
    let mut s = doc();
    // The Background is white everywhere the rectangles are not, so the top-left colour trims to them.
    s.execute("image.trim", json!({"basedOn": "topLeft"})).unwrap();
    assert_eq!(size(&s), (210, 160));
}

#[test]
fn transparent_pixels_trims_with_the_background_hidden_or_gone() {
    let mut s = doc();
    let id = background_id(&s);
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    s.execute("image.trim", json!({"basedOn": "transparent"})).unwrap();
    assert_eq!(size(&s), (210, 160), "hidden Background");

    let mut s = doc();
    let id = background_id(&s);
    s.execute("layer.delete", json!({"layer": id})).unwrap();
    s.execute("image.trim", json!({"basedOn": "transparent"})).unwrap();
    assert_eq!(size(&s), (210, 160), "no Background");
}

#[test]
fn refusal_follows_the_documents_background() {
    let mut s = doc();
    assert!(super::trim_transparent_refused(&s.active().unwrap().doc));
    let id = background_id(&s);
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    assert!(!super::trim_transparent_refused(&s.active().unwrap().doc));
}

/// Every command drops a floating selection before it runs, which moves pixels and adds a step: a refused Trim must
/// be turned down before that. The pixel colour choices still drop it and trim.
#[test]
fn a_refused_trim_leaves_a_floating_selection_floating() {
    let mut s = doc();
    s.execute("select.rect", json!({"x": 50, "y": 40, "width": 100, "height": 80})).unwrap();
    s.execute("select.float", json!({"dx": 5})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let past = steps(&s);
    for params in [json!({"basedOn": "transparent"}), json!({})] {
        assert!(s.execute("image.trim", params.clone()).is_err(), "{params}");
        let st = s.active().unwrap();
        assert!(st.floating.is_some(), "{params}: the piece dropped");
        assert!(std::sync::Arc::ptr_eq(&before, &st.doc), "{params}: the document changed");
        assert_eq!(steps(&s), past, "{params}: a step was recorded");
    }
    s.execute("image.trim", json!({"basedOn": "topLeft"})).unwrap();
    // The red rectangle moved 5 px right: x 55..260, y 40..200.
    assert_eq!(size(&s), (205, 160));
}

/// Transparency and position locks on an ordinary bottom layer give it a Background's traits; its clear margins trim
/// all the same.
#[test]
fn a_locked_bottom_layer_with_clear_margins_still_trims() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    paint(&mut s, Rect::new(50, 40, 150, 120), [1.0, 0.0, 0.0, 1.0]);
    lock_as_background(&mut s);
    assert!(s.active().unwrap().doc.background().is_some(), "the mark and the locks give it a Background's traits");
    s.execute("image.trim", json!({"basedOn": "transparent"})).unwrap();
    assert_eq!(size(&s), (100, 80));
}

/// Only the canvas counts: pixels a crop kept outside it, or a few at its corners, make the layer's bounds contain the
/// canvas without covering it, and the flattened image still has clear margins to trim.
#[test]
fn a_locked_bottom_layer_is_judged_by_the_pixels_inside_the_canvas() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    paint(&mut s, Rect::new(50, 40, 150, 120), [1.0, 0.0, 0.0, 1.0]);
    for outside in [Rect::new(-10, -10, -9, -9), Rect::new(400, 300, 401, 301)] {
        paint(&mut s, outside, [0.0, 0.0, 1.0, 1.0]);
    }
    lock_as_background(&mut s);
    assert!(s.active().unwrap().doc.background().is_some(), "the mark and the locks give it a Background's traits");
    assert!(!super::trim_transparent_refused(&s.active().unwrap().doc), "pixels outside the canvas");
    s.execute("image.trim", json!({"basedOn": "transparent"})).unwrap();
    assert_eq!(size(&s), (100, 80));

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    for rect in [Rect::new(50, 40, 150, 120), Rect::new(0, 0, 1, 1), Rect::new(399, 299, 400, 300)] {
        paint(&mut s, rect, [1.0, 0.0, 0.0, 1.0]);
    }
    lock_as_background(&mut s);
    assert!(!super::trim_transparent_refused(&s.active().unwrap().doc), "pixels at two corners");
}

/// A large solid Background is judged tile by tile, not pixel by pixel, and a canvas over the render cap is left to
/// the flatten limit: both answer at once.
#[test]
fn a_large_background_is_judged_without_reading_every_pixel() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 30000, "height": 30000, "background": "white"})).unwrap();
    assert!(super::trim_transparent_refused(&s.active().unwrap().doc));
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40000, "height": 40000, "background": "white"})).unwrap();
    assert!(!super::trim_transparent_refused(&s.active().unwrap().doc));
    let err = s.execute("image.trim", json!({"basedOn": "transparent"})).unwrap_err().to_string();
    assert!(err.contains("too large"), "{err}");
}

/// A floating copy can make the stored Background cover the canvas, which Trim then refuses: the refusal puts the
/// piece, the pixels and the History back as they were.
#[test]
fn a_trim_refused_after_the_drop_restores_the_floating_selection() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    paint(&mut s, Rect::new(0, 0, 200, 300), [1.0, 0.0, 0.0, 1.0]);
    lock_as_background(&mut s);
    assert!(!super::trim_transparent_refused(&s.active().unwrap().doc), "the left half only");
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 200, "height": 300})).unwrap();
    // A step undone, so there is a state to redo: the drop would discard it.
    paint(&mut s, Rect::new(10, 10, 20, 20), [0.0, 1.0, 0.0, 1.0]);
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().history.can_redo());
    s.execute("select.float", json!({"copy": true, "dx": 200})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let past = steps(&s);
    let err = s.execute("image.trim", json!({"basedOn": "transparent"})).unwrap_err().to_string();
    assert!(err.contains("the parameters are not valid at this time"), "{err}");
    let st = s.active().unwrap();
    assert!(st.history.can_redo(), "the redo state was lost");
    assert!(st.floating.is_some(), "the piece dropped");
    assert!(std::sync::Arc::ptr_eq(&before, &st.doc), "the document changed");
    assert_eq!(steps(&s), past, "a step was recorded");
}

/// The compositor multiplies a layer by its mask, so a masked-out margin is clear in the flattened image even where
/// the layer's own pixels are opaque; such a bottom layer is no Background and trims to the masked area.
#[test]
fn a_locked_bottom_layer_with_a_mask_still_trims() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    paint(&mut s, Rect::new(0, 0, 400, 300), [1.0, 0.0, 0.0, 1.0]);
    s.execute("select.rect", json!({"x": 50, "y": 40, "width": 100, "height": 80})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    lock_as_background(&mut s);
    assert!(s.active().unwrap().doc.background().is_some(), "the mark and the locks give it a Background's traits");
    assert!(!super::trim_transparent_refused(&s.active().unwrap().doc));
    s.execute("image.trim", json!({"basedOn": "transparent"})).unwrap();
    assert_eq!(size(&s), (100, 80));
}

/// Opacity, fill and Blend If can hide a bottom layer's opaque pixels, so one that covers the canvas with any of them
/// is no Background: it trims to the content above it.
#[test]
fn a_locked_bottom_layer_that_does_not_show_still_trims() {
    for (command, params) in [
        ("layer.setProps", json!({"opacity": 0.0})),
        ("layer.setProps", json!({"fill": 0.0})),
        ("layer.layerStyle.blendingOptions", json!({"blendIf": {"thisLayer": [200, 255]}})),
    ] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
        paint(&mut s, Rect::new(0, 0, 400, 300), [1.0, 0.0, 0.0, 1.0]);
        s.execute(command, params.clone()).unwrap();
        lock_as_background(&mut s);
        s.execute("layer.new.layer", json!({})).unwrap();
        paint(&mut s, Rect::new(50, 40, 150, 120), [0.0, 1.0, 0.0, 1.0]);
        assert!(s.active().unwrap().doc.background().is_some(), "{params}: the mark and the locks give it a Background's traits");
        assert!(!super::trim_transparent_refused(&s.active().unwrap().doc), "{params}");
        s.execute("image.trim", json!({"basedOn": "transparent"})).unwrap();
        assert_eq!(size(&s), (100, 80), "{params}");
    }
}

/// A `basedOn` that is neither pixel colour choice is judged by transparency, so it is refused like Transparent pixels.
#[test]
fn an_unrecognised_based_on_is_refused_like_transparent_pixels() {
    let mut s = doc();
    let before = steps(&s);
    for params in [json!({"basedOn": "Transparent"}), json!({"basedOn": "none"}), json!({"basedOn": 3})] {
        assert!(s.execute("image.trim", params.clone()).is_err(), "{params}");
        assert_eq!(size(&s), (400, 300), "{params}");
        assert_eq!(steps(&s), before, "{params}: a step was recorded");
    }
}
