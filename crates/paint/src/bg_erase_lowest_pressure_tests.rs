//! #18060: a Background Eraser stroke at the very lightest pen pressure erases nothing. With Size:
//! Pen Pressure and a 41 px hard tip, the reference application leaves the layer untouched at
//! pressure 0.01, while 0.02 and up paint a thin line; the lightest measurement below is 0.05,
//! which keeps the widths the item records.

use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba};

use crate::bg_erase::{BgEraseSettings, apply_background_eraser};
use crate::replace::{Limits, Sampling};
use crate::{BrushSettings, Stroke, StrokePoint};

const GREEN: [f32; 4] = [0.2, 0.6, 0.2, 1.0];
const Y: f64 = 20.0;

/// A 60 × 40 flat green field: any erased pixel shows.
fn field() -> Surface {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(Rect::new(0, 0, 60, 40), &from_rgba(&PixelFormat::RGBA8, GREEN));
    s
}

/// A constant-pressure horizontal stroke with the measured 41 px hard tip and Size: Pen Pressure.
fn stroke(pressure: f32) -> Stroke {
    Stroke {
        brush: BrushSettings { size: 41.0, hardness: 1.0, spacing: 0.25, pressure_size: true, ..Default::default() },
        points: (5..=35).map(|x| StrokePoint::new(f64::from(x), Y, pressure)).collect(),
    }
}

fn settings() -> BgEraseSettings {
    BgEraseSettings { sampling: Sampling::BackgroundSwatch, limits: Limits::Contiguous, tolerance: 0.5, background: GREEN, ..Default::default() }
}

/// Done when 1: at pressure 0.01 every pixel's alpha is unchanged.
#[test]
fn the_lightest_pressure_leaves_the_layer_untouched() {
    let pre = field();
    let mut s = pre.clone();
    let d = apply_background_eraser(&mut s, &stroke(0.01), &settings(), None).unwrap();
    assert!(d.is_empty(), "nothing was erased: {d:?}");
    assert_eq!(s, pre, "pressure 0.01 leaves the layer untouched");
}

/// Done when 2 and 3: 0.05 and above still erase, and a mouse stroke (pressure 1.0) is unchanged.
#[test]
fn pressure_005_and_above_still_erase() {
    for (pressure, erased) in [(0.05, false), (0.25, false), (0.5, false), (1.0, true)] {
        let mut s = field();
        let d = apply_background_eraser(&mut s, &stroke(pressure), &settings(), None).unwrap();
        assert!(!d.is_empty(), "pressure {pressure} erases");
        let centre = s.rgba(20, Y as i32)[3];
        match erased {
            true => assert_eq!(centre, 0.0, "the mouse (pressure 1.0) erases fully: {centre}"),
            false => assert!(centre < 1.0, "pressure {pressure} paints a thin line: {centre}"),
        }
    }
}
