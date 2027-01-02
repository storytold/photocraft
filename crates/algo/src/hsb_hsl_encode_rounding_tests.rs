//! #30238: in 8 bit, HSB/HSL rounds saturation and lightness as the reference application does.

use photocraft_color::{PixelFormat, SampleType};

use super::*;

fn encode(format: PixelFormat, colours: &[[i32; 3]], output: HsbModel) -> Vec<Vec<f32>> {
    let area = Rect::new(0, 0, colours.len() as i32, 1);
    let mut s = Surface::new(format);
    let samples: Vec<f32> = colours.iter().flat_map(|c| [c[0], c[1], c[2], 255]).map(|v| v as f32 / 255.0).collect();
    s.write_region(area, &samples);
    let out = apply_in(&s, &FilterParams::HsbHsl { input: HsbModel::Rgb, output }, area, area, None, area);
    (area.x0..area.x1).map(|x| out.pixel(x, 0)).collect()
}

/// The last two channels (saturation, then brightness or lightness) of 8-bit results, in levels.
fn levels(colours: &[[i32; 3]], output: HsbModel) -> Vec<(i32, i32)> {
    let level = |v: f32| (v * 255.0).round() as i32;
    encode(PixelFormat::RGBA8, colours, output).iter().map(|p| (level(p[1]), level(p[2]))).collect()
}

/// Every pair of smallest and largest channel, with the middle one in between.
fn pairs() -> Vec<[i32; 3]> {
    (0..=255).flat_map(|max| (0..=max).map(move |min| [max, (max + min) / 2, min])).collect()
}

#[test]
fn the_measured_colours() {
    let pure = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [0, 255, 255], [255, 0, 255], [255, 255, 0], [255, 128, 0]];
    assert_eq!(levels(&pure, HsbModel::Hsb), [(255, 255); 7]);
    assert_eq!(levels(&pure, HsbModel::Hsl), [(255, 127); 7]);
    for output in [HsbModel::Hsb, HsbModel::Hsl] {
        assert_eq!(levels(&[[128; 3]], output), [(0, 128)]);
    }
}

#[test]
fn hsb_saturation_rounds_down_and_brightness_is_the_largest_channel() {
    let colours = pairs();
    for (c, (s, b)) in colours.iter().zip(levels(&colours, HsbModel::Hsb)) {
        let (max, d) = (c[0], c[0] - c[2]);
        let want = if d == 0 { 0 } else { (256 * d - 1) / max };
        assert_eq!((s, b), (want, max), "{c:?}");
    }
}

#[test]
fn hsl_lightness_rounds_down_below_the_middle_and_up_above_it() {
    let colours = pairs();
    for (c, (s, l)) in colours.iter().zip(levels(&colours, HsbModel::Hsl)) {
        let (sum, d) = (c[0] + c[2], c[0] - c[2]);
        let allowed = match sum {
            ..=254 => [sum / 2; 2],
            255 => [sum / 2, sum / 2 + 1],
            257 if d > 1 => [129; 2],
            256 | 257 => [128; 2],
            _ => [(sum + 1) / 2; 2],
        };
        assert!(allowed.contains(&l), "{c:?}: lightness {l}, not {allowed:?}");
        let exact = if d == 0 { 0.0 } else { 255.0 * f64::from(d) / f64::from(255 - (sum - 255).abs()) };
        assert!((f64::from(s) - exact).abs() <= 1.0, "{c:?}: saturation {s}, not {exact}");
    }
}

/// The HSL saturation was not measured: it keeps the value of the fraction rounded to the nearest level,
/// 76.5 of (35, 50, 65) being 76 there.
#[test]
fn hsl_saturation_keeps_its_fraction_rounding() {
    assert_eq!(levels(&[[65, 50, 35]], HsbModel::Hsl), [(76, 50)]);
}

#[test]
fn deeper_samples_keep_the_exact_fractions() {
    for (depth, tolerance) in [(SampleType::U16, 1.0 / 65535.0), (SampleType::F32, 1e-6)] {
        let format = PixelFormat::new(photocraft_color::ColorMode::Rgb, depth, true);
        let p = encode(format, &[[255, 0, 0]], HsbModel::Hsl).remove(0);
        assert!((p[2] - 0.5).abs() <= tolerance, "{depth:?}: {p:?}");
    }
}

/// Of the colours whose smallest and largest channel add up to 257, only the two nearly gray ones round down.
#[test]
fn hsl_lightness_just_above_the_middle() {
    let colours = [[130, 128, 127], [255, 128, 2], [129, 128, 128], [129, 129, 128]];
    let lightness: Vec<i32> = levels(&colours, HsbModel::Hsl).iter().map(|(_, l)| *l).collect();
    assert_eq!(lightness, [129, 129, 128, 128]);
}
