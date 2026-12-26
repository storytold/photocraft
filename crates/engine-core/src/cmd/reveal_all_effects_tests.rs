//! Image › Reveal All counts a layer's effects that reach past the canvas (#30430).

use super::extra_cmds::reveal_all_bounds;
use super::*;

fn session_with_square(effect: bool) -> Session {
    session_with_square_at(effect, Rect::new(140, 60, 180, 100))
}

fn session_with_square_at(effect: bool, square: Rect) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "depth": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, a| {
        doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(square, &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    if effect {
        s.execute("layer.layerStyle.dropShadow", json!({"angle": 135, "useGlobalLight": false, "distance": 30, "size": 0, "opacity": 1.0})).unwrap();
    }
    s
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

#[test]
fn reveal_all_grows_to_a_drop_shadow_past_the_canvas() {
    let mut s = session_with_square(true);
    let b = reveal_all_bounds(doc(&s));
    assert_eq!((b.x0, b.y0), (0, 0), "nothing grows at the top or left");
    assert!(b.x1 > 200 && b.y1 > 100, "the canvas grows right and down to the shadow: {b:?}");
    // 30 px at 135 degrees moves the 40 x 40 square by about 21 px right and down (the upper bound of
    // the compositor would be 30 px on every side).
    assert_eq!((b.x1, b.y1), (201, 121));
    s.execute("image.revealAll", json!({})).unwrap();
    let d = doc(&s);
    assert_eq!((d.size.width, d.size.height), (b.width(), b.height()));
    assert_eq!(s.active().unwrap().history.entries().last().map(String::as_str), Some("Reveal All"));
}

#[test]
fn reveal_all_with_the_shadow_inside_the_canvas_changes_nothing() {
    // The same shadow, on a layer well inside the canvas.
    let mut s = session_with_square_at(true, Rect::new(20, 10, 60, 50));
    assert_eq!(reveal_all_bounds(doc(&s)), doc(&s).bounds());
    let steps = s.active().unwrap().history.past_len();
    let r = s.execute("image.revealAll", json!({})).unwrap();
    assert_eq!(r["changed"], json!(false));
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no history state");
}

#[test]
fn reveal_all_without_effects_keeps_the_canvas() {
    let mut s = session_with_square(false);
    assert_eq!(reveal_all_bounds(doc(&s)), doc(&s).bounds());
    let steps = s.active().unwrap().history.past_len();
    s.execute("image.revealAll", json!({})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

#[test]
fn reveal_all_ignores_a_hidden_layers_effects() {
    let mut s = session_with_square(true);
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("hide", |doc, _| {
        doc.layer_mut(id).unwrap().visible = false;
        Ok(())
    })
    .unwrap();
    assert_eq!(reveal_all_bounds(doc(&s)), doc(&s).bounds(), "today's behaviour: a hidden layer's effects don't count");
}
