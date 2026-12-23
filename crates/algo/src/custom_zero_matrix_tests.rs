//! Custom (5×5) with an all-zero matrix: the sum is 0, so only the offset is left.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, apply_in};

#[test]
fn all_zero_matrix_gives_the_clamped_offset_and_keeps_alpha() {
    let b = Rect::new(0, 0, 2, 1);
    let mut src = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    src.fill_rect(Rect::new(0, 0, 1, 1), &[80.0 / 255.0, 120.0 / 255.0, 200.0 / 255.0, 1.0]);
    for (offset, expected) in [(0.0, 0.0), (50.0, 50.0), (-20.0, 0.0), (300.0, 255.0)] {
        for kernel in [vec![0.0; 25], Vec::new()] {
            let out = apply_in(&src, &FilterParams::Custom { kernel, scale: 1.0, offset }, b, b, None, b);
            let opaque = out.pixel(0, 0);
            for v in &opaque[..3] {
                assert!((v * 255.0 - expected).abs() < 0.5, "offset {offset}: {} != {expected}", v * 255.0);
            }
            assert_eq!(opaque[3], 1.0);
            assert_eq!(out.pixel(1, 0)[3], 0.0, "transparent pixels stay transparent");
        }
    }
}
