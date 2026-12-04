//! #18072: a Perspective Crop that REDUCES with a quad touching or equal to the canvas keeps the
//! edge pixels' colour and opacity. The measured case is a uniform grey 64 document of 256 x 256
//! cropped with the whole canvas to 64 x 64 (4x) and to 128 x 128 (2x) with the default Bicubic
//! interpolation: every pixel of the result must read grey 64, and a normal layer must stay fully
//! opaque. On `upstream/main` the Background's outer rows and columns come out 77, and 90 at the
//! corners (the background colour mixed in), and a layer loses opacity there (alpha 237 at 4x,
//! 240 at 2x).
//!
//! The neighbours the issue names keep today's behaviour and are pinned here too: a quad strictly
//! inside the canvas, the same quad at its own size or enlarged, a quad that genuinely lies past
//! the canvas (backdrop colour on the Background, transparent on a layer), and the interior pixels.

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Color, Document, Layer, LayerContent, Size};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use crate::Session;

const CMD: &str = "image.perspectiveCrop";
const SIDE: u32 = 256;
/// The uniform grey of the measured document, as stored samples.
const GREY: f32 = 64.0 / 255.0;
/// The quad covering the whole canvas, and one that touches the left, top and bottom edges.
const WHOLE_CANVAS: [[f64; 2]; 4] = [[0.0, 0.0], [256.0, 0.0], [256.0, 256.0], [0.0, 256.0]];

/// The 8-bit values a pixel of a U8 document reads back (grey 64 is 64, opaque is 255).
fn byte8(surf: &Surface, x: i32, y: i32) -> [u32; 4] {
    surf.rgba(x, y).map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u32)
}

/// The layer to look at: index 0 is the Background, index 1 the normal "Paint" layer.
fn surface_of(doc_layers: &[Layer], index: usize) -> &Surface {
    doc_layers[index].surface().unwrap()
}

/// A 256 x 256 U8 RGB document whose Background (index 0) is a uniform grey 64.
fn grey_background(mut s: Session) -> Session {
    let mut doc = Document::with_background("grey", Size::new(SIDE, SIDE), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    doc.layers[0].surface_mut().unwrap().fill_rect(Rect::from_xywh(0, 0, SIDE, SIDE), &[GREY, GREY, GREY, 1.0]);
    s.add_document(doc, None);
    s
}

/// The same, with an extra fully opaque grey 64 normal layer (index 1) over the white Background.
fn grey_layer(mut s: Session) -> Session {
    let mut doc = Document::with_background("grey", Size::new(SIDE, SIDE), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let fmt = doc.pixel_format();
    doc.layers.push(Layer::new("Paint", LayerContent::Raster(Surface::new(fmt))));
    doc.layers[1].surface_mut().unwrap().fill_rect(Rect::from_xywh(0, 0, SIDE, SIDE), &[GREY, GREY, GREY, 1.0]);
    s.add_document(doc, None);
    s
}

/// Crops the grey document (Background or Paint layer) with `q` to `w` x `h` and hands back the
/// warped surface.
fn crop(session: &mut Session, q: &[[f64; 2]; 4], w: u32, h: u32) -> (Vec<Layer>, u32, u32) {
    session.execute(CMD, json!({"corners": q, "width": w, "height": h})).unwrap();
    let doc = session.active().unwrap().doc.clone();
    (doc.layers.to_vec(), doc.size.width, doc.size.height)
}

/// Every pixel of a reduced grey document must read grey 64; the report names the first offenders.
fn assert_all_grey_64(layers: &[Layer], index: usize, w: u32, h: u32) {
    let surf = surface_of(layers, index);
    let mut wrong: Vec<(i32, i32, [u32; 4])> = Vec::new();
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let p = byte8(surf, x, y);
            if p[0] != 64 || p[1] != 64 || p[2] != 64 || p[3] != 255 {
                wrong.push((x, y, p));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {} x {} pixels are not grey 64 opaque, first: {wrong:?}", wrong.len(), w, h);
}

/// The Background reduced 4x by the whole canvas: its outer rows and columns keep grey 64
/// (`upstream/main` reads 90 at the corners and 77 along the rest of the outer edge).
#[test]
fn the_background_reduced_four_times_by_the_canvas_keeps_grey_64_to_its_edges() {
    let mut s = grey_background(crate::session());
    let (layers, w, h) = crop(&mut s, &WHOLE_CANVAS, 64, 64);
    assert_eq!((w, h), (64, 64));
    assert_all_grey_64(&layers, 0, w, h);
}

/// The Background reduced 2x by the whole canvas: same, every pixel grey 64.
#[test]
fn the_background_reduced_two_times_by_the_canvas_keeps_grey_64_to_its_edges() {
    let mut s = grey_background(crate::session());
    let (layers, w, h) = crop(&mut s, &WHOLE_CANVAS, 128, 128);
    assert_eq!((w, h), (128, 128));
    assert_all_grey_64(&layers, 0, w, h);
}

/// A normal layer reduced 4x by the whole canvas stays fully opaque to its edges
/// (`upstream/main` reads alpha 237 at the outer pixels).
#[test]
fn a_layer_reduced_four_times_by_the_canvas_stays_opaque_to_its_edges() {
    let mut s = grey_layer(crate::session());
    let (layers, w, h) = crop(&mut s, &WHOLE_CANVAS, 64, 64);
    assert_eq!((w, h), (64, 64));
    assert_all_grey_64(&layers, 1, w, h);
}

/// A normal layer reduced 2x by the whole canvas stays fully opaque
/// (`upstream/main` reads alpha 240 at the outer pixels).
#[test]
fn a_layer_reduced_two_times_by_the_canvas_stays_opaque_to_its_edges() {
    let mut s = grey_layer(crate::session());
    let (layers, w, h) = crop(&mut s, &WHOLE_CANVAS, 128, 128);
    assert_eq!((w, h), (128, 128));
    assert_all_grey_64(&layers, 1, w, h);
}

/// A quad that only TOUCHES the canvas edges (left, top, bottom) reduces the same way: the pixels
/// along those edges keep grey 64 and stay opaque.
#[test]
fn a_quad_touching_three_canvas_edges_keeps_grey_64_on_the_background() {
    let q = [[0.0, 0.0], [256.0, 0.0], [256.0, 192.0], [0.0, 192.0]];
    let mut s = grey_background(crate::session());
    let (layers, w, h) = crop(&mut s, &q, 64, 48);
    assert_eq!((w, h), (64, 48));
    let surf = surface_of(&layers, 0);
    for x in 0..w as i32 {
        assert_eq!([byte8(surf, x, 0), byte8(surf, x, 1)], [[64, 64, 64, 255]; 2], "top edge at x = {x}");
    }
    for y in 0..h as i32 {
        assert_eq!(byte8(surf, 0, y), [64, 64, 64, 255], "left edge at y = {y}");
    }
    assert_eq!(byte8(surf, 63, 47), [64, 64, 64, 255], "the inner corner stays grey 64");
}

/// Neighbour (guard): a quad strictly inside the canvas keeps grey 64 at its edges, as today.
#[test]
fn a_quad_strictly_inside_the_canvas_keeps_grey_64_at_its_edges() {
    let q = [[8.0, 8.0], [248.0, 8.0], [248.0, 248.0], [8.0, 248.0]];
    let mut s = grey_background(crate::session());
    let (layers, w, h) = crop(&mut s, &q, 64, 64);
    assert_eq!((w, h), (64, 64));
    assert_all_grey_64(&layers, 0, w, h);
}

/// Neighbour: the whole-canvas quad at its own size (no reduction) stays grey 64.
#[test]
fn the_canvas_quad_at_its_own_size_keeps_grey_64() {
    let mut s = grey_background(crate::session());
    let (layers, w, h) = crop(&mut s, &WHOLE_CANVAS, 256, 256);
    assert_eq!((w, h), (256, 256));
    assert_all_grey_64(&layers, 0, w, h);
}

/// Neighbour: the whole-canvas quad enlarged 2x stays grey 64.
#[test]
fn the_canvas_quad_enlarged_two_times_keeps_grey_64() {
    let mut s = grey_background(crate::session());
    let (layers, w, h) = crop(&mut s, &WHOLE_CANVAS, 512, 512);
    assert_eq!((w, h), (512, 512));
    assert_all_grey_64(&layers, 0, w, h);
}

/// Neighbour: a quad that genuinely lies past the canvas is still filled with the background
/// colour on the Background, as today.
#[test]
fn a_quad_past_the_canvas_still_shows_the_backdrop_on_the_background() {
    let q = [[-64.0, -64.0], [320.0, -64.0], [320.0, 320.0], [-64.0, 320.0]];
    let mut s = grey_background(crate::session());
    let (layers, w, h) = crop(&mut s, &q, 64, 64);
    assert_eq!((w, h), (64, 64));
    let surf = surface_of(&layers, 0);
    assert_eq!(byte8(surf, 0, 0), [255, 255, 255, 255], "outside the image the backdrop shows");
    assert_eq!(byte8(surf, 16, 16), [64, 64, 64, 255], "inside the image grey 64");
}

/// Neighbour: the same quad past the canvas leaves a normal layer transparent there, as today.
#[test]
fn a_quad_past_the_canvas_still_leaves_a_layer_transparent() {
    let q = [[-64.0, -64.0], [320.0, -64.0], [320.0, 320.0], [-64.0, 320.0]];
    let mut s = grey_layer(crate::session());
    let (layers, w, h) = crop(&mut s, &q, 64, 64);
    assert_eq!((w, h), (64, 64));
    let surf = surface_of(&layers, 1);
    assert_eq!(byte8(surf, 0, 0), [0, 0, 0, 0], "outside the image the layer stays transparent");
    assert_eq!(byte8(surf, 16, 16), [64, 64, 64, 255], "inside the image grey 64 opaque");
}
