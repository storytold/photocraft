//! #31944: Art History Brush strokes are made of the brush's tip: its Roundness and Angle, or its
//! picture.

use super::*;

const SIDE: i32 = 200;

/// How much white (the history source) a click at the centre paints over red, per pixel, with the
/// tip `brush` sets.
fn painted(brush: Value, extra: Value) -> Vec<f32> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": SIDE, "height": SIDE, "depth": 8, "mode": "rgb", "background": "white"})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": [1, 0, 0]})).unwrap();
    s.execute("tools.setBrush", brush).unwrap();
    let mut p = json!({"points": [[100, 100]], "style": "dab", "area": 0, "state": 0});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("paint.artHistoryBrush", p).unwrap();
    let d = s.active().unwrap();
    let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y))).map(|(x, y)| surf.rgba(x, y)[1]).collect()
}

/// The paint `along` pixels from the click in the direction `degrees` (counter-clockwise).
fn at(px: &[f32], degrees: f32, along: f32) -> f32 {
    let (x, y) = (100.0 + along * degrees.to_radians().cos(), 100.0 - along * degrees.to_radians().sin());
    px[(y.floor() as i32 * SIDE + x.floor() as i32) as usize]
}

fn sum(px: &[f32]) -> f32 {
    px.iter().sum()
}

#[test]
fn roundness_and_angle_shape_the_dab() {
    let tip = |angle: i32| painted(json!({"size": 80, "hardness": 1.0, "roundness": 0.2, "angle": angle}), json!({}));
    for angle in [0, 45] {
        let (px, a) = (tip(angle), angle as f32);
        for side in [-1.0, 1.0] {
            assert!(at(&px, a, side * 36.0) > 0.95, "angle {angle}: painted out to the end of the long axis");
            assert_eq!(at(&px, a, side * 43.0), 0.0, "angle {angle}: nothing past it");
            assert!(at(&px, a + 90.0, side * 5.0) > 0.95, "angle {angle}: painted across the short axis");
            assert_eq!(at(&px, a + 90.0, side * 12.0), 0.0, "angle {angle}: thin");
        }
    }
}

/// A round tip looks the same at every angle, and a barely flattened one nearly as the round one.
#[test]
fn a_round_tip_ignores_the_angle_and_turns_gradually_into_an_ellipse() {
    let tip = |roundness: f32, angle: i32| painted(json!({"size": 41, "hardness": 0.5, "roundness": roundness, "angle": angle}), json!({}));
    let round = tip(1.0, 0);
    assert_eq!(round, tip(1.0, 45));
    let flattened = tip(0.99, 45);
    assert!((sum(&flattened) / sum(&round) - 0.99).abs() < 0.02, "{} of {}", sum(&flattened), sum(&round));
}

/// A picture whose left half paints and whose right half does not.
fn half_picture(extra: Value) -> Value {
    let mut b = json!({"size": 80, "hardness": 1.0, "tip": {"sampled": {"width": 8, "height": 8, "data": (0..64).map(|i| if i % 8 < 4 { 1.0 } else { 0.0 }).collect::<Vec<f32>>()}}});
    b.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    b
}

#[test]
fn a_picture_tip_paints_its_picture_turned_by_the_angle() {
    // The painted half lies on the left (180 degrees), turned counter-clockwise by Angle.
    for angle in [0, 90, 180] {
        let px = painted(half_picture(json!({"angle": angle})), json!({}));
        let a = angle as f32;
        assert!(at(&px, a + 180.0, 25.0) > 0.95, "angle {angle}: the picture's painted half");
        assert!(at(&px, a + 225.0, 45.0) > 0.95, "angle {angle}: also its corner, further out than half the size");
        assert_eq!(at(&px, a, 25.0), 0.0, "angle {angle}: its empty half");
    }
}

/// The tip keeps its angle along a stroke, whichever way the stroke runs, and Spacing counts from
/// its short axis.
#[test]
fn a_long_stroke_repeats_the_tip_without_turning_it() {
    let stroke = |spacing: f32| {
        let brush = json!({"size": 30, "hardness": 1.0, "roundness": 0.1, "angle": 45, "spacing": spacing});
        pieces(&painted(brush, json!({"style": "looseLong"})))
    };
    assert_eq!(stroke(0.25).len(), 1, "close dabs join into one line");
    // The dabs that lie apart and wholly on the canvas: each is long along 45 degrees and thin across.
    let apart = stroke(10.0);
    let whole: Vec<_> = apart.iter().filter(|p| p.iter().all(|&(x, y)| x > 0 && y > 0 && x < SIDE - 1 && y < SIDE - 1)).collect();
    assert!(whole.len() > 2, "{} dabs", whole.len());
    for dab in whole {
        let span = |f: fn(&(i32, i32)) -> i32| dab.iter().map(f).max().unwrap() - dab.iter().map(f).min().unwrap();
        let (along, across) = (span(|(x, y)| x - y), span(|(x, y)| x + y));
        assert!(along > 3 * across, "a dab spans {along} along the tip and {across} across it");
    }
}

/// The separate painted areas, each as its pixels.
fn pieces(px: &[f32]) -> Vec<Vec<(i32, i32)>> {
    let mut open: Vec<bool> = px.iter().map(|&v| v > 0.05).collect();
    let mut out = Vec::new();
    while let Some(first) = open.iter().position(|&o| o) {
        let (mut piece, mut todo) = (Vec::new(), vec![first as i32]);
        while let Some(i) = todo.pop() {
            if !std::mem::take(&mut open[i as usize]) {
                continue;
            }
            let (x, y) = (i % SIDE, i / SIDE);
            piece.push((x, y));
            for (nx, ny) in (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (x + dx, y + dy))) {
                if (0..SIDE).contains(&nx) && (0..SIDE).contains(&ny) && open[(ny * SIDE + nx) as usize] {
                    todo.push(ny * SIDE + nx);
                }
            }
        }
        out.push(piece);
    }
    out
}

#[test]
fn a_lighter_press_paints_the_picture_smaller() {
    let at_pressure = |p: f32| painted(half_picture(json!({})), json!({"points": [[100, 100, p]], "pressureSize": true}));
    let (full, light) = (at_pressure(1.0), at_pressure(0.3));
    let share = sum(&light) / sum(&full);
    assert!((share - 0.09).abs() < 0.02, "0.3 of the size paints 0.09 of the area, not {share}");
    assert_eq!(sum(&at_pressure(0.0)), 0.0);
}
