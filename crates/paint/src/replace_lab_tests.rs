//! #11922: in a Lab document, Color mode keeps the pixel's L and takes the foreground's a and b.
//! The setup is the issue's: red, green and pink stripes and the darker block (200,40,40), a blue
//! foreground, a 40 px hard tip, one click on each. Hue, Saturation and Luminosity, and 16 bits, work
//! in Lab too (#33307, on that issue's three patches).

use photocraft_color::{ColorMode, PixelFormat, SampleType};

use super::*;
use crate::{BrushSettings, StrokePoint};

const LAB8: PixelFormat = PixelFormat { mode: ColorMode::Lab, sample: SampleType::U8, alpha: true };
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

/// #33307: one click on each colour, as the reference application shows it in RGB. Some of its
/// colours lie outside sRGB, where the clipping differs a little, so the Lab values are compared
/// where they were read (8 bits) and the RGB ones at 16 bits, within 10 levels: the dark red channel
/// of a blue on the edge of sRGB moves that far with 1.5 units of a.
#[test]
fn every_mode_blends_in_lab_as_measured() {
    use ReplaceMode::{Color, Hue, Luminosity, Saturation};
    let patches = [[220, 30, 30], [30, 180, 60], [40, 60, 220]];
    let lab8 = [
        (Hue, [[48.2, 41.0, -69.0], [64.3, 34.0, -57.0], [34.1, 51.0, -85.0]]),
        (Saturation, [[48.2, 112.0, 86.0], [64.3, -111.0, 94.0], [33.7, 53.0, -111.0]]),
        (Luminosity, [[29.4, 70.0, 52.0], [29.4, -57.0, 48.0], [29.4, 40.0, -84.0]]),
    ];
    let rgb16 = [
        (Color, [[115.0, 63.0, 255.0], [171.0, 107.0, 255.0], [55.0, 17.0, 255.0]]),
        (Hue, [[130.0, 88.0, 234.0], [176.0, 135.0, 255.0], [83.0, 44.0, 220.0]]),
        (Saturation, [[255.0, 0.0, 0.0], [0.0, 194.0, 0.0], [0.0, 51.0, 255.0]]),
        (Luminosity, [[161.0, 0.0, 0.0], [0.0, 87.0, 0.0], [12.0, 49.0, 206.0]]),
    ];
    let clicked = |fmt: PixelFormat, mode: ReplaceMode, c: [u8; 3]| {
        let mut s = Surface::new(fmt);
        s.fill_rect(
            Rect::new(0, 0, 100, 100),
            &photocraft_raster::from_rgba(&fmt, [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0]),
        );
        click(&mut s, mode, 50.5);
        s
    };
    let near = |got: [f32; 3], want: [f32; 3], by: f32| got.iter().zip(want).all(|(g, w)| (g - w).abs() <= by);
    let lab16 = PixelFormat { sample: SampleType::U16, ..LAB8 };
    let mut wrong = Vec::new();
    for (i, c) in patches.into_iter().enumerate() {
        for (mode, want) in lab8 {
            let got = lab(&clicked(LAB8, mode, c), 50, 50);
            if !near(got, want[i], 3.0) {
                wrong.push(format!("8 bits, {mode:?} on {c:?}: Lab {got:?}, expected {:?}", want[i]));
            }
        }
        for (mode, want) in rgb16 {
            let p = clicked(lab16, mode, c).rgba(50, 50);
            let got = [p[0] * 255.0, p[1] * 255.0, p[2] * 255.0];
            if !near(got, want[i], 10.0) {
                wrong.push(format!("16 bits, {mode:?} on {c:?}: RGB {got:?}, expected {:?}", want[i]));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// White converts to an a a little off 0; Hue must not scale that up to the pixel's strength.
#[test]
fn hue_with_a_white_foreground_makes_the_pixel_neutral() {
    let mut s = target();
    click_with(&mut s, ReplaceMode::Hue, 50.5, [1.0; 4]);
    let after = lab(&s, 50, 50);
    assert!(after[1].abs() <= 1.0 && after[2].abs() <= 1.0, "{after:?}");
}
