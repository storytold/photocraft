//! The Move tool's transform controls and Free Transform's box frame the pixels a layer still
//! shows after the Eraser took some away, as Ctrl+click on the thumbnail does (#15494). The
//! Eraser only lowers alpha, so an erased pixel keeps its colour bytes; the frame must not count
//! it. Cut and Delete already reset the pixels and keep framing the rest.

use photocraft_engine::Session;
use photocraft_engine::transform_cmds::{transform_bounds, transform_frame, transform_frame_of};
use photocraft_geom::Rect;
use serde_json::json;

/// A 200x200 document at `depth` with a layer holding an opaque 100x100 block at (40, 30).
fn block(depth: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 200, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 40, "y": 30, "width": 100, "height": 100})).unwrap();
    s.execute("edit.fill", json!({"color": "#2050c0"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s
}

/// The Eraser at 100 % over the block's right half (the selection keeps its edge straight).
fn erase_right_half(s: &mut Session) {
    s.execute("select.rect", json!({"x": 90, "y": 30, "width": 50, "height": 100})).unwrap();
    s.execute(
        "paint.stroke",
        json!({"points": [[60, 20], [60, 80], [60, 140], [120, 140], [120, 80], [120, 20]], "size": 120, "hardness": 1.0, "erase": true}),
    )
    .unwrap();
    s.execute("select.deselect", json!({})).unwrap();
}

fn frame(s: &Session) -> Rect {
    let st = s.active().unwrap();
    let id = st.active_layer.unwrap();
    let l = st.doc.layer(id).unwrap();
    assert_eq!(transform_bounds(&st.doc, l), transform_frame(&st.doc, l), "no selection: the bounds are the frame");
    assert_eq!(transform_frame_of(&st.doc, &[id]), transform_frame(&st.doc, l));
    transform_frame(&st.doc, l)
}

fn alpha(s: &Session, x: i32, y: i32) -> f32 {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)[3]
}

const LEFT_HALF: Rect = Rect { x0: 40, y0: 30, x1: 90, y1: 130 };

#[test]
fn the_transform_frame_shrinks_to_what_the_eraser_left_at_every_depth() {
    for depth in [8, 16, 32] {
        let mut s = block(depth);
        assert_eq!(frame(&s), Rect::new(40, 30, 140, 130), "{depth}-bit: the painted block");
        erase_right_half(&mut s);
        assert_eq!(alpha(&s, 100, 80), 0.0, "{depth}-bit: erased");
        assert_eq!(alpha(&s, 60, 80), 1.0, "{depth}-bit: the left half stays");
        assert_eq!(frame(&s), LEFT_HALF, "{depth}-bit: the frame follows the remaining pixels");
    }
}

#[test]
fn free_transform_scales_the_erased_layer_from_its_visible_box() {
    for depth in [8, 16, 32] {
        let mut s = block(depth);
        erase_right_half(&mut s);
        // Half the width about the right edge: the 50 px left half becomes 25 px wide at its own right edge.
        s.execute("edit.transform", json!({"scaleX": 50, "reference": "right", "interpolation": "nearest"})).unwrap();
        assert_eq!(frame(&s), Rect::new(65, 30, 90, 130), "{depth}-bit");
    }
}

#[test]
fn cut_and_delete_keep_framing_the_rest() {
    for depth in [8, 16, 32] {
        for cmd in ["edit.clear", "edit.cut"] {
            let mut s = block(depth);
            s.execute("select.rect", json!({"x": 90, "y": 30, "width": 50, "height": 100})).unwrap();
            s.execute(cmd, json!({})).unwrap();
            // Cut has already dropped the selection (#29616).
            if cmd == "edit.clear" {
                s.execute("select.deselect", json!({})).unwrap();
            }
            assert_eq!(frame(&s), LEFT_HALF, "{depth}-bit {cmd}");
        }
    }
}

#[test]
fn a_partly_erased_pixel_still_counts() {
    for depth in [8, 16, 32] {
        let mut s = block(depth);
        s.execute("select.rect", json!({"x": 90, "y": 30, "width": 50, "height": 100})).unwrap();
        s.execute("paint.stroke", json!({"points": [[115, 80], [116, 80]], "size": 130, "hardness": 1.0, "opacity": 0.5, "erase": true})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        let a = alpha(&s, 100, 80);
        assert!(a > 0.0 && a < 1.0, "{depth}-bit: half erased, got {a}");
        assert_eq!(frame(&s), Rect::new(40, 30, 140, 130), "{depth}-bit: a half-transparent pixel is content");
    }
}
