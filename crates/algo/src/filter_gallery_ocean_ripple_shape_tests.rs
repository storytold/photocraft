//! Ocean Ripple breaks up straight edges and leaves calm patches at large sizes (#28767).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 256, 256);

fn ripple(s: &Surface, size: f32, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::OceanRipple);
    e.set("rippleSize", size);
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, B, B, None, tile, Some(B)).read_region(B)
}

#[test]
fn the_default_ripple_breaks_islands_off_a_straight_border() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    s.fill_rect(Rect::new(128, 0, 256, 256), &[1.0]);
    let out = ripple(&s, 9.0, 256);
    // Remove the connected white half. Any light pixels left are islands.
    let mut white: Vec<_> = out.iter().map(|&v| v > 0.5).collect();
    let seed = 255;
    assert!(white.get(seed) == Some(&true), "flood-fill seed must be white");
    let mut stack = vec![seed];
    while let Some(i) = stack.pop() {
        if std::mem::take(&mut white[i]) {
            if i % 256 > 0 {
                stack.push(i - 1);
            }
            if i % 256 < 255 {
                stack.push(i + 1);
            }
            if i >= 256 {
                stack.push(i - 256);
            }
            if i + 256 < white.len() {
                stack.push(i + 256);
            }
        }
    }
    let islands = white.iter().filter(|&&v| v).count();
    assert!(islands > 30, "{islands} disconnected pixels");
    assert!(out == ripple(&s, 9.0, 45));
}

#[test]
fn large_ripples_move_neighbours_together_and_leave_some_areas_still() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    for y in 0..256 {
        for x in 0..256 {
            s.write_pixel(x, y, &[x as f32 / 255.0, y as f32 / 255.0, 0.5, 0.6]);
        }
    }
    let input = s.read_region(B);
    let measure = |size| {
        let out = ripple(&s, size, 256);
        let mut still = 0;
        let mut change = 0.0;
        for row in out.as_chunks::<1024>().0 {
            let mut last = 0.0;
            for (x, p) in row.as_chunks::<4>().0.iter().enumerate() {
                let dx = p[0] * 255.0 - x as f32;
                if x > 0 {
                    change += (dx - last).abs();
                }
                last = dx;
            }
        }
        for (src, dst) in input.as_chunks::<4>().0.iter().zip(out.as_chunks::<4>().0) {
            assert_eq!(src[3], dst[3]);
            still += usize::from(src == dst);
        }
        (change, still as f32 / 65536.0)
    };
    let (fine, _) = measure(1.0);
    let (normal, usual) = measure(9.0);
    let (coarse, calm) = measure(15.0);
    assert!(fine > normal && normal > coarse, "{fine} {normal} {coarse}");
    assert!(usual < 0.08 && (0.18..0.36).contains(&calm), "{usual} {calm}");
}
