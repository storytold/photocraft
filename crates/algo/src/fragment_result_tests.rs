//! #30220: Fragment averages the four pixels at (-4,-4), (4,-4), (-4,4) and (4,4), not the four at 4 px left, right, above
//! and below. The pixel itself does not count; edges repeat; rounding and alpha weighting stay as they are.

use photocraft_color::{ColorMode, PixelFormat, SampleType};

use super::*;

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 40, y1: 40 };

fn blank(depth: SampleType) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, depth, true));
    s.fill_rect(AREA, &[0., 0., 0., 1.]);
    s
}

fn fragment(s: &Surface, selection: Option<&Surface>) -> Surface {
    apply_in(s, &FilterParams::Fragment, AREA, AREA, selection, AREA)
}

/// The 8-bit readout of channel `c` at (x, y).
fn at(s: &Surface, x: i32, y: i32, c: usize) -> i32 {
    let p = s.read_region(Rect::new(x, y, x + 1, y + 1));
    (p[c] * 255.0).round() as i32
}

/// Every (x, y) whose red is not 0, with its value.
fn lit(s: &Surface) -> Vec<(i32, i32, i32)> {
    (0..40).flat_map(|y| (0..40).map(move |x| (x, y))).map(|(x, y)| (x, y, at(s, x, y, 0))).filter(|p| p.2 != 0).collect()
}

#[test]
fn a_lone_white_pixel_lands_on_the_four_diagonal_copies() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let mut s = blank(depth);
        s.fill_rect(Rect::new(15, 15, 16, 16), &[1., 1., 1., 1.]);
        assert_eq!(lit(&fragment(&s, None)), vec![(11, 11, 64), (19, 11, 64), (11, 19, 64), (19, 19, 64)], "{depth:?}");
    }
}

#[test]
fn a_corner_pixel_repeats_past_the_edge() {
    let mut s = blank(SampleType::U8);
    s.fill_rect(Rect::new(0, 0, 1, 1), &[1., 1., 1., 1.]);
    let lit = lit(&fragment(&s, None));
    // The source at (0, 0) is read by every pixel whose copy offset lands on it or past the border.
    assert!(lit.iter().all(|&(x, y, v)| x <= 4 && y <= 4 && v == 64), "{lit:?}");
    assert_eq!(lit.len(), 25, "x 0 to 4, y 0 to 4");
}

#[test]
fn a_step_gives_one_band_of_half() {
    let mut s = blank(SampleType::U8);
    s.fill_rect(Rect::new(30, 0, 40, 40), &[1., 1., 1., 1.]);
    let out = fragment(&s, None);
    for x in 0..40 {
        let want = match x {
            0..=25 => 0,
            26..=33 => 128,
            _ => 255,
        };
        assert_eq!(at(&out, x, 20, 0), want, "x {x}");
    }
}

#[test]
fn rounding_and_alpha_weighting_stay() {
    // Sources 2,0,0,0 give 1; 255,255,0,0 give 128.
    let mut s = blank(SampleType::U8);
    s.fill_rect(Rect::new(11, 11, 12, 12), &[2. / 255., 0., 0., 1.]);
    assert_eq!(at(&fragment(&s, None), 15, 15, 0), 1);
    let mut s = blank(SampleType::U8);
    s.fill_rect(Rect::new(11, 11, 12, 12), &[1., 0., 0., 1.]);
    s.fill_rect(Rect::new(19, 11, 20, 12), &[1., 0., 0., 1.]);
    assert_eq!(at(&fragment(&s, None), 15, 15, 0), 128);
    // Opaque red, green at alpha 128 and two empty sources: 170, 85, 0 at alpha 96.
    let mut s = blank(SampleType::U8);
    s.fill_rect(Rect::new(10, 10, 20, 20), &[0., 0., 0., 0.]);
    s.fill_rect(Rect::new(11, 11, 12, 12), &[1., 0., 0., 1.]);
    s.fill_rect(Rect::new(19, 11, 20, 12), &[0., 1., 0., 128. / 255.]);
    let out = fragment(&s, None);
    assert_eq!([at(&out, 15, 15, 0), at(&out, 15, 15, 1), at(&out, 15, 15, 2), at(&out, 15, 15, 3)], [170, 85, 0, 96]);
}

#[test]
fn pixels_outside_a_selection_are_read_but_not_changed() {
    let mut s = blank(SampleType::U8);
    s.fill_rect(Rect::new(10, 10, 11, 11), &[1., 1., 1., 1.]);
    let mut selection = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    selection.fill_rect(Rect::new(12, 12, 20, 20), &[1.]);
    let out = fragment(&s, Some(&selection));
    assert_eq!(at(&out, 14, 14, 0), 64, "read from (10, 10), outside the selection");
    assert_eq!(at(&out, 10, 10, 0), 255, "outside the selection, unchanged");
}
