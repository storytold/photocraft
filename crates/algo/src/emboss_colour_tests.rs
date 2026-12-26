//! #29748: Emboss works on each colour channel on its own, so edges between colours keep colour and
//! flat areas are mid grey in every colour mode. Grey pictures and 32 bits keep their values.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba};

use crate::{FilterParams, apply_in};

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 40, y1: 12 };
const MIDDLE: i32 = 20;
const MODES: [ColorMode; 4] = [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab];

/// `left` and `right` of the middle, embossed at `angle` with height 2.
fn edge(format: PixelFormat, left: [f32; 4], right: [f32; 4], angle: f32) -> Surface {
    let mut s = Surface::new(format);
    s.fill_rect(AREA, &from_rgba(&format, right));
    s.fill_rect(Rect::new(0, 0, MIDDLE, 12), &from_rgba(&format, left));
    apply_in(&s, &FilterParams::Emboss { angle, height: 2.0, amount: 100.0 }, AREA, AREA, None, AREA)
}

fn grey(v: f32) -> [f32; 4] {
    [v, v, v, 1.0]
}

fn level(v: f32) -> i32 {
    (v * 255.0).round() as i32
}

#[test]
fn an_edge_between_two_colours_keeps_colour() {
    let (left, orange) = (grey(128.0 / 255.0), [1.0, 128.0 / 255.0, 0.0, 1.0]);
    for sample in [SampleType::U8, SampleType::U16] {
        for (angle, sign) in [(0.0, 1), (180.0, -1)] {
            let out = edge(PixelFormat::new(ColorMode::Rgb, sample, true), left, orange, angle);
            for x in [MIDDLE - 1, MIDDLE] {
                let [r, g, b] = [0, 1, 2].map(|c| level(out.pixel(x, 6)[c]));
                assert!((r - 128) * sign > 0 && g == 128 && (b - 128) * sign < 0, "{sample:?}, angle {angle} at {x}: {r},{g},{b}");
            }
            for x in [5, 35] {
                assert_eq!(out.pixel(x, 6)[..3].iter().map(|v| level(*v)).collect::<Vec<_>>(), [128; 3], "away from the edge");
            }
        }
    }
}

#[test]
fn a_flat_area_is_neutral_in_every_mode() {
    for sample in [SampleType::U8, SampleType::U16] {
        for color in [grey(0.0), grey(1.0), [0.8, 0.2, 0.4, 1.0]] {
            for mode in MODES {
                let out = edge(PixelFormat::new(mode, sample, true), color, color, 135.0).pixel(9, 6);
                let what = format!("{mode:?} {sample:?} {color:?}: {out:?}");
                assert_eq!(level(out[out.len() - 1]), 255, "alpha of {what}");
                for (c, v) in out[..out.len() - 1].iter().enumerate() {
                    if mode == ColorMode::Lab && c > 0 {
                        assert!((v * 255.0 - 128.0).abs() < 0.01, "a and b are neutral: {what}");
                    } else {
                        assert!((v - 0.5).abs() < 0.005, "{what}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_grey_shape_on_an_empty_lab_layer_stays_grey() {
    for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
        for angle in [0.0, 180.0] {
            let format = PixelFormat::new(ColorMode::Lab, sample, true);
            let mut s = Surface::new(format);
            let shape = Rect::new(10, 3, 30, 9);
            s.fill_rect(shape, &from_rgba(&format, grey(0.6)));
            let out = apply_in(&s, &FilterParams::Emboss { angle, height: 2.0, amount: 100.0 }, AREA, AREA, None, AREA);
            let flat = out.pixel(20, 6);
            for x in shape.x0..shape.x1 {
                let p = out.pixel(x, 6);
                assert!((1..3).all(|c| (p[c] - flat[c]).abs() < 1e-3), "{sample:?}, angle {angle} at {x}: {p:?}, in the middle {flat:?}");
            }
            assert_ne!(out.pixel(shape.x0, 6)[0], flat[0], "the outline is still a relief");
        }
    }
}

#[test]
fn a_flat_area_in_32_bits_keeps_the_grey_converted_from_rgb() {
    for mode in MODES {
        let format = PixelFormat::new(mode, SampleType::F32, true);
        let color = [0.8, 0.2, 0.4, 0.6];
        let out = edge(format, color, color, 135.0).pixel(9, 6);
        for (got, want) in out.iter().zip(from_rgba(&format, [0.5, 0.5, 0.5, color[3]])) {
            assert!((got - want).abs() < 1e-6, "{mode:?}: {out:?}");
        }
    }
}

/// Half way in the flat area and as far from it as the step is high, up to the rounding to whole levels. 16 bits show an
/// offset that 8 bits round away.
#[test]
fn a_step_between_greys_moves_the_level_by_as_much() {
    for mode in [ColorMode::Grayscale, ColorMode::Rgb] {
        for (left, right) in [(32768.0, 32767.0), (25000.0, 30000.0)] {
            let out = edge(PixelFormat::new(mode, SampleType::U16, true), grey(left / 65535.0), grey(right / 65535.0), 0.0);
            for (x, moved) in [(5, 0.0), (MIDDLE, right - left)] {
                let level = out.pixel(x, 6)[0] * 65535.0;
                assert!((level - 65535.0 / 2.0 - moved).abs() < 1.5, "{mode:?}, {left} to {right} at {x}: {level}");
            }
        }
    }
}

#[test]
fn a_black_to_white_edge_is_white_and_stays_grey() {
    for mode in MODES {
        let out = edge(PixelFormat::new(mode, SampleType::U8, true), grey(0.0), grey(1.0), 0.0).pixel(MIDDLE, 6);
        match mode {
            ColorMode::Cmyk => assert_eq!(out[..4], [0.0; 4], "no ink"),
            ColorMode::Lab => assert!(out[0] == 1.0 && level(out[1]) == 128 && level(out[2]) == 128, "{out:?}"),
            _ => assert!(out.iter().all(|v| *v == 1.0), "{mode:?}: {out:?}"),
        }
    }
    let grey_edge = |mode| edge(PixelFormat::new(mode, SampleType::U8, true), grey(100.0 / 255.0), grey(120.0 / 255.0), 0.0);
    let (rgb, gray) = (grey_edge(ColorMode::Rgb), grey_edge(ColorMode::Grayscale));
    for x in 0..AREA.x1 {
        let p = rgb.pixel(x, 6);
        assert!(p[0] == p[1] && p[1] == p[2] && p[0] == gray.pixel(x, 6)[0], "at {x}: {p:?}");
    }
}
