//! Displace grid alignment (#27274). Red and green record the source column and row.
use super::*;
use photocraft_color::{PixelFormat, SampleType};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 256, y1: 256 };

fn apply_map(frame: Rect, stretch: bool, level: fn(i32) -> f32) -> Surface {
    let mut image = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    let ramp: Vec<_> = (0..256).flat_map(|y| (0..256).flat_map(move |x| [x as f32 / 255.0, y as f32 / 255.0, 0.0, 1.0])).collect();
    image.write_region(CANVAS, &ramp);
    let mut selection = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    selection.fill_rect(frame, &[1.0]);
    let data = (0..16).flat_map(|y| (0..16).flat_map(move |x| [level(x) / 255.0, level(y) / 255.0, 0.0, 1.0])).collect();
    let map = Image { rect: Rect::new(0, 0, 16, 16), ch: 4, data };
    let params = FilterParams::Displace {
        horizontal: 10.0,
        vertical: 10.0,
        stretch,
        undefined: UndefinedAreas::Repeat,
        map: Some(std::sync::Arc::new(map)),
        map_8bit: true,
    };
    apply(&image, &params, frame, frame, (frame != CANVAS).then_some(&selection))
}

fn step(i: i32) -> f32 {
    if i < 8 { 255.0 } else { 128.0 }
}

fn shifts(result: &Surface, x: i32, y: i32) -> [i32; 2] {
    let p = result.pixel(x, y);
    [(p[0] * 255.0).round() as i32 - x, (p[1] * 255.0).round() as i32 - y]
}

#[test]
fn the_stretched_step_reaches_neutral_at_the_midpoint_on_both_axes() {
    let out = apply_map(CANVAS, true, step);
    for (at, want) in [(0, 13), (60, 13), (120, 6), (124, 3), (126, 2), (127, 1), (128, 0), (200, 0)] {
        let got = [shifts(&out, at, 200)[0], shifts(&out, 200, at)[1]];
        assert!(got.iter().all(|d| (d - want).abs() <= 1), "at {at}, got {got:?}, expected {want}");
    }
}

#[test]
fn a_selection_sets_the_origin_and_size_of_the_stretched_grid() {
    let out = apply_map(Rect::new(0, 37, 128, 101), true, step);
    for (at, want) in [(10, 13), (60, 6), (100, 0), (120, 0)] {
        let got = [shifts(&out, at, 87)[0], shifts(&out, 100, 37 + at / 2)[1]];
        assert!(got.iter().all(|d| (d - want).abs() <= 1), "at {at}, got {got:?}, expected {want}");
    }
}

#[test]
fn shrinking_the_map_reads_the_aligned_samples_without_averaging() {
    let out = apply_map(Rect::new(0, 0, 8, 8), true, |i| if i % 2 == 0 { 128.0 } else { 255.0 });
    for at in 0..8 {
        assert_eq!(shifts(&out, at, at), [0, 0]);
    }
}

/// Pixel 224 of 416 lands on sample 112 of a 208-sample map, which moves it 192 px onto the first
/// pixel. A trace of sample 113 left it just short of that, and Wrap read the last pixel.
#[test]
fn a_stretched_position_on_a_map_sample_wraps_to_the_first_pixel() {
    for vertical in [false, true] {
        let line = |n: i32| if vertical { Rect::new(0, 0, 1, n) } else { Rect::new(0, 0, n, 1) };
        let frame = line(416);
        let mut image = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
        let pixels: Vec<_> = (0..416).flat_map(|i| [if i == 0 { 1.0 } else { 0.0 }, 0.0, 0.0, 1.0]).collect();
        image.write_region(frame, &pixels);
        let data = (0..208)
            .flat_map(|i| {
                let level = if i == 113 { 0.0 } else { 224.0 / 255.0 };
                let still = 128.0 / 255.0;
                if vertical { [still, level, 0.0, 1.0] } else { [level, still, 0.0, 1.0] }
            })
            .collect();
        let params = FilterParams::Displace {
            horizontal: if vertical { 0.0 } else { 200.0 },
            vertical: if vertical { 200.0 } else { 0.0 },
            stretch: true,
            undefined: UndefinedAreas::Wrap,
            map: Some(std::sync::Arc::new(Image { rect: line(208), ch: 4, data })),
            map_8bit: true,
        };
        let out = apply(&image, &params, frame, frame, None);
        let (x, y) = if vertical { (0, 224) } else { (224, 0) };
        assert_eq!(out.pixel(x, y)[0], 1.0, "vertical {vertical}");
    }
}

#[test]
fn tile_repeats_sharply_and_an_equal_size_stretch_matches_one_tile() {
    let tiled = apply_map(CANVAS, false, step);
    for at in 0..64 {
        let shift = if at % 16 < 8 { 13 } else { 0 };
        assert_eq!(shifts(&tiled, at, at), [shift, shift]);
    }
    let frame = Rect::new(5, 9, 21, 25);
    let by_tile = apply_map(frame, false, step);
    let by_stretch = apply_map(frame, true, step);
    assert_eq!(by_tile.read_region(frame), by_stretch.read_region(frame));
}
