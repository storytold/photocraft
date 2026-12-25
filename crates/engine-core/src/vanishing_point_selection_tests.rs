//! #32370: Vanishing Point changes only the selected pixels.

use photocraft_doc::Layer;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::vp_cmds::{VP, visible_image};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 200, y1: 120 };

/// A colour ramp to paint on, above the white background the paste takes its picture from.
fn session() -> (Session, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 120})).unwrap();
    let white = s.active().unwrap().active_layer.unwrap().0;
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("ramp", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for x in 0..200 {
            surface.fill_rect(Rect::new(x, 0, x + 1, 120), &[x as f32 / 255.0, 0.2, (x % 5) as f32 / 5.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    (s, white)
}

/// The visible pixels after `params` ran with the columns left of x = 100 selected, feathered or not, or nothing.
fn run(selected: bool, feather: Option<f32>, params: &Value) -> Vec<f32> {
    let (mut s, white) = session();
    if selected {
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 120})).unwrap();
    }
    if let Some(radius) = feather {
        s.execute("select.modify.feather", json!({"radius": radius})).unwrap();
    }
    let mut params = params.clone();
    params["planes"] = json!([{"corners": [[5, 5], [195, 5], [195, 115], [5, 115]]}]);
    if params.get("paste").is_some() {
        params["paste"][0]["layer"] = json!(white);
    }
    s.execute(VP, params).unwrap();
    let st = s.active().unwrap();
    assert!(st.active_layer.and_then(|id| st.doc.layer(id)).and_then(Layer::surface).is_some());
    visible_image(&st.doc).read_region(CANVAS)
}

#[test]
fn a_paste_and_clone_strokes_stop_at_the_selection() {
    let (s, _) = session();
    let before = visible_image(&s.active().unwrap().doc).read_region(CANVAS);
    let across = json!([{"source": [40, 60], "points": [[80, 60], [90, 60], [100, 60], [110, 60], [120, 60]], "size": 20}]);
    for edit in [
        json!({"clone": across}),
        json!({"clone": across, "newLayer": true}),
        json!({"paste": [{"plane": 0, "at": [0.3, 0.2], "width": 0.5}]}),
        json!({"paste": [{"plane": 0, "at": [0.3, 0.2], "width": 0.5}], "newLayer": true}),
    ] {
        let (free, clipped, soft) = (run(false, None, &edit), run(true, None, &edit), run(true, Some(4.0), &edit));
        let n = free.len() / (200 * 120);
        let pixel = |v: &[f32], i: usize| v[i * n..(i + 1) * n].to_vec();
        let (mut inside, mut outside, mut between) = (0, 0, 0);
        for i in 0..200 * 120 {
            let (was, all, cut) = (pixel(&before, i), pixel(&free, i), pixel(&clipped, i));
            if i % 200 < 100 {
                assert_eq!(cut, all, "{edit}: a selected pixel is painted as without a selection, ({}, {})", i % 200, i / 200);
                inside += usize::from(all != was);
            } else {
                assert_eq!(cut, was, "{edit}: a pixel outside the selection is unchanged, ({}, {})", i % 200, i / 200);
                outside += usize::from(all != was);
            }
            // A soft edge lies between the pixel as it was and as it is painted.
            for ((a, b), v) in was.iter().zip(&all).zip(pixel(&soft, i)) {
                assert!(v >= a.min(*b) - 0.01 && v <= a.max(*b) + 0.01, "{edit}: ({}, {}): {v} is not between {a} and {b}", i % 200, i / 200);
                between += usize::from((v - a).abs() > 0.02 && (v - b).abs() > 0.02);
            }
        }
        assert!(inside > 50 && outside > 50, "{edit}: it reaches both sides of the selection's edge: {inside}, {outside}");
        assert!(between > 0, "{edit}: a feathered selection fades the edge");
    }
}
