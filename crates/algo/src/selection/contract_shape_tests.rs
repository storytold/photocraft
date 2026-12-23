//! Select > Modify > Contract against the reference measurement (#26969): each pixel takes the lowest
//! strength at (dx, dy) from it with |dx| <= R, |dy| <= R and |dx| + |dy| <= R + floor(R/2).

use photocraft_geom::Rect;

use super::{contract, contract_octagon, ellipse_surface, feather};

const W: usize = 400;
const H: usize = 300;
const RECT: Rect = Rect { x0: 100, y0: 100, x1: 300, y1: 200 };
const L_SHAPE: [Rect; 2] = [Rect { x0: 100, y0: 220, x1: 200, y1: 290 }, Rect { x0: 200, y0: 250, x1: 300, y1: 290 }];

fn fill(m: &mut [f32], r: Rect, value: f32) {
    for y in r.y0..r.y1 {
        m[y as usize * W + r.x0 as usize..y as usize * W + r.x1 as usize].fill(value);
    }
}

fn mask(parts: &[Rect]) -> Vec<f32> {
    let mut m = vec![0.0; W * H];
    for r in parts {
        fill(&mut m, *r, 1.0);
    }
    m
}

/// The issue's small squares and thin lines.
fn squares_and_lines() -> Vec<Rect> {
    let squares = [(20, 1), (30, 2), (40, 3), (50, 4), (60, 5), (80, 7)].map(|(x, side)| Rect::new(x, 20, x + side, 20 + side));
    let lines = [(50, 1), (60, 2), (70, 3)].map(|(y, thick)| Rect::new(20, y, 200, y + thick));
    squares.into_iter().chain(lines).collect()
}

/// The rectangle with holes of 2, 5 and 10 px.
fn rectangle_with_holes() -> Vec<f32> {
    let mut m = mask(&[RECT]);
    for (x, side) in [(150, 2), (200, 5), (250, 10)] {
        fill(&mut m, Rect::new(x, 140, x + side, 140 + side), 0.0);
    }
    m
}

/// The issue's selection of small squares, lines, a rectangle with holes, an L and two ellipses.
fn multi_part() -> Vec<f32> {
    let area = Rect::new(0, 0, W as i32, H as i32);
    let ellipses = [Rect::new(320, 20, 380, 80), Rect::new(310, 100, 390, 290)].map(|r| ellipse_surface(r, area, true).read_region(area));
    let parts = [rectangle_with_holes(), mask(&squares_and_lines()), mask(&L_SHAPE)];
    let mut m = vec![0.0f32; W * H];
    for part in parts.iter().chain(&ellipses) {
        for (o, v) in m.iter_mut().zip(part) {
            *o = o.max(*v);
        }
    }
    m
}

/// The measured rule, one offset at a time.
fn rule(m: &[f32], r: i32) -> Vec<f32> {
    let mut out = m.to_vec();
    for dy in -r..=r {
        for dx in -r..=r {
            if dx.abs() + dy.abs() > r + r / 2 {
                continue;
            }
            for y in 0.max(-dy)..(H as i32).min(H as i32 - dy) {
                let (from, to) = ((0.max(-dx)) as usize, (W as i32).min(W as i32 - dx) as usize);
                let source = ((y + dy) as usize * W + from).wrapping_add_signed(dx as isize);
                for (o, v) in out[y as usize * W + from..y as usize * W + to].iter_mut().zip(&m[source..]) {
                    *o = o.min(*v);
                }
            }
        }
    }
    out
}

/// How many pixels of the result are more than one level of 255 off the rule.
fn off_the_rule(m: &[f32], r: i32) -> usize {
    let (got, want) = (contract_octagon(m, W, H, r as f32), rule(m, r));
    assert_eq!(got.len(), want.len());
    got.iter().zip(&want).filter(|(g, w)| (*g - *w).abs() > 1.0 / 255.0).count()
}

#[test]
fn a_selection_of_many_parts_follows_the_measured_rule() {
    let m = multi_part();
    let radii = [1, 2, 3, 4, 5, 7, 10, 15, 25];
    assert_eq!(radii.map(|r| (r, off_the_rule(&m, r))), radii.map(|r| (r, 0)));
}

#[test]
fn a_hole_grows_to_a_box_with_cut_corners() {
    let m = rectangle_with_holes();
    let out = contract_octagon(&m, W, H, 10.0);
    let open = (130..160).flat_map(|y| (240..270).map(move |x| y * W + x)).filter(|&i| out[i] < 0.5).count();
    assert_eq!(open, 840, "of the 30 x 30 px box around the 10 px hole");
}

#[test]
fn an_inner_corner_is_cut_at_45_degrees() {
    let m = mask(&L_SHAPE);
    let last = |r: f32, rows: std::ops::RangeInclusive<usize>| -> Vec<usize> {
        let out = contract_octagon(&m, W, H, r);
        rows.map(|y| out[y * W..(y + 1) * W].iter().rposition(|v| *v >= 0.5).unwrap() + 1).collect()
    };
    assert_eq!(last(3.0, 249..=253), [197, 197, 198, 199, 297]);
    assert_eq!(last(10.0, 253..=260), [190, 190, 191, 192, 193, 194, 195, 290]);
    assert_eq!(last(15.0, 255..=265), [185, 185, 186, 187, 188, 189, 190, 191, 192, 193, 285]);
}

#[test]
fn a_hard_selection_stays_hard() {
    let mut m = rectangle_with_holes();
    for r in L_SHAPE.into_iter().chain(squares_and_lines()) {
        fill(&mut m, r, 1.0);
    }
    for r in [1.0, 2.0, 3.0, 10.0] {
        let grey = contract_octagon(&m, W, H, r).iter().filter(|v| **v != 0.0 && **v != 1.0).count();
        assert_eq!(grey, 0, "partly selected pixels at {r} px");
    }
}

#[test]
fn a_feathered_edge_moves_in_and_stays_soft() {
    for (soft, r) in [(5.0, 4), (10.0, 10)] {
        let m = feather(&mask(&[RECT]), W, H, soft);
        assert_eq!(off_the_rule(&m, r), 0, "feathered by {soft} px, contracted by {r} px");
        let out = contract_octagon(&m, W, H, r as f32);
        // The whole ramp of the left edge, up to the middle of the rectangle.
        let row = 150 * W;
        assert_eq!(out[row + 60 + r as usize..row + 180], m[row + 60..row + 180 - r as usize], "the ramp moved by {r} px");
    }
}

#[test]
fn a_fraction_of_a_pixel_is_cut_off() {
    let m = multi_part();
    for (r, whole) in [(1.99, 1.0), (2.4, 2.0), (2.6, 2.0), (2.9, 2.0), (3.5, 3.0)] {
        assert!(contract_octagon(&m, W, H, r) == contract_octagon(&m, W, H, whole), "{r} px differs from {whole} px");
    }
}

#[test]
fn shapes_without_an_inner_corner_keep_the_round_result() {
    let mut parts = squares_and_lines();
    parts.push(RECT);
    // Select All reaches here with the canvas margin selected (all ones) or unselected.
    let all_with_a_margin = mask(&[Rect::new(30, 30, W as i32 - 30, H as i32 - 30)]);
    for (name, m) in [("parts", mask(&parts)), ("select all", vec![1.0; W * H]), ("select all at bounds", all_with_a_margin)] {
        for r in [1.0, 2.0, 3.0, 5.0, 10.0, 25.0] {
            assert!(contract_octagon(&m, W, H, r) == contract(&m, W, H, r), "{name} at {r} px");
        }
    }
}

#[test]
fn an_enormous_radius_ends() {
    // A negative zero sends the filter through its path of one pass per pixel.
    assert_eq!(contract_octagon(&[1.0, -0.0, 1.0], 3, 1, f32::MAX), [0.0; 3]);
}
