//! #11922: in a Lab document, Color mode keeps the pixel's L and takes the foreground's a and b.
//! The setup is the issue's: red, green and pink stripes and the darker block (200,40,40), a blue
//! foreground, a 40 px hard tip, one click on each. Hue, Saturation and Luminosity, and 16 bits, work
//! in Lab too (#33307, on that issue's three patches).

use photocraft_color::{ColorMode, PixelFormat, SampleType};

use super::*;
use crate::{BrushSettings, StrokePoint};

const LAB8: PixelFormat = PixelFormat { mode: ColorMode::Lab, sample: SampleType::U8, alpha: true };
const LAB16: PixelFormat = PixelFormat { sample: SampleType::U16, ..LAB8 };
const COLOURS: [[u8; 3]; 4] = [[220, 30, 30], [30, 180, 60], [240, 120, 120], [200, 40, 40]];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// A Lab/8 surface with the four colours in 100 px columns.
fn target() -> Surface {
    let fmt = LAB8;
    let mut s = Surface::new(fmt);
    for (i, c) in COLOURS.iter().enumerate() {
        let rgba = [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0];
        let x0 = i as i32 * 100;
        s.fill_rect(Rect::new(x0, 0, x0 + 100, 100), &photocraft_raster::from_rgba(&fmt, rgba));
    }
    s
}

fn click(s: &mut Surface, mode: ReplaceMode, x: f64) {
    click_with(s, mode, x, BLUE);
}

fn click_with(s: &mut Surface, mode: ReplaceMode, x: f64, color: [f32; 4]) {
    let stroke = Stroke {
        brush: BrushSettings { size: 40.0, hardness: 1.0, spacing: 0.25, pressure_size: false, ..Default::default() },
        points: vec![StrokePoint::new(x, 50.0, 1.0)],
    };
    let rs = ReplaceSettings { mode, color, ..Default::default() };
    apply_color_replacement(s, &stroke, &rs, None, false).unwrap();
}

/// The stored L (0..100) and a, b (-128..127) at a pixel.
fn lab(s: &Surface, x: i32, y: i32) -> [f32; 3] {
    let px = s.pixel(x, y);
    [px[0] * 100.0, px[1] * 255.0 - 128.0, px[2] * 255.0 - 128.0]
}

#[test]
fn color_keeps_l_and_takes_the_foregrounds_a_and_b() {
    let fg = photocraft_color::convert::srgb_to_lab([0.0, 0.0, 1.0]);
    for i in 0..COLOURS.len() {
        let mut s = target();
        let x = i as i32 * 100 + 50;
        let before = lab(&s, x, 50);
        click(&mut s, ReplaceMode::Color, f64::from(x) + 0.5);
        let after = lab(&s, x, 50);
        assert!((after[0] - before[0]).abs() <= 1.0, "colour {i}: L {} → {}", before[0], after[0]);
        assert!((after[1] - fg[1]).abs() <= 2.0 && (after[2] - fg[2]).abs() <= 2.0, "colour {i}: a, b {:?} vs the foreground's {:?}", &after[1..], &fg[1..]);
        // Outside the tip nothing changed.
        assert_eq!(lab(&s, x - 40, 50), before, "colour {i} outside the tip");
    }
}

/// #33307: one click on each of the issue's patches, against the Lab values the reference
/// application stored: the 8-bit table of the issue, and 16-bit values read from its document.
#[test]
fn every_mode_blends_in_lab_as_measured() {
    use ReplaceMode::{Color, Hue, Luminosity, Saturation};
    let patches: [[u8; 3]; 3] = [[220, 30, 30], [30, 180, 60], [40, 60, 220]];
    let lab8 = [
        (Hue, [[48.2, 41.0, -69.0], [64.3, 34.0, -57.0], [34.1, 51.0, -85.0]]),
        (Saturation, [[48.2, 112.0, 86.0], [64.3, -111.0, 94.0], [33.7, 53.0, -111.0]]),
        (Luminosity, [[29.4, 70.0, 52.0], [29.4, -57.0, 48.0], [29.4, 40.0, -84.0]]),
    ];
    let lab16 = [
        (Color, [[48.18, 68.77, -111.94], [64.39, 68.77, -111.94], [34.09, 68.77, -111.94]]),
        (Hue, [[48.18, 42.49, -69.17], [64.39, 34.77, -56.62], [34.09, 52.0, -84.65]]),
        (Saturation, [[48.18, 111.94, 84.62], [64.39, -111.93, 94.85], [34.09, 52.72, -111.93]]),
        (Luminosity, [[29.41, 69.17, 52.29], [29.41, -56.62, 47.98], [29.41, 39.87, -84.65]]),
    ];
    let mut wrong = Vec::new();
    for (fmt, within, table) in [(LAB8, 3.0, &lab8[..]), (LAB16, 1.0, &lab16[..])] {
        for (mode, want) in table {
            for (c, want) in patches.into_iter().zip(want) {
                let mut s = Surface::new(fmt);
                let rgba = [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0];
                s.fill_rect(Rect::new(0, 0, 100, 100), &photocraft_raster::from_rgba(&fmt, rgba));
                click(&mut s, *mode, 50.5);
                let got = lab(&s, 50, 50);
                if got.iter().zip(want).any(|(g, w)| (g - w).abs() > within) {
                    wrong.push(format!("{:?}, {mode:?} on {c:?}: Lab {got:?}, expected {want:?}", fmt.sample));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// #33307: colours without a hue, as measured. White converts to an a a little off 0, which must not
/// count as a hue; at 16 bits an a of 0.2 is many stored steps and does.
#[test]
fn neutral_colours_blend_in_lab_as_measured() {
    const WHITE: [f32; 4] = [1.0; 4];
    // (format, mode, foreground, the pixel's Lab, the reference's a and b)
    for (fmt, mode, fg, px, want) in [
        (LAB8, ReplaceMode::Hue, WHITE, [48.18, 69.0, 52.0], [0.0, 0.0]),
        (LAB16, ReplaceMode::Hue, WHITE, [48.18, 69.17, 52.29], [69.17, 69.17]),
        (LAB8, ReplaceMode::Saturation, BLUE, [50.0, 0.0, 0.0], [0.0, 0.0]),
        (LAB16, ReplaceMode::Saturation, BLUE, [50.0, 0.0, 0.0], [0.0, 0.0]),
        (LAB16, ReplaceMode::Saturation, BLUE, [50.0, 0.2, 0.0], [111.94, 0.0]),
    ] {
        let mut s = Surface::new(fmt);
        s.fill_rect(Rect::new(0, 0, 100, 100), &[px[0] / 100.0, (px[1] + 128.0) / 255.0, (px[2] + 128.0) / 255.0, 1.0]);
        click_with(&mut s, mode, 50.5, fg);
        let got = lab(&s, 50, 50);
        assert!((got[1] - want[0]).abs() <= 1.0 && (got[2] - want[1]).abs() <= 1.0, "{:?} {mode:?} on {px:?}: {got:?}, expected {want:?}", fmt.sample);
    }
}
