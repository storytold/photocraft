//! #30868, #30869, #30870, #30871, #30873: Mezzotint's grain is one amount for all channels of a pixel, as strong and as
//! coarse as measured for each type.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, MezzotintType as Type, apply};

const W: usize = 400;
const H: usize = 250;
const AREA: Rect = Rect { x0: 0, y0: 0, x1: W as i32, y1: H as i32 };
const TYPES: [Type; 10] = [
    Type::FineDots,
    Type::MediumDots,
    Type::GrainyDots,
    Type::CoarseDots,
    Type::ShortLines,
    Type::MediumLines,
    Type::LongLines,
    Type::ShortStrokes,
    Type::MediumStrokes,
    Type::LongStrokes,
];

/// A layer of one colour after Mezzotint, pixel by pixel.
fn flat(mode: ColorMode, colour: &[f32], kind: Type) -> Vec<Vec<f32>> {
    let format = PixelFormat::new(mode, SampleType::F32, true);
    let mut layer = Surface::new(format);
    layer.fill_rect(AREA, colour);
    let out = apply(&layer, &FilterParams::Mezzotint { kind, seed: 5 }, AREA, AREA, None);
    out.read_region(AREA).chunks_exact(format.channels()).map(<[f32]>::to_vec).collect()
}

/// Which pixels of a flat grey turn white.
fn white(grey: f32, kind: Type) -> Vec<bool> {
    flat(ColorMode::Grayscale, &[grey, 1.0], kind).iter().map(|px| px[0] == 1.0).collect()
}

fn share(pixels: &[bool]) -> f32 {
    pixels.iter().filter(|w| **w).count() as f32 / pixels.len() as f32
}

/// The mean run of white pixels across or down.
fn run(pixels: &[bool], down: bool) -> f32 {
    let at = |i: usize| if down { pixels[i / H + i % H * W] } else { pixels[i] };
    let line = if down { H } else { W };
    let starts = (0..pixels.len()).filter(|&i| at(i) && (i % line == 0 || !at(i - 1))).count();
    pixels.iter().filter(|w| **w).count() as f32 / starts as f32
}

#[test]
fn all_channels_of_a_pixel_share_the_grain() {
    let orange = [[1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [1.0, 1.0, 1.0], [0.0, 0.0, 0.0]];
    for kind in TYPES {
        let grey = flat(ColorMode::Rgb, &[0.5, 0.5, 0.5, 0.4], kind);
        assert!(grey.iter().all(|px| px[..3] == [0.0; 3] || px[..3] == [1.0; 3]), "{kind:?}: grey stays black and white");
        assert!(grey.iter().all(|px| px[3] == 0.4), "{kind:?}: alpha");
        let coloured = flat(ColorMode::Rgb, &[1.0, 128.0 / 255.0, 0.0, 1.0], kind);
        assert!(coloured.iter().all(|px| orange.iter().any(|c| px[..3] == *c)), "{kind:?}: no colours beside the four of orange");
        // Inks, and L, a and b, are compared with one amount too.
        for mode in [ColorMode::Cmyk, ColorMode::Lab] {
            let values = [0.5, 0.5, 0.5, 0.5, 1.0];
            let same = flat(mode, &values[5 - PixelFormat::new(mode, SampleType::F32, true).channels()..], kind);
            assert!(same.iter().all(|px| px[..px.len() - 1].iter().all(|v| *v == px[0] && (*v == 0.0 || *v == 1.0))), "{kind:?}, {mode:?}");
            let both = same.iter().any(|px| px[0] == 0.0) && same.iter().any(|px| px[0] == 1.0);
            assert!(both, "{kind:?}, {mode:?}");
        }
    }
}

#[test]
fn each_type_flips_as_much_black_and_white_as_measured() {
    // The shares of black that turns white and of white that turns black.
    let measured =
        [(0.17, 0.17), (0.06, 0.05), (0.1, 0.11), (0.1, 0.09), (0.05, 0.02), (0.002, 0.013), (0.0, 0.0), (0.005, 0.007), (0.05, 0.02), (0.012, 0.004)];
    let share_of = |grey: f32, kind: Type| share(&white(grey, kind));
    for (kind, (black, lost)) in TYPES.into_iter().zip(measured) {
        let (from_black, from_white) = (share_of(0.0, kind), 1.0 - share_of(1.0, kind));
        assert!((from_black - black).abs() < 0.025 && (from_white - lost).abs() < 0.025, "{kind:?}: {from_black} and {from_white}");
        let middle = share_of(128.0 / 255.0, kind) * 255.0;
        assert!((118.0..=148.0).contains(&middle), "{kind:?}: grey 128 keeps a mean of {middle}");
    }
    let ramps =
        [(Type::FineDots, [0.19, 0.23, 0.30, 0.39, 0.47, 0.64, 0.69, 0.73, 0.80]), (Type::LongLines, [0.0, 0.01, 0.02, 0.11, 0.52, 0.89, 0.99, 1.0, 1.0])];
    for (kind, bands) in ramps {
        for (band, want) in (0..).zip(bands) {
            let got = share_of((band as f32 + 0.5) / 9.0, kind);
            assert!((got - want).abs() < 0.06, "{kind:?}, band {band}: {got}, not {want}");
        }
    }
}

#[test]
fn the_grain_is_as_coarse_as_measured() {
    // The mean run of white in grey 128, across and down.
    let measured = [(2.1, 2.1), (2.4, 2.5), (3.5, 3.6), (3.9, 4.3), (8.0, 2.0), (10.1, 2.0), (13.1, 1.7), (6.0, 3.0), (10.7, 3.0), (17.2, 3.3)];
    for (kind, (across, down)) in TYPES.into_iter().zip(measured) {
        let pixels = white(128.0 / 255.0, kind);
        let (got_across, got_down) = (run(&pixels, false), run(&pixels, true));
        assert!((got_across / across - 1.0).abs() < 0.15 && (got_down / down - 1.0).abs() < 0.2, "{kind:?}: {got_across} across, {got_down} down");
    }
}

/// The old dots were squares of 2 or 3 px on a grid, so their edges stood at every second or third column.
#[test]
fn dots_have_no_grid() {
    for kind in &TYPES[..4] {
        let pixels = white(128.0 / 255.0, *kind);
        for cell in [2, 3] {
            let edges = |phase: usize| {
                let columns: Vec<bool> = (0..pixels.len()).filter(|i| i % W != 0 && i % W % cell == phase).map(|i| pixels[i] != pixels[i - 1]).collect();
                share(&columns)
            };
            let shares: Vec<f32> = (0..cell).map(edges).collect();
            assert!(shares.iter().all(|s| (s / shares[0] - 1.0).abs() < 0.1), "{kind:?}, every {cell} px: {shares:?}");
        }
    }
}
