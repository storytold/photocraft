//! #30261: Find Edges makes a Lab picture neutral. Channels targeted without the others keep their own edges.

use photocraft_geom::Rect;
use serde_json::{Value, json};

const NEUTRAL: f32 = 128.0 / 255.0;

/// The components at x 2 (flat) and x 7 (beside the step at x 8) after Find Edges on `target`, on a layer whose L, a and b
/// all step.
fn edges(target: &Value) -> [Vec<f32>; 2] {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 8, "mode": "lab"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("picture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 8, 8), &[0.0, 0.0, 1.0, 1.0]);
        surface.fill_rect(Rect::new(8, 0, 16, 8), &[1.0, 1.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("filter.stylize.findEdges", json!({"target": target})).unwrap();
    let state = s.active().unwrap();
    let surface = state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap();
    [2, 7].map(|x| surface.pixel(x, 4))
}

#[test]
fn some_lab_channels_keep_their_own_edges_and_all_of_them_give_a_neutral_picture() {
    let before = [0.0, 0.0, 1.0];
    for targeted in [vec![1], vec![1, 2], vec![0, 1], vec![0, 2]] {
        let [flat, step] = edges(&json!({"colors": targeted}));
        for c in 0..3 {
            let want = if targeted.contains(&c) { (1.0, 0.0) } else { (before[c], before[c]) };
            assert_eq!((flat[c], step[c]), want, "{targeted:?}, component {c}");
        }
    }
    for target in [json!({"colors": [0, 1, 2]}), json!("pixels")] {
        let [flat, step] = edges(&target);
        assert_eq!((&flat[..3], &step[..3]), ([1.0, NEUTRAL, NEUTRAL].as_slice(), [0.0, NEUTRAL, NEUTRAL].as_slice()), "{target}");
    }
}
