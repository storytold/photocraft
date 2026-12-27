//! #32265: Trace Contour finds an edge that lies on the border of the selection. #32264: in Lab it traces the lightness,
//! or the channels that are targeted.

use photocraft_geom::Rect;
use serde_json::json;

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 64, y1: 8 };

/// The gray values of a row, black up to x 31 and white from x 32, after Trace Contour in the columns `selected`. Left of
/// the canvas the layer goes on in white.
fn traced(selected: Option<std::ops::Range<i32>>, edge: &str) -> Vec<f32> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": CANVAS.x1, "height": CANVAS.y1})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("picture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(CANVAS.inflate(10), &[1.0; 4]);
        surface.fill_rect(Rect::new(0, -10, 32, 18), &[0.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    if let Some(columns) = selected {
        s.execute("select.rect", json!({"x": columns.start, "y": 0, "width": columns.end - columns.start, "height": CANVAS.y1})).unwrap();
    }
    s.execute("filter.stylize.traceContour", json!({"level": 128, "edge": edge})).unwrap();
    let doc = &s.active().unwrap().doc;
    let surface = doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap();
    (CANVAS.x0..CANVAS.x1).map(|x| surface.pixel(x, 4)[0]).collect()
}

#[test]
fn the_line_is_the_one_drawn_without_a_selection() {
    for edge in ["lower", "upper"] {
        let whole = traced(None, edge);
        assert!(whole.contains(&0.0) && whole[0] == 1.0, "{edge}: a line at the step, and none for the pixels off the canvas");
        for selected in [32..44, 20..44, 0..32, 20..32, 0..64] {
            let row = traced(Some(selected.clone()), edge);
            for (x, got) in (CANVAS.x0..CANVAS.x1).zip(row) {
                let before = if x < 32 { 0.0 } else { 1.0 };
                assert_eq!(got, if selected.contains(&x) { whole[x as usize] } else { before }, "{edge}, {selected:?} selected: {x}");
            }
        }
    }
}

#[test]
fn in_lab_a_targeted_channel_is_traced_and_the_others_stay() {
    // Every component steps at x 32, on a layer that ends at transparency from y 4 on.
    let (left, right) = ([0.2, 0.7, 0.3, 1.0], [0.8, 0.3, 0.7, 1.0]);
    // All three together are the whole layer.
    let targets =
        [(json!({"color": 1}), vec![1]), (json!({"colors": [0, 2]}), vec![0, 2]), (json!({"colors": [0, 1, 2]}), vec![0]), (json!("pixels"), vec![0])];
    for (target, traced) in targets {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": CANVAS.x1, "height": CANVAS.y1, "mode": "lab"})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.edit("picture", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(Rect::new(0, 0, 32, 4), &left);
            surface.fill_rect(Rect::new(32, 0, 64, 4), &right);
            Ok(())
        })
        .unwrap();
        let picture = |s: &crate::Session| s.active().unwrap().doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap().clone();
        let before = picture(&s);
        s.execute("filter.stylize.traceContour", json!({"level": 128, "edge": "lower", "target": target})).unwrap();
        let after = picture(&s);
        for x in CANVAS.x0..CANVAS.x1 {
            for c in 0..4 {
                // The bright side of the step: the right one for L and b, the left one for a.
                let line = x == if c == 1 { 31 } else { 32 };
                let want = if traced.contains(&c) { f32::from(u8::from(!line)) } else { before.pixel(x, 3)[c] };
                assert_eq!(after.pixel(x, 3)[c], want, "{target}, x {x}, component {c}");
            }
        }
    }
}
