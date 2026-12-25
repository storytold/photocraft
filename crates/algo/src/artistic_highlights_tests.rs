//! #28520: Highlight Area and Intensity of Film Grain and Smudge Stick.

use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::GalleryFilter::{FilmGrain, SmudgeStick};
use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const AREA: Rect = Rect::new(0, 0, 64, 64);

/// The average of an area of one colour (0 to 255) with a Highlight Area and an Intensity.
fn average(filter: GalleryFilter, color: [u8; 3], area: f32, intensity: f32) -> [f32; 3] {
    let mut s = Surface::new(PixelFormat::RGBA8);
    let [r, g, b] = color.map(|v| f32::from(v) / 255.0);
    s.fill_rect(AREA, &[r, g, b, 1.0]);
    let mut e = GalleryEffect::new(filter);
    e.set("highlightArea", area);
    e.set("intensity", intensity);
    let out = apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, AREA, AREA, None, 64, Some(AREA)).read_region(AREA);
    let mut sum = [0.0; 3];
    for p in out.as_chunks::<4>().0 {
        sum = std::array::from_fn(|c| sum[c] + p[c]);
    }
    sum.map(|v| v / (64.0 * 64.0) * 255.0)
}

/// Dark tones of Smudge Stick miss the fine streaks of #28501, which lift them by up to 8.
#[test]
fn tones_get_the_measured_highlights() {
    for (filter, tolerance, rows) in [
        (
            FilmGrain,
            3.0,
            [
                (32, [52.0, 51.0, 107.0]),
                (64, [77.0, 78.0, 189.0]),
                (128, [128.0, 126.0, 255.0]),
                (192, [178.0, 179.0, 255.0]),
                (208, [227.0, 192.0, 255.0]),
                (224, [255.0, 203.0, 255.0]),
                (255, [255.0, 229.0, 255.0]),
            ],
        ),
        (
            SmudgeStick,
            9.0,
            [
                (32, [34.0, 30.0, 87.0]),
                (64, [59.0, 58.0, 171.0]),
                (128, [107.0, 109.0, 255.0]),
                (192, [162.0, 160.0, 255.0]),
                (208, [207.0, 172.0, 255.0]),
                (224, [255.0, 185.0, 255.0]),
                (255, [255.0, 211.0, 255.0]),
            ],
        ),
    ] {
        for (tone, want) in rows {
            let got = [(0.0, 10.0), (0.0, 0.0), (20.0, 10.0)].map(|(area, intensity)| average(filter, [tone; 3], area, intensity)[0]);
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= tolerance), "{filter:?} on {tone}: {got:?}, not {want:?}");
        }
    }
}

#[test]
fn colours_brighten_in_proportion() {
    for filter in [FilmGrain, SmudgeStick] {
        let red = average(filter, [200, 50, 50], 20.0, 10.0);
        assert!((red[0] - 255.0).abs() < 1.0 && (red[1] - 64.0).abs() < 2.0, "{filter:?}: {red:?}");
        let orange = average(filter, [255, 128, 0], 0.0, 10.0);
        assert!((orange[0] - 255.0).abs() < 1.0 && (orange[1] - 128.0).abs() < 2.0 && orange[2] < 1.0, "{filter:?}: {orange:?}");
    }
}

/// In 32 bits a colour can be fainter than a level of 8 bits, or brighter than white.
#[test]
fn faint_and_bright_colours_keep_their_channels() {
    let area = Rect::new(0, 0, 8, 8);
    let film = |color: [f32; 3], settings: &[(&str, f32)]| {
        let mut s = Surface::new(PixelFormat::new(photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::F32, false));
        s.fill_rect(area, &color);
        let mut e = GalleryEffect::new(FilmGrain);
        for (key, value) in settings {
            e.set(key, *value);
        }
        apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, area, area, None, 64, Some(area)).read_region(area)
    };
    for faint in [5e-7, 2e-6] {
        let out = film([faint, 0.0, 0.0], &[("grain", 4.0)]);
        assert!(out.as_chunks::<3>().0.iter().any(|p| p[0] > 0.05) && out.as_chunks::<3>().0.iter().all(|p| p[1] == 0.0 && p[2] == 0.0), "{faint} stays red");
    }
    for intensity in [0.0, 10.0] {
        let out = film([2.0, 0.5, 0.25], &[("grain", 0.0), ("highlightArea", 0.0), ("intensity", intensity)]);
        assert!(out.as_chunks::<3>().0.iter().all(|p| (p[1] - 0.5).abs() < 1e-5 && (p[2] - 0.25).abs() < 1e-5), "Intensity {intensity}: {:?}", &out[..3]);
    }
}

#[test]
fn more_intensity_or_area_is_never_darker() {
    for filter in [FilmGrain, SmudgeStick] {
        for tone in [0, 40, 100, 160, 210, 255] {
            let by_intensity = [0.0, 3.0, 7.0, 10.0].map(|intensity| average(filter, [tone; 3], 8.0, intensity)[0]);
            let by_area = [0.0, 5.0, 12.0, 20.0].map(|area| average(filter, [tone; 3], area, 6.0)[0]);
            for steps in [by_intensity, by_area] {
                assert!(steps.is_sorted_by(|a, b| a <= &(b + 0.01)), "{filter:?} on {tone}: {steps:?}");
            }
        }
    }
}
