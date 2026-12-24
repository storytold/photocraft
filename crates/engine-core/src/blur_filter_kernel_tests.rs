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

#[test]
fn blur_impulse_corner_step_and_double_pass_rgb8() {
    // White pixel on black: 128 centre, 32 beside, 0 diagonal, 0 further out.
    let mut s = new_doc(11, 11, "rgb", 8, true);
    fill_active(&mut s, Rect::new(0, 0, 11, 11), &[0.0, 0.0, 0.0, 1.0]);
    fill_active(&mut s, Rect::new(5, 5, 6, 6), &[1.0, 1.0, 1.0, 1.0]);
    s.execute("filter.blur.blur", json!({})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Blur"));
    assert_eq!(active_pixel_u8(&s, 5, 5), vec![128, 128, 128, 255]);
    assert_eq!(active_pixel_u8(&s, 4, 5), vec![32, 32, 32, 255]);
    assert_eq!(active_pixel_u8(&s, 6, 5), vec![32, 32, 32, 255]);
    assert_eq!(active_pixel_u8(&s, 5, 4), vec![32, 32, 32, 255]);
    assert_eq!(active_pixel_u8(&s, 5, 6), vec![32, 32, 32, 255]);
    assert_eq!(active_pixel_u8(&s, 4, 4), vec![0, 0, 0, 255]);
    assert_eq!(active_pixel_u8(&s, 3, 5), vec![0, 0, 0, 255]);

    // Run twice: 80 centre, 32 beside, 8 diagonal, 4 two pixels away.
    s.execute("filter.blur.blur", json!({})).unwrap();
    assert_eq!(active_pixel_u8(&s, 5, 5), vec![80, 80, 80, 255]);
    assert_eq!(active_pixel_u8(&s, 4, 5), vec![32, 32, 32, 255]);
    assert_eq!(active_pixel_u8(&s, 4, 4), vec![8, 8, 8, 255]);
    assert_eq!(active_pixel_u8(&s, 3, 5), vec![4, 4, 4, 255]);

    // White corner pixel (edges repeat): 191 corner, 32 two neighbours, 0 diagonal.
    let mut c = new_doc(8, 8, "rgb", 8, true);
    fill_active(&mut c, Rect::new(0, 0, 8, 8), &[0.0, 0.0, 0.0, 1.0]);
    fill_active(&mut c, Rect::new(0, 0, 1, 1), &[1.0, 1.0, 1.0, 1.0]);
    c.execute("filter.blur.blur", json!({})).unwrap();
    assert_eq!(active_pixel_u8(&c, 0, 0), vec![191, 191, 191, 255]);
    assert_eq!(active_pixel_u8(&c, 1, 0), vec![32, 32, 32, 255]);
    assert_eq!(active_pixel_u8(&c, 0, 1), vec![32, 32, 32, 255]);
    assert_eq!(active_pixel_u8(&c, 1, 1), vec![0, 0, 0, 255]);

    // Black to white step reads 0, 32, 223, 255 across the four pixels around it.
    let mut st = new_doc(10, 5, "rgb", 8, true);
    fill_active(&mut st, Rect::new(0, 0, 5, 5), &[0.0, 0.0, 0.0, 1.0]);
    fill_active(&mut st, Rect::new(5, 0, 10, 5), &[1.0, 1.0, 1.0, 1.0]);
    st.execute("filter.blur.blur", json!({})).unwrap();
    assert_eq!(active_pixel_u8(&st, 3, 2)[0], 0);
    assert_eq!(active_pixel_u8(&st, 4, 2)[0], 32);
    assert_eq!(active_pixel_u8(&st, 5, 2)[0], 223);
    assert_eq!(active_pixel_u8(&st, 6, 2)[0], 255);
}

#[test]
fn blur_half_up_rounding_on_small_values() {
    for (v, want_center, want_side) in [(1u8, 1u8, 0u8), (2, 1, 0), (3, 2, 0), (4, 2, 1), (5, 3, 1), (13, 7, 2), (100, 50, 13)] {
        let mut s = new_doc(7, 7, "rgb", 8, true);
        fill_active(&mut s, Rect::new(0, 0, 7, 7), &[0.0, 0.0, 0.0, 1.0]);
        let vf = f32::from(v) / 255.0;
        fill_active(&mut s, Rect::new(3, 3, 4, 4), &[vf, vf, vf, 1.0]);
        s.execute("filter.blur.blur", json!({})).unwrap();
        assert_eq!(active_pixel_u8(&s, 3, 3)[0], want_center, "center for v={v}");
        assert_eq!(active_pixel_u8(&s, 2, 3)[0], want_side, "side for v={v}");
    }
}

#[test]
fn blur_weights_colour_by_alpha_on_transparent_layer() {
    let mut s = new_doc(16, 5, "rgb", 8, true);
    fill_active(&mut s, Rect::new(0, 0, 16, 5), &[0.0, 0.0, 0.0, 0.0]);
    fill_active(&mut s, Rect::new(0, 0, 5, 5), &[1.0, 0.0, 0.0, 1.0]);
    fill_active(&mut s, Rect::new(5, 0, 10, 5), &[0.0, 1.0, 0.0, 128.0 / 255.0]);
    s.execute("filter.blur.blur", json!({})).unwrap();

    assert_eq!(active_pixel_u8(&s, 4, 2), vec![238, 17, 0, 239]);
    assert_eq!(active_pixel_u8(&s, 5, 2), vec![57, 198, 0, 144]);
    assert_eq!(active_pixel_u8(&s, 9, 2), vec![0, 255, 0, 112]);
    assert_eq!(active_pixel_u8(&s, 10, 2), vec![0, 255, 0, 16]);
}

#[test]
fn blur_respects_selection_while_reading_outside_and_works_across_modes_and_depths() {
    // Selection: only selected pixels change, but pixels outside it are still read.
    let mut sel = new_doc(10, 5, "rgb", 8, true);
    fill_active(&mut sel, Rect::new(0, 0, 5, 5), &[0.0, 0.0, 0.0, 1.0]);
    fill_active(&mut sel, Rect::new(5, 0, 10, 5), &[1.0, 1.0, 1.0, 1.0]);
    sel.execute("select.rect", json!({"x": 0, "y": 0, "width": 5, "height": 5})).unwrap();
    sel.execute("filter.blur.blur", json!({})).unwrap();
    assert_eq!(active_pixel_u8(&sel, 4, 2)[0], 32);
    assert_eq!(active_pixel_u8(&sel, 5, 2)[0], 255);

    // Grayscale, CMYK, Lab (8-bit) and RGB (16-bit, 32-bit).
    for (mode, depth, ch) in [("grayscale", 8, 2usize), ("cmyk", 8, 5), ("lab", 8, 4), ("rgb", 16, 4), ("rgb", 32, 4)] {
        let mut d = new_doc(7, 7, mode, depth, true);
        let mut zero = vec![0.0f32; ch];
        zero[ch - 1] = 1.0;
        let mut peak = vec![0.0f32; ch];
        peak[0] = 1.0;
        peak[ch - 1] = 1.0;
        fill_active(&mut d, Rect::new(0, 0, 7, 7), &zero);
        fill_active(&mut d, Rect::new(3, 3, 4, 4), &peak);
        d.execute("filter.blur.blur", json!({})).unwrap();
        assert_eq!(active_pixel_u8(&d, 3, 3)[0], 128, "{mode}/{depth} center");
        assert_eq!(active_pixel_u8(&d, 2, 3)[0], 32, "{mode}/{depth} side");
        assert_eq!(active_pixel_u8(&d, 2, 2)[0], 0, "{mode}/{depth} diag");
    }
}

#[test]
fn blur_more_and_gaussian_blur_are_unchanged() {
    let mut more = new_doc(7, 7, "rgb", 8, true);
    fill_active(&mut more, Rect::new(0, 0, 7, 7), &[0.0, 0.0, 0.0, 1.0]);
    fill_active(&mut more, Rect::new(3, 3, 4, 4), &[1.0, 1.0, 1.0, 1.0]);
    more.execute("filter.blur.blurMore", json!({})).unwrap();
    // Blur More kernel [1 2 1; 2 2 2; 1 2 1] / 14 -> centre 2/14*255 = 36, diag 1/14*255 = 18.
    assert_eq!(active_pixel_u8(&more, 3, 3)[0], 36);
    assert_eq!(active_pixel_u8(&more, 2, 2)[0], 18);

    let mut gauss = new_doc(7, 7, "rgb", 8, true);
    fill_active(&mut gauss, Rect::new(0, 0, 7, 7), &[0.0, 0.0, 0.0, 1.0]);
    fill_active(&mut gauss, Rect::new(3, 3, 4, 4), &[1.0, 1.0, 1.0, 1.0]);
    gauss.execute("filter.blur.gaussianBlur", json!({"radius": 0.6})).unwrap();
    // Gaussian Blur at radius 0.6 keeps its prior 110 / 28 / 7 response.
    assert_eq!(active_pixel_u8(&gauss, 3, 3)[0], 110);
    assert_eq!(active_pixel_u8(&gauss, 2, 3)[0], 28);
    assert_eq!(active_pixel_u8(&gauss, 2, 2)[0], 7);
}
