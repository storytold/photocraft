//! #30723: between 200 and 300 % a lens flare floods the picture as strongly as the reference application's.
//! The means below were measured there on the picture of `flare`.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, LensType, apply};

/// The measured picture: 300 x 200 px of black, with the flare at (90, 60). Its pixels as 8-bit levels.
fn flare(lens: LensType, brightness: f32) -> Vec<[f32; 3]> {
    flare_at(0.3, lens, brightness)
}

fn flare_at(center: f32, lens: LensType, brightness: f32) -> Vec<[f32; 3]> {
    let area = Rect::new(0, 0, 300, 200);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    s.fill_rect(area, &[0.0; 3]);
    let lit = apply(&s, &FilterParams::LensFlare { brightness, center_x: center, center_y: center, lens }, area, area, None);
    lit.read_region(area).as_chunks::<3>().0.iter().map(|px| px.map(|v| (v * 255.0).round())).collect()
}

fn mean(picture: &[[f32; 3]]) -> f64 {
    picture.iter().flatten().map(|v| f64::from(*v)).sum::<f64>() / (picture.len() * 3) as f64
}

#[test]
fn a_flare_at_230_percent_is_as_bright_as_measured() {
    let picture = flare(LensType::Zoom, 230.0);
    assert!((mean(&picture) - 232.62).abs() < 5.0, "mean {}", mean(&picture));
    let white = picture.iter().filter(|px| **px == [255.0; 3]).count();
    assert!((38_000..45_000).contains(&white), "{white} white pixels, not 41241");
    let far = picture[150 * 300 + 250];
    assert!(far.iter().zip([185.0, 159.0, 172.0]).all(|(got, want)| (got - want).abs() < 8.0), "{far:?} at (250, 150)");
}

/// The other lenses in the same picture: two flood like the Zoom lens, the Movie Prime lens brightens evenly.
#[test]
fn the_other_lenses_are_as_bright_as_measured_between_200_and_300_percent() {
    let measured = [
        (LensType::Prime35, [(215.0, 213.32), (230.0, 232.90), (250.0, 248.83), (275.0, 254.85)]),
        (LensType::Prime105, [(215.0, 250.26), (230.0, 254.60), (250.0, 255.0), (275.0, 255.0)]),
        (LensType::MoviePrime, [(215.0, 77.89), (230.0, 94.81), (250.0, 119.27), (275.0, 149.97)]),
    ];
    for (lens, means) in measured {
        for (brightness, want) in means {
            let got = mean(&flare(lens, brightness));
            assert!((got - want).abs() < 2.5, "{lens:?} at {brightness} %: {got}, not {want}");
        }
    }
}

/// The rays of the level at 150 % only measure how the light grows, so they must not come out as dark lines.
#[test]
fn no_dark_line_follows_the_150_percent_ray_at_230_percent() {
    let picture = flare(LensType::Zoom, 230.0);
    // The 16.41 degree ray of the 150 % level, from the flare at (90, 60) in units of 300 / 800 px.
    let (sin, cos) = 16.41f32.to_radians().sin_cos();
    let mut worst = 0.0f32;
    // From 400 to 445 units out, where the picture around the ray is smooth.
    for units in (400..445).step_by(3) {
        let r = units as f32 * 0.375;
        let (x, y) = (90.0 + r * cos, 60.0 + r * sin);
        let at = |across: f32| picture[(y - across * cos).floor() as usize * 300 + (x + across * sin).floor() as usize];
        let (a, b) = (at(3.0), at(-3.0));
        for k in 0..3 {
            // The ray is drawn without antialiasing; its pixel may be either side of the point on its line.
            let on = at(-1.0)[k].min(at(0.0)[k]).min(at(1.0)[k]);
            // A white pixel on the line cannot show it; white neighbours still show a darker one.
            if on < 255.0 {
                worst = worst.max((a[k] + b[k]) / 2.0 - on);
            }
        }
    }
    assert!(worst < 4.0, "a dark line {worst} levels below its neighbours");
}

#[test]
fn the_measured_levels_stay() {
    for (brightness, want) in [(100.0, 16.81), (130.0, 41.98), (200.0, 184.85), (300.0, 255.0)] {
        let got = mean(&flare(LensType::Zoom, brightness));
        assert!((got - want).abs() < 1.5, "{brightness} %: {got}, not {want}");
    }
}

#[test]
fn every_lens_gets_brighter_up_to_300_percent() {
    for lens in [LensType::Zoom, LensType::Prime35, LensType::Prime105, LensType::MoviePrime] {
        for center in [0.3, 0.5] {
            let means: Vec<f64> = [200, 220, 240, 260, 280, 290, 297, 300].iter().map(|&at| mean(&flare_at(center, lens, at as f32))).collect();
            // Where nearly everything is white, single pixels go between 254 and 255.
            assert!(means.windows(2).all(|pair| pair[0] <= pair[1] + 0.01), "{lens:?} at {center}: {means:?}");
        }
    }
}
