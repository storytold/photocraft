//! Select › Modify › Smooth on soft selections (#32005): which pixels end up selected follows the
//! mask cut at ½, and an edge keeps its soft strengths.

use super::{feather, smooth};

const W: usize = 200;
const H: usize = 150;

fn mask(f: impl Fn(f32, f32) -> f32) -> Vec<f32> {
    // 8-bit strengths, as a selection stores them.
    (0..W * H).map(|i| (f((i % W) as f32 + 0.5, (i / W) as f32 + 0.5).clamp(0.0, 1.0) * 255.0).round() / 255.0).collect()
}

/// How many of the pixels in the `(2r + 1)²` square around `(x, y)` are at least half selected,
/// the canvas edge repeated outwards, against half of that square.
fn mostly_selected(m: &[f32], x: usize, y: usize, r: i32) -> bool {
    let at = |v: usize, d: i32, n: usize| (v as i32 + d).clamp(0, n as i32 - 1) as usize;
    let count = (-r..=r).flat_map(|dy| (-r..=r).map(move |dx| (dx, dy))).filter(|&(dx, dy)| m[at(y, dy, H) * W + at(x, dx, W)] >= 0.5).count();
    2 * count as i32 > (2 * r + 1).pow(2)
}

#[test]
fn soft_edges_stay_soft_and_corners_round() {
    let ellipse = mask(|x, y| 0.5 + (1.0 - ((x - 100.0) / 80.0).hypot((y - 75.0) / 50.0)) * 60.0);
    let rect = mask(|x, y| f32::from(u8::from((60.0..140.0).contains(&x) && (50.0..100.0).contains(&y))));
    let feathered = |radius: f32| feather(&rect, W, H, radius).iter().map(|v| (v * 255.0).round() / 255.0).collect::<Vec<_>>();
    for (name, m, r) in [("ellipse", &ellipse, 1), ("ellipse", &ellipse, 5), ("feather 10", &feathered(10.0), 1), ("feather 5", &feathered(5.0), 4)] {
        let s = smooth(m, W, H, r as f32);
        let (mut soft, mut moved) = (0, 0);
        for (i, (before, after)) in m.iter().zip(&s).enumerate() {
            let selected = mostly_selected(m, i % W, i / W, r);
            assert_eq!(*after >= 0.5, selected, "{name}, radius {r}, ({}, {}): {before} became {after}", i % W, i / W);
            if (*before >= 0.5) == selected {
                assert_eq!(after, before, "{name}, radius {r}: a pixel that keeps its side keeps its strength");
                soft += usize::from(*after > 0.0 && *after < 1.0);
            } else {
                moved += 1;
            }
        }
        assert!(soft > 100, "{name}, radius {r}: {soft} partly selected pixels are left");
        assert!(r == 1 || moved > 0, "{name}, radius {r}: the corners were not rounded");
    }
}
