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
#[test]
fn repeating_a_preset_on_point_type_returns_it_to_place() {
    // Sizes whose box width and height differ by an odd number turn about a centre off the pixel
    // grid (odd width - height), so a run of sizes tries both kinds.
    for size in 30..40 {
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
}

/// #20136: measured in the reference application, a 48 px "Hello" with its baseline at 600,400 is
/// framed from y 358.81, 56.78 px high, with the reference point at y 387.20. The measured font can't
/// ship here: the bundled face stands in with its cap height and bounding-box depth.
#[test]
fn a_point_type_frame_is_as_high_as_measured() {
    let mut face = photocraft_text::fonts::INTER_REGULAR.to_vec();
    let count = usize::from(u16::from_be_bytes([face[4], face[5]]));
    for (tag, at, v) in [(b"head", 18, 2048i16), (b"head", 38, -665), (b"OS/2", 88, 1467)] {
        let record = (0..count).map(|i| 12 + i * 16).find(|&r| &face[r..r + 4] == tag).unwrap();
        let table = u32::from_be_bytes(face[record + 8..record + 12].try_into().unwrap()) as usize;
        face[table + at..table + at + 2].copy_from_slice(&v.to_be_bytes());
    }
    photocraft_text::shared().lock().unwrap().register_font_data_as(face, "Point Box Probe");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    s.execute("type.create", json!({"x": 600, "y": 400, "text": "Hello", "size": 48, "font": "Point Box Probe"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    let doc = &s.active().unwrap().doc;
    let frame = transform_frame_of(doc, &[id]);
    let within = |got: f64, want: f64| (got - want).abs() < 1.0;
    assert!(within(frame.x0.into(), 600.0) && within(frame.y0.into(), 358.81), "{frame:?}");
    assert!(within(frame.height().into(), 56.78), "{frame:?}");
    assert!(within(f64::from(frame.y0 + frame.y1) / 2.0, 387.20), "{frame:?}");
    let (_, y) = lone_point_type_centre(doc, &[id]).unwrap();
    assert!((y - 387.20).abs() < 0.05, "the presets turn about the measured point: {y}");
}
