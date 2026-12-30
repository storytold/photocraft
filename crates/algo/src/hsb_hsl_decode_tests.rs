//! #30239: in 8 bit, HSB/HSL turns hue, saturation and brightness or lightness back into the measured RGB.

use photocraft_color::{ColorMode, PixelFormat, SampleType};

use super::*;

/// Runs the filter on these colours, one pixel each, in levels of 255.
fn run(depth: SampleType, colours: &[[f32; 3]], input: HsbModel, output: HsbModel) -> Vec<[f32; 3]> {
    let area = Rect::new(0, 0, colours.len() as i32, 1);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, depth, true));
    s.write_region(area, &colours.iter().flat_map(|c| [c[0], c[1], c[2], 255.0]).map(|v| v / 255.0).collect::<Vec<_>>());
    let out = apply_in(&s, &FilterParams::HsbHsl { input, output }, area, area, None, area).read_region(area);
    out.chunks(4).map(|p| [p[0] * 255.0, p[1] * 255.0, p[2] * 255.0]).collect()
}

fn run_8bit(colours: &[[i32; 3]], input: HsbModel, output: HsbModel) -> Vec<[i32; 3]> {
    let colours: Vec<_> = colours.iter().map(|c| c.map(|v| v as f32)).collect();
    run(SampleType::U8, &colours, input, output).iter().map(|c| c.map(|v| v.round() as i32)).collect()
}

/// Every 16th value of each channel, and 255.
fn grid() -> Vec<[i32; 3]> {
    let steps = || (0..=16).map(|i| (i * 16).min(255));
    steps().flat_map(|a| steps().flat_map(move |b| steps().map(move |c| [a, b, c]))).collect()
}

#[test]
fn every_pure_hue_gives_the_measured_colour() {
    let hsb: Vec<_> = (0..256).map(|hue| [hue, 255, 255]).collect();
    let hsl: Vec<_> = (0..256).map(|hue| [hue, 255, 128]).collect();
    let rgb = run_8bit(&hsb, HsbModel::Hsb, HsbModel::Rgb);
    assert_eq!(run_8bit(&hsl, HsbModel::Hsl, HsbModel::Rgb), rgb);
    let [red, yellow, green, cyan, blue, magenta] = [[255, 0, 0], [255, 255, 0], [0, 255, 0], [0, 255, 255], [0, 0, 255], [255, 0, 255]];
    for (hue, want) in [(0, red), (42, yellow), (43, yellow), (85, green), (86, green), (128, cyan), (170, blue), (171, blue), (213, magenta), (214, magenta)] {
        assert_eq!(rgb[hue], want, "hue {hue}");
    }
    // The measured ramp climbs by 5 to 11 levels a step, so a wrong number in it stands out.
    assert!(rgb[..43].windows(2).all(|pair| (5..=11).contains(&(pair[1][1] - pair[0][1]))), "{:?}", &rgb[..43]);
    // Ten steps into each sixth of the turn: 65 on the way up, 65 from the end on the way down.
    for (hue, want) in [(10, [255, 65, 0]), (75, [65, 255, 0]), (96, [0, 255, 65]), (160, [0, 65, 255]), (181, [65, 0, 255]), (246, [255, 0, 65])] {
        assert_eq!(rgb[hue], want, "hue {hue}");
    }
}

#[test]
fn less_saturated_and_darker_colours_are_mixed_as_measured() {
    let colours = [0, 32, 128, 176, 240].map(|hue| [hue, 128, 128]);
    let hsb = [[128, 64, 64], [128, 111, 64], [64, 128, 128], [73, 64, 128], [128, 64, 89]];
    let hsl = [[192, 64, 64], [192, 158, 64], [64, 192, 192], [81, 64, 192], [192, 64, 114]];
    for (model, want) in [(HsbModel::Hsb, hsb), (HsbModel::Hsl, hsl)] {
        for (got, want) in run_8bit(&colours, model, HsbModel::Rgb).iter().zip(want) {
            assert!(got.iter().zip(want).all(|(got, want)| (got - want).abs() <= 1), "{model:?}: {got:?}, not {want:?}");
        }
        // Without saturation or light nothing of the hue is left.
        let grey = run_8bit(&[[77, 0, 90], [77, 200, 0]], model, HsbModel::Rgb);
        assert_eq!(grey, [[90; 3], [0; 3]], "{model:?}");
    }
    assert_eq!(run_8bit(&[[77, 200, 255]], HsbModel::Hsl, HsbModel::Rgb), [[255; 3]]);
}

#[test]
fn from_hsb_to_hsl_and_back_goes_through_8_bit_rgb() {
    let colours = grid();
    for (from, to) in [(HsbModel::Hsb, HsbModel::Hsl), (HsbModel::Hsl, HsbModel::Hsb)] {
        let two_runs = run_8bit(&run_8bit(&colours, from, HsbModel::Rgb), HsbModel::Rgb, to);
        assert_eq!(run_8bit(&colours, from, to), two_runs, "{from:?} to {to:?}");
    }
}

/// Deeper samples go round the turn in a straight line, as measured in 16 bit.
#[test]
fn deeper_samples_keep_the_even_ramp() {
    for depth in [SampleType::U16, SampleType::F32] {
        // A quarter of the way from red to yellow.
        let rgb = run(depth, &[[255.0 / 24.0, 255.0, 255.0]], HsbModel::Hsb, HsbModel::Rgb)[0];
        assert!((rgb[0] - 255.0).abs() < 0.1 && (rgb[1] - 63.75).abs() < 0.1 && rgb[2].abs() < 0.1, "{depth:?}: {rgb:?}");
    }
}
