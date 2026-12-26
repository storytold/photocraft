//! #30684: with a selection Lens Blur mixes only the selected pixels.

use super::lens_blur_radius_tests::{CANVAS, halves, lens, middle_row};
use super::*;
use photocraft_color::{ColorMode, PixelFormat, SampleType};

/// A selection with the coverage `share(x)` in every row.
fn selection(share: impl Fn(i32) -> f32) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    let row: Vec<f32> = (CANVAS.x0..CANVAS.x1).map(share).collect();
    s.write_region(CANVAS, &row.repeat(CANVAS.height() as usize));
    s
}

fn blurred(s: &Surface, sel: Option<&Surface>) -> Vec<i32> {
    middle_row(&apply_in(s, &lens(15.0), CANVAS, CANVAS, sel, CANVAS))
}

#[test]
fn nothing_from_outside_the_selection_gets_in() {
    let before = middle_row(&halves());
    for half in [0..100, 100..200] {
        let sel = selection(|x| f32::from(u8::from(half.contains(&x))));
        assert_eq!(blurred(&halves(), Some(&sel)), before, "{half:?} selected");
    }
}

#[test]
fn an_edge_well_inside_the_selection_blurs_as_without_one() {
    let free = blurred(&halves(), None);
    let sel = selection(|x| f32::from(u8::from((60..140).contains(&x))));
    assert_eq!(blurred(&halves(), Some(&sel)), free);
    // The edge of the canvas counts as selected as far as the pixels on it are.
    assert_eq!(blurred(&halves(), Some(&selection(|_| 1.0))), free);
}

/// A layer can have pixels beside the canvas. They count at its edge, unless a part of the canvas is not selected.
#[test]
fn a_selection_of_the_whole_canvas_is_like_none() {
    let beside = Rect::new(CANVAS.x1, CANVAS.y0, CANVAS.x1 + 30, CANVAS.y1);
    let mut wide = halves();
    wide.fill_rect(beside, &[0.5]);
    let row = |sel: Option<&Surface>| middle_row(&apply_in(&wide, &lens(15.0), CANVAS, CANVAS, sel, CANVAS.union(&beside)));
    let free = row(None);
    assert_ne!(free, blurred(&halves(), None), "the pixels beside the canvas count");
    assert_eq!(row(Some(&selection(|_| 1.0))), free);
    assert_ne!(row(Some(&selection(|x| f32::from(u8::from(x > 5)))))[150..], free[150..]);
}

/// Not measured, so it stays as it was: with a depth map the blur mixes past the selection.
#[test]
fn a_depth_map_mixes_past_the_selection_as_before() {
    let mut params = lens(15.0);
    if let FilterParams::LensBlur { depth, depth_map, .. } = &mut params {
        let mut far = Image::new(CANVAS, 1);
        far.data.fill(1.0);
        (*depth, *depth_map) = (DepthSource::LayerMask, Some(std::sync::Arc::new(far)));
    }
    let sel = selection(|x| f32::from(u8::from(x < 100)));
    let row = middle_row(&apply_in(&halves(), &params, CANVAS, CANVAS, Some(&sel), CANVAS));
    assert_eq!(row[..100], blurred(&halves(), None)[..100], "the selected half reads the other one");
    assert!(row[100..].iter().all(|v| *v == 255), "which itself stays");
}

#[test]
fn a_feathered_selection_leaves_no_seam() {
    let feathered = selection(|x| ((x - 80) as f32 / 40.0).clamp(0.0, 1.0));
    let row = blurred(&halves(), Some(&feathered));
    assert!(row.is_sorted(), "{row:?}");
    assert!((1..255).contains(&row[99]) && (1..255).contains(&row[100]), "both sides blur");
    let mut gray = halves();
    gray.fill_rect(CANVAS, &[128.0 / 255.0]);
    assert!(blurred(&gray, Some(&feathered)).iter().all(|v| *v == 128));
}
