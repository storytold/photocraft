//! #19800: `\` (`layer.toggleMaskOverlay`) cycles normal > overlay > normal, so from the black and
//! white mask view it returns to the normal composite first and a second `\` shows the overlay.
//! Before, the first `\` jumped from the black and white view straight to the overlay.

use serde_json::json;

use crate::Session;

/// A 300 x 200 RGB 8-bit document with a layer that has a layer mask revealing the rectangle
/// 100,50 - 200,150, that layer active. Only the view state is under test, so the mask is written
/// on the document directly (the paint commands are not installed in this crate's session).
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Green"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
    let layer = doc.layers.last_mut().expect("the new layer");
    let mask = layer.mask.as_mut().expect("the layer mask");
    for y in 0..200 {
        for x in 0..300 {
            let shown = (100..200).contains(&x) && (50..150).contains(&y);
            mask.surface.write_pixel(x, y, &[if shown { 1.0 } else { 0.0 }]);
        }
    }
    s
}

/// The shown mask view's mode; `None` is the normal composite.
fn mode(s: &Session) -> Option<&'static str> {
    let st = s.active().unwrap();
    let shown = crate::cmd::mask_view_cmds::current(st)?;
    Some(match shown.mode {
        crate::cmd::mask_view_cmds::MaskViewMode::Gray => "gray",
        crate::cmd::mask_view_cmds::MaskViewMode::Overlay => "overlay",
    })
}

#[test]
fn backslash_from_the_black_and_white_view_returns_to_the_normal_composite() {
    let mut s = session();
    let steps = s.active().unwrap().history.past_len();

    s.execute("view.layerMask", json!({"mode": "gray"})).unwrap();
    assert_eq!(mode(&s), Some("gray"));

    s.execute("layer.toggleMaskOverlay", json!({})).unwrap();
    assert_eq!(mode(&s), None, "the first `\\` leaves the black and white view for the normal composite");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "a view change adds no history step");

    s.execute("layer.toggleMaskOverlay", json!({})).unwrap();
    assert_eq!(mode(&s), Some("overlay"), "a second `\\` shows the overlay");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "a view change adds no history step");
}

#[test]
fn backslash_from_the_normal_view_and_the_overlay_keeps_todays_cycle() {
    let mut s = session();
    assert_eq!(mode(&s), None);
    s.execute("layer.toggleMaskOverlay", json!({})).unwrap();
    assert_eq!(mode(&s), Some("overlay"));
    s.execute("layer.toggleMaskOverlay", json!({})).unwrap();
    assert_eq!(mode(&s), None, "`\\` from the overlay goes back to the normal view");
    s.execute("layer.toggleMaskOverlay", json!({})).unwrap();
    assert_eq!(mode(&s), Some("overlay"));
}

#[test]
fn the_view_command_and_the_key_agree_on_the_cycle() {
    // The task bar's mask view menu follows `view.layerMask {mode:"toggleOverlay"}`, the command
    // `\` runs: the same cycle from every view.
    for (start, after_first, after_second) in [("gray", None, Some("overlay")), ("overlay", None, Some("overlay")), ("off", Some("overlay"), None)] {
        let mut s = session();
        s.execute("view.layerMask", json!({"mode": start})).unwrap();
        s.execute("view.layerMask", json!({"mode": "toggleOverlay"})).unwrap();
        assert_eq!(mode(&s), after_first, "from {start}: the first toggle");
        s.execute("view.layerMask", json!({"mode": "toggleOverlay"})).unwrap();
        assert_eq!(mode(&s), after_second, "from {start}: the second toggle");
    }
}

#[test]
fn toggle_gray_is_unchanged() {
    let mut s = session();
    s.execute("view.layerMask", json!({"mode": "toggleGray"})).unwrap();
    assert_eq!(mode(&s), Some("gray"));
    s.execute("view.layerMask", json!({"mode": "toggleGray"})).unwrap();
    assert_eq!(mode(&s), None);
    // From the overlay, toggleGray shows the black and white view (it only asks about gray).
    s.execute("view.layerMask", json!({"mode": "overlay"})).unwrap();
    s.execute("view.layerMask", json!({"mode": "toggleGray"})).unwrap();
    assert_eq!(mode(&s), Some("gray"));
}
