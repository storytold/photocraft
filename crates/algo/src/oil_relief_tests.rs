//! #31305: Shine sets the strength of the whole relief of Oil Paint, and the relief moves all channels equally.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, apply_tiled};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 160, y1: 120 };

fn painted(shine: f32, bristle_detail: f32, lighting: bool, color: impl Fn(i32, i32) -> [u8; 3]) -> impl Fn(i32, i32) -> [f32; 3] {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    for (x, y) in pixels() {
        let [r, g, b] = color(x, y).map(|v| f32::from(v) / 255.0);
        surface.write_pixel(x, y, &[r, g, b, 1.0]);
    }
    let params = FilterParams::OilPaint { stylization: 4.0, cleanliness: 2.3, scale: 0.8, bristle_detail, lighting, angle: -60.0, shine };
    let out = apply_tiled(&surface, &params, CANVAS, CANVAS, None, 256, Some(CANVAS));
    move |x, y| {
        let px = out.pixel(x, y);
        [px[0], px[1], px[2]].map(|v| v * 255.0)
    }
}

fn pixels() -> impl Iterator<Item = (i32, i32)> {
    (CANVAS.y0..CANVAS.y1).flat_map(|y| (CANVAS.x0..CANVAS.x1).map(move |x| (x, y)))
}

/// The average and the standard deviation of a flat grey area.
fn relief(gray: u8, shine: f32, bristle_detail: f32) -> (f32, f32) {
    let at = painted(shine, bristle_detail, true, |_, _| [gray; 3]);
    let count = pixels().count() as f32;
    let average = pixels().map(|(x, y)| at(x, y)[0]).sum::<f32>() / count;
    (average, (pixels().map(|(x, y)| (at(x, y)[0] - average).powi(2)).sum::<f32>() / count).sqrt())
}

#[test]
fn no_shine_is_no_lighting() {
    let picture = |x: i32, y: i32| if (x / 9 + y / 7) % 2 == 0 { [40, 90, 200] } else { [250, 180, (x + y) as u8 / 2] };
    let (dull, unlit) = (painted(0.0, 10.0, true, picture), painted(0.0, 10.0, false, picture));
    assert!(pixels().all(|(x, y)| dull(x, y) == unlit(x, y)));
}

#[test]
fn the_relief_is_as_strong_as_measured() {
    for (gray, shine, bristle_detail, average, deviation) in
        [(255, 1.3, 10.0, 244.1, 16.9), (128, 1.3, 10.0, 128.6, 13.4), (255, 1.3, 0.0, 248.6, 10.3), (255, 10.0, 10.0, 200.7, 72.6)]
    {
        let got = relief(gray, shine, bristle_detail);
        let near = |got: f32, want: f32| (got - want).abs() < 2.0 + deviation * 0.12;
        assert!(near(got.0, average) && near(got.1, deviation), "grey {gray}, shine {shine}, detail {bristle_detail}: {got:?}");
    }
    let (average, deviation) = relief(128, 10.0, 10.0);
    assert!((average - 128.0).abs() < 4.0 && deviation > 50.0, "{average}, {deviation}");
}

#[test]
fn a_flat_colour_moves_by_the_same_amount_in_every_channel() {
    let color = [200.0, 50.0, 50.0];
    let at = painted(4.0, 10.0, true, |_, _| color.map(|v| v as u8));
    let mut lit = 0;
    for (x, y) in pixels() {
        let got = at(x, y);
        if got.iter().all(|v| *v > 0.5 && *v < 254.5) {
            let [r, g, b]: [f32; 3] = std::array::from_fn(|c| got[c] - color[c]);
            assert!((r - g).abs() < 1.01 && (g - b).abs() < 1.01, "({x}, {y}): {got:?}");
            lit += i32::from(r.abs() > 10.0);
        }
    }
    assert!(lit > 1000, "{lit}");
}
