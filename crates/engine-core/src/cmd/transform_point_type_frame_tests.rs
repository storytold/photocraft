//! #20036: Free Transform on a lone point type layer frames its text box (origin to advance end,
//! line top to bottom), not the rendered ink; pixel layers and several layers keep their frame.

use super::*;
use crate::Session;

/// A document with point text "Hello" whose baseline origin is at (`ORIGIN_X`, 60).
const ORIGIN_X: i32 = 20;

fn point_text() -> (Session, LayerId) {
    point_text_sized(36)
}

fn point_text_sized(size: u32) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120})).unwrap();
    s.execute("type.create", json!({"x": ORIGIN_X, "y": 60, "text": "Hello", "size": size})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    (s, id)
}

fn ink(s: &Session, id: LayerId) -> Rect {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds()
}

#[test]
fn a_point_type_frame_is_its_text_box_not_its_ink() {
    let (mut s, id) = point_text();
    let ink = ink(&s, id);
    let st = s.active().unwrap();
    let frame = transform_frame(&st.doc, st.doc.layer(id).unwrap());
    assert!(ink.width() > 0 && ink.height() > 0, "the text renders");
    assert!(frame.x0 <= ORIGIN_X && frame.x0 >= ORIGIN_X - 1, "the box starts at the origin's x: {frame:?}");
    assert!(frame.width() > ink.width() && frame.height() > ink.height(), "the box is wider and taller than the ink: {frame:?} vs {ink:?}");
    assert_eq!(frame.union(&ink), frame, "the box holds the ink");
    // Free Transform without `rect` and the presets start from the same box.
    assert_eq!(transform_frame_of(&st.doc, &[id]), frame);
    let r = s.execute("edit.transform", json!({"dx": 1})).unwrap();
    assert_eq!(r["rect"], json!([frame.x0 as f64, frame.y0 as f64, frame.x1 as f64, frame.y1 as f64]), "edit.transform frames the text box");
}

#[test]
fn pixel_layers_and_several_layers_keep_their_frame() {
    let (mut s, text) = point_text();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(150, 20, 190, 50), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let pixels = s.active().unwrap().active_layer.unwrap();
    let st = s.active().unwrap();
    let painted = ink(&s, pixels);
    assert_eq!(transform_frame(&st.doc, st.doc.layer(pixels).unwrap()), painted, "a pixel layer frames its pixels");
    let both = transform_frame_of(&st.doc, &[text, pixels]);
    assert_eq!(both, ink(&s, text).union(&painted), "several layers frame their content");
}

/// #20036: the flip and rotate presets turn about the text box, and what they leave of the matrix
/// still frames it, so repeating one turns about the same centre and the text comes back in place.
/// A quarter turn about a centre off the pixel grid rounds its pivot (a box whose width and height
/// differ by an odd number), which moves any layer, so the type is sized to avoid that.
#[test]
fn repeating_a_preset_on_point_type_returns_it_to_place() {
    let size = (30..48)
        .find(|size| {
            let (s, id) = point_text_sized(*size);
            let st = s.active().unwrap();
            let b = transform_frame(&st.doc, st.doc.layer(id).unwrap());
            b.width().abs_diff(b.height()).is_multiple_of(2)
        })
        .expect("some size gives a box on the grid");
    for (preset, times) in [("flipHorizontal", 2), ("flipVertical", 2), ("rotate180", 2), ("rotate90Cw", 4), ("rotate90Ccw", 4)] {
        let (mut s, id) = point_text_sized(size);
        let (frame, before) = {
            let st = s.active().unwrap();
            (transform_frame(&st.doc, st.doc.layer(id).unwrap()), ink(&s, id))
        };
        for _ in 0..times {
            s.execute(&format!("edit.transform.{preset}"), json!({})).unwrap();
        }
        let st = s.active().unwrap();
        assert_eq!(transform_frame(&st.doc, st.doc.layer(id).unwrap()), frame, "{preset} {times} times keeps the frame");
        assert_eq!(ink(&s, id), before, "{preset} {times} times leaves the ink where it was");
    }
}
