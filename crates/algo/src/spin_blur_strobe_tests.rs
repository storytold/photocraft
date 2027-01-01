//! #32078: Spin Blur strobe (Strobe Strength, Strobe Flashes, Strobe Flash Duration).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, SpinPin, apply};

/// A 160x160 black surface with one white pixel 50 px to the right of the centre `(80, 80)`.
fn dot_layer() -> (Rect, Surface) {
    let bounds = Rect::new(0, 0, 160, 160);
    let mut layer = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    layer.fill_rect(bounds, &[0.0, 0.0, 0.0, 1.0]);
    layer.fill_rect(Rect::new(130, 80, 131, 81), &[1.0; 4]);
    (bounds, layer)
}

fn spin_pin(strength: f32, flashes: f32, duration: f32) -> SpinPin {
    SpinPin {
        radius_x: 75.0 / 160.0,
        radius_y: 75.0 / 160.0,
        blur_angle: 90.0,
        strobe_strength: strength,
        strobe_flashes: flashes,
        strobe_flash_duration: duration,
        ..SpinPin::default()
    }
}

/// Brightness at radius 50 px and `angle_deg` degrees from the dot, taking the local 3x3 max
/// around the pixel at that angle so subpixel rounding does not miss a 1-degree copy.
fn peak_at(surface: &Surface, angle_deg: f32) -> f32 {
    let (s, c) = angle_deg.to_radians().sin_cos();
    let cx = (80.0 + 50.5 * c).floor() as i32;
    let cy = (80.0 + 50.5 * s).floor() as i32;
    let mut best = 0.0f32;
    for dy in -1..=1 {
        for dx in -1..=1 {
            best = best.max(surface.pixel(cx + dx, cy + dy)[0]);
        }
    }
    best
}

/// Exact brightness of the pixel at radius 50 px and `angle_deg`.
fn sample_at(surface: &Surface, angle_deg: f32) -> f32 {
    let (s, c) = angle_deg.to_radians().sin_cos();
    let x = (80.0 + 50.5 * c).floor() as i32;
    let y = (80.0 + 50.5 * s).floor() as i32;
    surface.pixel(x, y)[0]
}

#[test]
fn strobe_flashes_4_2_and_1_place_copies_with_nothing_between() {
    let (bounds, layer) = dot_layer();

    // 4 flashes at -45, -15, 15, 45 degrees.
    let four = apply(&layer, &FilterParams::SpinBlur { pins: vec![spin_pin(100.0, 4.0, 1.0)] }, bounds, bounds, None);
    for angle in [-45.0, -15.0, 15.0, 45.0] {
        assert!(peak_at(&four, angle) > 0.05, "4 flashes: expected copy at {angle}°");
    }
    for gap in [-30.0, 0.0, 30.0] {
        assert_eq!(sample_at(&four, gap), 0.0, "4 flashes: expected black at {gap}°");
    }

    // 2 flashes at -45 and 45 degrees.
    let two = apply(&layer, &FilterParams::SpinBlur { pins: vec![spin_pin(100.0, 2.0, 1.0)] }, bounds, bounds, None);
    for angle in [-45.0, 45.0] {
        assert!(peak_at(&two, angle) > 0.1, "2 flashes: expected copy at {angle}°");
    }
    for gap in [-20.0, 0.0, 20.0] {
        assert_eq!(sample_at(&two, gap), 0.0, "2 flashes: expected black at {gap}°");
    }

    // 1 flash at 0 degrees (the pixel's own place).
    let one = apply(&layer, &FilterParams::SpinBlur { pins: vec![spin_pin(100.0, 1.0, 1.0)] }, bounds, bounds, None);
    assert!(peak_at(&one, 0.0) > 0.1, "1 flash: expected copy at 0°");
    for gap in [-45.0, -20.0, 20.0, 45.0] {
        assert_eq!(sample_at(&one, gap), 0.0, "1 flash: expected black at {gap}°");
    }
}

#[test]
fn strength_50_is_the_average_of_even_blur_and_flashes() {
    let (bounds, layer) = dot_layer();
    let even = apply(&layer, &FilterParams::SpinBlur { pins: vec![spin_pin(0.0, 4.0, 1.0)] }, bounds, bounds, None);
    let full = apply(&layer, &FilterParams::SpinBlur { pins: vec![spin_pin(100.0, 4.0, 1.0)] }, bounds, bounds, None);
    let half = apply(&layer, &FilterParams::SpinBlur { pins: vec![spin_pin(50.0, 4.0, 1.0)] }, bounds, bounds, None);

    for y in bounds.y0..bounds.y1 {
        for x in bounds.x0..bounds.x1 {
            let e = even.pixel(x, y)[0];
            let f = full.pixel(x, y)[0];
            let h = half.pixel(x, y)[0];
            let want = 0.5 * (e + f);
            assert!((h - want).abs() < 1e-4, "({x}, {y}): got {h}, expected average {want} of even={e} and full={f}");
        }
    }
}

#[test]
fn duration_20_gives_four_arcs_about_20_degrees_wide() {
    let (bounds, layer) = dot_layer();
    let out = apply(&layer, &FilterParams::SpinBlur { pins: vec![spin_pin(100.0, 4.0, 20.0)] }, bounds, bounds, None);

    // Inside each 20° arc around -45, -15, 15, 45 (e.g., center +/- 7°): lit.
    for center in [-45.0, -15.0, 15.0, 45.0] {
        for offset in [-7.0, 0.0, 7.0] {
            assert!(peak_at(&out, center + offset) > 0.005, "expected lit arc at {}°", center + offset);
        }
    }
    // Midpoints between the arcs (-30, 0, 30) are 15° from the nearest center (> 10° half-width): black.
    for gap in [-30.0, 0.0, 30.0] {
        assert_eq!(sample_at(&out, gap), 0.0, "expected dark gap at {gap}°");
    }
}

#[test]
fn strength_zero_is_identical_to_without_strobe() {
    let (bounds, layer) = dot_layer();
    let base = apply(&layer, &FilterParams::SpinBlur { pins: vec![spin_pin(0.0, 4.0, 1.0)] }, bounds, bounds, None);
    for (flashes, duration) in [(1.0, 0.0), (8.0, 20.0), (100.0, 15.0)] {
        let out = apply(&layer, &FilterParams::SpinBlur { pins: vec![spin_pin(0.0, flashes, duration)] }, bounds, bounds, None);
        for y in bounds.y0..bounds.y1 {
            for x in bounds.x0..bounds.x1 {
                assert_eq!(out.pixel(x, y), base.pixel(x, y), "strength 0 differed at ({x}, {y}) for flashes={flashes}, duration={duration}");
            }
        }
    }
}

#[test]
fn even_grey_unchanged_and_extreme_limits_do_not_panic() {
    let bounds = Rect::new(0, 0, 80, 80);
    let mut layer = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    let colour = [0.4, 0.5, 0.6, 0.8];
    layer.fill_rect(bounds, &colour);

    let cases = [
        (0.0, 1.0, 0.0, 0.0),
        (100.0, 1.0, 0.0, 90.0),
        (100.0, 100.0, 20.0, 360.0),
        (50.0, 100.0, 0.0, 360.0),
        (100.0, 4.0, 20.0, 0.0),
        (50.0, 1.0, 20.0, 15.0),
        (f32::NAN, f32::NAN, f32::NAN, 90.0),
    ];
    for (strength, flashes, duration, blur_angle) in cases {
        let pin = SpinPin {
            radius_x: 0.4,
            radius_y: 0.4,
            blur_angle,
            strobe_strength: strength,
            strobe_flashes: flashes,
            strobe_flash_duration: duration,
            ..SpinPin::default()
        };
        let out = apply(&layer, &FilterParams::SpinBlur { pins: vec![pin.clone()] }, bounds, bounds, None);
        for (x, y) in [(10, 10), (40, 40), (55, 40), (65, 40), (79, 79)] {
            let px = out.pixel(x, y);
            assert!(px.iter().zip(colour).all(|(v, want)| (v - want).abs() < 1e-4), "{pin:?} at ({x}, {y}): got {px:?}, want {colour:?}");
        }
    }
}

#[test]
fn full_turn_strobe_flashes_do_not_overlap_at_ends() {
    let (bounds, layer) = dot_layer();
    let pin = SpinPin { blur_angle: 360.0, ..spin_pin(100.0, 2.0, 1.0) };
    let out = apply(&layer, &FilterParams::SpinBlur { pins: vec![pin] }, bounds, bounds, None);

    // 2 flashes over a full 360° turn land at -180° and 0° (two distinct copies 180° apart),
    // with dark gaps at -90° and +90°.
    for angle in [-180.0, 0.0] {
        assert!(peak_at(&out, angle) > 0.1, "360° with 2 flashes: expected copy at {angle}°");
    }
    for gap in [-90.0, 90.0] {
        assert_eq!(sample_at(&out, gap), 0.0, "360° with 2 flashes: expected black at {gap}°");
    }
}

/// A 1 px dot 400 px from the centre of a 1000 px canvas, inside the flash of a spin whose ring is wider than the samples
/// a pixel takes for it.
fn wide_ring_layer() -> (Rect, Surface) {
    let bounds = Rect::new(0, 0, 1000, 1000);
    let mut layer = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    layer.fill_rect(bounds, &[0.0, 0.0, 0.0, 1.0]);
    layer.fill_rect(Rect::new(900, 500, 901, 501), &[1.0; 4]);
    (bounds, layer)
}

#[test]
fn wide_flash_on_a_large_ring_does_not_skip_a_one_pixel_dot() {
    let (bounds, layer) = wide_ring_layer();
    // The ring through the dot is about 400 px in radius: a 20° flash is 140 px, and 1 flash is allowed 64 samples.
    let pin = SpinPin { radius_x: 0.45, radius_y: 0.45, blur_angle: 0.0, ..spin_pin(100.0, 1.0, 20.0) };
    let out = apply(&layer, &FilterParams::SpinBlur { pins: vec![pin] }, bounds, bounds, None);
    // The flash average around the dot is the dot spread over 140 px, so every pixel of that arc is lit.
    let mut dark = 0;
    for step in -5..=5 {
        let angle = (step as f32 * 1.5).to_radians();
        let (s, c) = angle.sin_cos();
        let (x, y) = ((500.0 + 400.5 * c).floor() as i32, (500.0 + 400.5 * s).floor() as i32);
        let value = out.pixel(x, y)[0];
        if !(value.is_finite() && value > 0.0) {
            dark += 1;
        }
    }
    assert_eq!(dark, 0, "the flash skipped the dot between its samples");
}

#[test]
fn wide_flash_keeps_the_even_blur_of_a_pixel_with_no_arc() {
    let (bounds, layer) = wide_ring_layer();
    // No blur angle: the even blur is the pixel itself, whatever the flash does.
    let pin = |strength| SpinPin { radius_x: 0.49, radius_y: 0.49, blur_angle: 0.0, ..spin_pin(strength, 1.0, 20.0) };
    let run = |strength| apply(&layer, &FilterParams::SpinBlur { pins: vec![pin(strength)] }, bounds, bounds, None);
    let (even, full, half) = (run(0.0), run(100.0), run(50.0));
    for y in bounds.y0..bounds.y1 {
        for x in bounds.x0..bounds.x1 {
            let (e, f, h) = (even.pixel(x, y)[0], full.pixel(x, y)[0], half.pixel(x, y)[0]);
            let want = 0.5 * (e + f);
            assert!((h - want).abs() < 1e-4, "({x}, {y}): got {h}, expected average {want} of even={e} and full={f}");
        }
    }
}

#[test]
fn wide_flash_on_a_ring_past_the_even_blurs_sample_cap_does_not_skip_a_one_pixel_dot() {
    // A full turn's rings take at most 4096 samples, which are more than 2 px apart beyond a radius of 652 px.
    let bounds = Rect::new(0, 0, 3000, 3000);
    let mut layer = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    layer.fill_rect(bounds, &[0.0, 0.0, 0.0, 1.0]);
    let (cx, cy, first, rings) = (1500.0f32, 1500.0f32, 1400, 20);
    let dot = |radius: f32, degrees: f32| {
        let (s, c) = degrees.to_radians().sin_cos();
        ((cx + radius * c).floor() as i32, (cy + radius * s).floor() as i32)
    };
    // One dot 2° from the row of pixels at each of these radii, each on its own ring.
    for k in 0..rings {
        let (x, y) = dot((first + k) as f32 + 0.5, 2.0);
        layer.fill_rect(Rect::new(x, y, x + 1, y + 1), &[1.0; 4]);
    }
    let pin = SpinPin { radius_x: 0.75, radius_y: 0.75, blur_angle: 360.0, ..spin_pin(100.0, 1.0, 20.0) };
    let area = Rect::new(1500 + first - 1, 1490, 1500 + first + rings + 1, 1510);
    let out = apply(&layer, &FilterParams::SpinBlur { pins: vec![pin] }, area, bounds, None);
    for k in 0..rings {
        let value = out.pixel(1500 + first + k, 1500)[0];
        assert!(value.is_finite() && value > 0.0, "ring {k}: the flash skipped the dot between its samples ({value})");
    }
}
