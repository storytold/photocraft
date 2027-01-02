//! #32277: the Tree fields have the measured limits, and Light Direction is an angle.

use serde_json::{Value, json};

const SIZE: u32 = 200;

/// The straight RGBA pixels of the tree `params` draw.
fn tree(params: Value) -> Vec<[f32; 4]> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": SIZE, "height": SIZE})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("filter.render.tree", params).unwrap();
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let pixels = surface.read_region(photocraft_geom::Rect::from_xywh(0, 0, SIZE, SIZE));
    pixels.as_chunks::<4>().0.to_vec()
}

/// How much brighter the crown is on the right than on the left.
fn brighter_right(pixels: &[[f32; 4]]) -> f32 {
    let mut sides = [(0.0f32, 0.0f32); 2];
    for (i, [r, g, b, a]) in pixels.iter().enumerate() {
        let side = &mut sides[usize::from(i % SIZE as usize >= SIZE as usize / 2)];
        *side = (side.0 + (r + g + b) * a, side.1 + a);
    }
    sides[1].0 / sides[1].1 - sides[0].0 / sides[0].1
}

#[test]
fn light_direction_moves_the_light_and_not_the_tree() {
    let [right, above, left] = [0, 90, 180].map(|angle| tree(json!({"lightDirection": angle})));
    let sides = [&right, &above, &left].map(|pixels| brighter_right(pixels));
    assert!(sides[0] > sides[1] && sides[1] > sides[2] && sides[0] > 0.0 && sides[2] < 0.0, "{sides:?}");
    for lit in [&above, &left] {
        let same = right.iter().zip(lit).all(|(a, b)| (a[3] - b[3]).abs() < 0.02);
        assert!(same, "the tree covers the same pixels");
    }
}

#[test]
fn the_four_fields_at_their_minimum_draw_nothing() {
    for kind in 1..=34 {
        let pixels = tree(json!({"baseTreeType": kind, "leavesAmount": 0, "leavesSize": 0, "branchesHeight": 70, "branchesThickness": 0}));
        assert!(pixels.iter().all(|px| px[3] == 0.0), "tree {kind}");
    }
}

#[test]
fn a_recorded_height_below_the_limit_plays_with_the_closest_one() {
    assert_eq!(tree(json!({"branchesHeight": 50})), tree(json!({"branchesHeight": 70})));
    assert_ne!(tree(json!({"branchesHeight": 70})), tree(json!({})));
}

#[test]
fn a_recorded_height_above_the_limit_is_refused() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": SIZE, "height": SIZE})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    for height in [301, 400] {
        let err = s.execute("filter.render.tree", json!({"branchesHeight": height})).unwrap_err().to_string();
        assert!(err.contains("branchesHeight"), "{err}");
    }
    s.execute("filter.render.tree", json!({"branchesHeight": 300})).unwrap();
}

/// Without branches the crown stays where the thinnest branches hold it, and does not sink to the ground.
#[test]
fn the_crown_keeps_its_place_without_branches() {
    for kind in 1..=34 {
        let [none, thinnest] = [0, 1].map(|thickness| tree(json!({"baseTreeType": kind, "branchesThickness": thickness})));
        let cover: f32 = none.iter().map(|px| px[3]).sum();
        let elsewhere: f32 = none.iter().zip(&thinnest).map(|(a, b)| (a[3] - b[3]).max(0.0)).sum();
        // Types 13 and 30 have no leaves, so without branches nothing is left of them.
        if !matches!(kind, 13 | 30) {
            assert!(cover > 0.0, "tree {kind}: no branches removed the whole tree");
        }
        assert!(elsewhere <= cover * 0.1, "tree {kind}: {elsewhere} of {cover} lies outside the tree with thin branches");
    }
}
