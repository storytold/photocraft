//! Select > Modify > Expand against the reference measurement (#26982): each pixel takes the highest
//! strength at (dx, dy) from it with |dx| <= R, |dy| <= R and |dx| + |dy| <= R + ceil(R/2).

use photocraft_geom::Rect;

use super::{ellipse_surface, expand_octagon, feather};

const W: usize = 400;
const H: usize = 300;
const RECT: Rect = Rect { x0: 100, y0: 100, x1: 300, y1: 200 };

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

/// The measured rule, one offset at a time.
fn rule(m: &[f32], r: i32) -> Vec<f32> {
    let mut out = m.to_vec();
    for dy in -r..=r {
        for dx in -r..=r {
            if dx.abs() + dy.abs() > r + (r + 1) / 2 {
                continue;
            }
            for y in 0.max(-dy)..(H as i32).min(H as i32 - dy) {
                let (from, to) = ((0.max(-dx)) as usize, (W as i32).min(W as i32 - dx) as usize);
                let source = ((y + dy) as usize * W + from).wrapping_add_signed(dx as isize);
                for (o, v) in out[y as usize * W + from..y as usize * W + to].iter_mut().zip(&m[source..]) {
                    *o = o.max(*v);
                }
            }
        }
    }
    out
}

fn assert_follows_the_rule(m: &[f32], r: i32) {
    let got = expand_octagon(m, W, H, r as f32);
    let want = rule(m, r);
    assert_eq!(got.len(), want.len());
    let off = got.iter().zip(&want).filter(|(g, w)| (*g - *w).abs() > 1.0 / 255.0).count();
    assert_eq!(off, 0, "{off} pixels off the rule at {r} px");
}

fn selected(m: &[f32]) -> usize {
    m.iter().filter(|v| **v >= 0.5).count()
}

fn partial(m: &[f32]) -> usize {
    m.iter().filter(|v| **v > 0.0 && **v < 1.0).count()
}

/// Left, top, right and bottom of the pixels that round to at least one level of 255.
fn bounds(m: &[f32]) -> [usize; 4] {
    let on: Vec<(usize, usize)> = m.iter().enumerate().filter(|(_, v)| **v * 255.0 >= 0.5).map(|(i, _)| (i % W, i / W)).collect();
    let xs = || on.iter().map(|p| p.0);
    let ys = || on.iter().map(|p| p.1);
    [xs().min().unwrap(), ys().min().unwrap(), xs().max().unwrap() + 1, ys().max().unwrap() + 1]
}

#[test]
fn a_hard_rectangle_grows_to_the_measured_pixel_counts_without_grey() {
    let m = mask(&[RECT]);
    let measured = [(1, 20604), (2, 21212), (3, 21832), (4, 22452), (5, 23088), (7, 24372), (10, 26340), (15, 29788), (25, 37188), (50, 58700)];
    let got = measured.map(|(r, _)| {
        let out = expand_octagon(&m, W, H, r as f32);
        (r, selected(&out), partial(&out))
    });
    assert_eq!(got, measured.map(|(r, count)| (r, count, 0)));
}

#[test]
fn the_corner_is_cut_at_45_degrees() {
    let m = mask(&[RECT]);
    for (r, measured) in [(1, vec![99]), (2, vec![99, 98]), (5, vec![97, 96, 95]), (7, vec![96, 95, 94, 93]), (10, vec![95, 94, 93, 92, 91, 90])] {
        let out = expand_octagon(&m, W, H, r as f32);
        let first: Vec<usize> = (100 - r..).take(measured.len()).map(|y| out[y * W..(y + 1) * W].iter().position(|v| *v >= 0.5).unwrap()).collect();
        assert_eq!(first, measured, "{r} px, from the new top edge down");
    }
}

#[test]
fn one_pixel_grows_to_a_square_and_then_loses_its_corner_pixels() {
    let m = mask(&[Rect::new(200, 150, 201, 151)]);
    let got = [1.0, 3.0].map(|r| {
        let out = expand_octagon(&m, W, H, r);
        (selected(&out), partial(&out))
    });
    assert_eq!(got, [(9, 0), (45, 0)]);
}

#[test]
fn holes_and_gaps_close_at_the_measured_distance() {
    for (hole, left) in [(2, [0, 0, 0]), (5, [9, 0, 0]), (10, [64, 16, 0])] {
        let mut m = mask(&[RECT]);
        fill(&mut m, Rect::new(200, 140, 200 + hole, 140 + hole), 0.0);
        let got = [1.0, 3.0, 5.0].map(|r| {
            let out = expand_octagon(&m, W, H, r);
            (100..200).flat_map(|y| (100..300).map(move |x| y * W + x)).filter(|&i| out[i] < 0.5).count()
        });
        assert_eq!(got, left, "a {hole} px hole at 1, 3 and 5 px");
    }
    for gap in [5, 6, 7, 8] {
        let m = mask(&[Rect::new(100, 100, 150, 200), Rect::new(150 + gap, 100, 250, 200)]);
        let row = &expand_octagon(&m, W, H, 3.0)[150 * W..151 * W];
        assert_eq!(row[100..250].iter().all(|v| *v >= 0.5), gap <= 2 * 3, "a {gap} px gap at 3 px");
    }
}

#[test]
fn a_feathered_edge_moves_out_and_stays_soft() {
    for (soft, r) in [(5.0, 4), (10.0, 10)] {
        let m = feather(&mask(&[RECT]), W, H, soft);
        assert_follows_the_rule(&m, r);
        let out = expand_octagon(&m, W, H, r as f32);
        let ([x0, y0, x1, y1], by) = (bounds(&m), r as usize);
        assert_eq!(bounds(&out), [x0 - by, y0 - by, x1 + by, y1 + by], "feathered by {soft} px, expanded by {r} px");
    }
}

#[test]
fn an_anti_aliased_rim_moves_out_unchanged() {
    let area = Rect::new(0, 0, W as i32, H as i32);
    let m = ellipse_surface(Rect::new(110, 80, 290, 210), area, true).read_region(area);
    for r in [1, 3, 5] {
        assert_follows_the_rule(&m, r);
    }
}

#[test]
fn a_fraction_of_a_pixel_is_cut_off() {
    let m = mask(&[RECT]);
    for (r, whole) in [(1.99, 1.0), (2.4, 2.0), (2.6, 2.0), (2.9, 2.0), (3.5, 3.0)] {
        assert!(expand_octagon(&m, W, H, r) == expand_octagon(&m, W, H, whole), "{r} px differs from {whole} px");
    }
}

#[test]
fn invalid_input_gives_nothing_and_an_enormous_radius_ends() {
    for r in [-1.0, f32::NAN, f32::INFINITY] {
        assert!(expand_octagon(&[1.0], 1, 1, r).is_empty(), "{r} px");
    }
    for (w, h) in [(2, 2), (0, 1), (usize::MAX, 2)] {
        assert!(expand_octagon(&[1.0], w, h, 2.0).is_empty(), "{w} x {h}");
    }
    // A negative zero sends the filter through its path of one pass per pixel.
    assert_eq!(expand_octagon(&[-0.0, 1.0, 0.0], 3, 1, f32::MAX), [1.0; 3]);
}
