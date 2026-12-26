//! #28764: a filter run on a Smart Object becomes a Smart Filter, whose own opacity and blend mode do what Fade
//! would. Edit › Fade is then unavailable, with a reason pointing to the filter's blending options, and `edit.fade`
//! is refused with the same reason. Fade after a filter on a pixel layer works as before.

use super::*;

/// A 64 x 48 document whose active layer has a painted block, as a pixel layer or (`smart`) a Smart Object.
fn session(smart: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(8, 8, 40, 30), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    if smart {
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    }
    s
}

#[test]
fn fade_is_unavailable_after_a_smart_filter() {
    let mut s = session(true);
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    let reason = can_fade(&s).expect_err("Fade is unavailable after a Smart Filter");
    assert!(reason.contains("Smart Filter") && reason.contains("Blending Options"), "{reason}");
    let err = s.execute("edit.fade", json!({"opacity": 50})).unwrap_err().to_string();
    assert!(err.contains("Smart Filter") && err.contains("Blending Options"), "the command gives the same reason: {err}");
}

#[test]
fn fade_after_a_filter_on_a_pixel_layer_still_works() {
    let mut s = session(false);
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    assert!(can_fade(&s).is_ok(), "{:?}", can_fade(&s));
    s.execute("edit.fade", json!({"opacity": 50})).unwrap();
}
