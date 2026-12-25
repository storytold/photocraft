//! #31148: a slanted Motion Blur gives the values measured in the reference application: a white dot at (60, 60) on black, in
//! a picture of 200 x 120 px.

use photocraft_color::{PixelFormat, SampleType};

use super::*;

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 200, y1: 120 };

/// Angle, distance, the first column and row of the table, and its levels. Every other pixel is black.
type Measured = (f32, f32, (i32, i32), &'static [&'static [i32]]);

const DOTS: [Measured; 5] = [
    (45.0, 4.0, (58, 58), &[&[0, 0, 0, 19], &[0, 0, 19, 45], &[0, 19, 45, 19], &[19, 45, 19, 0], &[45, 19, 0, 0], &[19, 0, 0, 0]]),
    (
        45.0,
        10.0,
        (56, 56),
        &[
            &[0, 0, 0, 0, 0, 0, 0, 10],
            &[0, 0, 0, 0, 0, 0, 10, 23],
            &[0, 0, 0, 0, 0, 10, 23, 10],
            &[0, 0, 0, 0, 10, 23, 10, 0],
            &[0, 0, 0, 10, 23, 10, 0, 0],
            &[0, 0, 10, 23, 10, 0, 0, 0],
            &[0, 10, 23, 10, 0, 0, 0, 0],
            &[10, 23, 10, 0, 0, 0, 0, 0],
            &[23, 10, 0, 0, 0, 0, 0, 0],
            &[10, 0, 0, 0, 0, 0, 0, 0],
        ],
    ),
    (
        30.0,
        10.0,
        (55, 57),
        &[
            &[0, 0, 0, 0, 0, 0, 0, 0, 2, 9],
            &[0, 0, 0, 0, 0, 0, 1, 7, 15, 20],
            &[0, 0, 0, 0, 0, 6, 13, 19, 15, 3],
            &[0, 0, 0, 5, 12, 19, 17, 5, 0, 0],
            &[0, 4, 10, 18, 18, 8, 0, 0, 0, 0],
            &[9, 17, 19, 10, 0, 0, 0, 0, 0, 0],
            &[20, 13, 1, 0, 0, 0, 0, 0, 0, 0],
            &[3, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ],
    ),
    (
        -30.0,
        10.0,
        (55, 57),
        &[
            &[9, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            &[21, 24, 13, 0, 0, 0, 0, 0, 0, 0],
            &[0, 4, 18, 25, 16, 2, 0, 0, 0, 0],
            &[0, 0, 0, 2, 14, 25, 20, 6, 0, 0],
            &[0, 0, 0, 0, 0, 0, 11, 23, 22, 9],
            &[0, 0, 0, 0, 0, 0, 0, 0, 8, 21],
        ],
    ),
    (
        10.0,
        20.0,
        (50, 58),
        &[
            &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 3, 6, 8],
            &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 3, 5, 7, 10, 11, 12, 12, 11, 9, 7],
            &[0, 0, 0, 0, 2, 4, 7, 9, 11, 12, 12, 11, 9, 7, 5, 3, 1, 0, 0, 0, 0],
            &[8, 10, 12, 12, 11, 10, 8, 6, 4, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            &[7, 4, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ],
    ),
];

fn blur(source: &Surface, angle: f32, distance: f32) -> Surface {
    let canvas = source.content_bounds();
    apply_in(source, &FilterParams::MotionBlur { angle, distance }, canvas, canvas, None, canvas)
}

fn blurred_dot(angle: f32, distance: f32) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    s.fill_rect(CANVAS, &[0.0; 3]);
    s.write_pixel(60, 60, &[1.0; 3]);
    apply_in(&s, &FilterParams::MotionBlur { angle, distance }, CANVAS, CANVAS, None, CANVAS)
}

fn level(s: &Surface, x: i32, y: i32) -> i32 {
    (s.pixel(x, y)[0] * 255.0).round() as i32
}

#[test]
fn a_dot_gives_the_measured_line() {
    for (angle, distance, (x0, y0), rows) in DOTS {
        let out = blurred_dot(angle, distance);
        for y in CANVAS.y0..CANVAS.y1 {
            for x in CANVAS.x0..CANVAS.x1 {
                let row = usize::try_from(y - y0).ok().and_then(|y| rows.get(y));
                let want = usize::try_from(x - x0).ok().and_then(|x| row?.get(x)).copied().unwrap_or(0);
                let got = level(&out, x, y);
                assert!((got - want).abs() <= 2, "{angle} degrees, {distance} px, at ({x}, {y}): {got}, not {want}");
            }
        }
    }
}

/// The line goes a whole number of pixels each way, and one that runs down is a pixel shorter.
#[test]
fn the_ends_of_the_line_are_whole_pixels() {
    assert_eq!(blurred_dot(45.0, 1.0).to_interleaved(CANVAS), blurred_dot(45.0, 2.0).to_interleaved(CANVAS));
    for (angle, distance, rows, value) in [(90.0, 10.0, 55..=65, 23), (-90.0, 10.0, 55..=64, 26), (90.0, 3.0, 58..=61, 64), (-90.0, 3.0, 59..=61, 85)] {
        let out = blurred_dot(angle, distance);
        for y in CANVAS.y0..CANVAS.y1 {
            let want = if rows.contains(&y) { value } else { 0 };
            assert!((level(&out, 60, y) - want).abs() <= 1, "{angle} degrees, {distance} px, row {y}: {}", level(&out, 60, y));
        }
    }
    assert_eq!(blurred_dot(135.0, 10.0).to_interleaved(CANVAS), blurred_dot(-45.0, 10.0).to_interleaved(CANVAS), "a line has no front");
}

/// A flat area keeps its colour at every angle and distance, up to and along the edge of its transparency.
#[test]
fn a_flat_colour_stays_the_same() {
    let area = Rect::new(-20, 10, 130, 90);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in area.y0..area.y1 {
        for x in area.x0..area.x1 {
            let alpha = if x < 60 { 1.0 } else { ((x * 7 + y * 13) % 5) as f32 / 4.0 };
            // The colour stored in a clear pixel must not show.
            s.write_pixel(x, y, &if alpha > 0.0 { [0.2, 0.5, 0.9, alpha] } else { [7.0, -2.0, 0.0, 0.0] });
        }
    }
    for angle in [0.0, 17.0, 45.0, 60.0, 90.0, -8.0, -45.0, -72.0] {
        for distance in [1.0, 6.0, 41.0, 700.0] {
            let out = blur(&s, angle, distance);
            for (x, y) in (area.y0..area.y1).flat_map(|y| (area.x0..area.x1).map(move |x| (x, y))) {
                let px = out.pixel(x, y);
                let near = px.iter().zip([0.2, 0.5, 0.9]).all(|(v, want)| (v - want).abs() < 1e-4);
                assert!((near || px[3] < 1e-3) && (0.0..=1.0).contains(&px[3]), "{angle} degrees, {distance} px, at ({x}, {y}): {px:?}");
            }
            let far = 60 - 3 - distance as i32;
            assert!((area.x0..far).all(|x| out.pixel(x, 50)[3] > 0.9999), "{angle} degrees, {distance} px: the opaque part stays opaque");
        }
    }
}

/// The cubic does not take a 32-bit picture beyond its darkest and brightest value.
#[test]
fn a_bright_spot_has_no_dark_edge() {
    for (alpha, angle) in [(false, 30.0), (false, -30.0), (false, 45.0), (true, 45.0), (true, 70.0)] {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, alpha));
        s.fill_rect(CANVAS, if alpha { &[0.0, 0.6] } else { &[0.0] });
        s.fill_rect(Rect::new(60, 60, 64, 64), if alpha { &[50.0, 0.5] } else { &[50.0] });
        let out = blur(&s, angle, 9.0);
        let (low, high) =
            (0..120).flat_map(|y| (0..200).map(move |x| (x, y))).map(|(x, y)| out.pixel(x, y)[0]).fold((0.0f32, 0.0f32), |(a, b), v| (a.min(v), b.max(v)));
        assert!(low >= 0.0 && high > 10.0 && high <= 50.0, "{angle}, alpha {alpha}: {low} to {high}");
    }
}

/// The blur of an edge between two grays is that of black and white with less contrast, and never darker or lighter than them.
#[test]
fn a_gray_edge_gets_no_bands() {
    let edge = |low: f32, high: f32, angle: f32, distance: f32| {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
        s.fill_rect(CANVAS, &[high]);
        s.fill_rect(Rect::new(0, 0, 200, 60), &[low]);
        blur(&s, angle, distance).read_region(CANVAS)
    };
    for (angle, distance) in [(45.0, 4.0), (30.0, 10.0), (-30.0, 10.0), (-72.0, 25.0)] {
        let full = edge(0.0, 1.0, angle, distance);
        for (gray, full) in edge(0.2, 0.8, angle, distance).iter().zip(&full) {
            assert!((0.2 - 1e-5..=0.8 + 1e-5).contains(gray) && (gray - (0.2 + 0.6 * full)).abs() < 1e-4, "{angle} degrees, {distance} px: {gray}");
        }
    }
}

/// The split into tiles, the selection and the repeated border change nothing about a pixel.
#[test]
fn tiles_do_not_show() {
    let area = Rect::new(-13, 9, 77, 60);
    let mut selection = Surface::new(PixelFormat::GRAY8);
    for (x, y) in (area.y0..area.y1).flat_map(|y| (area.x0..area.x1).map(move |x| (x, y))) {
        selection.write_pixel(x, y, &[((x + y * 3).rem_euclid(5)) as f32 / 4.0]);
    }
    for (mode, sample, alpha) in
        [(ColorMode::Rgb, SampleType::U8, true), (ColorMode::Cmyk, SampleType::U16, false), (ColorMode::Grayscale, SampleType::F32, true)]
    {
        let mut s = Surface::new(PixelFormat::new(mode, sample, alpha));
        for (x, y) in (area.y0..area.y1).flat_map(|y| (area.x0..area.x1).map(move |x| (x, y))) {
            let pixel: Vec<f32> = (0..s.channels() as i32).map(|c| ((x * 37 + y * 13 + c * 29).rem_euclid(256)) as f32 / 255.0).collect();
            s.write_pixel(x, y, &pixel);
        }
        for (angle, distance) in [(0.0, 25.0), (30.0, 11.0), (45.0, 130.0), (-72.0, 25.0), (90.0, 4.0)] {
            let params = FilterParams::MotionBlur { angle, distance };
            for (extent, mask) in [(None, None), (Some(area), None), (Some(area), Some(&selection))] {
                let whole = apply_tiled(&s, &params, area, area, mask, 1024, extent).to_interleaved(area);
                for tile in [5, 32] {
                    let split = apply_tiled(&s, &params, area, area, mask, tile, extent).to_interleaved(area);
                    assert!(
                        whole == split,
                        "{mode:?} {sample:?}, {angle} degrees, {distance} px, tiles of {tile}, extent {extent:?}, selection {}",
                        mask.is_some()
                    );
                }
            }
        }
    }
}
