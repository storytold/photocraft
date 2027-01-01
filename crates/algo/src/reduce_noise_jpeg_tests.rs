//! #31742: Remove JPEG Artifact in Reduce Noise weakens the borders of the 8 x 8 blocks and leaves edges and colours alone.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, apply_in, apply_tiled};

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 240, y1: 160 };
const WIDTH: usize = 240;
const HEIGHT: usize = 160;

const JPEG: FilterParams = FilterParams::ReduceNoise {
    strength: 0.0,
    preserve_details: 0.0,
    reduce_color_noise: 0.0,
    sharpen_details: 0.0,
    remove_jpeg_artifact: true,
    channels: crate::NoiseChannels::NONE,
};

fn surface(colour: impl Fn(i32, i32) -> [f32; 3]) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    for y in AREA.y0..AREA.y1 {
        for x in AREA.x0..AREA.x1 {
            s.write_pixel(x, y, &colour(x, y));
        }
    }
    s
}

fn run(s: &Surface) -> Surface {
    apply_in(s, &JPEG, AREA, AREA, None, AREA)
}

/// The value `of` each pixel in `area`, 0 to 255.
fn values(s: &Surface, area: Rect, of: impl Fn(&[f32; 3]) -> f32) -> Vec<f32> {
    s.read_region(area).as_chunks::<3>().0.iter().map(|px| of(px) * 255.0).collect()
}

fn brightness(px: &[f32; 3]) -> f32 {
    0.299 * px[0] + 0.587 * px[1] + 0.114 * px[2]
}

fn mean(v: &[f32]) -> f32 {
    v.iter().sum::<f32>() / v.len() as f32
}

fn deviation(v: &[f32]) -> f32 {
    let middle = mean(v);
    mean(&v.iter().map(|v| (v - middle).powi(2)).collect::<Vec<_>>()).sqrt()
}

/// The measured picture: dark (30) beside light (220) beside gray, with 10 % Gaussian noise in each channel. The edge at
/// x = 84 lies inside a block.
fn noisy_edge() -> Surface {
    let mut seed = 7u64;
    let mut uniform = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 33) as f32 + 0.5) / 2f32.powi(31)
    };
    let noise: Vec<f32> = (0..WIDTH * HEIGHT * 3).map(|_| 25.5 * (-2.0 * uniform().ln()).sqrt() * (std::f32::consts::TAU * uniform()).cos()).collect();
    surface(|x, y| {
        let level = if x < 84 {
            30.0
        } else if x < 164 {
            220.0
        } else {
            128.0
        };
        let at = (y as usize * WIDTH + x as usize) * 3;
        [0, 1, 2].map(|c| ((level + noise[at + c]) / 255.0).clamp(0.0, 1.0))
    })
}

#[test]
fn an_edge_inside_a_block_and_the_colour_noise_stay() {
    let before = noisy_edge();
    let after = run(&before);
    for x in [83, 84] {
        // Also where the border of a block crosses the edge.
        for rows in [(0..160).collect::<Vec<i32>>(), (8..152).filter(|y| matches!(y % 8, 0 | 7)).collect()] {
            let column = |s: &Surface| mean(&rows.iter().flat_map(|y| values(s, Rect::new(x, *y, x + 1, y + 1), brightness)).collect::<Vec<_>>());
            assert!((column(&after) - column(&before)).abs() < 2.0, "column {x} goes from {} to {}", column(&before), column(&after));
        }
    }
    let gray = Rect::new(176, 8, 232, 152);
    let noise = deviation(&values(&after, gray, brightness));
    assert!((noise - 15.7).abs() < 1.5, "the noise falls from 17.5 to {noise}, not 15.7");
    for difference in [|px: &[f32; 3]| px[0] - px[1], |px: &[f32; 3]| px[2] - px[1]] {
        let [was, is] = [&before, &after].map(|s| deviation(&values(s, gray, difference)));
        assert!((was - is).abs() < 0.2, "the colour noise goes from {was} to {is}");
    }
}

/// Smooth waves with a round and a straight edge, 0 to 255.
fn photo(x: i32, y: i32) -> f32 {
    let (fx, fy) = (x as f32, y as f32);
    let waves = 128.0 + 45.0 * (fx / 37.0 + fy / 53.0).sin() + 25.0 * (fy / 23.0 - fx / 71.0).sin();
    let disc = if (x - 150).pow(2) + (y - 70).pow(2) < 1600 { 50.0 } else { 0.0 };
    waves + disc - if y > 100 && x < 90 { 45.0 } else { 0.0 }
}

/// What a strong compression in blocks of 8 x 8 pixels leaves of the photo: the cosine transform of each block, rounded to
/// coarse steps.
fn compressed_photo() -> Vec<f32> {
    let wave = |u: usize, x: usize| {
        let scale = if u == 0 { 0.125f32 } else { 0.25 }.sqrt();
        scale * ((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI / 16.0).cos()
    };
    let cells = || (0..64).map(|i| (i % 8, i / 8));
    let mut out = vec![0.0; WIDTH * HEIGHT];
    for block in 0..(WIDTH / 8) * (HEIGHT / 8) {
        let (left, top) = (block % (WIDTH / 8) * 8, block / (WIDTH / 8) * 8);
        let waves: Vec<f32> = cells()
            .map(|(u, v)| {
                let amount: f32 = cells().map(|(x, y)| (photo((left + x) as i32, (top + y) as i32) - 128.0) * wave(u, x) * wave(v, y)).sum();
                let step = 45.0 * (1.0 + 0.35 * (u + v) as f32);
                (amount / step).round() * step
            })
            .collect();
        for (x, y) in cells() {
            let value: f32 = cells().zip(&waves).map(|((u, v), amount)| amount * wave(u, x) * wave(v, y)).sum();
            out[(top + y) * WIDTH + left + x] = (value + 128.0).clamp(0.0, 255.0).round();
        }
    }
    out
}

/// How much larger the steps between two blocks are than those inside of them.
fn blockiness(picture: &[f32]) -> f32 {
    let (mut between, mut inside) = (Vec::new(), Vec::new());
    for y in 0..HEIGHT - 1 {
        for x in 0..WIDTH - 1 {
            let at = y * WIDTH + x;
            for (place, next) in [(x, at + 1), (y, at + WIDTH)] {
                if place % 8 == 7 { &mut between } else { &mut inside }.push((picture[next] - picture[at]).abs());
            }
        }
    }
    mean(&between) - mean(&inside)
}

#[test]
fn the_blocks_of_a_compressed_picture_get_weaker() {
    let blocks = compressed_photo();
    let out = values(&run(&surface(|x, y| [blocks[y as usize * WIDTH + x as usize] / 255.0; 3])), AREA, brightness);
    let (was, is) = (blockiness(&blocks), blockiness(&out));
    assert!(was > 3.0 && is < was / 4.0, "the steps between blocks go from {was} to {is}");
    let error =
        |picture: &[f32]| mean(&picture.iter().enumerate().map(|(at, v)| (v - photo((at % WIDTH) as i32, (at / WIDTH) as i32)).powi(2)).collect::<Vec<_>>());
    assert!(error(&out) < error(&blocks) * 0.9, "it comes closer to the picture before: {} to {}", error(&blocks), error(&out));
}

#[test]
fn an_edge_and_a_ramp_across_the_border_of_a_block_stay() {
    // A sharp edge between two blocks, and light that grows evenly over them.
    let before = surface(|x, y| if y < 80 { [if x < 88 { 30.0 } else { 220.0 } / 255.0; 3] } else { [(x as f32 / 255.0).min(1.0); 3] });
    let (was, is) = (values(&before, AREA, brightness), values(&run(&before), AREA, brightness));
    for (at, (was, is)) in was.iter().zip(&is).enumerate().filter(|(at, _)| !(76..84).contains(&(at / WIDTH))) {
        assert!((was - is).abs() < 1.1, "({}, {}): {was} becomes {is}", at % WIDTH, at / WIDTH);
    }
}

#[test]
fn an_edge_beside_the_border_of_a_block_gets_no_halo() {
    for turned in [false, true] {
        for edge in 86..=90 {
            let before = surface(|x, y| [if (if turned { y } else { x }) < edge { 100.0 } else { 124.0 } / 255.0; 3]);
            let after = run(&before);
            let column = |s: &Surface| {
                let line = if turned { Rect::new(100, 60, 101, 120) } else { Rect::new(60, 77, 120, 78) };
                values(s, line, brightness)
            };
            for (at, (was, is)) in column(&before).iter().zip(column(&after)).enumerate() {
                assert!((99.5..124.5).contains(&is), "edge at {edge}, turned {turned}: {was} becomes {is} at {}", at + 60);
                let beside = (at as i32 + 60 - edge).unsigned_abs() <= 1;
                assert!(beside || (was - is).abs() < 0.6, "edge at {edge}, turned {turned}: {was} becomes {is} at {}", at + 60);
            }
        }
    }
}

#[test]
fn a_small_step_on_the_border_of_a_block_does_not_spread_past_an_edge_beside_it() {
    // 130 up to x = 86, 100 at 87 and 112 from the border of a block at 88 on: the edge between 86 and 87 stops the spreading.
    for turned in [false, true] {
        let level = |at: i32| match at {
            ..87 => 130.0,
            87 => 100.0,
            _ => 112.0,
        };
        let before = surface(|x, y| [level(if turned { y } else { x }) / 255.0; 3]);
        let after = run(&before);
        for at in 84..=86 {
            let (x, y) = if turned { (100, at) } else { (at, 77) };
            let is = values(&after, Rect::new(x, y, x + 1, y + 1), brightness)[0];
            assert!((is - 130.0).abs() < 0.5, "turned {turned}: 130 becomes {is} at {at}");
        }
    }
}

#[test]
fn a_soft_edge_on_the_border_of_a_block_gets_no_softer() {
    // The levels at x = 85 to 90, with the border of a block in the middle, and flat on either side.
    for levels in [[30.0, 37.0, 61.0, 99.0, 123.0, 130.0], [32.0, 32.0, 74.0, 126.0, 168.0, 168.0]] {
        for turned in [false, true] {
            let level = |at: i32| levels[(at - 85).clamp(0, 5) as usize];
            let before = surface(|x, y| [level(if turned { y } else { x }) / 255.0; 3]);
            let step = |s: &Surface| {
                let [a, b] = [87, 88].map(|at| {
                    let (x, y) = if turned { (100, at) } else { (at, 77) };
                    values(s, Rect::new(x, y, x + 1, y + 1), brightness)[0]
                });
                b - a
            };
            let (was, is) = (step(&before), step(&run(&before)));
            assert!(is > was - 0.5, "turned {turned}: the step of {was} becomes {is}");
        }
    }
}

#[test]
fn an_edge_of_24_levels_or_more_on_the_border_of_a_block_stays() {
    // Flat on either side of the border at 88, rising and falling, from just 24 levels on.
    for (low, high) in [(100.0, 124.0), (124.0, 100.0), (100.0, 144.0), (144.0, 100.0)] {
        for turned in [false, true] {
            let before = surface(|x, y| [if (if turned { y } else { x }) < 88 { low } else { high } / 255.0; 3]);
            let (was, is) = (values(&before, AREA, brightness), values(&run(&before), AREA, brightness));
            for (at, (was, is)) in was.iter().zip(&is).enumerate() {
                assert!((was - is).abs() < 0.5, "turned {turned}, ({}, {}): {was} becomes {is}", at % WIDTH, at / WIDTH);
            }
        }
    }
}

#[test]
fn the_blocks_are_counted_from_the_corner_of_the_document() {
    let before = noisy_edge();
    let tiled = |tile: i32| apply_tiled(&before, &JPEG, AREA, AREA, None, tile, Some(AREA)).read_region(AREA);
    assert!(tiled(37) == tiled(256), "the size of the tiles does not show");
}
