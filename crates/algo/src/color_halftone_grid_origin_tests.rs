//! Measured dot positions on the image and selection from #27309.
use super::*;
use photocraft_color::{PixelFormat, SampleType};

const IMAGE: Rect = Rect::new(0, 0, 200, 120);

fn dots(bounds: Rect, radius: f32, angle: f32, level: f32, tile: i32) -> Vec<f32> {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    s.fill_rect(IMAGE, &[level]);
    let params = FilterParams::ColorHalftone { max_radius: radius, angles: [angle; 4] };
    apply_tiled(&s, &params, bounds, bounds, None, tile, Some(IMAGE)).read_region(bounds)
}

#[test]
fn the_same_dot_follows_the_rotated_axes_at_three_radii() {
    for angle in [0.0_f32, 45.0, 90.0, 108.0, 162.0] {
        let (s, c) = angle.to_radians().sin_cos();
        // Measured centre at (-3.5, -3.5) on the two screen axes.
        let x = (100.0 - 3.5 * (c - s)).floor() as usize;
        let y = (60.0 - 3.5 * (s + c)).floor() as usize;
        for radius in [4.0, 8.0, 16.0] {
            let out = dots(IMAGE, radius, angle, 0.94, 200);
            assert!(out[y * 200 + x] < 0.5, "missing dot at {x},{y} for {radius} and {angle}");
            assert!(out[60 * 200 + 100] > 0.9, "gap at the image centre for {radius} and {angle}");
        }
    }
}

#[test]
fn the_largest_dots_extend_in_from_beyond_the_bottom_edge() {
    // At this tone the dots are about 38 px in radius. Their centres
    // are near (-17, 123) and (163, 123) in image coordinates.
    let p = dots(IMAGE, 127.0, 0.0, 0.86, 200);
    let bottom = &p[119 * 200..];
    assert!(bottom[15] < 0.1 && bottom[32] > 0.9);
    assert!(bottom[120] > 0.9 && bottom[132] < 0.1);
}

#[test]
fn moving_the_selection_keeps_its_centre_halfway_between_four_dots() {
    let p = dots(Rect::new(21, 10, 61, 50), 8.0, 0.0, 0.94, 40);
    assert!(p == dots(Rect::new(128, 45, 168, 85), 8.0, 0.0, 0.94, 13));
    for y in [14, 25] {
        for x in [14, 25] {
            assert!(p[40 * y + x] < 0.1);
        }
    }
    assert!(p[40 * 20 + 20] > 0.9);
}

#[test]
fn a_quarter_turn_moves_the_grid_but_a_whole_turn_does_not() {
    let at = |angle, tile| dots(IMAGE, 8.0, angle, 0.5, tile);
    let a = at(45.0, 200);
    let b = at(135.0, 200);
    assert!(a.iter().zip(b).filter(|(u, v)| (*u - *v).abs() > 0.5).count() > a.len() / 4);
    assert!(at(-45.0, 200) == at(315.0, 17));
}
