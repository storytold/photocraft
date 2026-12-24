//! Glowing Edges beside transparency (#28832): the colour stored under fully transparent pixels
//! is not part of the picture, so it must not be outlined.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const W: i32 = 56;
const H: i32 = 24;

/// A transparent strip storing `hidden`, then opaque red, then half-opaque blue.
fn layer(hidden: [f32; 3]) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in 0..H {
        for x in 0..W {
            let px = match x {
                0..=15 => [hidden[0], hidden[1], hidden[2], 0.0],
                16..=39 => [0.8, 0.2, 0.2, 1.0],
                _ => [0.1, 0.2, 0.9, 0.5],
            };
            s.write_pixel(x, y, &px);
        }
    }
    s
}

fn glow(s: &Surface, tile: i32) -> Surface {
    let b = Rect::new(0, 0, W, H);
    let fp = FilterParams::FilterGallery { effects: vec![GalleryEffect::new(GalleryFilter::GlowingEdges)] };
    apply_tiled(s, &fp, b, b, None, tile, Some(b))
}

#[test]
fn hidden_colour_is_not_outlined() {
    let (black, white) = (layer([0.0; 3]), layer([1.0; 3]));
    let (a, b, tiled) = (glow(&black, 256), glow(&white, 256), glow(&white, 16));
    for y in 0..H {
        for x in 0..W {
            let (pa, pb, pt) = (a.pixel(x, y), b.pixel(x, y), tiled.pixel(x, y));
            assert_eq!(pa.last(), black.pixel(x, y).last(), "alpha changed at {x},{y}");
            if x >= 16 {
                assert_eq!(pa, pb, "hidden colour shows at {x},{y}");
                assert!(pb.iter().zip(&pt).all(|(p, q)| (p - q).abs() < 1e-3), "tiling differs at {x},{y}");
            }
            if (16..28).contains(&x) {
                assert!(pa.iter().take(3).all(|&v| v < 0.01), "outline at {x},{y}: {pa:?}");
            }
        }
    }
    // The border between the opaque and the half-opaque colour is still an edge.
    assert!(a.pixel(39, H / 2).iter().take(3).any(|&v| v > 0.1));
}
