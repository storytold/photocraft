//! #31147: along a row or a column Motion Blur is the plain mean of one pixel more than its distance, of which an odd one
//! has the spare pixel to the right or below. Measured in the reference application: a white dot at (60, 60), a white
//! corner pixel and white from x = 150 on, in a black picture of 200 x 120 px.

use photocraft_color::{PixelFormat, SampleType};

use super::*;

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 200, y1: 120 };

fn blurred(angle: f32, distance: f32) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    s.fill_rect(CANVAS, &[0.0; 3]);
    s.fill_rect(Rect::new(150, 0, 200, 120), &[1.0; 3]);
    s.write_pixel(60, 60, &[1.0; 3]);
    s.write_pixel(0, 0, &[1.0; 3]);
    apply_in(&s, &FilterParams::MotionBlur { angle, distance }, CANVAS, CANVAS, None, CANVAS)
}

#[track_caller]
fn assert_levels(s: &Surface, (x, y): (i32, i32), step: (i32, i32), want: &[i32]) {
    let at = |i: i32| (s.pixel(x + step.0 * i, y + step.1 * i)[0] * 255.0).round() as i32;
    let got: Vec<i32> = (0..want.len() as i32).map(at).collect();
    assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() <= 1), "from ({x}, {y}): {got:?}, not {want:?}");
}

/// The distance, the dot from its first pixel on, the edge from its first pixel on, the corner.
type Measured = (f32, i32, &'static [i32], i32, &'static [i32], &'static [i32]);

#[test]
fn a_flat_line_gives_the_measured_values() {
    let table: [Measured; 5] = [
        (1.0, 58, &[0, 128, 128, 0], 148, &[0, 128, 255], &[128, 0]),
        (3.0, 57, &[0, 64, 64, 64, 64, 0], 147, &[0, 64, 128, 191, 255], &[128, 64, 0]),
        (4.0, 57, &[0, 51, 51, 51, 51, 51, 0], 147, &[0, 51, 102, 153, 204, 255], &[153, 102, 51, 0]),
        (5.0, 56, &[0, 42, 42, 42, 42, 42, 42, 0], 146, &[0, 42, 85, 127, 170, 212, 255], &[127, 85, 42, 0]),
        (
            11.0,
            53,
            &[0, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 0],
            143,
            &[0, 21, 42, 64, 85, 106, 127, 149, 170, 191, 212, 234, 255],
            &[127, 106, 85, 64, 42, 21],
        ),
    ];
    for (distance, dot_from, dot, edge_from, edge, corner) in table {
        let out = blurred(0.0, distance);
        assert_levels(&out, (dot_from, 60), (1, 0), dot);
        assert_levels(&out, (edge_from, 50), (1, 0), edge);
        assert_levels(&out, (0, 0), (1, 0), corner);
    }
    // Upwards the spare pixel lies above the dot.
    assert_levels(&blurred(90.0, 1.0), (60, 58), (0, 1), &[0, 128, 128, 0]);
    assert_levels(&blurred(90.0, 3.0), (60, 57), (0, 1), &[0, 64, 64, 64, 64, 0]);
}

/// A wide blur follows the same rule over many tiles.
#[test]
fn a_wide_line_is_a_plain_mean_too() {
    let area = Rect::new(0, 0, 2600, 70);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    s.fill_rect(area, &[0.0]);
    s.fill_rect(Rect::new(1500, 0, 2600, 70), &[1.0]);
    let out = apply_in(&s, &FilterParams::MotionBlur { angle: 0.0, distance: 501.0 }, area, area, None, area);
    for x in area.x0..area.x1 {
        // 250 pixels to the left, the pixel itself and 251 to its right.
        let want = (x + 251 - 1499).clamp(0, 502) as f32 / 502.0;
        assert!((out.pixel(x, 35)[0] - want).abs() < 1e-5, "{x}: {}, not {want}", out.pixel(x, 35)[0]);
    }
}
