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

/// The whole picture, sharpened.
fn whole(s: &Surface, reduce_noise: f32) -> Vec<f32> {
    let area = Rect::new(0, 0, SIZE, SIZE);
    crate::apply_in(s, &params(reduce_noise), area, area, None, area).read_region(area)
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

/// A white pixel in the corner is no strong edge either, though the blur repeats it past the corner: all of the ring around it
/// is held back as much as the formula says for a weak edge, also the pixel across the corner.
#[test]
fn a_single_pixel_in_the_corner_is_no_strong_edge() {
    let s = picture(SampleType::U16, |x, y| if (x, y) == (0, 0) { 255.0 } else { 128.0 });
    let (none, full) = (whole(&s, 0.0), whole(&s, 100.0));
    let level = |levels: &[f32], x: i32, y: i32| levels[4 * (y * SIZE + x) as usize] * 255.0;
    for (x, y) in [(1, 0), (0, 1), (1, 1), (2, 0), (2, 1), (2, 2), (3, 0)] {
        let added = level(&none, x, y) - 128.0;
        // At Amount 200 the more of the difference is taken back the smaller it is.
        let taken = (-added.abs() / 255.0 / 2.0 * 40.0).exp();
        let held = (level(&none, x, y) - level(&full, x, y)) / added;
        assert!((held - taken).abs() < 0.03, "{x},{y}: {held} of {added} is taken back, a weak edge takes back {taken}");
    }
}

/// An edge that is strong is no weaker for reaching the border of the picture, or for lying near it.
#[test]
fn a_strong_edge_reaching_the_border_is_left_alone() {
    let (low, high) = (64.0, 192.0);
    let pictures = [
        ("through the picture", picture(SampleType::U16, |x, _| if x < EDGE { low } else { high })),
        ("near the left", picture(SampleType::U16, |x, _| if x < 2 { low } else { high })),
        ("near the top", picture(SampleType::U16, |_, y| if y < 2 { low } else { high })),
        ("near the bottom", picture(SampleType::U16, |_, y| if y < SIZE - 2 { low } else { high })),
        ("near the right", picture(SampleType::U16, |x, _| if x < SIZE - 2 { low } else { high })),
        ("one pixel from the left", picture(SampleType::U16, |x, _| if x < 1 { low } else { high })),
        ("one pixel from the top", picture(SampleType::U16, |_, y| if y < 1 { low } else { high })),
        ("one pixel from the bottom", picture(SampleType::U16, |_, y| if y < SIZE - 1 { low } else { high })),
        ("one pixel from the right", picture(SampleType::U16, |x, _| if x < SIZE - 1 { low } else { high })),
    ];
    for (name, s) in pictures {
        assert_eq!(whole(&s, 100.0), whole(&s, 0.0), "{name}");
    }
}

/// A picture of one, two or three lines has fewer pixels along an edge than an edge is judged from, and its strong edge is no
/// weaker for that.
#[test]
fn a_strong_edge_in_a_short_picture_is_left_alone() {
    for (lines, edge) in (1..=4).flat_map(|lines| [1, EDGE, SIZE - 1].map(|edge| (lines, edge))) {
        let area = Rect::new(0, 0, SIZE, lines);
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U16, true));
        let px: Vec<f32> = (0..SIZE * lines).flat_map(|i| [if i % SIZE < edge { 64.0 / 255.0 } else { 192.0 / 255.0 }; 3].into_iter().chain([1.0])).collect();
        s.write_region(area, &px);
        let sharpened = |noise: f32| crate::apply_in(&s, &params(noise), area, area, None, area).read_region(area);
        assert_eq!(sharpened(100.0), sharpened(0.0), "{lines} lines, edge at {edge}");
    }
}

/// Past a window that is all there is of the picture, the sharpening took zeros: Reduce Noise makes nothing of them either.
#[test]
fn nothing_is_made_of_a_window_past_its_pixels() {
    let window = Rect::new(0, 0, 3, 3);
    let src = crate::image::Image::new(window, 3);
    let src = crate::image::Image { data: vec![0.2; 27], ..src };
    let out = Rect::new(-1, 0, 3, 3);
    let ctx = crate::Ctx { bounds: window, mode: ColorMode::Rgb, alpha: false };
    let sharpened = |noise| crate::sharpen::smart(&src, out, &ctx, 200.0, 0.0, noise);
    let (none, held) = (sharpened(0.0), sharpened(100.0));
    assert!(none[..3].iter().all(|v| *v == 0.0), "{none:?}");
    assert_eq!(held, none);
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

/// The kernel, not the filter around it: an amount that is 0 once divided by 100 sharpens nothing, and nothing is taken back, which
/// would divide by it.
#[test]
fn the_kernel_with_an_amount_too_small_to_count_changes_nothing() {
    let area = Rect::new(10, 10, 20, 20);
    let src = crate::image::Image::read(&edge(SampleType::F32, 60.0, 60.0), Rect::new(0, 0, SIZE, SIZE));
    let ctx = crate::Ctx { bounds: area, mode: ColorMode::Rgb, alpha: true };
    let sharpened = |amount| crate::kernel(&FilterParams::SmartSharpen { amount, radius: 1.0, reduce_noise: 100.0 }, &src, area, &ctx);
    let least = sharpened(f32::from_bits(1));
    assert!(least.iter().all(|v| v.is_finite()));
    assert_eq!(least, src.crop(area));
}

/// A radius the blur takes can still need more for Reduce Noise than may be held: the filter gives no result then, and leaves what
/// it was given.
#[test]
fn reduce_noise_that_would_hold_too_much_gives_no_result() {
    use crate::sharpen::weak_edges::{Pixels, Settings, hold_back};
    let ctx = |area| crate::Ctx { bounds: area, mode: ColorMode::Rgb, alpha: true };
    let run = |area: Rect, radius: f32| {
        let (window, mut sharp) = (crate::image::Image::new(area, 4), vec![0.25; area.width() as usize * area.height() as usize * 4]);
        let held = hold_back(
            &mut sharp,
            &Pixels::Window(&window),
            area,
            &ctx(area),
            Settings { amount: 200.0, radius, noise: 100.0 },
            &photocraft_raster::Interrupt::NONE,
        );
        (held, sharp.iter().all(|v| *v == 0.25))
    };
    assert!(crate::sharpen::exact::valid_params(200.0, 15_000.0, 0.0));
    assert_eq!(run(Rect::new(0, 0, 2000, 1), 15_000.0), (false, true));
    assert!(run(Rect::new(0, 0, 2000, 1), 1.0).0);
}

/// A window that is read already gives what the layer does, whatever part of the area around a tile it has.
#[test]
fn a_window_read_already_is_no_different_from_the_layer() {
    use crate::image::Image;
    use crate::sharpen::weak_edges::{Pixels, Settings, hold_back};
    let extent = Rect::new(0, 0, SIZE, SIZE);
    let s = picture(SampleType::U16, |x, y| [20.0, 60.0, 190.0, 75.0][((x / 3 + y / 5) % 4) as usize]);
    let ctx = crate::Ctx { bounds: extent, mode: ColorMode::Rgb, alpha: true };
    let settings = Settings { amount: 200.0, radius: 1.0, noise: 100.0 };
    for out in [Rect::new(0, 0, 16, 16), Rect::new(20, 22, 31, 29), Rect::new(SIZE - 9, SIZE - 12, SIZE, SIZE)] {
        let sharp =
            crate::sharpen::smart_with(&Image::read_clamped(&s, out.inflate(4), extent), out, &ctx, 200.0, 1.0, &photocraft_raster::Interrupt::NONE).unwrap();
        let mut layer = sharp.clone();
        assert!(hold_back(&mut layer, &Pixels::Layer(&s, Some(extent), None), out, &ctx, settings, &photocraft_raster::Interrupt::NONE));
        for margin in [0, 1, 4, 9, 40] {
            // A window repeats the last pixels past the extent.
            let window = Image::read_clamped(&s, out.inflate(margin), extent);
            let mut windowed = sharp.clone();
            assert!(hold_back(&mut windowed, &Pixels::Layer(&s, Some(extent), Some(&window)), out, &ctx, settings, &photocraft_raster::Interrupt::NONE));
            assert_eq!(windowed, layer, "{out:?} with a window of {margin} around");
        }
    }
}
