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
    Image { rect: out, ch: 1, data: path(&src, out, &ctx, &[blur]) }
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
    for y in [150, 200] {
        let ends = [shift(185, y), shift(215, y)];
        assert!(ends.iter().all(|d| *d > 0.2 && *d < 2.0), "row {y}: {ends:?}");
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
