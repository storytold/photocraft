//! Brightness smoothing at low Preserve Details (#30177).
use crate::{Distribution, FilterParams, apply};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

fn levels(px: &[f32]) -> f32 {
    255.0 * (0.299 * px[0] + 0.587 * px[1] + 0.114 * px[2])
}

fn noise(image: &Surface, patch: Rect) -> f32 {
    let values = image.read_region(patch);
    let pixels = values.as_chunks::<3>().0;
    let mean = pixels.iter().map(|px| levels(px)).sum::<f32>() / pixels.len() as f32;
    (pixels.iter().map(|px| (levels(px) - mean).powi(2)).sum::<f32>() / pixels.len() as f32).sqrt()
}

#[test]
fn smooth_noise_and_a_lone_dark_pixel_but_keep_a_line_an_edge_and_colour_differences() {
    let area = Rect::new(0, 0, 200, 100);
    let patch = Rect::new(94, 12, 188, 88);
    let mut image = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    image.fill_rect(area, &[0.5; 3]);
    let add = FilterParams::AddNoise { amount: 10.0, distribution: Distribution::Gaussian, monochromatic: false, seed: 56 };
    let mut src = apply(&image, &add, area, area, None);
    src.fill_rect(Rect::new(0, 0, 16, 100), &[0.12; 3]);
    src.fill_rect(Rect::new(16, 0, 32, 100), &[0.87; 3]);
    src.fill_rect(Rect::new(48, 0, 49, 100), &[0.96; 3]);
    src.write_pixel(72, 50, &[29.0 / 255.0, 0.0, 1.0 / 255.0]);
    let run = |strength, preserve_details| {
        let p = FilterParams::ReduceNoise {
            strength,
            preserve_details,
            reduce_color_noise: 0.0,
            sharpen_details: 0.0,
            remove_jpeg_artifact: false,
            channels: Default::default(),
        };
        apply(&src, &p, area, area, None)
    };
    let full = run(10.0, 0.0);
    let input = noise(&src, patch);
    let low = noise(&run(3.0, 0.0), patch);
    let high = noise(&full, patch);
    let at = |x| levels(&full.pixel(x, 50));
    assert!((input - 17.5).abs() < 1.0);
    assert!((low - 8.0).abs() < 1.5 && (high - 5.3).abs() < 1.0, "noise at strengths 3 and 10: {low}, {high}");
    assert!((at(72) - 100.0).abs() < 15.0, "dark speck at {}", at(72));
    assert!(at(48) > 215.0 && at(16) - at(15) > 170.0, "line {}, edge {} to {}", at(48), at(15), at(16));
    for (s, keep, least) in [(6.0, 60.0, 0.8), (10.0, 100.0, 0.2)] {
        let gentle = noise(&run(s, keep), patch);
        assert!(input - gentle > least && input - gentle < 2.0, "noise at {s}/{keep}: {gentle} from {input}");
    }
    for (a, b) in src.read_region(patch).as_chunks::<3>().0.iter().zip(full.read_region(patch).as_chunks::<3>().0) {
        for c in 1..3 {
            assert!(((a[c] - a[0]) - (b[c] - b[0])).abs() < 1.5 / 255.0);
        }
    }
}

#[test]
fn keep_faint_edges_and_lines_that_are_not_noise() {
    let area = Rect::new(0, 0, 60, 60);
    // A step and a one-pixel line, upright and diagonal, and lines at angles between those, 40 levels above grey.
    let shapes: [fn(i32, i32) -> bool; 7] = [
        |x, _| x >= 30,
        |x, y| x + y >= 60,
        |x, _| x == 30,
        |x, y| x + y == 60,
        |x, y| y - 30 == (x - 30).div_euclid(2),
        |x, y| x - 30 == (y - 30).div_euclid(2),
        |x, y| y - 30 == (x - 30).div_euclid(3),
    ];
    for alpha in [false, true] {
        for (shape, inside) in shapes.iter().enumerate() {
            let mut src = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, alpha));
            for y in 0..60 {
                for x in 0..60 {
                    let v = if inside(x, y) { 140.0 / 255.0 } else { 100.0 / 255.0 };
                    src.write_pixel(x, y, &[v, v, v, 1.0]);
                }
            }
            if alpha {
                // Transparency within reach, so the covered pixels are filtered by themselves.
                src.write_pixel(30, 27, &[0.0; 4]);
            }
            let p = FilterParams::ReduceNoise {
                strength: 3.0,
                preserve_details: 0.0,
                reduce_color_noise: 0.0,
                sharpen_details: 0.0,
                remove_jpeg_artifact: false,
                channels: Default::default(),
            };
            let out = apply(&src, &p, area, area, None);
            let kept = levels(&out.pixel(30, 30)[..3]) - levels(&out.pixel(29, 30)[..3]);
            assert!(kept > 34.0, "shape {shape}, alpha {alpha}: {kept} of 40 levels kept");
        }
    }
}

#[test]
fn keep_a_thin_line_on_uniform_grey() {
    let area = Rect::new(0, 0, 60, 40);
    let mut src = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    src.fill_rect(area, &[128.0 / 255.0; 3]);
    src.fill_rect(Rect::new(30, 0, 31, 40), &[244.0 / 255.0; 3]);
    let p = FilterParams::ReduceNoise {
        strength: 10.0,
        preserve_details: 0.0,
        reduce_color_noise: 0.0,
        sharpen_details: 0.0,
        remove_jpeg_artifact: false,
        channels: Default::default(),
    };
    let out = apply(&src, &p, area, area, None);
    let line = levels(&out.pixel(30, 20));
    assert!(line > 220.0, "line {line}");
}

#[test]
fn leave_no_dark_rim_where_an_opaque_shape_meets_transparency() {
    let area = Rect::new(0, 0, 60, 40);
    let mut src = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    src.fill_rect(area, &[0.0; 4]);
    src.fill_rect(Rect::new(20, 10, 50, 30), &[48.0 / 255.0, 48.0 / 255.0, 48.0 / 255.0, 1.0]);
    let run = |preserve_details| {
        let p = FilterParams::ReduceNoise {
            strength: 2.0,
            preserve_details,
            reduce_color_noise: 0.0,
            sharpen_details: 0.0,
            remove_jpeg_artifact: false,
            channels: Default::default(),
        };
        apply(&src, &p, area, area, None)
    };
    let (low, normal) = (run(0.0), run(60.0));
    let rim = |image: &Surface| levels(&image.pixel(20, 20)[..3]);
    assert!(rim(&low) > rim(&normal) - 1.0, "rim {} against {}", rim(&low), rim(&normal));
    assert!((levels(&low.pixel(35, 20)[..3]) - 48.0).abs() < 0.5);
}

#[test]
fn smooth_a_noisy_opaque_shape_up_to_transparency_without_a_dark_rim() {
    let area = Rect::new(0, 0, 80, 120);
    let shape = Rect::new(20, 10, 60, 110);
    let mut src = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    src.fill_rect(area, &[0.0; 4]);
    src.fill_rect(shape, &[48.0 / 255.0, 48.0 / 255.0, 48.0 / 255.0, 1.0]);
    let add = FilterParams::AddNoise { amount: 10.0, distribution: Distribution::Gaussian, monochromatic: true, seed: 56 };
    let src = apply(&src, &add, shape, area, None);
    let run = |preserve_details| {
        let p = FilterParams::ReduceNoise {
            strength: 2.0,
            preserve_details,
            reduce_color_noise: 0.0,
            sharpen_details: 0.0,
            remove_jpeg_artifact: false,
            channels: Default::default(),
        };
        apply(&src, &p, area, area, None)
    };
    let (low, normal) = (run(0.0), run(60.0));
    // Mean and deviation of the brightness in one column of the shape.
    let column = |image: &Surface, x| {
        let values: Vec<f32> = (12..108).map(|y| levels(&image.pixel(x, y)[..3])).collect();
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        (mean, (values.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / values.len() as f32).sqrt())
    };
    for x in [20, 59] {
        let (rim, noise) = column(&low, x);
        let (normal_rim, normal_noise) = column(&normal, x);
        assert!(rim > normal_rim - 1.0, "rim {rim} against {normal_rim}");
        assert!(noise < 0.8 * normal_noise, "edge noise {noise} against {normal_noise}");
    }
}

#[test]
fn keep_the_end_of_a_thin_line_on_a_transparent_layer() {
    let area = Rect::new(0, 0, 60, 40);
    let mut src = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    src.fill_rect(area, &[0.0; 4]);
    src.fill_rect(Rect::new(20, 10, 21, 30), &[24.0 / 255.0, 24.0 / 255.0, 24.0 / 255.0, 1.0]);
    let p = FilterParams::ReduceNoise {
        strength: 3.0,
        preserve_details: 0.0,
        reduce_color_noise: 0.0,
        sharpen_details: 0.0,
        remove_jpeg_artifact: false,
        channels: Default::default(),
    };
    let out = apply(&src, &p, area, area, None);
    // The plain filter already takes it to 20; the stronger smoothing adds nothing on top.
    let end = levels(&out.pixel(20, 10)[..3]);
    assert!(end > 19.0, "line end {end}");
}
