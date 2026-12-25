//! #30048: the soft edge of a feathered selection fades the averaged colour and does not change it.

use photocraft_color::{ColorMode, PixelFormat, SampleType};

use super::*;

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 40, y1: 20 };

/// The document of the issue: black, with a white band at x 10 to 12.
fn band() -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    s.fill_rect(CANVAS, &[0., 0., 0., 1.]);
    s.fill_rect(Rect::new(10, 0, 13, 20), &[1.; 4]);
    s
}

/// A selection over the full height with this coverage per column.
fn columns(coverage: impl Fn(i32) -> f32) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    for x in CANVAS.x0..CANVAS.x1 {
        s.fill_rect(Rect::new(x, 0, x + 1, 20), &[coverage(x)]);
    }
    s
}

/// x 10 to 29 with a soft edge, as a feather of 3 px leaves it: half at the hard edge.
fn feathered(x: i32) -> f32 {
    let step = |edge: f32| 1. / (1. + (-(x as f32 + 0.5 - edge) / 1.7).exp());
    step(10.) - step(30.)
}

fn averaged(selection: &Surface) -> Surface {
    let area = selection.content_bounds().intersect(&CANVAS);
    apply_preserving_alpha_with(&band(), area, area, Some(selection), &Interrupt::NONE).unwrap()
}

fn level(s: &Surface, x: i32) -> f32 {
    s.pixel(x, 10)[0] * 255.
}

#[test]
fn a_feathered_selection_fills_with_the_colour_of_the_hard_one() {
    let hard = averaged(&columns(|x| if (10..30).contains(&x) { 1. } else { 0. }));
    // Three of the twenty columns are white.
    assert!((level(&hard, 20) - 38.25).abs() <= 1., "{}", level(&hard, 20));
    let soft = averaged(&columns(feathered));
    for x in 0..40 {
        let before = if (10..13).contains(&x) { 255. } else { 0. };
        let want = before + (38.25 - before) * feathered(x);
        assert!((level(&soft, x) - want).abs() <= 1.01, "x {x}: {}, not {want}", level(&soft, x));
        assert_eq!(soft.pixel(x, 10)[3], 1.);
    }
}

/// Not measured: with nothing half selected the coverage weights the mean as before.
#[test]
fn a_faint_selection_still_weights_the_mean() {
    let faint = averaged(&columns(|x| if x < 13 { 0.4 } else { 0.1 }));
    // Ten black and three white columns at 0.4, twenty-seven black ones at 0.1.
    let mean = 255. * 3. * 0.4 / (13. * 0.4 + 27. * 0.1);
    assert!((level(&faint, 5) - mean * 0.4).abs() <= 1., "{}", level(&faint, 5));
}
