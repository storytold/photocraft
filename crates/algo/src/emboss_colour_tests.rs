//! #29748: Emboss works on each colour channel on its own, so edges between colours keep colour and
//! flat areas are mid grey in every colour mode.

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
