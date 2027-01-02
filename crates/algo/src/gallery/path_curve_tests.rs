//! Path Blur follows the curve through the middle of a path (#31523).

use super::{BlurPath, Ctx, Image, Rect, path};
use photocraft_color::ColorMode;

const ARC: [[f32; 2]; 3] = [[0.25, 250.0 / 300.0], [0.5, 200.0 / 300.0], [0.75, 250.0 / 300.0]];

fn streaks(points: &[[f32; 2]], out: Rect) -> Image {
    let bounds = Rect::new(0, 0, 400, 300);
    let ctx = Ctx { bounds, mode: ColorMode::Grayscale, alpha: false };
    let mut src = Image { rect: bounds, ch: 1, data: vec![0.0; 400 * 300] };
    for (x, y) in [(100, 100), (200, 150), (200, 200)] {
        src.data[y * 400 + x] = 1.0;
    }
    let blur = BlurPath { points: points.to_vec(), speed: 32.0, taper: 0.0 };
    Image { rect: out, ch: 1, data: path(&src, out, &ctx, &[blur], true, 0, 4) }
}

#[test]
fn the_middle_streak_bends_at_both_ends_and_the_left_one_rises() {
    let out = Rect::new(80, 90, 220, 210);
    let image = streaks(&ARC, out);
    // Mean vertical displacement of the white pixel's light in a column.
    let shift = |x: i32, y: i32| {
        let mut light = 0.0;
        let mut moment = 0.0;
        for dy in -8..=8 {
            let k = (y + dy - out.y0) * out.width() as i32 + x - out.x0;
            let v = image.data[k as usize];
            light += v;
            moment += dy as f32 * v;
        }
        assert!(light > 0.0, "gap at column {x} near row {y}");
        moment / light
    };
    for (y, low, high) in [(150, 0.35, 0.65), (200, 0.8, 1.3)] {
        let ends = [shift(185, y), shift(215, y)];
        assert!(ends.iter().all(|d| *d > low && *d < high), "row {y}: {ends:?}");
        assert!((shift(201, y) - shift(199, y)).abs() < 0.1);
    }
    let rise = (shift(85, 100) - shift(115, 100)) / 30.0;
    assert!((rise - 0.2).abs() < 0.04, "rise per pixel: {rise}");
}

#[test]
fn coincident_points_do_not_split_or_turn_a_streak() {
    let out = Rect::new(180, 145, 220, 155);
    let [a, b, c] = ARC;
    let curve = streaks(&[a, b, b, c], out);
    assert_eq!(curve, streaks(&ARC, out));
    let reversed = streaks(&[c, b, a], out);
    assert!(curve.data.iter().zip(&reversed.data).all(|(p, q)| (p - q).abs() < 1e-5));
    let line = streaks(&[a, c], out);
    assert_eq!(line, streaks(&[a, a, c], out));
    assert_eq!(line, streaks(&[a, [0.5, a[1]], c], out));
    let still = streaks(&[b, b, b], out);
    assert_eq!(still.data.iter().sum::<f32>(), 1.0);
    assert_eq!(streaks(&[a, c, a], out), still);
}

#[test]
fn a_long_shallow_curve_still_blurs_far_from_it() {
    let bounds = Rect::new(0, 0, 4096, 3072);
    let ctx = Ctx { bounds, mode: ColorMode::Grayscale, alpha: false };
    let around = Rect::new(2000, 2327, 2097, 2424);
    let mut src = Image { rect: around, ch: 1, data: vec![0.0; 97 * 97] };
    src.data[48 * 97 + 48] = 1.0;
    let points = [[0.0, 1025.0], [2048.0, 1024.0], [4096.0, 1025.0]].map(|[x, y]| [x / 4096.0, y / 3072.0]);
    let blur = BlurPath { points: points.to_vec(), speed: 32.0, taper: 0.0 };
    let out = path(&src, Rect::new(2048, 2375, 2049, 2376), &ctx, &[blur], true, 0, 4);
    assert!(out[0] < 0.1, "the white pixel stayed sharp: {out:?}");
}

#[test]
fn a_diagonal_path_that_goes_partly_back_stays_on_its_line() {
    let out = Rect::new(180, 135, 220, 165);
    let image = streaks(&[[0.0, 0.0], [1.0, 1.0], [0.6, 0.6]], out);
    let lit: Vec<_> = image.data.iter().enumerate().filter(|(_, v)| **v > 0.0).map(|(i, _)| (out.x0 + i as i32 % 40, out.y0 + i as i32 / 40)).collect();
    assert!(lit.len() > 10, "the white pixel is streaked: {lit:?}");
    assert!(lit.iter().all(|(x, y)| ((y - 150) as f32 - 0.75 * (x - 200) as f32).abs() <= 1.0), "{lit:?}");
}

#[test]
fn a_point_that_differs_by_rounding_only_is_the_same_point() {
    let out = Rect::new(180, 145, 220, 155);
    let [a, b, c] = ARC;
    assert!(streaks(&[a, b, [b[0].next_up(), b[1]], c], out) == streaks(&ARC, out));
}

/// How far from each pixel its streak reads on average, across and down.
fn centres<const P: usize>(bounds: Rect, points: &[[f32; 2]], speed: f32, at: [(i32, i32); P]) -> [(f32, f32); P] {
    let ctx = Ctx { bounds, mode: ColorMode::Grayscale, alpha: false };
    let blur = BlurPath { points: points.iter().map(|[x, y]| [x / bounds.width() as f32, y / bounds.height() as f32]).collect(), speed, taper: 0.0 };
    // A source that holds its own column or row reads back the mean place a streak sampled.
    let [across, down] = [(1.0, 0.0), (0.0, 1.0)].map(|(a, d)| {
        let data = (0..bounds.width() * bounds.height()).map(|i| a * (i % bounds.width()) as f32 + d * (i / bounds.width()) as f32).collect();
        Image { rect: bounds, ch: 1, data }
    });
    at.map(|(x, y)| {
        let out = Rect::new(x, y, x + 1, y + 1);
        let read = |src: &Image| path(src, out, &ctx, std::slice::from_ref(&blur), true, 0, 4)[0];
        (read(&across) - x as f32, read(&down) - y as f32)
    })
}

#[test]
fn a_right_angle_bends_alike_on_both_sides_of_its_diagonal() {
    let bounds = Rect::new(0, 0, 256, 256);
    let [before, after] = centres(bounds, &[[64.0, 128.0], [128.0, 128.0], [128.0, 192.0]], 64.0, [(127, 127), (128, 128)]);
    for (x, y) in [before, after] {
        assert!(x < -1.0 && y > 1.0, "both bend toward the path: {before:?} {after:?}");
    }
    // The two pixels mirror each other; next to each other, they also read almost alike.
    assert!((before.0 - after.0).abs() < 0.5 && (before.1 - after.1).abs() < 0.5, "{before:?} {after:?}");
}

/// Moving a path by a hundredth of a pixel moves no streak visibly, also where the direction halfway along it crosses
/// the axis the streak is not sampled along, or its sampling axis changes.
#[test]
fn the_bend_does_not_jump() {
    for (size, points, speed, at, shift) in [
        (1000, [[480.0, 620.0], [500.0, 380.0], [520.0, 620.0]], 500.0, (508, 455), [(0.0, 0.0), (-0.01, 0.0)]),
        (400, [[80.5, 160.5], [200.5, 200.5], [240.5, 320.5]], 32.0, (200, 200), [(0.001, -0.001), (-0.001, 0.001)]),
    ] {
        let [p, q] = shift.map(|(x, y)| centres(Rect::new(0, 0, size, size), &points.map(|[a, b]| [a + x, b + y]), speed, [at])[0]);
        assert!((p.0 - q.0).abs() < 0.2 && (p.1 - q.1).abs() < 0.2, "{at:?}: {p:?} {q:?}");
    }
}

/// How far a pixel's streak reaches along a horizontal row: the mean distance of what it reads from the pixel.
fn reach(paths: &[(&[[f32; 2]], f32)], (x, y): (i32, i32)) -> f32 {
    let bounds = Rect::new(0, 0, 400, 300);
    let ctx = Ctx { bounds, mode: ColorMode::Grayscale, alpha: false };
    let blurs: Vec<_> = paths
        .iter()
        .map(|(points, speed)| BlurPath { points: points.iter().map(|[a, b]| [a / 400.0, b / 300.0]).collect(), speed: *speed, taper: 0.0 })
        .collect();
    let data = (0..400 * 300).map(|i| ((i % 400) as f32 - x as f32).abs()).collect();
    let src = Image { rect: bounds, ch: 1, data };
    path(&src, Rect::new(x, y, x + 1, y + 1), &ctx, &blurs, true, 0, 4)[0]
}

/// A span cut into pieces weighs as the one chord it was: next to a straight path of another speed, a pixel much
/// closer to a gently curved path blurs about as far as when the same path is straight.
#[test]
fn a_gently_curved_path_weighs_as_much_as_a_straight_one() {
    let straight: [[f32; 2]; 3] = [[50.0, 100.0], [150.0, 100.0], [250.0, 100.0]];
    let curved: [[f32; 2]; 3] = [[50.0, 100.0], [150.0, 99.0], [250.0, 100.0]];
    let beside: (&[[f32; 2]], f32) = (&[[50.0, 145.0], [250.0, 145.0]], 0.0);
    for at in [(100, 115), (106, 115), (112, 115), (200, 115)] {
        let line = reach(&[(&straight, 100.0), beside], at);
        let bent = reach(&[(&curved, 100.0), beside], at);
        assert!(line > 10.0, "the straight path blurs {at:?}: {line}");
        assert!(bent > 0.9 * line && bent < 1.1 * line, "{at:?}: {bent} against {line}");
    }
}

/// A span that acquires a turn too small to see does not change how the spans of its path are grouped: the streak
/// of a pixel next to a path whose first span turns by a thousandth of a pixel reads as before.
#[test]
fn a_span_that_acquires_a_tiny_turn_does_not_move_a_streak() {
    let offset = |delta: f32| {
        let points = [[50.0, 100.0], [150.0, 100.0 + delta], [250.0, 100.0], [250.0, 250.0]];
        let bounds = Rect::new(0, 0, 400, 300);
        let ctx = Ctx { bounds, mode: ColorMode::Grayscale, alpha: false };
        let blur = BlurPath { points: points.iter().map(|[a, b]| [a / 400.0, b / 300.0]).collect(), speed: 100.0, taper: 0.0 };
        let down = Image { rect: bounds, ch: 1, data: (0..400 * 300).map(|i| (i / 400) as f32).collect() };
        path(&down, Rect::new(200, 115, 201, 116), &ctx, &[blur], true, 0, 4)[0] - 115.0
    };
    let (a, b) = (offset(0.0001), offset(0.001));
    assert!(a > 1.0, "the streak bends toward the path: {a}");
    assert!((a - b).abs() < 0.05, "{a} against {b}");
}

/// A path of two points is a line whatever their distance: ends that differ by less than rounding stay two points.
#[test]
fn the_ends_of_a_two_point_path_stay_apart() {
    let out = Rect::new(180, 145, 220, 155);
    let image = streaks(&[[0.5, 0.5], [0.500_000_1, 0.5]], out);
    let at = (150 - out.y0) as usize * out.width() as usize + (200 - out.x0) as usize;
    assert!(image.data[at] < 0.5, "the white pixel is streaked: {}", image.data[at]);
}
