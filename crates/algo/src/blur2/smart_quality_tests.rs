//! Smart Blur above each quality's dense range (#31991).
use super::*;
use crate::{FilterParams, apply_in};
use photocraft_color::{ColorMode, PixelFormat};
use photocraft_raster::Surface;

fn low_row(radius: f32, level: impl Fn(i32) -> u8) -> Vec<i32> {
    middle_row(radius, 25.0, BlurQuality::Low, |x, _| level(x))
}

/// The one row the tests look at.
const OUTPUT: Rect = Rect::new(0, 20, 200, 21);

/// The output for a pattern with room to continue past its edges.
fn middle_row(radius: f32, threshold: f32, quality: BlurQuality, level: impl Fn(i32, i32) -> u8) -> Vec<i32> {
    row_of(OUTPUT.inflate(radius.ceil() as i32), radius, threshold, quality, level)
}

/// The output for an image covering `area`, whose edge pixels repeat beyond it.
fn row_of(area: Rect, radius: f32, threshold: f32, quality: BlurQuality, level: impl Fn(i32, i32) -> u8) -> Vec<i32> {
    let mut image = Surface::new(PixelFormat::RGBA8);
    let pixels: Vec<u8> = (0..area.width() * area.height())
        .flat_map(|i| {
            let (x, y) = xy(area, i as usize);
            let v = level(x, y);
            [v, v, v, 255]
        })
        .collect();
    image.write_interleaved(area, &pixels);
    let params = FilterParams::SmartBlur { radius, threshold, quality, mode: SmartBlurMode::Normal };
    let out = apply_in(&image, &params, OUTPUT, area, None, area);
    (0..200).map(|x| (out.pixel(x, 20)[0] * 255.0).round() as i32).collect()
}

#[test]
fn low_quality_smooths_two_pixel_stripes_without_blurring_the_high_contrast_edge() {
    let row = low_row(10.0, |x| match x {
        ..100 => {
            if x.rem_euclid(4) < 2 {
                100
            } else {
                120
            }
        }
        100..150 => 0,
        _ => 255,
    });
    let smooth = &row[4..=90];
    assert!(smooth.iter().max().unwrap() - smooth.iter().min().unwrap() <= 1, "{smooth:?}");
    assert!(row[40..48].iter().all(|v| (*v - 110).abs() <= 1));
    assert_eq!(row[149..151], [0, 255]);
}

#[test]
fn low_quality_follows_the_full_disc_where_the_image_edge_repeats() {
    let stripes = |x: i32, _| if x.rem_euclid(4) < 2 { 100 } else { 120 };
    let [low, high] = [BlurQuality::Low, BlurQuality::High].map(|quality| row_of(OUTPUT, 10.0, 25.0, quality, stripes));
    // The repeated first pixel darkens the columns within one radius of the edge, as it does for the full disc.
    assert!(low[..=90].iter().zip(&high).all(|(low, high)| low.abs_diff(*high) <= 1), "Low {low:?}, High {high:?}");
    let smooth = &low[10..=90];
    assert!(smooth.iter().max().unwrap() - smooth.iter().min().unwrap() <= 1, "{smooth:?}");
}

#[test]
fn one_line_fades_symmetrically_without_gaps_or_separate_copies() {
    for radius in [5, 10] {
        let row = low_row(radius as f32, |x| if x == 100 { 120 } else { 100 });
        let right = &row[100..=101 + radius];
        assert!(right[1] > 100 && right[0] < 120, "radius {radius}: {right:?}");
        assert!(right.windows(2).all(|p| p[0] >= p[1]), "radius {radius}: {right:?}");
        assert!(right.iter().eq(row[99 - radius..=100].iter().rev()), "radius {radius}: {:?}", &row[99 - radius..=101 + radius]);
    }
}

#[test]
fn a_diagonal_line_fades_symmetrically_without_gaps_or_separate_copies() {
    for radius in [5, 7, 10] {
        for half_width in [0, 1] {
            let row = middle_row(radius as f32, 100.0, BlurQuality::Low, |x, y| if (x - y).abs() <= half_width { 199 } else { 100 });
            // The line crosses this row at column 20.
            let right = &row[20..=20 + 2 * radius];
            assert!(right[radius] > 100 && right[0] < 199, "radius {radius}, half width {half_width}: {right:?}");
            assert!(right.windows(2).all(|p| p[0] >= p[1]), "radius {radius}, half width {half_width}: {right:?}");
            assert!(right.iter().eq(row[20 - 2 * radius..=20].iter().rev()), "radius {radius}, half width {half_width}: {row:?}");
        }
    }
}

#[test]
fn a_line_never_returns_as_a_separate_copy_at_low_radii_up_to_twelve() {
    // Once the line has faded to the background level of 100, it must not show again further out.
    let stays_faded = |row: &[i32]| row.iter().skip_while(|v| **v > 100).all(|v| *v == 100);
    for tenths in 41..=120 {
        let radius = tenths as f32 / 10.0;
        let reach = radius.ceil() as usize;
        let row = low_row(radius, |x| if x == 100 { 120 } else { 100 });
        assert!(stays_faded(&row[100..=100 + reach + 1]), "radius {radius}: {row:?}");
        for half_width in [0, 1] {
            let row = middle_row(radius, 100.0, BlurQuality::Low, |x, y| if (x - y).abs() <= half_width { 199 } else { 100 });
            assert!(stays_faded(&row[20..=20 + 2 * reach]), "radius {radius}, half width {half_width}: {row:?}");
        }
    }
}

#[test]
fn a_low_contrast_step_gets_wider_as_low_radius_increases() {
    let width = |radius, quality| {
        let row = middle_row(radius, 25.0, quality, |x, _| if x < 100 { 100 } else { 120 });
        // Count pixels between 10% and 90% of the step, inclusive.
        row.into_iter().filter(|v| (102..=118).contains(v)).count()
    };
    let [at_five, at_seven, at_ten] = [5.0, 7.0, 10.0].map(|r| width(r, BlurQuality::Low));
    let high = width(10.0, BlurQuality::High);
    assert!(at_five < at_seven && at_seven < at_ten, "Low widths: {at_five}, {at_seven}, {at_ten}");
    assert!(at_ten.abs_diff(high) <= 2, "radius 10 widths: Low {at_ten}, High {high}");
}

#[test]
fn sparse_low_samples_visit_the_centre_pixel_once() {
    for radius in 5..=100 {
        let stride = (radius + 3) / 4;
        let visits = smart_positions(radius as f32, BlurQuality::Low, stride).into_iter().filter(|&p| p == (0, 0)).count();
        assert_eq!(visits, 1, "radius {radius}");
    }
}

#[test]
fn a_lone_bright_pixel_always_contributes_to_its_own_blur() {
    let bounds = Rect::new(-100, -100, 101, 101);
    let mut src = Image::new(bounds, 1);
    let middle = src.data.len() / 2;
    src.data[middle] = 0.25;
    let ctx = Ctx { bounds, mode: ColorMode::Grayscale, alpha: false };
    let out = Rect::new(0, 0, 1, 1);
    for quality in [BlurQuality::Low, BlurQuality::Medium, BlurQuality::High] {
        for radius in 1..=100 {
            let value = smart_blur(&src, out, &ctx, radius as f32, 100.0, quality, SmartBlurMode::Normal)[0];
            assert!(value > 0.0 && value < 0.25, "{quality:?} at {radius} gave {value}");
        }
    }
}
