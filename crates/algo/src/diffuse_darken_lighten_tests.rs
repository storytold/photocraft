//! Darken Only and Lighten Only of Diffuse combine a pixel with one random neighbour channel by
//! channel, alpha included (#29464).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{DiffuseMode, FilterParams, apply_in};

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 60, y1: 100 };
const GREY: [u8; 4] = [128, 128, 128, 255];
const BLUE: [u8; 4] = [0, 128, 255, 255];
const ORANGE: [u8; 4] = [255, 128, 0, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
/// A mode with the value it picks of two.
type Mode = (DiffuseMode, fn(u8, u8) -> u8);
const BOTH: [Mode; 2] = [(DiffuseMode::DarkenOnly, u8::min), (DiffuseMode::LightenOnly, u8::max)];

fn unit(c: [u8; 4]) -> [f32; 4] {
    c.map(|v| f32::from(v) / 255.0)
}

fn at(s: &Surface, x: i32, y: i32) -> [u8; 4] {
    s.rgba(x, y).map(|v| (v * 255.0).round() as u8)
}

fn diffuse(s: &Surface, mode: DiffuseMode) -> Surface {
    apply_in(s, &FilterParams::Diffuse { mode, seed: 7 }, AREA, AREA, None, AREA)
}

fn pixels(r: Rect) -> impl Iterator<Item = (i32, i32)> {
    (r.y0..r.y1).flat_map(move |y| (r.x0..r.x1).map(move |x| (x, y)))
}

/// The pixel and its neighbours at most 1 px away, inside the image.
fn near(s: &Surface, x: i32, y: i32) -> impl Iterator<Item = [u8; 4]> {
    pixels(Rect::new(x - 1, y - 1, x + 2, y + 2)).map(move |(x, y)| at(s, x.clamp(AREA.x0, AREA.x1 - 1), y.clamp(AREA.y0, AREA.y1 - 1)))
}

#[test]
fn every_channel_takes_the_extreme_of_the_pixel_and_one_neighbour() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(AREA, &unit(GREY));
    s.fill_rect(Rect::new(30, 0, 60, 100), &unit(ORANGE));
    for ((mode, extreme), mixed) in BOTH.into_iter().zip([[128, 128, 0, 255], [255, 128, 128, 255]]) {
        let out = diffuse(&s, mode);
        for (x, y) in pixels(AREA) {
            let (own, got) = (at(&s, x, y), at(&out, x, y));
            assert!(near(&s, x, y).any(|nb| got == std::array::from_fn(|c| extreme(own[c], nb[c]))), "{mode:?} at {x},{y}: {got:?}");
        }
        assert!(pixels(AREA).any(|(x, y)| at(&out, x, y) == mixed), "{mode:?} mixes the two colours along their border");
    }
}

/// All channels take the same neighbour: one of three stripes never gets its red from one side and its blue from the other.
#[test]
fn the_channels_share_the_neighbour() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    for (x, colour) in (0..AREA.x1).map(|x| (x, [ORANGE, GREY, BLUE][x as usize % 3])) {
        s.fill_rect(Rect::new(x, AREA.y0, x + 1, AREA.y1), &unit(colour));
    }
    for ((mode, extreme), torn) in BOTH.into_iter().zip([[0, 128, 0, 255], [255, 128, 255, 255]]) {
        let out = diffuse(&s, mode);
        let grey: Vec<[u8; 4]> = pixels(AREA).filter(|(x, _)| x % 3 == 1).map(|(x, y)| at(&out, x, y)).collect();
        assert!(!grey.contains(&torn), "{mode:?}");
        for side in [ORANGE, BLUE] {
            assert!(grey.contains(&std::array::from_fn(|c| extreme(GREY[c], side[c]))), "{mode:?} mixes in {side:?} too");
        }
    }
}

#[test]
fn an_opaque_shape_shrinks_or_grows_and_keeps_its_colour() {
    // Another colour is stored in the transparent pixels, which must not show.
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(AREA, &unit([0, 255, 0, 0]));
    let square = Rect::new(14, 34, 46, 66);
    s.fill_rect(square, &unit(RED));
    let opaque = |s: &Surface| pixels(AREA).filter(|&(x, y)| at(s, x, y)[3] == 255).count();
    for (mode, _) in BOTH {
        let out = diffuse(&s, mode);
        for (x, y) in pixels(AREA) {
            let got = at(&out, x, y);
            assert!(got == RED || got[3] == 0, "{mode:?} at {x},{y}: {got:?}");
            // Also where the pixel turns transparent: a transparency lock puts the old alpha back over the colour.
            if square.contains(x, y) {
                assert_eq!(got[..3], RED[..3], "{mode:?} at {x},{y} keeps its colour");
            }
        }
        assert_eq!(opaque(&out) < opaque(&s), mode == DiffuseMode::DarkenOnly, "{mode:?}");
        assert_ne!(opaque(&out), opaque(&s), "{mode:?}");
    }
}

/// Not measured: a partly transparent pixel, or one beside it, still takes the whole neighbour or stays.
#[test]
fn partly_transparent_pixels_still_take_a_whole_neighbour() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    let colours = [[255, 0, 0, 128], BLUE, [0, 0, 255, 100]];
    for x in 0..AREA.x1 {
        s.fill_rect(Rect::new(x, AREA.y0, x + 1, AREA.y1), &unit(colours[x as usize % 3]));
    }
    for (mode, _) in BOTH {
        let out = diffuse(&s, mode);
        assert!(pixels(AREA).all(|(x, y)| colours.contains(&at(&out, x, y))), "{mode:?}: no mixed colours");
        assert!(pixels(AREA).any(|(x, y)| at(&out, x, y) != at(&s, x, y)), "{mode:?}: pixels moved");
    }
}

#[test]
fn other_modes_still_take_a_whole_neighbour() {
    for mode in [ColorMode::Cmyk, ColorMode::Lab, ColorMode::Multichannel] {
        let format = PixelFormat::new(mode, SampleType::U8, false);
        let mut s = Surface::new(format);
        let (left, right) = ([0.2, 0.8, 0.6, 0.4], [0.8, 0.2, 0.4, 0.6]);
        s.fill_rect(AREA, &left[..format.channels()]);
        s.fill_rect(Rect::new(30, 0, 60, 100), &right[..format.channels()]);
        let sides = [s.pixel(0, 0), s.pixel(59, 0)];
        for (extreme, _) in BOTH {
            let out = diffuse(&s, extreme);
            assert!(pixels(AREA).all(|(x, y)| sides.contains(&out.pixel(x, y))), "{mode:?} {extreme:?}: no mixed colours");
            assert!(pixels(AREA).any(|(x, y)| out.pixel(x, y) != s.pixel(x, y)), "{mode:?} {extreme:?}: pixels moved");
        }
    }
}
