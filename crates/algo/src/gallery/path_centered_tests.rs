//! #31520: Path Blur's Centered Blur option lets each pixel's streak run only forward along the path.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{BlurPath, FilterParams, apply, apply_tiled};

/// Path Blur along one straight path on an opaque black layer with `white` set to white.
fn blurred(area: Rect, white: Rect, points: [[f32; 2]; 2], speed: f32, taper: f32, centered: bool) -> Surface {
    let (layer, params) = setup(area, white, points, speed, taper, centered);
    apply(&layer, &params, area, area, None)
}

/// [`blurred`] computed in blocks of `tile` px (the automatic block size grows with the halo).
fn blurred_in_tiles(area: Rect, white: Rect, points: [[f32; 2]; 2], speed: f32, taper: f32, centered: bool, tile: i32) -> Surface {
    let (layer, params) = setup(area, white, points, speed, taper, centered);
    apply_tiled(&layer, &params, area, area, None, tile, None)
}

fn setup(area: Rect, white: Rect, points: [[f32; 2]; 2], speed: f32, taper: f32, centered: bool) -> (Surface, FilterParams) {
    let mut layer = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    layer.fill_rect(area, &[0.0, 0.0, 0.0, 1.0]);
    layer.fill_rect(white, &[1.0; 4]);
    (layer, FilterParams::PathBlur { paths: vec![BlurPath { points: points.to_vec(), speed, taper }], centered, strobe_strength: 0, strobe_flashes: 4 })
}

fn pixel(x: i32, y: i32) -> Rect {
    Rect::new(x, y, x + 1, y + 1)
}

/// The levels, 0 to 255, from `(x, y)` on, each a step further.
fn levels(layer: &Surface, (x, y): (i32, i32), (dx, dy): (i32, i32), count: i32) -> Vec<f32> {
    (0..count).map(|i| layer.pixel(x + i * dx, y + i * dy)[0] * 255.0).collect()
}

const RIGHT: [[f32; 2]; 2] = [[0.2, 0.5], [0.8, 0.5]];
const LEFT: [[f32; 2]; 2] = [[0.8, 0.5], [0.2, 0.5]];
const DOWN: [[f32; 2]; 2] = [[0.5, 0.2], [0.5, 0.8]];
const UP: [[f32; 2]; 2] = [[0.5, 0.8], [0.5, 0.2]];
const DOWN_LEFT: [[f32; 2]; 2] = [[0.8, 0.2], [0.2, 0.8]];
const AREA: Rect = Rect { x0: 0, y0: 0, x1: 200, y1: 60 };

#[test]
fn off_smears_a_pixel_forward_along_a_rightward_path() {
    // Reference measurement: white pixel at x 100, path to the right, streak 8 px -> x 100..=108.
    let layer = blurred(AREA, pixel(100, 30), RIGHT, 8.0, 0.0, false);
    assert_eq!(layer.pixel(99, 30)[0], 0.0, "nothing before x 100");
    assert_eq!(layer.pixel(109, 30)[0], 0.0, "nothing after x 108");
    let streak = levels(&layer, (100, 30), (1, 0), 9);
    let (ends, middle) = ([streak[0], streak[8]], &streak[1..8]);
    assert!(ends.iter().all(|v| (*v - 22.5).abs() <= 2.0), "ends: {ends:?}");
    assert!(middle.iter().all(|v| (*v - 30.0).abs() <= 2.0 && (*v - middle[0]).abs() < 0.01), "middle: {middle:?}");
    assert!((streak.iter().sum::<f32>() - 255.0).abs() < 0.1, "light conserved: {streak:?}");

    // Centered on covers x 96..=104 (symmetric around x 100).
    let centered = blurred(AREA, pixel(100, 30), RIGHT, 8.0, 0.0, true);
    assert_eq!(centered.pixel(95, 30)[0], 0.0);
    assert_eq!(centered.pixel(105, 30)[0], 0.0);
    let c_streak = levels(&centered, (96, 30), (1, 0), 9);
    assert!(c_streak.iter().all(|v| *v > 0.0), "centered covers x 96..=104: {c_streak:?}");
}

#[test]
fn a_leftward_path_mirrors_the_rightward_streak() {
    let right = blurred(AREA, pixel(100, 30), RIGHT, 8.0, 0.0, false);
    let left = blurred(AREA, pixel(100, 30), LEFT, 8.0, 0.0, false);
    assert_eq!(left.pixel(91, 30)[0], 0.0, "nothing before x 92");
    assert_eq!(left.pixel(101, 30)[0], 0.0, "nothing after x 100");
    let r_streak = levels(&right, (100, 30), (1, 0), 9);
    let l_streak = levels(&left, (100, 30), (-1, 0), 9);
    for (i, (r, l)) in r_streak.iter().zip(&l_streak).enumerate() {
        assert!((r - l).abs() < 1e-4, "step {i}: right {r} != left {l}");
    }
}

#[test]
fn vertical_and_diagonal_paths_smear_only_forward() {
    let down = blurred(AREA, pixel(100, 30), DOWN, 8.0, 0.0, false);
    let up = blurred(AREA, pixel(100, 30), UP, 8.0, 0.0, false);
    assert_eq!(down.pixel(100, 29)[0], 0.0);
    assert_eq!(down.pixel(100, 39)[0], 0.0);
    assert!(levels(&down, (100, 30), (0, 1), 9).iter().all(|v| *v > 0.0));
    assert_eq!(up.pixel(100, 31)[0], 0.0);
    assert_eq!(up.pixel(100, 21)[0], 0.0);
    assert!(levels(&up, (100, 30), (0, -1), 9).iter().all(|v| *v > 0.0));

    let diag = blurred(Rect::new(0, 0, 80, 80), pixel(40, 40), DOWN_LEFT, 16.0, 0.0, false);
    // Up-right (behind the path direction) stays black; down-left gets the streak.
    assert_eq!(diag.pixel(41, 39)[0], 0.0, "nothing behind the path direction");
    let forward: Vec<f32> = levels(&diag, (40, 40), (-1, 1), 20).into_iter().filter(|v| *v > 0.0).collect();
    assert!((11..=13).contains(&forward.len()), "{forward:?}");
    assert!((forward.iter().sum::<f32>() - 255.0).abs() < 0.1, "{forward:?}");
}

#[test]
fn long_uncentered_streaks_are_not_cut_at_tile_borders() {
    // Explicit 256 px blocks (the automatic size for this halo is 448 px, which would hold a
    // streak in one block): the rightward streak (x 100..=300) and the leftward one
    // (x 240..=440) both cross the x = 256 border with their source more than a half-length
    // halo (101 px) outside the block that needs it, so a half-length halo would cut them
    // (the rightward source is 156 px left of the border, the leftward one 184 px right of it).
    let area = Rect::new(0, 0, 640, 8);
    for (points, white_x, start_x, step) in [(RIGHT, 100, 100, 1), (LEFT, 440, 440, -1)] {
        let layer = blurred_in_tiles(area, Rect::new(white_x, 0, white_x + 1, 8), points, 200.0, 0.0, false, 256);
        let streak = levels(&layer, (start_x, 4), (step, 0), 201);
        let middle = &streak[1..200];
        assert!(
            middle.iter().all(|v| *v > 1.0 && (*v - middle[0]).abs() < 0.01),
            "streak cut at tile border for {points:?}: min={}, max={}",
            middle.iter().copied().fold(f32::INFINITY, f32::min),
            middle.iter().copied().fold(f32::NEG_INFINITY, f32::max),
        );
        assert!((streak.iter().sum::<f32>() - 255.0).abs() < 0.1, "light lost at tile border");
    }
}

#[test]
fn deserializing_without_centered_defaults_to_true() {
    let json = serde_json::json!({"filter": "pathBlur", "paths": []});
    let parsed: FilterParams = serde_json::from_value(json).expect("deserializes without centered");
    assert_eq!(parsed, FilterParams::PathBlur { paths: Vec::new(), centered: true, strobe_strength: 0, strobe_flashes: 4 });
}
