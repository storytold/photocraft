//! #31519, #31518: Path Blur turns a pixel into an even streak, and Taper lets it fade the same way everywhere.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{BlurPath, FilterParams, apply};

/// Path Blur along one straight path, given in fractions of `area`, on an opaque black layer that is white in `white`.
fn blurred(area: Rect, white: Rect, points: [[f32; 2]; 2], speed: f32, taper: f32) -> Surface {
    let mut layer = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    layer.fill_rect(area, &[0.0, 0.0, 0.0, 1.0]);
    layer.fill_rect(white, &[1.0; 4]);
    apply(
        &layer,
        &FilterParams::PathBlur { paths: vec![BlurPath { points: points.to_vec(), speed, taper }], centered: true, strobe_strength: 0, strobe_flashes: 4 },
        area,
        area,
        None,
    )
}

fn pixel(x: i32, y: i32) -> Rect {
    Rect::new(x, y, x + 1, y + 1)
}

/// The levels, 0 to 255, from the pixel `(x, y)` on, each a step further.
fn levels(layer: &Surface, (x, y): (i32, i32), (dx, dy): (i32, i32), count: i32) -> Vec<f32> {
    (0..count).map(|i| layer.pixel(x + i * dx, y + i * dy)[0] * 255.0).collect()
}

const ACROSS: [[f32; 2]; 2] = [[0.2, 0.5], [0.8, 0.5]];
const DOWN: [[f32; 2]; 2] = [[0.5, 0.2], [0.5, 0.8]];
const DIAGONAL: [[f32; 2]; 2] = [[0.0, 0.0], [1.0, 1.0]];
const AREA: Rect = Rect { x0: 0, y0: 0, x1: 80, y1: 80 };

#[test]
fn a_pixel_becomes_the_measured_even_streak() {
    for (points, step) in [(ACROSS, (1, 0)), (DOWN, (0, 1))] {
        for (length, end, inside) in [(8, 23.0, 31.0), (16, 12.0, 15.5), (32, 6.0, 8.0)] {
            let layer = blurred(AREA, pixel(40, 40), points, length as f32, 0.0);
            let start = (40 - step.0 * (length / 2 + 1), 40 - step.1 * (length / 2 + 1));
            let row = levels(&layer, start, step, length + 3);
            assert_eq!((row[0], row[length as usize + 2]), (0.0, 0.0), "{length} px covers {} pixels", length + 1);
            let streak = &row[1..=length as usize + 1];
            let (ends, middle) = ([streak[0], streak[length as usize]], &streak[1..length as usize]);
            assert!(ends.iter().all(|v| (v - end).abs() <= 1.0), "{length} px: {ends:?}");
            assert!(middle.iter().all(|v| (v - inside).abs() <= 1.5 && (v - middle[0]).abs() < 0.01), "{length} px: {middle:?}");
            assert!((row.iter().sum::<f32>() - 255.0).abs() < 0.1, "{length} px keeps the light of the pixel");
        }
    }
}

#[test]
fn a_diagonal_streak_is_even_and_stays_on_its_line() {
    let layer = blurred(AREA, pixel(40, 40), DIAGONAL, 16.0, 0.0);
    let streak: Vec<f32> = levels(&layer, (20, 20), (1, 1), 41).into_iter().filter(|v| *v > 0.0).collect();
    // 16 px along the diagonal are 11 to 12 pixels across and down.
    assert!((11..=13).contains(&streak.len()), "{streak:?}");
    let middle = &streak[1..streak.len() - 1];
    assert!(middle.iter().all(|v| (v - middle[0]).abs() < 0.05 && *v >= streak[0]), "{streak:?}");
    assert!((streak.iter().sum::<f32>() - 255.0).abs() < 0.1, "nothing beside the line: {streak:?}");
}

#[test]
fn a_long_streak_has_no_gaps() {
    let area = Rect::new(0, 0, 640, 4);
    let layer = blurred(area, Rect::new(320, 0, 321, 4), ACROSS, 500.0, 0.0);
    let band = levels(&layer, (71, 2), (1, 0), 499);
    assert!(band.iter().all(|v| *v > 0.4 && (v - band[0]).abs() < 0.001), "{band:?}");
}

#[test]
fn taper_fades_every_streak_as_measured() {
    for (length, taper, measured) in [
        (8.0, 50.0, vec![4.0, 11.0, 23.0, 48.0, 80.0, 48.0, 23.0, 8.0, 4.0]),
        (16.0, 100.0, vec![1.0, 1.0, 2.0, 5.0, 10.0, 22.0, 46.0, 75.0, 46.0, 22.0, 8.0, 5.0, 2.0, 1.0, 1.0]),
    ] {
        let count = measured.len() as i32;
        // Near the start of the path, near its end and far away from it.
        for (x, y) in [(18, 40), (62, 40), (40, 6)] {
            let layer = blurred(AREA, pixel(x, y), ACROSS, length, taper);
            let row = levels(&layer, (x - count / 2, y), (1, 0), count);
            assert!(row.iter().zip(&measured).all(|(v, m)| (v - m).abs() <= 5.0), "{length} px, Taper {taper}, ({x}, {y}): {row:?}");
            let all = levels(&layer, (0, y), (1, 0), 80);
            assert_eq!(all.iter().filter(|v| **v > 0.0).count(), length as usize + 1, "({x}, {y}): the length stays");
            assert!((all.iter().sum::<f32>() - 255.0).abs() < 0.1, "({x}, {y}): the light stays");
        }
    }
}

/// A streak that does not reach the next pixel leaves soft pixels and hidden colours alone too; a longer one starts gently.
#[test]
fn the_shortest_streaks_change_nothing_and_then_a_little() {
    let mut layer = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    layer.fill_rect(AREA, &[0.8, 0.3, 0.1, 0.1]);
    layer.fill_rect(pixel(40, 40), &[0.8, 0.3, 0.1, 0.0]);
    let run = |points: [[f32; 2]; 2], speed: f32| {
        let paths = vec![BlurPath { points: points.to_vec(), speed, taper: 0.0 }];
        apply(&layer, &FilterParams::PathBlur { paths, centered: true, strobe_strength: 0, strobe_flashes: 4 }, AREA, AREA, None)
    };
    for (points, still, short) in [(ACROSS, 0.5, 0.6), (DOWN, 0.5, 0.6), (DIAGONAL, 0.7, 0.8)] {
        assert_eq!(run(points, still).read_region(AREA), layer.read_region(AREA), "{still} px along {points:?}");
        let alpha = run(points, short).pixel(40, 40)[3];
        assert!(alpha > 0.0 && alpha < 0.02, "{short} px along {points:?}: {alpha}");
    }
}

/// Beyond the edge of the picture the edge pixel repeats, also where no coordinate is left.
#[test]
fn a_streak_past_the_last_coordinate_reads_the_edge() {
    for (x0, edge) in [(i32::MIN, i32::MIN), (i32::MAX - 1024, i32::MAX - 1)] {
        let area = Rect::new(x0, 0, x0 + 1024, 8);
        let layer = blurred(area, Rect::new(edge, 0, edge + 1, 8), ACROSS, 100.0, 0.0);
        let level = layer.pixel(edge, 4)[0];
        assert!(level > 0.5 && level < 0.55, "half the streak and the pixel itself are white: {level}");
    }
    // Down a column at the first or last coordinate: every streak stays in its own one.
    for (x0, white, beside) in [(i32::MIN, i32::MIN, i32::MIN + 1), (i32::MAX - 64, i32::MAX - 1, i32::MAX - 2)] {
        let layer = blurred(Rect::new(x0, 0, x0 + 64, 80), Rect::new(white, 0, white + 1, 80), DOWN, 20.0, 0.0);
        let levels = [white, beside].map(|x| layer.pixel(x, 40)[0]);
        assert!(levels[0] > 0.999 && levels[1] == 0.0, "{levels:?}");
    }
}

#[test]
fn an_even_area_does_not_change() {
    let mut layer = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    layer.fill_rect(AREA, &[0.25, 0.5, 0.75, 0.6]);
    let curve = vec![[0.1, 0.9], [0.5, 0.2], [0.9, 0.8]];
    for (speed, taper) in [(0.6, 0.0), (7.3, 100.0), (50.0, 0.01), (500.0, 40.0)] {
        let paths = vec![BlurPath { points: curve.clone(), speed, taper }, BlurPath { speed: speed / 2.0, ..BlurPath::default() }];
        let out = apply(&layer, &FilterParams::PathBlur { paths, centered: true, strobe_strength: 0, strobe_flashes: 4 }, AREA, AREA, None);
        for (x, y) in [(0, 0), (79, 79), (40, 30), (11, 63)] {
            let px = out.pixel(x, y);
            assert!(px.iter().zip([0.25, 0.5, 0.75, 0.6]).all(|(v, want)| (v - want).abs() < 1e-4), "{speed} px, Taper {taper}, ({x}, {y}): {px:?}");
        }
    }
}
