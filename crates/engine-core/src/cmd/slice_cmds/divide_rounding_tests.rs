//! Dividing a slice evenly rounds each inner edge to the nearest pixel, half a pixel down (#28142).

use serde_json::{Value, json};

/// The distinct left and top edges of the parts, with the last right and bottom edge, after dividing
/// one slice given as `[x, y, width, height]`.
fn divided(rect: [i32; 4], mut params: Value) -> (Vec<i32>, Vec<i32>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 300})).unwrap();
    let id = s.execute("slice.new", json!({"rect": rect})).unwrap()["slice"].clone();
    params["slice"] = id;
    s.execute("slice.divide", params).unwrap();
    let parts = &s.active().unwrap().doc.slices.list;
    let mut xs: Vec<i32> = parts.iter().flat_map(|p| [p.rect.x0, p.rect.x1]).collect();
    let mut ys: Vec<i32> = parts.iter().flat_map(|p| [p.rect.y0, p.rect.y1]).collect();
    for edges in [&mut xs, &mut ys] {
        edges.sort_unstable();
        edges.dedup();
    }
    // No gaps or overlap: the parts add up to the slice.
    let area: u64 = parts.iter().map(|p| u64::from(p.rect.width()) * u64::from(p.rect.height())).sum();
    assert_eq!(area, rect[2] as u64 * rect[3] as u64);
    (xs, ys)
}

#[test]
fn slices_down_round_to_the_nearest_pixel() {
    let (_, ys) = divided([100, 100, 150, 100], json!({"horizontal": 3}));
    assert_eq!(ys, [100, 133, 167, 200]);
}

#[test]
fn slices_across_round_to_the_nearest_pixel() {
    let (xs, _) = divided([100, 100, 100, 150], json!({"vertical": 3}));
    assert_eq!(xs, [100, 133, 167, 200]);
}

#[test]
fn an_edge_on_half_a_pixel_rounds_down() {
    let (_, ys) = divided([0, 10, 20, 45], json!({"horizontal": 2}));
    assert_eq!(ys, [10, 32, 55]);
}

#[test]
fn dividing_by_pixel_size_is_unchanged() {
    let (_, ys) = divided([0, 0, 20, 100], json!({"horizontalSize": 40}));
    assert_eq!(ys, [0, 40, 80, 100]);
}
