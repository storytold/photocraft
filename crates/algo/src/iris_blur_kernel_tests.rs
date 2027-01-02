//! #30455, #30457, #32195, #32196: outside their sharp area Iris Blur and Tilt-Shift spread each point into an even disc, and
//! only the pixels inside the image count.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, IrisPin};

const IMAGE: Rect = Rect { x0: 0, y0: 0, x1: 400, y1: 300 };

/// One start iris, 140 x 105 px around the centre.
fn iris(blur: f32) -> FilterParams {
    FilterParams::IrisBlur { pins: vec![IrisPin { radius_x: 140.0 / 300.0, radius_y: 105.0 / 300.0, blur, ..IrisPin::default() }] }
}

/// The start band.
fn tilt(blur: f32) -> FilterParams {
    FilterParams::TiltShift { blur, center_x: 0.5, center_y: 0.5, angle: 0.0, focus: 0.1, transition: 0.15 }
}

/// The picture `value(x, y)`, grey (0 to 255) and its opacity, blurred as the command does.
fn blurred(value: impl Fn(i32, i32) -> [f32; 2], params: &FilterParams) -> Surface {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, true));
    let samples: Vec<f32> = (0..IMAGE.y1).flat_map(|y| (0..IMAGE.x1).map(move |x| (x, y))).flat_map(|(x, y)| value(x, y)).collect();
    surface.write_region(IMAGE, &samples.chunks(2).flat_map(|p| [p[0] / 255.0, p[1]]).collect::<Vec<_>>());
    crate::apply_in(&surface, params, IMAGE, IMAGE, None, IMAGE)
}

fn at(surface: &Surface, x: i32, y: i32) -> f32 {
    surface.read_region(Rect::new(x, y, x + 1, y + 1))[0] * 255.0
}

/// Stripes above, grey with three white points below.
fn stripes(x: i32, y: i32) -> [f32; 2] {
    let tone = match y {
        0..150 => ((x / 8) % 2) as f32 * 255.0,
        _ if y == 225 && x % 100 == 0 && x > 0 => 255.0,
        _ => 128.0,
    };
    [tone, 1.0]
}

#[track_caller]
fn check(name: &str, got: impl Iterator<Item = f32>, want: &[i32], tolerance: f32) {
    let got: Vec<f32> = got.map(f32::round).collect();
    assert!(got.iter().zip(want).all(|(got, want)| (got - *want as f32).abs() <= tolerance), "{name}: {got:?}, not {want:?}");
}

#[test]
fn the_measured_stripes() {
    let picture = blurred(stripes, &iris(15.0));
    let row = [132, 139, 144, 147, 147, 144, 139, 132, 123, 116, 111, 108, 108, 111, 116, 123, 132, 139];
    check("Iris Blur, inside", (16..34).map(|x| at(&picture, x, 10)), &row, 3.0);
    let row = [100, 105, 110, 111, 110, 108, 104, 101, 98, 96, 96, 99, 103, 109, 116, 123];
    check("Iris Blur, at the edge", (0..16).map(|x| at(&picture, x, 10)), &row, 5.0);
    let sharp = |picture: &Surface, xs: std::ops::Range<i32>| xs.step_by(3).all(|x| (at(picture, x, 145) - stripes(x, 145)[0]).abs() < 0.01);
    assert!(sharp(&picture, 180..220), "the sharp core stays");
    let picture = blurred(stripes, &tilt(15.0));
    let column = [107, 108, 110, 107, 107, 107, 107, 107, 107, 107, 107, 107, 107];
    check("Tilt-Shift, at the edge", (0..13).map(|i| at(&picture, 4, i * 5)), &column, 5.0);
    assert!(sharp(&picture, 0..400), "the sharp band stays");
}

#[test]
fn the_measured_squares() {
    let square = |x: i32, y: i32| [if (197..=203).contains(&x) && ((22..=28).contains(&y) || (272..=278).contains(&y)) { 255.0 } else { 0.0 }, 1.0];
    let picture = blurred(square, &tilt(15.0));
    for y in [25, 275] {
        check("the middle", std::iter::once(at(&picture, 200, y)), &[19], 3.0);
        assert!([200 - 17, 200 + 17].iter().all(|&x| at(&picture, x, y).round() > 0.0), "it reaches 18 px, within 1");
        assert!([200 - 20, 200 + 20].iter().all(|&x| at(&picture, x, y).round() == 0.0), "it ends there");
    }
    let red = |x: i32, y: i32| [76.0, if (100..200).contains(&x) && (50..150).contains(&y) { 1.0 } else { 0.0 }];
    let grown = blurred(red, &tilt(5.0)).content_bounds();
    let want = Rect::new(95, 45, 205, 150);
    let off = [grown.x0 - want.x0, grown.y0 - want.y0, grown.x1 - want.x1];
    assert!(off.iter().all(|d| d.abs() <= 1) && grown.y1 == want.y1, "{grown:?}, not {want:?}");
}

#[test]
fn an_even_picture_and_0_px_change_nothing() {
    for params in [iris(15.0), tilt(15.0), iris(200.0), tilt(200.0)] {
        let picture = blurred(|_, _| [77.0, 1.0], &params);
        assert!([(0, 0), (399, 0), (1, 298), (200, 299), (200, 150)].iter().all(|&(x, y)| (at(&picture, x, y) - 77.0).abs() < 0.01), "{params:?}");
    }
    for params in [iris(0.0), tilt(0.0)] {
        let picture = blurred(stripes, &params);
        assert!((0..400).step_by(7).all(|x| (at(&picture, x, 75) - stripes(x, 75)[0]).abs() < 0.01), "{params:?}");
    }
}

/// Also where the area to write goes past the image, so that a tile lies across its edge.
#[test]
fn a_pixel_does_not_depend_on_its_tile() {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    let image = Rect::new(0, 0, 40, 40);
    surface.write_region(image, &(0..1600).map(|i| if i % 40 < 8 { 0.0 } else { 1.0 }).collect::<Vec<_>>());
    for params in [iris(15.0), tilt(15.0)] {
        let [small, large] =
            [10, 64].map(|tile| crate::apply_tiled(&surface, &params, Rect::new(-10, 0, 40, 40), image, None, tile, Some(image)).read_region(image));
        assert!(small.iter().zip(&large).all(|(a, b)| (a - b).abs() < 1e-5), "{params:?}");
    }
}
