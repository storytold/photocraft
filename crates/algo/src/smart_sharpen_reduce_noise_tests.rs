//! #32021: Reduce Noise in Smart Sharpen leaves strong edges alone and holds back weak ones. Values are levels of 0 to 255, at
//! Amount 200 and Radius 1 as measured.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::FilterParams;

const SIZE: i32 = 60;
/// The first pixel right of the edge.
const EDGE: i32 = 30;

fn params(reduce_noise: f32) -> FilterParams {
    FilterParams::SmartSharpen { amount: 200.0, radius: 1.0, reduce_noise }
}

fn picture(sample: SampleType, level: impl Fn(i32, i32) -> f32) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
    let area = Rect::new(0, 0, SIZE, SIZE);
    let px: Vec<f32> = (0..SIZE * SIZE)
        .flat_map(|i| {
            let v = level(i % SIZE, i / SIZE) / 255.0;
            [v, v, v, 1.0]
        })
        .collect();
    s.write_region(area, &px);
    s
}

/// The red levels of the row through the middle, sharpened.
fn row(s: &Surface, reduce_noise: f32) -> Vec<f32> {
    let area = Rect::new(0, 0, SIZE, SIZE);
    let out = crate::apply_in(s, &params(reduce_noise), area, area, None, area);
    out.read_region(Rect::new(0, SIZE / 2, SIZE, SIZE / 2 + 1)).chunks(4).map(|px| px[0] * 255.0).collect()
}

fn edge(sample: SampleType, from: f32, to: f32) -> Surface {
    picture(sample, |x, _| if x < EDGE { from } else { to })
}

/// How far the levels at the edge go past `from` and `to`.
fn overshoot(row: &[f32], from: f32, to: f32) -> [f32; 2] {
    [from - row[EDGE as usize - 1], row[EDGE as usize] - to]
}

#[test]
fn a_strong_edge_is_the_same_at_every_value() {
    for sample in [SampleType::U8, SampleType::U16] {
        for (from, to) in [(64.0, 192.0), (192.0, 64.0)] {
            let s = edge(sample, from, to);
            let none = row(&s, 0.0);
            assert!(overshoot(&none, from, to).iter().all(|over| over.abs() > 10.0), "{none:?}");
            for amount in [10.0, 50.0, 100.0] {
                assert_eq!(row(&s, amount), none, "{sample:?}, Reduce Noise {amount}");
            }
        }
    }
}

#[test]
fn a_weak_edge_is_held_back_but_keeps_a_halo() {
    for (from, to) in [(20.0, 60.0), (195.0, 235.0)] {
        for sample in [SampleType::U8, SampleType::U16] {
            let s = edge(sample, from, to);
            let none = row(&s, 0.0);
            assert_eq!(row(&s, 10.0), none, "{sample:?}: up to 10 nothing changes");
            let (before, after) = (overshoot(&none, from, to), overshoot(&row(&s, 100.0), from, to));
            // One side of each edge reaches black or white with and without Reduce Noise.
            let held: Vec<bool> = before.iter().zip(&after).map(|(before, after)| *after < before - 1.0).collect();
            assert!(held.contains(&true) && after.iter().all(|over| *over > 1.0), "{sample:?} {from} to {to}: {before:?} becomes {after:?}");
        }
    }
}

#[test]
fn both_depths_give_the_same_levels() {
    for (from, to) in [(64.0, 192.0), (20.0, 60.0)] {
        let levels = |sample| -> Vec<f32> { row(&edge(sample, from, to), 100.0).iter().map(|v| v.round()).collect() };
        assert_eq!(levels(SampleType::U8), levels(SampleType::U16), "{from} to {to}");
    }
}

/// Measured too: the dark ring around a single white pixel gets weaker, though the pixel differs as much as a strong edge.
#[test]
fn a_single_pixel_is_no_strong_edge() {
    let s = picture(SampleType::U8, |x, y| if (x, y) == (EDGE, SIZE / 2) { 255.0 } else { 128.0 });
    let (none, full) = (row(&s, 0.0), row(&s, 100.0));
    let beside = EDGE as usize + 1;
    assert!(none[beside] < 120.0 && full[beside] > none[beside] && full[beside] < 128.0, "{} becomes {}", none[beside], full[beside]);
}

/// The picture is filtered in tiles, and each looks past its border.
#[test]
fn the_tiles_do_not_show() {
    let s = picture(SampleType::U16, |x, y| [20.0, 60.0, 190.0][((x / 9 + y / 13) % 3) as usize]);
    let area = Rect::new(0, 0, SIZE, SIZE);
    let whole = crate::apply_in(&s, &params(100.0), area, area, None, area);
    for x in (0..SIZE).step_by(11) {
        let part = Rect::new(x, 0, (x + 11).min(SIZE), SIZE);
        let alone = crate::apply_in(&s, &params(100.0), part, area, None, area);
        assert_eq!(alone.read_region(part), whole.read_region(part), "from x {x}");
    }
}
