//! Blast carries the source colour in solid steps. Wind still fades (#32457).

use super::*;
use photocraft_color::{PixelFormat, SampleType};

#[test]
fn a_faint_grayscale_edge_gives_a_faint_but_even_blast_streak() {
    let canvas = Rect::new(0, 0, 64, 16);
    let mut src = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    src.fill_rect(canvas, &[0.5]);
    src.fill_rect(Rect::new(0, 0, 1, 16), &[0.501]);
    let params = FilterParams::Wind { method: WindMethod::Blast, from_right: false, seed: 7 };
    let out = apply_tiled(&src, &params, canvas, canvas, None, 7, Some(canvas));
    let y = (0..canvas.y1).find(|&y| out.pixel(1, y)[0] > 0.5).expect("at least one streak");
    assert!(out.pixel(1, y)[0] < src.pixel(0, y)[0]);
    assert_eq!(out.pixel(1, y), out.pixel(10, y));
}

#[test]
fn blast_leaves_gaps_and_copies_the_edge_in_whole_ten_pixel_steps() {
    let canvas = Rect::new(0, 0, 64, 96);
    for (light, dark) in [(255, 0), (128, 112)] {
        let mut src = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
        src.fill_rect(canvas, &[dark as f32 / 255.0; 3]);
        src.fill_rect(Rect::new(0, 0, 1, 96), &[light as f32 / 255.0; 3]);
        let run = |method, tile| apply_tiled(&src, &FilterParams::Wind { method, from_right: false, seed: 7 }, canvas, canvas, None, tile, Some(canvas));
        let out = run(WindMethod::Blast, 128);
        assert_eq!(out.read_region(canvas), run(WindMethod::Blast, 7).read_region(canvas));
        let (bright, dim) = (src.pixel(0, 0), src.pixel(1, 0));
        let mut lengths = std::collections::BTreeSet::new();
        for y in 0..canvas.y1 {
            let n = (1..canvas.x1).take_while(|&x| out.pixel(x, y) == bright).count();
            assert!(n <= 50 && n.is_multiple_of(10), "streak length {n}");
            assert!((1 + n as i32..canvas.x1).all(|x| out.pixel(x, y) == dim), "partial or broken streak in row {y}");
            lengths.insert(n);
        }
        assert_eq!(lengths, [0, 10, 20, 30, 40, 50].into_iter().collect());
        let wind = run(WindMethod::Wind, 128);
        assert!((0..canvas.y1).any(|y| {
            let pixel = wind.pixel(1, y);
            pixel != bright && pixel != dim
        }));
        // Check Wind's first pixel independently of the shared kernels, including skipped rows.
        for y in 0..canvas.y1 {
            let roll = crate::noise::hash01(0, y, 45, 7);
            let weight = if crate::noise::hash01(0, y, 43, 7) < 0.37 {
                0.0
            } else if roll < 0.25 {
                0.5
            } else if roll < 0.75 {
                0.75
            } else {
                0.875
            };
            let expected = dim[0] + (bright[0] - dim[0]) * weight;
            assert!((wind.pixel(1, y)[0] - expected).abs() <= 0.5 / 255.0 + f32::EPSILON, "row {y}");
        }
    }
}
