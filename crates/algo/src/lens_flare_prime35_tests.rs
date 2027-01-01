//! Reflections and the outer rim on the 300 by 200 canvas in #30722.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, LensType, apply_tiled};

fn prime(center_x: f32, center_y: f32, tile: i32) -> Vec<f32> {
    let b = Rect::new(0, 0, 300, 200);
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    surface.fill_rect(b, &[0.0; 3]);
    let params = FilterParams::LensFlare { lens: LensType::Prime35, brightness: 100.0, center_x, center_y };
    apply_tiled(&surface, &params, b, b, None, tile, Some(b)).read_region(b)
}

#[test]
fn the_two_cyan_spots_follow_the_flare_to_the_opposite_corner() {
    for (center, center_y) in [(0.3, 0.3), (0.7, 0.3), (0.3, 0.7), (0.7, 0.7)] {
        let out = prime(center, center_y, 47);
        let cyan = |x: usize, y: usize| {
            let column = if center < 0.5 { x } else { 299 - x };
            let row = if center_y < 0.5 { y } else { 199 - y };
            let [r, g, b] = out.as_chunks::<3>().0[row * 300 + column];
            (g.min(b) - r) * 255.0
        };
        let between = cyan(34, 23);
        let far = cyan(24, 16);
        let near = cyan(44, 29);
        assert!(far > between + 15.0 && near > far && near > 40.0, "centre {center},{center_y}: {far} {between} {near}");
        assert!(cyan(44, 42) < near * 0.5);
    }
}

#[test]
fn the_green_halo_fades_gradually_all_the_way_to_black() {
    let out = prime(0.3, 0.3, 300);
    assert!(out == prime(0.3, 0.3, 37));
    let green = |x: usize| out.as_chunks::<3>().0[136 * 300 + x][1] * 255.0;
    assert!(green(250) > 20.0 && green(255) < green(250) * 0.8);
    assert!(green(260) > 0.0 && green(260) < green(255) * 0.6 && green(265) < 1.0);
    for x in 250..265 {
        let drop = green(x) - green(x + 1);
        assert!((-0.01..3.1).contains(&drop), "green dropped by {drop} levels at {x}");
    }
}
