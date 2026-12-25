//! #30321: High Pass with a small radius against the values measured in 8 bits.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, apply_tiled};

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 40, y1: 40 };

/// The levels of a picture `level(x, y)` after High Pass, from `x` on along the row 20.
fn row(radius: f32, turned: bool, x: i32, count: i32, level: impl Fn(i32, i32) -> i32) -> Vec<i32> {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    let place = |x: i32, y: i32| if turned { (y, x) } else { (x, y) };
    for (x, y) in (0..40).flat_map(|y| (0..40).map(move |x| (x, y))) {
        let (u, v) = place(x, y);
        surface.write_pixel(u, v, &[level(x, y) as f32 / 255.0; 3]);
    }
    let out = apply_tiled(&surface, &FilterParams::HighPass { radius }, AREA, AREA, None, 16, Some(AREA));
    (x..x + count)
        .map(|x| {
            let (u, v) = place(x, 20);
            (out.pixel(u, v)[1] * 255.0).round() as i32
        })
        .collect()
}

/// Two pixels on each side of an edge between 50 and 200.
fn step(radius: f32, turned: bool) -> Vec<i32> {
    row(radius, turned, 18, 4, |x, _| if x < 20 { 50 } else { 200 })
}

#[test]
fn an_edge_and_a_dot_give_the_measured_values() {
    for (radius, edge, dot) in [
        (0.1, [128, 128, 128, 128], [128, 128, 128, 128, 128]),
        (0.2, [128, 123, 133, 128], [128, 121, 155, 121, 128]),
        (0.3, [128, 107, 149, 128], [128, 108, 224, 108, 128]),
        (0.5, [128, 96, 160, 128], [128, 103, 255, 103, 128]),
        (0.7, [124, 89, 167, 132], [126, 106, 255, 106, 126]),
        (1.0, [116, 81, 175, 140], [123, 110, 255, 110, 123]),
        (1.5, [105, 74, 182, 151], [122, 116, 255, 116, 122]),
        (2.0, [95, 70, 186, 161], [123, 120, 255, 120, 123]),
        (2.5, [89, 66, 190, 167], [124, 123, 255, 123, 124]),
        (2.55, [89, 66, 190, 167], [124, 123, 255, 123, 124]),
    ] {
        for turned in [false, true] {
            let got = [step(radius, turned), row(radius, turned, 18, 5, |x, y| if (x, y) == (20, 20) { 200 } else { 0 })].concat();
            let near = got.iter().zip(edge.into_iter().chain(dot)).all(|(got, want)| (got - want).abs() <= 1);
            assert!(near, "radius {radius}, down {turned}: {got:?}, not {edge:?} and {dot:?}");
        }
    }
}

#[test]
fn a_larger_radius_never_gives_a_weaker_edge() {
    // The strongest edge so far.
    let mut before = step(0.1, false);
    for tenth in 2..60 {
        let now = step(tenth as f32 / 10.0, false);
        // Down on the dark side and up on the bright one. What does not change is 127.5 in 8 bits and may round either way.
        let grows = now.iter().zip(&before).enumerate().all(|(i, (now, before))| if i < 2 { *now <= before + 1 } else { now + 1 >= *before });
        assert!(grows, "{tenth}: {before:?}, then {now:?}");
        for (i, (before, now)) in before.iter_mut().zip(now).enumerate() {
            *before = if i < 2 { now.min(*before) } else { now.max(*before) };
        }
    }
}
