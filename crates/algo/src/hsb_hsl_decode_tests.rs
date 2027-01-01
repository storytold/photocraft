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

// Measured RGB from #30239, expanded in hue order and written as 0xRRGGBB.
const MEASURED_PURE_RGB: [u32; 256] = [
    0xFF0000, 0xFF0700, 0xFF0E00, 0xFF1500, 0xFF1C00, 0xFF2200, 0xFF2800, 0xFF2F00, 0xFF3500, 0xFF3B00, 0xFF4100, 0xFF4700, 0xFF4C00, 0xFF5200, 0xFF5800,
    0xFF5D00, 0xFF6300, 0xFF6800, 0xFF6E00, 0xFF7300, 0xFF7900, 0xFF7E00, 0xFF8400, 0xFF8900, 0xFF8E00, 0xFF9400, 0xFF9900, 0xFF9F00, 0xFFA500, 0xFFAA00,
    0xFFB000, 0xFFB600, 0xFFBB00, 0xFFC100, 0xFFC700, 0xFFCD00, 0xFFD300, 0xFFDA00, 0xFFE000, 0xFFE700, 0xFFED00, 0xFFF400, 0xFFFF00, 0xFFFF00, 0xF4FF00,
    0xEDFF00, 0xE7FF00, 0xE0FF00, 0xDAFF00, 0xD3FF00, 0xCDFF00, 0xC7FF00, 0xC1FF00, 0xBBFF00, 0xB6FF00, 0xB0FF00, 0xAAFF00, 0xA5FF00, 0x9FFF00, 0x99FF00,
    0x94FF00, 0x8EFF00, 0x89FF00, 0x84FF00, 0x7EFF00, 0x79FF00, 0x73FF00, 0x6EFF00, 0x68FF00, 0x63FF00, 0x5DFF00, 0x58FF00, 0x52FF00, 0x4CFF00, 0x47FF00,
    0x41FF00, 0x3BFF00, 0x35FF00, 0x2FFF00, 0x28FF00, 0x22FF00, 0x1CFF00, 0x15FF00, 0x0EFF00, 0x07FF00, 0x00FF00, 0x00FF00, 0x00FF07, 0x00FF0E, 0x00FF15,
    0x00FF1C, 0x00FF22, 0x00FF28, 0x00FF2F, 0x00FF35, 0x00FF3B, 0x00FF41, 0x00FF47, 0x00FF4C, 0x00FF52, 0x00FF58, 0x00FF5D, 0x00FF63, 0x00FF68, 0x00FF6E,
    0x00FF73, 0x00FF79, 0x00FF7E, 0x00FF84, 0x00FF89, 0x00FF8E, 0x00FF94, 0x00FF99, 0x00FF9F, 0x00FFA5, 0x00FFAA, 0x00FFB0, 0x00FFB6, 0x00FFBB, 0x00FFC1,
    0x00FFC7, 0x00FFCD, 0x00FFD3, 0x00FFDA, 0x00FFE0, 0x00FFE7, 0x00FFED, 0x00FFF4, 0x00FFFF, 0x00F4FF, 0x00EDFF, 0x00E7FF, 0x00E0FF, 0x00DAFF, 0x00D3FF,
    0x00CDFF, 0x00C7FF, 0x00C1FF, 0x00BBFF, 0x00B6FF, 0x00B0FF, 0x00AAFF, 0x00A5FF, 0x009FFF, 0x0099FF, 0x0094FF, 0x008EFF, 0x0089FF, 0x0084FF, 0x007EFF,
    0x0079FF, 0x0073FF, 0x006EFF, 0x0068FF, 0x0063FF, 0x005DFF, 0x0058FF, 0x0052FF, 0x004CFF, 0x0047FF, 0x0041FF, 0x003BFF, 0x0035FF, 0x002FFF, 0x0028FF,
    0x0022FF, 0x001CFF, 0x0015FF, 0x000EFF, 0x0007FF, 0x0000FF, 0x0000FF, 0x0700FF, 0x0E00FF, 0x1500FF, 0x1C00FF, 0x2200FF, 0x2800FF, 0x2F00FF, 0x3500FF,
    0x3B00FF, 0x4100FF, 0x4700FF, 0x4C00FF, 0x5200FF, 0x5800FF, 0x5D00FF, 0x6300FF, 0x6800FF, 0x6E00FF, 0x7300FF, 0x7900FF, 0x7E00FF, 0x8400FF, 0x8900FF,
    0x8E00FF, 0x9400FF, 0x9900FF, 0x9F00FF, 0xA500FF, 0xAA00FF, 0xB000FF, 0xB600FF, 0xBB00FF, 0xC100FF, 0xC700FF, 0xCD00FF, 0xD300FF, 0xDA00FF, 0xE000FF,
    0xE700FF, 0xED00FF, 0xF400FF, 0xFF00FF, 0xFF00FF, 0xFF00F4, 0xFF00ED, 0xFF00E7, 0xFF00E0, 0xFF00DA, 0xFF00D3, 0xFF00CD, 0xFF00C7, 0xFF00C1, 0xFF00BB,
    0xFF00B6, 0xFF00B0, 0xFF00AA, 0xFF00A5, 0xFF009F, 0xFF0099, 0xFF0094, 0xFF008E, 0xFF0089, 0xFF0084, 0xFF007E, 0xFF0079, 0xFF0073, 0xFF006E, 0xFF0068,
    0xFF0063, 0xFF005D, 0xFF0058, 0xFF0052, 0xFF004C, 0xFF0047, 0xFF0041, 0xFF003B, 0xFF0035, 0xFF002F, 0xFF0028, 0xFF0022, 0xFF001C, 0xFF0015, 0xFF000E,
    0xFF0007,
];

#[test]
fn every_pure_hue_gives_the_measured_colour() {
    for (model, last) in [(HsbModel::Hsb, 255), (HsbModel::Hsl, 128)] {
        let colours: Vec<_> = (0..256).map(|hue| [hue, 255, last]).collect();
        let rgb = run_8bit(&colours, model, HsbModel::Rgb);
        assert_eq!(rgb.len(), MEASURED_PURE_RGB.len(), "{model:?}");
        for (hue, (got, want)) in rgb.into_iter().zip(MEASURED_PURE_RGB).enumerate() {
            let [_, red, green, blue] = want.to_be_bytes();
            assert_eq!(got, [red, green, blue].map(i32::from), "{model:?} hue {hue}");
        }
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
