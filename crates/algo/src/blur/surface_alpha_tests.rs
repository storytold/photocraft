//! #32136: Surface Blur softens the outline of a shape on a transparent layer.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, apply_in};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 40, y1: 40 };
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

fn layer(depth: SampleType) -> Surface {
    Surface::new(PixelFormat::new(ColorMode::Rgb, depth, true))
}

fn blurred(layer: &Surface, radius: f32, threshold: f32) -> Surface {
    apply_in(layer, &FilterParams::SurfaceBlur { radius, threshold }, CANVAS, CANVAS, None, CANVAS)
}

fn pixels(layer: &Surface) -> impl Iterator<Item = ((i32, i32), Vec<f32>)> + '_ {
    (0..40).flat_map(|y| (0..40).map(move |x| (x, y))).map(|(x, y)| ((x, y), layer.pixel(x, y)))
}

#[test]
fn a_square_gets_the_measured_outline_in_its_own_colour() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let mut square = layer(depth);
        square.fill_rect(Rect::new(10, 10, 30, 30), &RED);
        let out = blurred(&square, 3.0, 255.0);
        for (x, want) in (6..).zip([0.0, 23.0, 49.0, 79.0, 176.0, 206.0, 232.0, 255.0, 255.0]) {
            let alpha = out.pixel(x, 20)[3] * 255.0;
            assert!((alpha - want).abs() <= 1.0, "{depth:?}, x {x}: {alpha}, not {want}");
        }
        assert!(pixels(&out).filter(|(_, px)| px[3] > 0.0).all(|(_, px)| px[..3] == RED[..3]), "{depth:?}: every visible pixel is red");
        // Opaque and empty differ by 255 levels, which has no weight from a threshold of 102 down.
        let hard = blurred(&square, 3.0, 102.0);
        assert!(pixels(&hard).zip(pixels(&square)).all(|((_, a), (_, b))| a[3] == b[3]), "{depth:?}");
    }
}

/// The colour an empty pixel keeps in the file must not show, and between two shapes both lend theirs.
#[test]
fn an_empty_pixel_takes_the_colour_of_its_visible_neighbours() {
    let mut shapes = layer(SampleType::F32);
    shapes.fill_rect(CANVAS, &[0.0, 0.0, 1.0, 0.0]);
    shapes.fill_rect(Rect::new(5, 0, 18, 40), &RED);
    shapes.fill_rect(Rect::new(22, 0, 35, 40), &[0.0, 1.0, 0.0, 0.5]);
    let out = blurred(&shapes, 4.0, 255.0);
    assert!(pixels(&out).filter(|(_, px)| px[3] > 0.0).all(|(_, px)| px[2] == 0.0), "no hidden blue");
    let [near_red, middle, near_green] = [2, 20, 37].map(|x| out.pixel(x, 20));
    assert_eq!((near_red[..2].to_vec(), near_green[..2].to_vec()), (vec![1.0, 0.0], vec![0.0, 1.0]));
    assert!(middle[0] > 0.1 && middle[1] > 0.1 && (middle[0] + middle[1] - 1.0).abs() < 1e-5, "{middle:?}");
}

/// A colour that is not finite in an empty pixel never shows, and a donor that is almost opaque still lends its colour.
#[test]
fn hidden_colours_and_nearly_opaque_donors() {
    let mut shape = layer(SampleType::F32);
    shape.fill_rect(CANVAS, &[f32::NAN, f32::INFINITY, f32::NAN, 0.0]);
    shape.fill_rect(Rect::new(10, 10, 30, 30), &[1.0, 0.0, 0.0, 1.0 - f32::EPSILON / 2.0]);
    // From here on an opaque pixel has no weight for an empty one, so these have hardly any.
    let out = blurred(&shape, 3.0, 102.0);
    let visible = pixels(&out).filter(|(_, px)| px[3] > 0.0).inspect(|((x, y), px)| assert_eq!(px[..3], [1.0, 0.0, 0.0], "at ({x}, {y})")).count();
    assert!(visible > 20 * 20, "empty pixels become visible: {visible}");
    // A feathered selection gives such a pixel no weight from its own hidden colour, which must not come back as NaN.
    let mut selection = Surface::new(PixelFormat::GRAY8);
    selection.fill_rect(CANVAS, &[0.5]);
    let feathered = apply_in(&shape, &FilterParams::SurfaceBlur { radius: 3.0, threshold: 102.0 }, CANVAS, CANVAS, Some(&selection), CANVAS);
    assert!(pixels(&feathered).filter(|(_, px)| px[3] > 0.0).all(|(_, px)| px[..3].iter().all(|v| v.is_finite())));
    assert!(pixels(&feathered).any(|(_, px)| px[3] > 0.0), "pixels stay visible");
}

/// Strong donors that have left the window leave nothing behind in the colour of a pixel that only a very faint donor makes visible.
#[test]
fn a_faint_donor_keeps_its_colour_after_strong_ones_left_the_window() {
    let mut shapes = layer(SampleType::F32);
    // Shares and colours that are not exact in f32, so that running sums round.
    for x in 0..10 {
        shapes.fill_rect(Rect::new(x, 0, x + 1, 40), &[1.0 - x as f32 * 0.0137, 0.0, 0.0, 0.21 + x as f32 * 0.0373]);
    }
    shapes.fill_rect(Rect::new(28, 0, 29, 40), &[0.0, 1.0, 0.0, 1.0 - f32::EPSILON / 2.0]);
    let out = blurred(&shapes, 8.0, 102.0);
    // Their windows (17 px wide) hold the faint donor and no strong one.
    for x in (20..28).chain(29..37) {
        let px = out.pixel(x, 20);
        assert!(px[3] > 0.0, "x {x}: {px:?}");
        assert!(px[0].abs() < 1e-4 && (px[1] - 1.0).abs() < 1e-4 && px[2].abs() < 1e-4, "x {x}: {px:?}");
    }
}

/// A sample that is not finite beside a window, on either side of it or at the end of the layer, is not in its sum.
#[test]
fn a_colour_that_is_not_finite_outside_the_window_does_not_reach_it() {
    let mut shapes = layer(SampleType::F32);
    shapes.fill_rect(Rect::new(21, 0, 22, 40), &RED);
    for nan in [
        Rect::new(0, 0, 1, 40),
        Rect::new(39, 0, 40, 40),
        Rect::new(0, 0, 40, 1),
        Rect::new(0, 39, 40, 40),
        Rect::new(10, 10, 11, 11),
        Rect::new(30, 30, 31, 31),
    ] {
        shapes.fill_rect(nan, &[f32::NAN, f32::INFINITY, f32::NAN, 0.5]);
    }
    let px = blurred(&shapes, 2.0, 255.0).pixel(20, 20);
    assert!(px[3] > 0.0 && px[..3] == RED[..3], "{px:?}");
}

/// Colours too large for their sum to be a float still lend their colour.
#[test]
fn donors_of_a_huge_colour_lend_it_without_overflowing() {
    let mut shapes = layer(SampleType::F32);
    shapes.fill_rect(CANVAS, &[1e38, 0.0, 0.0, 0.5]);
    shapes.fill_rect(Rect::new(20, 20, 21, 21), &[0.0, 0.0, 0.0, 0.0]);
    let px = blurred(&shapes, 2.0, 255.0).pixel(20, 20);
    assert!(px[3] > 0.0 && px[0].is_finite() && (px[0] / 1e38 - 1.0).abs() < 1e-5 && px[1] == 0.0, "{px:?}");
}

/// Strong donors in the layer, even far from a window, leave no trace in the colour of a pixel that only a faint donor makes visible.
#[test]
fn a_faint_donor_keeps_its_colour_among_strong_donors_of_a_large_scale() {
    let mut shapes = layer(SampleType::F32);
    shapes.fill_rect(Rect::new(0, 0, 10, 40), &[1e9, 0.0, 0.0, 0.3]);
    shapes.fill_rect(Rect::new(28, 0, 29, 40), &[0.0, 1.0, 0.0, 1.0 - f32::EPSILON / 2.0]);
    let px = blurred(&shapes, 8.0, 102.0).pixel(22, 20);
    assert!(px[3] > 0.0 && px[0].abs() < 1e-3 && (px[1] - 1.0).abs() < 1e-4, "{px:?}");
}

/// 8 bits take a histogram and the other depths ranked sums at a large radius, and all of them the direct sum at a small one.
#[test]
fn all_depths_agree_on_soft_edges() {
    for radius in [2.0, 14.0] {
        let [eight, sixteen, float] = [SampleType::U8, SampleType::U16, SampleType::F32].map(|depth| {
            let mut soft = layer(depth);
            for x in 0..40 {
                let level = |v: i32| v.clamp(0, 255) as f32 / 255.0;
                soft.fill_rect(Rect::new(x, 0, x + 1, 40), &[level(x * 5), level(200 - x * 4), 0.2, level(x * 15 - 120)]);
            }
            blurred(&soft, radius, 60.0)
        });
        for other in [&sixteen, &float] {
            for ((at, a), (_, b)) in pixels(&eight).zip(pixels(other)) {
                // The colour of a nearly empty pixel depends on how its alpha is rounded.
                let far = (a[3] - b[3]).abs() > 1.01 / 255.0 || a[3] > 0.02 && a.iter().zip(&b).any(|(a, b)| (a - b).abs() > 1.01 / 255.0);
                assert!(!far, "radius {radius}, {at:?}: {a:?} and {b:?}");
            }
        }
    }
}

/// Alpha values off the 8-bit grid at a large radius take the ranked sums, which must match the direct sum.
#[test]
fn off_grid_alpha_at_a_large_radius_matches_the_direct_sum() {
    use crate::Ctx;
    use crate::image::Image;
    let ctx = Ctx { bounds: CANVAS, mode: ColorMode::Rgb, alpha: true };
    let (mut img, mut plane) = (Image::new(CANVAS, 4), Image::new(CANVAS, 1));
    for (i, (px, a)) in img.data.as_chunks_mut::<4>().0.iter_mut().zip(&mut plane.data).enumerate() {
        let v = ((i * 37 + i / 40 * 11) % 97) as f32 / 97.0;
        px.copy_from_slice(&[v, 1.0 - v, v * v, v]);
        *a = v;
    }
    let out = Rect::new(8, 8, 32, 32);
    let (radius, threshold) = (14, 60.0);
    let res = super::surface(&img, out, &ctx, radius as f32, threshold);
    let direct = super::surface_direct(&plane, out, &Ctx { alpha: false, ..ctx }, radius, super::surface_limit(threshold));
    assert_eq!(res.len(), direct.len() * 4);
    for (px, want) in res.as_chunks::<4>().0.iter().zip(&direct) {
        assert!((px[3] - want).abs() < 1e-5, "{} and {want}", px[3]);
    }
}

#[test]
fn opaque_layers_and_despeckle_keep_their_alpha() {
    let mut noise = layer(SampleType::U16);
    let mut soft = layer(SampleType::U16);
    for ((x, y), _) in pixels(&noise.clone()) {
        let v = ((x * 71 + y * 113) % 64) as f32 / 63.0;
        noise.write_pixel(x, y, &[v, 1.0 - v, v * v, 1.0]);
        soft.write_pixel(x, y, &[v, 1.0 - v, v * v, (x * 5 + y) as f32 / 255.0]);
    }
    assert!(pixels(&blurred(&noise, 5.0, 255.0)).all(|(_, px)| px[3] == 1.0), "also along the edge of the canvas");
    let out = apply_in(&soft, &FilterParams::Despeckle, CANVAS, CANVAS, None, CANVAS);
    assert!(pixels(&out).zip(pixels(&soft)).all(|((_, a), (_, b))| a[3] == b[3]));
    assert!(pixels(&out).zip(pixels(&soft)).any(|((_, a), (_, b))| a[0] != b[0]));
}
