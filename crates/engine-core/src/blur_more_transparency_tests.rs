use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

fn u8_px(px: &[f32]) -> Vec<u8> {
    px.iter().map(|&v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect()
}

fn active_pixel_u8(s: &Session, x: i32, y: i32) -> Vec<u8> {
    let active = s.active().unwrap();
    let id = active.active_layer.unwrap();
    let LayerContent::Raster(surf) = &active.doc.layer(id).unwrap().content else {
        panic!("expected raster layer");
    };
    u8_px(&surf.pixel(x, y))
}

fn fill_active(s: &mut Session, rect: Rect, color: &[f32]) {
    s.edit("paint", |doc, active| {
        if let Some(LayerContent::Raster(surf)) = active.and_then(|id| doc.layer_mut(id)).map(|l| &mut l.content) {
            surf.fill_rect(rect, color);
        }
        Ok(())
    })
    .unwrap();
}

fn new_doc(width: i32, height: i32, mode: &str, depth: i32, transparent: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": width, "height": height, "mode": mode, "depth": depth})).unwrap();
    if transparent {
        s.execute("layer.new.layer", json!({})).unwrap();
    }
    s
}

fn assert_near_rgba(actual: &[u8], expected: [u8; 4], x: i32) {
    assert_eq!(actual.len(), 4, "expected RGBA pixel at x={x}");
    for (c, (&got, want)) in actual.iter().zip(expected).enumerate() {
        assert!(got.abs_diff(want) <= 1, "channel {c} at x={x}: got {got}, want {want} (pixel {actual:?})");
    }
}

fn transparent_edge_doc() -> Session {
    let mut s = new_doc(20, 10, "rgb", 8, true);
    fill_active(&mut s, Rect::new(0, 0, 20, 10), &[0.0, 0.0, 0.0, 0.0]);
    fill_active(&mut s, Rect::new(0, 0, 5, 10), &[1.0, 0.0, 0.0, 1.0]);
    fill_active(&mut s, Rect::new(5, 0, 10, 10), &[0.0, 1.0, 0.0, 128.0 / 255.0]);
    s
}

#[test]
fn blur_more_blurs_alpha_and_weights_colour_by_alpha_on_transparent_layer() {
    let mut s = transparent_edge_doc();
    s.execute("filter.blur.blurMore", json!({})).unwrap();

    assert_eq!(s.active().unwrap().history.undo_label(), Some("Blur More"));
    assert_near_rgba(&active_pixel_u8(&s, 4, 5), [212, 43, 0, 219], 4);
    assert_near_rgba(&active_pixel_u8(&s, 5, 5), [114, 141, 0, 164], 5);
    assert_near_rgba(&active_pixel_u8(&s, 9, 5), [0, 255, 0, 91], 9);
    assert_near_rgba(&active_pixel_u8(&s, 10, 5), [0, 255, 0, 37], 10);
}

#[test]
fn blur_more_keeps_opaque_impulse_response_and_custom_behaviour() {
    let mut opaque = new_doc(7, 7, "rgb", 8, false);
    fill_active(&mut opaque, Rect::new(0, 0, 7, 7), &[0.0, 0.0, 0.0, 1.0]);
    fill_active(&mut opaque, Rect::new(3, 3, 4, 4), &[1.0, 1.0, 1.0, 1.0]);
    opaque.execute("filter.blur.blurMore", json!({})).unwrap();
    assert_eq!(active_pixel_u8(&opaque, 3, 3)[0], 36);
    assert_eq!(active_pixel_u8(&opaque, 2, 3)[0], 36);
    assert_eq!(active_pixel_u8(&opaque, 2, 2)[0], 18);

    // Filter > Other > Custom still preserves alpha on transparent layers.
    let mut custom = transparent_edge_doc();
    custom
        .execute(
            "filter.other.custom",
            json!({
                "kernel": [
                    0, 0, 0, 0, 0,
                    0, 1, 2, 1, 0,
                    0, 2, 2, 2, 0,
                    0, 1, 2, 1, 0,
                    0, 0, 0, 0, 0
                ],
                "scale": 14,
                "offset": 0
            }),
        )
        .unwrap();
    assert_eq!(active_pixel_u8(&custom, 4, 5), vec![182, 73, 0, 255]);
    assert_eq!(active_pixel_u8(&custom, 5, 5), vec![73, 182, 0, 128]);
    assert_eq!(active_pixel_u8(&custom, 9, 5), vec![0, 255, 0, 128]);
    assert_eq!(active_pixel_u8(&custom, 10, 5)[3], 0);
}

#[test]
fn blur_more_with_locked_transparency_keeps_todays_result() {
    let mut s = transparent_edge_doc();
    s.execute("layer.lockLayers", json!({"transparency": true})).unwrap();
    s.execute("filter.blur.blurMore", json!({})).unwrap();

    assert_eq!(s.active().unwrap().history.undo_label(), Some("Blur More"));
    assert_eq!(active_pixel_u8(&s, 4, 5), vec![182, 73, 0, 255]);
    assert_eq!(active_pixel_u8(&s, 5, 5), vec![73, 182, 0, 128]);
    assert_eq!(active_pixel_u8(&s, 9, 5), vec![0, 255, 0, 128]);
    // An empty pixel stays empty; the convolution still leaves its (invisible) colour, as before.
    assert_eq!(active_pixel_u8(&s, 10, 5), vec![0, 73, 0, 0]);
}

#[test]
fn blur_more_handles_16_bit_and_32_bit_transparent_layers_cleanly() {
    for depth in [16, 32] {
        let mut s = new_doc(10, 6, "rgb", depth, true);
        fill_active(&mut s, Rect::new(0, 0, 10, 6), &[0.0, 0.0, 0.0, 0.0]);
        fill_active(&mut s, Rect::new(0, 0, 5, 6), &[0.0, 1.0, 0.0, 0.5]);
        s.execute("filter.blur.blurMore", json!({})).unwrap();

        let active = s.active().unwrap();
        let LayerContent::Raster(surf) = &active.doc.layer(active.active_layer.unwrap()).unwrap().content else {
            panic!("expected raster layer");
        };
        // Custom keeps alpha, and counts an empty neighbour's colour as the pixel's own.
        let (inside, outside) = (surf.pixel(4, 3), surf.pixel(5, 3));
        assert!((inside[3] - 0.5).abs() < 1e-3 && (inside[1] - 1.0).abs() < 1e-3, "depth {depth} inside={inside:?}");
        assert!(outside[3].abs() < 1e-3, "depth {depth} outside={outside:?}");
    }
}

#[test]
fn blur_more_with_locked_transparency_rounds_a_tie_as_it_did_before() {
    // The sum for red is 189 · 3 = 567 over 14: exactly 40.5, which the Custom convolution stored as 40.
    let mut s = new_doc(3, 3, "rgb", 8, true);
    fill_active(&mut s, Rect::new(0, 0, 3, 3), &[0.0, 0.0, 0.0, 1.0]);
    fill_active(&mut s, Rect::new(1, 1, 2, 2), &[189.0 / 255.0, 0.0, 0.0, 1.0]);
    fill_active(&mut s, Rect::new(2, 2, 3, 3), &[0.0, 0.0, 0.0, 0.0]);
    s.execute("layer.lockLayers", json!({"transparency": true})).unwrap();
    s.execute("filter.blur.blurMore", json!({})).unwrap();
    assert_eq!(active_pixel_u8(&s, 1, 1)[0], 40);
}

#[test]
fn blur_more_keeps_alpha_on_a_layer_of_a_multichannel_document() {
    let mut s = new_doc(10, 6, "rgb", 8, false);
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.edit("layer", |doc, active| {
        let mut layer = photocraft_doc::Layer::raster("Pixels", doc.pixel_format());
        layer.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 5, 6), &[0.0, 1.0, 0.0, 128.0 / 255.0]);
        *active = Some(layer.id);
        doc.layers.push(layer);
        Ok(())
    })
    .unwrap();
    s.execute("filter.blur.blurMore", json!({})).unwrap();
    assert_eq!(active_pixel_u8(&s, 4, 3), vec![0, 255, 0, 128]);
    assert_eq!(active_pixel_u8(&s, 5, 3)[3], 0);
}

#[test]
fn blur_more_rounds_a_tie_on_opaque_pixels_as_it_did_before() {
    // The sum for red is 1 + 255 · 2 = 511 over 14: exactly 36.5, which the Custom convolution stored as 36.
    let mut s = new_doc(3, 3, "rgb", 8, true);
    fill_active(&mut s, Rect::new(0, 0, 3, 3), &[0.0, 0.0, 0.0, 1.0]);
    fill_active(&mut s, Rect::new(0, 0, 1, 1), &[1.0 / 255.0, 0.0, 0.0, 1.0]);
    fill_active(&mut s, Rect::new(1, 0, 2, 1), &[1.0, 0.0, 0.0, 1.0]);
    s.execute("filter.blur.blurMore", json!({})).unwrap();
    assert_eq!(active_pixel_u8(&s, 1, 1), vec![36, 0, 0, 255]);
}

/// A 3×3 opaque black 32-bit layer in a transparent-layer document.
fn float_doc_3x3() -> Session {
    let mut s = new_doc(3, 3, "rgb", 32, true);
    fill_active(&mut s, Rect::new(0, 0, 3, 3), &[0.0, 0.0, 0.0, 1.0]);
    s
}

fn active_pixel(s: &Session, x: i32, y: i32) -> Vec<f32> {
    let active = s.active().unwrap();
    let LayerContent::Raster(surf) = &active.doc.layer(active.active_layer.unwrap()).unwrap().content else {
        panic!("expected raster layer");
    };
    surf.pixel(x, y)
}

#[test]
fn blur_more_locked_float_samples_that_cancel_leave_black() {
    // The first four taps weigh 1, 2, 1 and 2: 2^26 · (1 + 2 − 1 − 2) is exactly zero.
    let big = 2.0_f32.powi(26);
    for locked in [true, false] {
        let mut s = float_doc_3x3();
        for (x, y, v) in [(0, 0, big), (1, 0, big), (2, 0, -big), (0, 1, -big)] {
            fill_active(&mut s, Rect::new(x, y, x + 1, y + 1), &[v, 0.0, 0.0, 1.0]);
        }
        if locked {
            s.execute("layer.lockLayers", json!({"transparency": true})).unwrap();
        }
        s.execute("filter.blur.blurMore", json!({})).unwrap();
        assert_eq!(active_pixel(&s, 1, 1)[0], 0.0, "locked {locked}");
    }
}
