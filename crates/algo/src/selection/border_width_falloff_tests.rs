//! Select > Modify > Border across a straight edge against the reference measurement (#26935).

use super::border;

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

#[test]
fn every_whole_width_up_to_20_reaches_its_width_to_both_sides_in_even_steps() {
    for width in 1..=20usize {
        let b = band(width as f32);
        let got = left_edge(&b);
        // x = 99 and 100 are at 49 and 50 here.
        let full: Vec<usize> = (0..100).filter(|&i| got[i] == 255).collect();
        assert_eq!(full, if width % 2 == 0 { vec![49, 50] } else { vec![50] }, "full pixels at {width} px");
        let soft: Vec<usize> = (0..100).filter(|&i| got[i] > 0).collect();
        assert_eq!((soft[0], soft.len()), (50 - width, 2 * width + width % 2), "band at {width} px");
        let step = got[50] - got[51];
        for i in 50..49 + width {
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

/// The selection surrounds the corner of a hole there, so the distances are not whole pixels.
#[test]
fn an_odd_band_fades_out_around_the_corner_of_a_hole() {
    let m: Vec<f32> = (0..60 * 60).map(|i| if (20..40).contains(&(i % 60)) && (20..40).contains(&(i / 60)) { 0.0 } else { 1.0 }).collect();
    for width in [1.0f32, 3.0, 5.0, 7.0] {
        let b = border(&m, 60, 60, width);
        let step = 1.0 / (width + 1.0);
        for i in 0..10 {
            // Diagonally away from the hole, one pixel at a time: about 1.41 px farther each.
            let (near, far) = (b[(19 - i) * 61], b[(18 - i) * 61]);
            assert!(near >= far && near - far < 1.6 * step, "{width} px, {i} px from the hole: {near} then {far}");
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
