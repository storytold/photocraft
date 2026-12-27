//! #29947: the photos of a scan are numbered by their highest corner, the highest first.

use super::*;

/// Photos by their left and top edge, size and degrees. They are found in the order they are given in.
#[track_caller]
fn check(photos: &[[i32; 5]]) {
    let mut px = vec![[0.95f32, 0.95, 0.95, 1.0]; 700 * 600];
    let middle = |[x, y, w, h, _]: [i32; 5]| [f64::from(x) + f64::from(w) / 2.0, f64::from(y) + f64::from(h) / 2.0];
    for photo in photos {
        let ([cx, cy], (s, c)) = (middle(*photo), f64::from(photo[4]).to_radians().sin_cos());
        for (i, p) in px.iter_mut().enumerate() {
            let (dx, dy) = ((i % 700) as f64 + 0.5 - cx, (i / 700) as f64 + 0.5 - cy);
            if (c * dx + s * dy).abs() < f64::from(photo[2]) / 2.0 && (c * dy - s * dx).abs() < f64::from(photo[3]) / 2.0 {
                *p = [0.2, 0.3, 0.4, 1.0];
            }
        }
    }
    let found = find_photos(700, 600, &px);
    assert_eq!(found.len(), photos.len(), "{found:?}");
    for (f, photo) in found.iter().zip(photos) {
        let want = middle(*photo);
        assert!((f.center[0] - want[0]).abs() < 4.0 && (f.center[1] - want[1]).abs() < 4.0, "{photo:?} is not next in {found:?}");
    }
}

#[test]
fn the_higher_top_edge_comes_first() {
    check(&[[400, 50, 150, 100, 0], [50, 100, 150, 100, 0]]);
    check(&[[300, 50, 150, 100, 0], [500, 250, 150, 100, 0], [50, 350, 150, 100, 0]]);
    // A tall photo, on either side of a short one.
    check(&[[400, 50, 150, 450, 0], [50, 100, 150, 100, 0]]);
    check(&[[50, 50, 150, 450, 0], [400, 100, 150, 100, 0]]);
    check(&[[400, 50, 150, 450, 0], [50, 300, 150, 100, 0]]);
    // Nearly the same height.
    check(&[[400, 95, 150, 100, 0], [50, 100, 150, 100, 0]]);
}

#[test]
fn the_same_top_edge_goes_from_left_to_right() {
    check(&[[30, 80, 100, 300, 0], [200, 80, 150, 100, 0], [420, 80, 200, 200, 0], [250, 420, 150, 100, 0]]);
}

/// Not measured: a turned photo counts with its highest corner.
#[test]
fn a_turned_photo_counts_with_its_highest_corner() {
    // Upright its top edge would be 10 px lower than the other one's; turned, a corner is higher.
    check(&[[400, 100, 200, 100, 15], [50, 90, 150, 100, 0]]);
}
