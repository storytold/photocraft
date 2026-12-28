//! Blast carries the source colour in solid steps. Wind still fades (#32457).

use super::*;
use photocraft_color::{PixelFormat, SampleType};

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
        assert!(lengths.contains(&0) && lengths.contains(&50), "{lengths:?}");
        let wind = run(WindMethod::Wind, 128);
        assert!((0..canvas.y1).any(|y| {
            let pixel = wind.pixel(1, y);
            pixel != bright && pixel != dim
        }));
    }
}
