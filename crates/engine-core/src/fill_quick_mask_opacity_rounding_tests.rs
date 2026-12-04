//! Edit › Fill at 50 % opacity into a one-channel 8-bit target (Quick Mask, alpha channel,
//! mask): an exact half between two 8-bit levels rounds down, as in the reference application,
//! where Black at 50 % over a 255 Quick Mask gives 127 (#17486). Other opacities (not measured),
//! full-opacity blends and pixel layers (even one-channel ones) keep their values.

use photocraft_color::{BlendMode, ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::pixel_fill::{Blend, Source, blend_into};

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 200, y1: 100 };
/// The selection made before entering Quick Mask: the channel is 255 inside, 0 outside.
const INSIDE: Rect = Rect { x0: 50, y0: 25, x1: 150, y1: 75 };

fn gray(v: u8) -> [f32; 4] {
    let g = f32::from(v) / 255.0;
    [g, g, g, 1.0]
}

/// The Quick Mask channel as entering with the selection 50,25-150,75 makes it.
fn quick_mask() -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    s.fill_rect(INSIDE, &[1.0]);
    s
}

/// Fill a mask or channel target (`mask_target`), as Edit › Fill does for the Quick Mask.
fn fill(surf: &mut Surface, color: [f32; 4], mode: BlendMode, opacity: f32) {
    fill_target(surf, color, mode, opacity, true);
}

fn fill_target(surf: &mut Surface, color: [f32; 4], mode: BlendMode, opacity: f32, mask_target: bool) {
    blend_into(surf, AREA, &Source::Color(color), None, Blend { mode, opacity, keep_alpha: false, restore: false, threshold: false, mask_target }).unwrap();
}

/// Channel 0 at (`x`, `y`) as an 8-bit level.
fn level(s: &Surface, x: i32, y: i32) -> u8 {
    (s.sample_channel(x, y, 0) * 255.0).round() as u8
}

#[test]
fn black_at_50_percent_over_white_quick_mask_gives_127() {
    let mut q = quick_mask();
    fill(&mut q, gray(0), BlendMode::Normal, 0.5);
    assert_eq!(level(&q, 100, 50), 127, "inside, over 255");
    assert_eq!(level(&q, 10, 10), 0, "outside, over 0");
}

#[test]
fn gray_multiply_and_screen_keep_their_values() {
    let mut q = quick_mask();
    fill(&mut q, gray(128), BlendMode::Multiply, 1.0);
    assert_eq!((level(&q, 100, 50), level(&q, 10, 10)), (128, 0), "Multiply");
    let mut q = quick_mask();
    fill(&mut q, gray(128), BlendMode::Screen, 1.0);
    assert_eq!((level(&q, 100, 50), level(&q, 10, 10)), (255, 128), "Screen");
}

#[test]
fn pixel_layer_fill_at_50_percent_keeps_todays_value() {
    let mut layer = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    layer.fill_rect(AREA, &[1.0, 1.0, 1.0, 1.0]);
    fill_target(&mut layer, gray(0), BlendMode::Normal, 0.5, false);
    let px = layer.pixel(100, 50);
    assert_eq!((px[0] * 255.0).round() as u8, 128, "an RGB layer still rounds 127.5 up");
}

#[test]
fn sixteen_bit_channel_keeps_todays_value() {
    let mut q = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U16, false));
    q.fill_rect(INSIDE, &[1.0]);
    fill(&mut q, gray(0), BlendMode::Normal, 0.5);
    let v = q.sample_channel(100, 50, 0);
    assert!((v - 0.5).abs() < 1.0 / 32768.0, "16-bit is not on the 8-bit grid: {v}");
}

#[test]
fn black_at_30_percent_over_white_quick_mask_keeps_179() {
    // Only 50 % was measured; 255 x 0.7 = 178.5 keeps rounding up, as today.
    let mut q = quick_mask();
    fill(&mut q, gray(0), BlendMode::Normal, 0.3);
    assert_eq!(level(&q, 100, 50), 179, "inside, over 255");
    assert_eq!(level(&q, 10, 10), 0, "outside, over 0");
}

#[test]
fn one_channel_pixel_layer_at_50_percent_keeps_todays_value() {
    // A Grayscale 8-bit layer with no alpha is one channel like the Quick Mask, but it is pixels.
    let mut layer = quick_mask();
    fill_target(&mut layer, gray(0), BlendMode::Normal, 0.5, false);
    assert_eq!(level(&layer, 100, 50), 128, "a pixel layer still rounds 127.5 up");
}
