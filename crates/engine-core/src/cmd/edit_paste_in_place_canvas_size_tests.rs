//! #29679: Paste in Place into a document of another size keeps the pixels' relative position.

use super::*;

const SOURCE: (u32, u32) = (400, 300);

fn new_document(s: &mut Session, size: (u32, u32), resolution: f32) {
    s.execute("file.new", json!({"width": size.0, "height": size.1, "resolution": resolution})).unwrap();
}

/// Adds a layer with a 100 x 100 px square at `at`.
fn square(s: &mut Session, at: (i32, i32)) {
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, a| {
        doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::from_xywh(at.0, at.1, 100, 100), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
}

/// A session holding the square copied from a [`SOURCE`] document with a selection `border` px
/// larger than it, or without a selection.
fn copied(at: (i32, i32), border: Option<u32>) -> Session {
    let mut s = crate::session();
    new_document(&mut s, SOURCE, 72.0);
    square(&mut s, at);
    if let Some(border) = border {
        let (x, y, side) = (at.0 - border as i32, at.1 - border as i32, 100 + 2 * border);
        s.execute("select.rect", json!({"x": x, "y": y, "width": side, "height": side})).unwrap();
    }
    s.execute("edit.copy", json!({})).unwrap();
    s
}

/// Where Paste in Place puts the pixels.
fn pasted(s: &mut Session) -> (i32, i32) {
    s.execute("edit.pasteSpecial.pasteInPlace", json!({})).unwrap();
    let st = s.active().unwrap();
    let b = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds();
    assert_eq!((b.width(), b.height()), (100, 100), "not scaled");
    (b.x0, b.y0)
}

#[test]
fn the_middle_keeps_its_fraction_of_the_canvas() {
    for (target, near, far) in [
        (SOURCE, (50, 50), (200, 100)),
        ((800, 600), (150, 150), (450, 250)),
        ((200, 150), (0, 0), (75, 25)),
        ((300, 300), (25, 50), (137, 100)),
        ((400, 150), (50, 0), (200, 25)),
        ((150, 300), (-12, 50), (43, 100)),
    ] {
        for (at, want) in [((50, 50), near), ((200, 100), far)] {
            // A selection with an empty border, one that fits, and a whole layer.
            for border in [Some(10), Some(0), None] {
                let mut s = copied(at, border);
                new_document(&mut s, target, 72.0);
                assert_eq!(pasted(&mut s), want, "{at:?} into {target:?}, border {border:?}");
            }
        }
    }
}

#[test]
fn the_target_selection_and_a_closed_source_make_no_difference() {
    let mut s = copied((200, 100), Some(0));
    s.execute("file.close", json!({"save": "discard"})).unwrap();
    new_document(&mut s, (200, 150), 72.0);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
    assert_eq!(pasted(&mut s), (75, 25));
}

/// A selection of two rectangles spans pixels it leaves out. They are copied clear, with their colour.
#[test]
fn pixels_left_out_by_the_selection_do_not_count() {
    let mut s = copied((50, 50), None);
    for (mode, [x, y, width, height]) in [("new", [100, 50, 50, 100]), ("add", [0, 0, 10, 10])] {
        s.execute("select.rect", json!({"x": x, "y": y, "width": width, "height": height, "mode": mode})).unwrap();
    }
    s.execute("edit.copy", json!({})).unwrap();
    new_document(&mut s, (800, 600), 72.0);
    s.execute("edit.pasteSpecial.pasteInPlace", json!({})).unwrap();
    let st = s.active().unwrap();
    let b = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().covered_bounds();
    assert_eq!(b, Rect::from_xywh(225, 150, 50, 100), "the middle of the right half, 125 of 400, is 250 of 800");
}

/// It is pasted whole, so its part beyond the canvas counts too.
#[test]
fn a_type_layer_moves_like_pixels() {
    let bounds = |s: &Session| {
        let st = s.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds()
    };
    for (x, crosses) in [(200, false), (385, true)] {
        let mut s = crate::session();
        new_document(&mut s, SOURCE, 72.0);
        s.execute("type.create", json!({"text": "Type", "x": x, "y": 200})).unwrap();
        let from = bounds(&s);
        assert_eq!(from.x1 > SOURCE.0 as i32, crosses, "{from:?}");
        s.execute("edit.copy", json!({})).unwrap();
        new_document(&mut s, (200, 150), 72.0);
        s.execute("edit.pasteSpecial.pasteInPlace", json!({})).unwrap();
        let to = bounds(&s);
        for (a, b) in [((from.x0, from.x1), (to.x0, to.x1)), ((from.y0, from.y1), (to.y0, to.y1))] {
            assert!((mid(a.0, a.1) / 2.0 - mid(b.0, b.1)).abs() <= 1.0, "the middle of {from:?} is halfway as far in {to:?}");
        }
    }
}

/// A shape's cache ends at the canvas, so its path tells where the whole shape went.
#[test]
fn a_shape_across_the_canvas_edge_moves_as_a_whole() {
    let bounds = |s: &Session| {
        let st = s.active().unwrap();
        let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a shape layer") };
        shape.path.control_bounds().unwrap()
    };
    let mut s = crate::session();
    new_document(&mut s, SOURCE, 72.0);
    s.execute("shape.create", json!({"kind": "rect", "rect": [350, 50, 100, 100], "fill": "#ff0000"})).unwrap();
    assert_eq!(bounds(&s), (350.0, 50.0, 450.0, 150.0));
    s.execute("edit.copy", json!({})).unwrap();
    new_document(&mut s, (800, 600), 72.0);
    s.execute("edit.pasteSpecial.pasteInPlace", json!({})).unwrap();
    assert_eq!(bounds(&s), (750.0, 150.0, 850.0, 250.0), "its middle is on the right edge again");

    // Indexed Color takes the pixels that were on the canvas instead, so theirs is the middle that counts.
    new_document(&mut s, (800, 600), 72.0);
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    s.execute("edit.pasteSpecial.pasteInPlace", json!({})).unwrap();
    let st = s.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().covered_bounds();
    assert_eq!(pixels, Rect::from_xywh(725, 150, 50, 100));
}

/// A group's own surface is the composite cut at the canvas, so what it holds tells where it went.
#[test]
fn a_group_across_the_canvas_edge_moves_like_its_shape() {
    let mut s = crate::session();
    new_document(&mut s, SOURCE, 72.0);
    s.execute("shape.create", json!({"kind": "rect", "rect": [350, 50, 100, 100], "fill": "#ff0000"})).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().is_group());
    s.execute("edit.copy", json!({})).unwrap();
    new_document(&mut s, (800, 600), 72.0);
    s.execute("edit.pasteSpecial.pasteInPlace", json!({})).unwrap();
    let st = s.active().unwrap();
    let group = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let LayerContent::Shape(shape) = &group.children().unwrap()[0].content else { panic!("a shape layer") };
    assert_eq!(shape.path.control_bounds().unwrap(), (750.0, 150.0, 850.0, 250.0), "its middle is on the right edge again");
}

/// Adds a canvas-sized layer of red pixels to the active layer's place.
fn photo(s: &mut Session) {
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, a| {
        doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::from_xywh(0, 0, SOURCE.0, SOURCE.1), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
}

/// The mask of the group's first layer after the group `build` makes in a [`SOURCE`] document is
/// pasted in place into one of size `target`.
fn grouped_mask_after_paste(build: impl FnOnce(&mut Session), target: (u32, u32)) -> Rect {
    let mut s = crate::session();
    new_document(&mut s, SOURCE, 72.0);
    build(&mut s);
    s.execute("layer.groupLayers", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().is_group());
    s.execute("edit.copy", json!({})).unwrap();
    new_document(&mut s, target, 72.0);
    s.execute("edit.pasteSpecial.pasteInPlace", json!({})).unwrap();
    let st = s.active().unwrap();
    let group = st.doc.layer(st.active_layer.unwrap()).unwrap();
    group.children().unwrap()[0].mask.as_ref().unwrap().surface.content_bounds()
}

/// A canvas-sized photo masked to a square is measured by the square, not by the photo: the one at
/// the right edge lands on the canvas, the one at the left edge keeps its fraction of it.
#[test]
fn a_group_is_measured_by_what_its_masks_show() {
    for (at, want) in [((300, 100), Rect::from_xywh(125, 25, 100, 100)), ((0, 100), Rect::from_xywh(-25, 25, 100, 100))] {
        let moved = grouped_mask_after_paste(
            |s| {
                photo(s);
                s.edit("mask", |doc, a| {
                    let mut mask = photocraft_doc::LayerMask::hide_all();
                    mask.surface.fill_rect(Rect::from_xywh(at.0, at.1, 100, 100), &[1.0]);
                    doc.layer_mut(a.unwrap()).unwrap().mask = Some(mask);
                    Ok(())
                })
                .unwrap();
            },
            (200, 150),
        );
        assert_eq!(moved, want, "the square at {at:?}");
    }
}

/// An image clipped to a shape shows only within the shape.
#[test]
fn a_clipped_image_is_measured_by_its_base() {
    let mut s = crate::session();
    new_document(&mut s, SOURCE, 72.0);
    square(&mut s, (300, 100));
    let base = s.active().unwrap().active_layer.unwrap().0;
    photo(&mut s);
    s.edit("clip", |doc, a| {
        doc.layer_mut(a.unwrap()).unwrap().clipped = true;
        Ok(())
    })
    .unwrap();
    s.execute("layer.select", json!({"layer": base, "mode": "add"})).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    new_document(&mut s, (200, 150), 72.0);
    s.execute("edit.pasteSpecial.pasteInPlace", json!({})).unwrap();
    let st = s.active().unwrap();
    let group = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let [shape, image] = group.children().unwrap() else { panic!("two layers in the group") };
    assert!(image.clipped);
    assert_eq!(shape.surface().unwrap().content_bounds(), Rect::from_xywh(125, 25, 100, 100), "the square, not the photo, was measured");
}

/// A fill has no pixels of its own, and what it shows ends at the canvas, so its mask tells where it went.
#[test]
fn a_masked_fill_across_the_canvas_edge_moves_like_its_mask() {
    let mut s = crate::session();
    new_document(&mut s, SOURCE, 72.0);
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})).unwrap();
    s.edit("mask", |doc, a| {
        let mut mask = photocraft_doc::LayerMask::hide_all();
        mask.surface.fill_rect(Rect::from_xywh(350, 50, 100, 100), &[1.0]);
        doc.layer_mut(a.unwrap()).unwrap().mask = Some(mask);
        Ok(())
    })
    .unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    new_document(&mut s, (800, 600), 72.0);
    s.execute("edit.pasteSpecial.pasteInPlace", json!({})).unwrap();
    let st = s.active().unwrap();
    let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap();
    assert_eq!(mask.surface.content_bounds(), Rect::from_xywh(750, 150, 100, 100), "its middle is on the right edge again");
}

/// A fill whose vector mask is a square across the canvas edge moves like the square.
#[test]
fn a_vector_masked_fill_across_the_canvas_edge_moves_like_its_path() {
    let mut s = crate::session();
    new_document(&mut s, SOURCE, 72.0);
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})).unwrap();
    s.edit("mask", |doc, a| {
        let square = photocraft_doc::Subpath::polygon(&[(350.0, 50.0), (450.0, 50.0), (450.0, 150.0), (350.0, 150.0)]);
        doc.layer_mut(a.unwrap()).unwrap().vector_mask = Some(photocraft_doc::VectorMask::new(photocraft_doc::Path::new(vec![square])));
        Ok(())
    })
    .unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    new_document(&mut s, (800, 600), 72.0);
    s.execute("edit.pasteSpecial.pasteInPlace", json!({})).unwrap();
    let st = s.active().unwrap();
    let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().vector_mask.as_ref().unwrap();
    assert_eq!(mask.path.control_bounds().unwrap(), (750.0, 150.0, 850.0, 250.0), "its middle is on the right edge again");
}

#[test]
fn the_same_size_and_unmeasured_cases_keep_the_coordinates() {
    type Setup = fn(&mut Session);
    let cases: [(&str, Setup); 5] = [
        ("the same document", |_| {}),
        ("144 ppi, same pixels", |s| new_document(s, SOURCE, 144.0)),
        ("144 ppi and another size", |s| new_document(s, (200, 150), 144.0)),
        ("artboards", |s| {
            new_document(s, (200, 150), 72.0);
            s.execute("layer.new.artboard", json!({"name": "Board", "rect": [0, 0, 100, 100]})).unwrap();
        }),
        ("another application", |s| {
            new_document(s, (200, 150), 72.0);
            let clip = s.clipboard.as_mut().unwrap();
            (clip.source, clip.resolution) = (None, None);
        }),
    ];
    for (case, setup) in cases {
        let mut s = copied((200, 100), Some(0));
        setup(&mut s);
        assert_eq!(pasted(&mut s), (200, 100), "{case}");
    }
}
