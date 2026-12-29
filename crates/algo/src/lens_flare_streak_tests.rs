//! Small-image Movie Prime streaks on the black canvas in #30721.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, LensType, apply_tiled};

fn movie(scale: i32, tile: i32) -> Vec<f32> {
    let b = Rect::new(0, 0, 300 * scale, 200 * scale);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    s.fill_rect(b, &[0.0; 3]);
    let params = FilterParams::LensFlare { lens: LensType::MoviePrime, brightness: 100.0, center_x: 0.3, center_y: 0.3 };
    apply_tiled(&s, &params, b, b, None, tile, Some(b)).read_region(b)
}

fn peak(picture: &[f32], x: usize, y: usize) -> [f32; 3] {
    let at = |j| picture.as_chunks::<3>().0[j * 300 + x];
    (y - 5..=y + 5).map(at).fold([0.0; 3], |a, b| if a[2] >= b[2] { a } else { b }).map(|v| v * 255.0)
}

#[test]
fn the_two_horizontal_streaks_and_the_far_diagonal_are_clear_and_blue() {
    let small = movie(1, 300);
    let large = movie(2, 600);
    let mut half = Vec::with_capacity(small.len());
    for rows in large.as_chunks::<{ 2 * 600 * 3 }>().0 {
        let (top, bottom) = rows.split_at(600 * 3);
        for (a, b) in top.as_chunks::<6>().0.iter().zip(bottom.as_chunks::<6>().0) {
            for c in 0..3 {
                half.push((a[c] + a[c + 3] + b[c] + b[c + 3]) * 0.25);
            }
        }
    }
    // The overlap of the 20% tolerance bands for the three measured peaks.
    for p in [&small, &half] {
        for (x, y) in [(250, 60), (200, 140), (240, 174)] {
            let [r, g, b] = peak(p, x, y);
            assert!((29.0..41.0).contains(&r) && (56.0..79.5).contains(&g) && (90.0..126.5).contains(&b), "at {x},{y}: {r} {g} {b}");
        }
    }
}

#[test]
fn the_main_diagonal_has_no_gaps_or_bright_fragments_on_either_side_of_the_core() {
    let out = movie(1, 300);
    assert!(out == movie(1, 37));
    for xs in [42..70, 111..139] {
        let blues: Vec<_> = xs.map(|x| peak(&out, x, x - 30)[2]).collect();
        assert!(blues.iter().all(|v| (160.0..245.0).contains(v)), "{blues:?}");
        assert!(blues.windows(2).all(|p| (p[1] - p[0]).abs() < 12.0), "{blues:?}");
    }
}
