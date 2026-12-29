//! Select > Modify > Border across a straight edge against the reference measurement (#26935).

use super::{border, edt};

const W: usize = 400;
const H: usize = 300;

/// The rectangle (100,100)-(300,200) after Border `width`, in levels of 255.
fn band(width: f32) -> Vec<i32> {
    let m: Vec<f32> = (0..W * H).map(|i| if (100..300).contains(&(i % W)) && (100..200).contains(&(i / W)) { 1.0 } else { 0.0 }).collect();
    border(&m, W, H, width).iter().map(|v| (v * 255.0).round() as i32).collect()
}

/// Row y = 150 through the left edge, which lies between x = 99 and x = 100.
fn left_edge(b: &[i32]) -> &[i32] {
    &b[150 * W + 50..150 * W + 150]
}

#[test]
fn the_band_matches_the_measured_strength_at_every_measured_width() {
    let mirrored = |outside: &[i32], full: &[i32]| -> Vec<i32> { outside.iter().chain(full).chain(outside.iter().rev()).copied().collect() };
    let twenty: Vec<i32> = (0..19).map(|i| 8 + 13 * i).collect();
    let measured = [
        (1, 99, mirrored(&[127], &[255])),
        (2, 98, mirrored(&[127], &[255, 255])),
        (3, 97, mirrored(&[63, 127, 191], &[255])),
        (4, 96, mirrored(&[63, 127, 191], &[255, 255])),
        (5, 95, mirrored(&[40, 83, 126, 169, 212], &[255])),
        (7, 93, mirrored(&[31, 63, 95, 127, 159, 191, 223], &[255])),
        (10, 90, mirrored(&[21, 47, 73, 99, 125, 151, 177, 203, 229], &[255, 255])),
        (20, 80, mirrored(&twenty, &[255, 255])),
    ];
    let mut wrong = Vec::new();
    for (width, first, strengths) in measured {
        let mut want = vec![0; 100];
        want[first - 50..first - 50 + strengths.len()].copy_from_slice(&strengths);
        let b = band(width as f32);
        let got = left_edge(&b);
        if got.iter().zip(&want).any(|(g, w)| (g - w).abs() > 1) {
            wrong.push(format!("{width} px: {:?}", got.iter().filter(|v| **v > 0).collect::<Vec<_>>()));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The levels per pixel at 1, 2, ... 20 px: 255 divided by the width, or by the next even one, and rounded.
const STEPS: [i32; 20] = [128, 128, 64, 64, 43, 43, 32, 32, 26, 26, 21, 21, 18, 18, 16, 16, 14, 14, 13, 13];

#[test]
fn every_whole_width_up_to_20_reaches_its_width_to_both_sides_in_even_steps() {
    for (width, step) in (1usize..).zip(STEPS) {
        let b = band(width as f32);
        let got = left_edge(&b);
        // x = 99 and 100 are at 49 and 50 here.
        let full: Vec<usize> = (0..100).filter(|&i| got[i] == 255).collect();
        assert_eq!(full, if width % 2 == 0 { vec![49, 50] } else { vec![50] }, "full pixels at {width} px");
        let soft: Vec<usize> = (0..100).filter(|&i| got[i] > 0).collect();
        assert_eq!((soft[0], soft.len()), (50 - width, 2 * width + width % 2), "band at {width} px");
        for i in 50..49 + width.max(2) {
            assert_eq!(got[i] - got[i + 1], step, "{width} px: one step per pixel, {got:?}");
        }
    }
}

#[test]
fn an_odd_width_is_full_on_the_first_pixel_inside_all_four_edges() {
    let b = band(3.0);
    let at = |x: usize, y: usize| b[y * W + x];
    let from_outside_in = [
        ("left", [98, 99, 100, 101].map(|x| at(x, 150))),
        ("right", [301, 300, 299, 298].map(|x| at(x, 150))),
        ("top", [98, 99, 100, 101].map(|y| at(200, y))),
        ("bottom", [201, 200, 199, 198].map(|y| at(200, y))),
    ];
    for (edge, got) in from_outside_in {
        assert_eq!(got, [127, 191, 255, 191], "{edge}");
    }
}

#[test]
fn the_inner_corner_stays_square_and_the_middle_is_deselected() {
    for width in [1, 3, 4, 5, 20] {
        let b = band(width as f32);
        for step in 0..40 {
            let (x, y) = (100 + step, 100 + step);
            // On the diagonal, a pixel is as strong as one that far inside a straight edge.
            assert_eq!(b[y * W + x], b[150 * W + x], "{width} px, {step} px inside the corner");
        }
        assert_eq!(b[150 * W + 200], 0, "the middle at {width} px");
    }
}

#[test]
fn a_selection_that_is_not_one_rectangle_keeps_the_linear_ramp() {
    const SIZE: usize = 60;
    let rect = |x: std::ops::Range<usize>, y: std::ops::Range<usize>| move |px: usize, py: usize| x.contains(&px) && y.contains(&py);
    let (whole, right, lower) = (rect(15..45, 15..45), rect(30..45, 15..45), rect(15..45, 30..45));
    let (hole, corner, apart, below) = (rect(25..35, 25..35), rect(44..45, 44..45), rect(48..52, 15..45), rect(15..45, 48..52));
    type Shape<'a> = (&'a str, &'a dyn Fn(usize, usize) -> bool);
    let shapes: [Shape<'_>; 6] = [
        ("a hole", &|x, y| whole(x, y) && !hole(x, y)),
        ("an L", &|x, y| right(x, y) || lower(x, y)),
        ("a missing corner", &|x, y| whole(x, y) && !corner(x, y)),
        ("two side by side", &|x, y| whole(x, y) || apart(x, y)),
        ("two one below the other", &|x, y| whole(x, y) || below(x, y)),
        ("a circle", &|x, y| (x as f32 - 29.5).hypot(y as f32 - 29.5) < 15.0),
    ];
    for (name, on) in &shapes {
        let on: Vec<bool> = (0..SIZE * SIZE).map(|i| on(i % SIZE, i / SIZE)).collect();
        let m: Vec<f32> = on.iter().map(|on| f32::from(u8::from(*on))).collect();
        let off: Vec<bool> = on.iter().map(|on| !on).collect();
        let (to_on, to_off) = (edt(&on, SIZE, SIZE), edt(&off, SIZE, SIZE));
        for width in [1.0f32, 2.0, 3.0, 5.0, 10.0, 20.0] {
            let linear: Vec<f32> = (0..on.len()).map(|i| (1.0 - (if on[i] { to_off[i] } else { to_on[i] } - 1.0) / width).clamp(0.0, 1.0)).collect();
            assert!(border(&m, SIZE, SIZE, width) == linear, "{name} at {width} px");
        }
    }
}

#[test]
fn widths_that_were_not_measured_keep_the_linear_ramp() {
    for width in [1.5f32, 2.6, 3.25, 19.5, 20.5, 21.0, 45.0] {
        let b = band(width);
        for i in 0..100 {
            let d = if i < 50 { 50 - i } else { i - 49 } as f32;
            let want = ((1.0 - (d - 1.0) / width).clamp(0.0, 1.0) * 255.0).round() as i32;
            assert_eq!(left_edge(&b)[i], want, "{width} px, {d} px from the other side");
        }
    }
}
