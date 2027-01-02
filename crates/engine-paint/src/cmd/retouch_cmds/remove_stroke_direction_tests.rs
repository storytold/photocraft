//! Stroke-direction-aware Remove Tool behaviour (#6554): a stroke along or across a thin line or
//! sharp edge continues the structure through the hole instead of erasing the line or shifting the
//! edge.

use super::*;

fn paint_surface(s: &mut Session, w: i32, h: i32, mut pixel: impl FnMut(i32, i32) -> [f32; 4]) {
    let rect = Rect::new(0, 0, w, h);
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            data.extend_from_slice(&pixel(x, y));
        }
    }
    s.edit("setup", |doc, active| {
        let id = active.unwrap();
        doc.layer_mut(id).unwrap().surface_mut().unwrap().write_region(rect, &data);
        Ok(())
    })
    .unwrap();
}

/// #6554 repro: a 6 px black horizontal line across a 600×400 cloud-like background, crossed by
/// `[[250,190],[300,206],[350,194]]` size 30, continues the dark line through `x = 300` instead of
/// erasing it to the background.
#[test]
fn remove_wobbly_stroke_continues_thin_line_through_hole() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 400})).unwrap();
    paint_surface(&mut s, 600, 400, |x, y| {
        let v = (0.72 + 0.14 * (x as f32 * 0.025).sin() * (y as f32 * 0.03).cos() + 0.06 * (x as f32 * 0.012 + y as f32 * 0.018).cos()).clamp(0.1, 0.95);
        [v, v, v, 1.0]
    });
    s.execute("paint.pencil", json!({"points": [[0, 200], [600, 200]], "size": 6, "color": "#000000"})).unwrap();
    s.execute("paint.remove", json!({"points": [[250, 190], [300, 206], [350, 194]], "size": 30})).unwrap();

    let st = s.active().unwrap();
    let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let line_mean: f32 = (198..=201).map(|y| surf.rgba(300, y)[0]).sum::<f32>() / 4.0;
    let bg_above: f32 = (184..190).map(|y| surf.rgba(300, y)[0]).sum::<f32>() / 6.0;
    let bg_below: f32 = (210..216).map(|y| surf.rgba(300, y)[0]).sum::<f32>() / 6.0;
    assert!(line_mean < 0.25, "dark line should continue through x=300 (got mean luma {line_mean:.3})");
    assert!(bg_above > 0.50 && bg_below > 0.50, "background around the line should stay bright ({bg_above:.3}, {bg_below:.3})");
}

/// #6554: a vertical Remove stroke along a sharp dark/light edge (on the edge and offset onto the
/// bright side) keeps the edge in place instead of shifting it by several pixels.
#[test]
fn remove_vertical_stroke_keeps_edge_position() {
    let edge_x = 120i32;
    for (label, stroke_x) in [("on-edge", edge_x), ("offset-onto-light", edge_x + 10)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 240, "height": 300})).unwrap();
        paint_surface(&mut s, 240, 300, |x, y| {
            let v = if x < edge_x { 0.04 } else { (0.76 + 0.04 * (x as f32 * 0.6).sin() + 0.02 * (y as f32 * 0.15 + x as f32 * 0.2).cos()).clamp(0.0, 1.0) };
            [v, v, v, 1.0]
        });
        s.execute("paint.remove", json!({"points": [[stroke_x, 50], [stroke_x, 250]], "size": 20})).unwrap();

        let st = s.active().unwrap();
        let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        let (mut sum_off, mut max_off, mut rows) = (0.0f32, 0.0f32, 0usize);
        for y in 70..230 {
            if let Some(x) = (edge_x - 20..edge_x + 20).find(|&x| surf.rgba(x, y)[0] >= 0.40) {
                let off = (x - edge_x).abs() as f32;
                sum_off += off;
                max_off = max_off.max(off);
                rows += 1;
            }
        }
        assert_eq!(rows, 160, "{label}: every row should retain the edge");
        let mean_off = sum_off / rows as f32;
        assert!(mean_off < 1.0, "{label}: mean edge offset {mean_off:.2} px should stay under 1 px");
        assert!(max_off <= 2.0, "{label}: max edge offset {max_off:.2} px should stay within 2 px");
    }
}
