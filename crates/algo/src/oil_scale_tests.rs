//! #31304: Scale sets how coarse the relief of Oil Paint is, and changes nothing without lighting.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, apply_tiled};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 160, y1: 120 };

fn painted(scale: f32, lighting: bool, color: impl Fn(i32, i32) -> [f32; 3]) -> Surface {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    for (x, y) in (CANVAS.y0..CANVAS.y1).flat_map(|y| (CANVAS.x0..CANVAS.x1).map(move |x| (x, y))) {
        let [r, g, b] = color(x, y);
        surface.write_pixel(x, y, &[r, g, b, 1.0]);
    }
    let params = FilterParams::OilPaint { stylization: 4.0, cleanliness: 2.3, scale, bristle_detail: 10.0, lighting, angle: -60.0, shine: 1.3 };
    apply_tiled(&surface, &params, CANVAS, CANVAS, None, 256, Some(CANVAS))
}

#[test]
fn scale_changes_nothing_without_lighting() {
    let picture = |x: i32, y: i32| [((x / 8 + y / 8) % 2) as f32 * 0.7, (x as f32 * 0.31 + y as f32 * 0.17).sin() * 0.5 + 0.5, y as f32 / 120.0];
    let [fine, start, coarse] = [0.1, 0.8, 10.0].map(|scale| painted(scale, false, picture).to_interleaved(CANVAS));
    assert!(fine == start && start == coarse);
}

/// The relief on a flat area: how much neighbours differ against the whole spread, and that spread.
fn relief(scale: f32) -> (f32, f32) {
    let out = painted(scale, true, |_, _| [0.5; 3]);
    let inner = CANVAS.inflate(-30);
    let at = |x: i32, y: i32| out.pixel(x, y)[0];
    let places: Vec<(i32, i32)> = (inner.y0..inner.y1).flat_map(|y| (inner.x0..inner.x1).map(move |x| (x, y))).collect();
    let mean = |values: &dyn Fn(i32, i32) -> f32| places.iter().map(|(x, y)| values(*x, *y)).sum::<f32>() / places.len() as f32;
    let average = mean(&at);
    let spread = mean(&|x, y| (at(x, y) - average).powi(2)).sqrt();
    let steps = mean(&|x, y| ((at(x + 1, y) - at(x, y)).powi(2) + (at(x, y + 1) - at(x, y)).powi(2)) * 0.5).sqrt();
    (steps / spread, spread)
}

#[test]
fn a_higher_scale_makes_the_relief_coarser_and_about_as_strong() {
    let reliefs = [0.1, 0.8, 3.0, 10.0].map(relief);
    assert!(reliefs.is_sorted_by(|a, b| b.0 < a.0 * 0.97), "{reliefs:?}");
    assert!(reliefs.iter().all(|r| (r.1 / reliefs[1].1 - 1.0).abs() < 0.3), "{reliefs:?}");
}
