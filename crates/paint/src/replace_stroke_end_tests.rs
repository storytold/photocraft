//! #12524: a Color Replacement stroke lays no dab on its very end, so the end is replaced less than
//! the middle, as the reference application measures.

use super::*;
use crate::{BrushSettings, StrokePoint};
use photocraft_color::PixelFormat;

/// Block 7 of #11916's table, (200, 180, 40), over x 600..900, swept by a 40 px hard round tip
/// through `xs` at y 50: Color mode with blue at Tolerance 100, sampled once from the
/// (200, 40, 40) patch the stroke starts on. The tip is centred on the pixel under the pointer,
/// as a click in the reference is.
fn swept(xs: &[f64]) -> Surface {
    let fmt = PixelFormat::RGBA8;
    let mut s = Surface::new(fmt);
    let rgb = |r: f32, g: f32, b: f32| photocraft_raster::from_rgba(&fmt, [r / 255.0, g / 255.0, b / 255.0, 1.0]);
    s.fill_rect(Rect::new(0, 0, 600, 100), &rgb(200.0, 40.0, 40.0));
    s.fill_rect(Rect::new(600, 0, 900, 100), &rgb(200.0, 180.0, 40.0));
    let stroke = Stroke {
        brush: BrushSettings { size: 40.0, hardness: 1.0, spacing: 0.25, pressure_size: false, ..Default::default() },
        points: xs.iter().map(|&x| StrokePoint::new(x + 0.5, 50.5, 1.0)).collect(),
    };
    let rs = ReplaceSettings { sampling: Sampling::Once, limits: Limits::Discontiguous, tolerance: 1.0, color: [0.0, 0.0, 1.0, 1.0], ..Default::default() };
    apply_color_replacement(&mut s, &stroke, &rs, None, false).expect("the stroke fits");
    s
}

fn at(s: &Surface, x: i32) -> [f32; 3] {
    let c = s.rgba(x, 50);
    [c[0] * 255.0, c[1] * 255.0, c[2] * 255.0]
}

#[track_caller]
fn near(got: [f32; 3], want: [f32; 3]) {
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 6.0), "{got:?}, the reference has {want:?}");
}

/// Spacing puts a dab exactly on x 750. The reference leaves it out: over several drags the end
/// reads 176..182, 169..172, 141..181 there, since its dabs land a fraction of a pixel apart from
/// run to run. A stroke on to x 790 covers the same pixel with all its dabs. The first assertion
/// is the reference as remeasured for this change (179, 170, 161), not the issue's 182, 172, 141:
/// that blue is the low end of the 141..181 band the reference spans from run to run.
#[test]
fn the_end_of_a_stroke_is_replaced_less_than_its_middle() {
    near(at(&swept(&[50.0, 750.0]), 750), [179.0, 170.0, 161.0]);
    near(at(&swept(&[50.0, 790.0]), 750), [166.0, 165.0, 238.0]);
}

/// The dab held back at a pointer sample is laid once the pointer moves on: however the drag is
/// sampled, the stroke is the same.
#[test]
fn a_pointer_sample_on_a_dab_does_not_lose_it() {
    let (whole, sampled) = (swept(&[50.0, 790.0]), swept(&[50.0, 700.0, 750.0, 750.0, 760.0, 790.0]));
    for x in 600..830 {
        assert_eq!(at(&whole, x), at(&sampled, x), "x {x}");
    }
}

/// Where a tip of `size` at Spacing 50 % lays its dabs along `xs`.
fn centres(size: f32, xs: &[f64]) -> Vec<f64> {
    let brush = BrushSettings { size, spacing: 0.5, smoothing: crate::Smoothing { enabled: false, ..Default::default() }, ..Default::default() };
    let mut g = crate::dynamics::DabGenerator::new(&brush, 1.0).for_color_replacement();
    let (mut dabs, mut dual) = (Vec::new(), Vec::new());
    g.push(&xs.iter().map(|&x| StrokePoint::new(x, 5.0, 1.0)).collect::<Vec<_>>(), &mut dabs, &mut dual);
    g.finish(&mut dabs, &mut dual);
    dabs.iter().map(|d| d.center.x).collect()
}

/// A pointer trembling on the held dab can travel a whole spacing without leaving it: the dab due
/// next does not take the held one's place.
#[test]
fn a_trembling_pointer_does_not_lose_the_held_dab() {
    let mut xs = vec![19.0, 20.0];
    xs.extend((0..168).map(|i| if i % 2 == 0 { 20.003 } else { 19.997 }));
    xs.push(21.0);
    let dabs = centres(1.0, &xs);
    assert!(dabs.get(1).is_some_and(|x| (x - 20.0).abs() < 1e-6), "the dab due at 20 is laid next: {dabs:?}");
}

/// The held dab keeps its own place: a sample a hair past it does not pull it onto the next pixel,
/// where Continuous sampling would read another colour.
#[test]
fn a_held_dab_is_laid_where_spacing_put_it() {
    let (whole, sampled) = (centres(20.0, &[20.999, 55.0]), centres(20.0, &[20.999, 31.001, 31.002, 55.0]));
    assert_eq!(whole.len(), sampled.len());
    assert!(whole.iter().zip(&sampled).all(|(a, b)| (a - b).abs() < 1e-6), "{whole:?} {sampled:?}");
}

/// Off the centre line of a partly replaced area the dabs show as scallops, as in the reference:
/// pixels under one more dab are replaced further.
#[test]
fn a_partly_replaced_area_shows_the_dabs() {
    let s = swept(&[50.0, 790.0]);
    let blue: Vec<f32> = (650..700).map(|x| s.rgba(x, 40)[2] * 255.0).collect();
    let turns = blue.windows(2).map(|w| w[1] - w[0]).filter(|d| d.abs() > 1.0).map(f32::signum).collect::<Vec<_>>();
    assert!(turns.windows(2).filter(|w| w[0] != w[1]).count() >= 8, "one scallop per 10 px dab step: {blue:?}");
}

/// A dab held back at a pointer sample keeps the path length it was due at, not the pointer's when it is laid.
#[test]
fn a_held_dab_keeps_its_own_path_length() {
    let brush = BrushSettings { size: 20.0, spacing: 0.5, smoothing: crate::Smoothing { enabled: false, ..Default::default() }, ..Default::default() };
    let mut g = crate::dynamics::DabGenerator::new(&brush, 1.0).for_color_replacement();
    let (mut dabs, mut dual) = (Vec::new(), Vec::new());
    // The pointer trembles on the dab due at 30, then goes on.
    let xs = [20.0, 30.0, 30.003, 29.997, 30.003, 29.997, 55.0];
    g.push(&xs.map(|x| StrokePoint::new(x, 5.0, 1.0)), &mut dabs, &mut dual);
    let held = dabs.iter().find(|d| (d.center.x - 30.0).abs() < 1e-6).expect("the held dab is laid");
    assert!((held.path - 10.0).abs() < 1e-3, "{}", held.path);
}
