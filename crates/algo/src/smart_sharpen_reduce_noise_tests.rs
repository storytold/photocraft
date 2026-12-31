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

/// The colour of a transparent pixel can be anything, also infinite. Reduce Noise leaves it alone, and it spreads no farther than
/// the sharpening alone lets it.
#[test]
fn an_infinite_colour_under_a_transparent_pixel_changes_nothing() {
    let area = Rect::new(0, 0, SIZE, SIZE);
    let hidden = Rect::new(EDGE, 30, EDGE + 1, 31);
    let mut s = edge(SampleType::F32, 20.0, 60.0);
    s.write_region(hidden, &[f32::INFINITY, f32::INFINITY, f32::INFINITY, 0.0]);
    let sharpened = |noise: f32| crate::apply_in(&s, &params(noise), area, area, None, area);
    let (held, whole) = (sharpened(100.0), sharpened(0.0));
    assert_eq!(held.read_region(hidden), [f32::INFINITY, f32::INFINITY, f32::INFINITY, 0.0]);
    let finite = |s: &Surface| s.read_region(area).iter().map(|v| v.is_finite()).collect::<Vec<_>>();
    assert_eq!(finite(&held), finite(&whole));
}

#[test]
fn a_radius_too_large_to_run_gives_no_result() {
    let area = Rect::new(0, 0, 4, 4);
    let src = crate::image::Image::read(&edge(SampleType::F32, 20.0, 60.0), area);
    let ctx = crate::Ctx { bounds: area, mode: ColorMode::Rgb, alpha: true };
    assert!(crate::sharpen::smart(&src, area, &ctx, 200.0, 1e9, 100.0).is_empty());
}

/// The estimate counts the lines looked at together and one value for each column in every line around a tile, but not the whole
/// window around it, which has no bound a large radius would keep to.
#[test]
fn the_memory_estimate_grows_with_the_radius_and_stays_small() {
    let area = Rect::new(0, 0, 1024, 1024);
    let extra = |radius| {
        let bytes = |reduce_noise| crate::working_bytes(&FilterParams::SmartSharpen { amount: 200.0, radius, reduce_noise }, area, area, 1);
        bytes(100.0) - bytes(0.0)
    };
    let columns = |radius: u64| (256 + 2 * 3 * radius) * 256 * 4;
    assert!(extra(1.0) > columns(1) && extra(64.0) > columns(64) && extra(64.0) > extra(1.0));
    let window = (2 * 3 * 2200u64).pow(2) * 4;
    assert!(extra(2200.0) < window, "{}", extra(2200.0));
}

/// A white pixel in the corner is no strong edge either, though the blur repeats it past the corner: the faint part of the ring
/// around it is held back.
#[test]
fn a_single_pixel_in_the_corner_is_no_strong_edge() {
    let area = Rect::new(0, 0, SIZE, SIZE);
    let s = picture(SampleType::U16, |x, y| if (x, y) == (0, 0) { 255.0 } else { 128.0 });
    let level = |noise: f32| crate::apply_in(&s, &params(noise), area, area, None, area).pixel(3, 0)[0] * 255.0;
    let (none, full) = (level(0.0), level(100.0));
    assert!(none < 127.8 && full - none > (128.0 - none) * 0.5, "{none} becomes {full}");
}

/// A tile as near to the last coordinate as the blur allows gives what it gives elsewhere.
#[test]
fn reduce_noise_reaches_no_farther_than_the_blur_at_the_last_coordinates() {
    let level = |x: i32, y: i32| [20.0, 60.0, 190.0][((x / 5 + y / 4) % 3) as usize] / 255.0;
    let sharpened = |x0: i32, y0: i32| {
        let area = Rect::new(x0, y0, x0 + 16, y0 + 16);
        let px: Vec<f32> = (0..256).flat_map(|i| [level(i % 16, i / 16), level(i % 16, i / 16), level(i % 16, i / 16), 1.0]).collect();
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U16, true));
        s.write_region(area, &px);
        crate::apply_in(&s, &params(100.0), area, area, None, area).read_region(area)
    };
    let last = 1_000_000 - 4;
    let elsewhere = sharpened(0, 0);
    assert_eq!(sharpened(last - 16, last - 16), elsewhere);
    assert_eq!(sharpened(-last, -last), elsewhere);
}

/// An amount above 0 that is 0 in the kernel sharpens nothing.
#[test]
fn an_amount_too_small_to_count_changes_nothing() {
    let area = Rect::new(0, 0, SIZE, SIZE);
    let s = edge(SampleType::F32, 60.0, 60.0);
    let least = FilterParams::SmartSharpen { amount: f32::from_bits(1), radius: 1.0, reduce_noise: 100.0 };
    assert_eq!(crate::apply_in(&s, &least, area, area, None, area).read_region(area), s.read_region(area));
}
