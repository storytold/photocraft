//! Trap spreads the lighter ink only, and the overlap is as wide as the trap (#26673).

use std::ops::Range;

use super::trap;

const W: usize = 200;
const H: usize = 100;
const C: [f32; 4] = [1.0, 0.0, 0.0, 0.0];
const M: [f32; 4] = [0.0, 1.0, 0.0, 0.0];
const Y: [f32; 4] = [0.0, 0.0, 1.0, 0.0];
const K: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const PAPER: [f32; 4] = [0.0; 4];

/// The issue's measured document: cyan | magenta halves, a yellow square in the cyan, a black one
/// in the magenta and a paper one across the edge.
fn document() -> Vec<f32> {
    let mut px: Vec<f32> = (0..W * H).flat_map(|i| if i % W < 100 { C } else { M }).collect();
    for (x0, y0, ink) in [(40, 40, Y), (140, 40, K), (90, 70, PAPER)] {
        for y in y0..y0 + 20 {
            for x in x0..x0 + 20 {
                px[(y * W + x) * 4..][..4].copy_from_slice(&ink);
            }
        }
    }
    px
}

fn trapped(width: usize) -> Vec<f32> {
    let mut px = document();
    trap(&mut px, W, H, 4, width);
    px
}

/// The columns of row `y` holding exactly `ink`, within `xs`.
fn columns(px: &[f32], y: usize, xs: Range<usize>, ink: [f32; 4]) -> Vec<usize> {
    xs.filter(|x| px[(y * W + x) * 4..][..4] == ink).collect()
}

#[test]
fn yellow_spreads_into_cyan_and_cyan_stays_out_of_yellow() {
    let px = trapped(4);
    assert_eq!(columns(&px, 50, 0..90, [1.0, 0.0, 1.0, 0.0]), [36, 37, 38, 39, 60, 61, 62, 63]);
    assert_eq!(columns(&px, 50, 0..90, Y), (40..60).collect::<Vec<_>>());
}

#[test]
fn magenta_spreads_under_black_and_black_stays_put() {
    let px = trapped(4);
    assert_eq!(columns(&px, 50, 110..W, [0.0, 1.0, 0.0, 1.0]), [140, 141, 142, 143, 156, 157, 158, 159]);
    assert_eq!(columns(&px, 50, 110..W, K), (144..156).collect::<Vec<_>>());
    assert_eq!(columns(&px, 50, 110..W, M), (110..140).chain(160..W).collect::<Vec<_>>());
}

#[test]
fn cyan_and_magenta_share_the_width() {
    for (width, overlap) in [(1, 99..100), (2, 99..101), (3, 98..101), (4, 98..102), (5, 97..102), (10, 95..105), (11, 94..105)] {
        let px = trapped(width);
        assert_eq!(columns(&px, 10, 0..W, [1.0, 1.0, 0.0, 0.0]), overlap.collect::<Vec<_>>(), "{width} px");
        assert_eq!(columns(&px, 80, 0..W, PAPER), (90..110).collect::<Vec<_>>(), "{width} px: paper");
    }
}
