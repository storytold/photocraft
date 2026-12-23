//! #17698: the rim of the aliased (Pencil) round tip at hardness 100. One Eraser click in Pencil
//! mode in the reference application erases 7868 / 17708 / 31452 / 70784 / 196620 pixels at
//! 100 / 150 / 200 / 300 / 500 px in 8-bit RGB, a few more than the disc of radius size / 2, and
//! 4429 at 75 px in 16-bit RGB. Sizes 1 to 75 in 8-bit already matched and keep their pixels.
//! The Pencil paints exactly the pixels the Eraser in Pencil mode erases.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_raster::Surface;

use crate::StrokePoint;
use crate::brush::BrushSettings;
use crate::render::render_stroke;

const RGB8: PixelFormat = PixelFormat::RGBA8;
const RGB16: PixelFormat = PixelFormat { mode: ColorMode::Rgb, sample: SampleType::U16, alpha: true };
const GRAY8: PixelFormat = PixelFormat { mode: ColorMode::Grayscale, sample: SampleType::U8, alpha: true };

/// Where the click lands: inside pixel (600, 600), so odd tips centre on that pixel and even ones
/// on its top-left corner.
const AT: (f64, f64) = (600.3, 600.3);

fn tip(size: f32, hardness: f32, erase: bool) -> BrushSettings {
    BrushSettings { aliased: true, hardness, size, erase, pressure_size: false, spacing: 0.25, ..Default::default() }
}

/// The pixels one click of `brush` marks: erased from an opaque layer, or painted on an empty one.
pub(crate) fn click(fmt: PixelFormat, brush: &BrushSettings) -> Vec<(i32, i32)> {
    click_at_pressure(fmt, brush, 1.0)
}

/// [`click`] with pen `pressure`.
pub(crate) fn click_at_pressure(fmt: PixelFormat, brush: &BrushSettings, pressure: f32) -> Vec<(i32, i32)> {
    let mut s = if brush.erase { Surface::with_default(fmt, &[0.0, 0.0, 1.0, 1.0]) } else { Surface::new(fmt) };
    render_stroke(&mut s, brush, &[StrokePoint::new(AT.0, AT.1, pressure)], None, false, 1.0);
    let r = (brush.size / 2.0).ceil() as i32 + 3;
    let mut marked = Vec::new();
    for y in 600 - r..=600 + r {
        for x in 600 - r..=600 + r {
            let a = s.rgba(x, y)[3];
            if brush.erase {
                assert!(a == 0.0 || a == 1.0, "pixel ({x}, {y}) is partly erased: alpha {a}");
                if a < 1.0 {
                    marked.push((x, y));
                }
            } else if a > 0.0 {
                marked.push((x, y));
            }
        }
    }
    marked
}

#[test]
fn eight_bit_large_discs_erase_the_reference_counts() {
    for (size, count) in [(100.0, 7868), (150.0, 17708), (200.0, 31452), (300.0, 70784), (500.0, 196620)] {
        assert_eq!(click(RGB8, &tip(size, 1.0, true)).len(), count, "{size} px");
    }
}

#[test]
fn eight_bit_hundred_px_fourth_rows_are_thirty_eight_wide() {
    let px = click(RGB8, &tip(100.0, 1.0, true));
    let top = px.iter().map(|p| p.1).min().unwrap();
    let bottom = px.iter().map(|p| p.1).max().unwrap();
    for y in [top + 3, bottom - 3] {
        assert_eq!(px.iter().filter(|p| p.1 == y).count(), 38, "row {y}");
    }
}

#[test]
fn sixteen_bit_discs_erase_the_reference_counts() {
    for (size, count) in [(75.0, 4429), (100.0, 7868)] {
        assert_eq!(click(RGB16, &tip(size, 1.0, true)).len(), count, "{size} px");
    }
}

#[test]
fn eight_bit_sizes_up_to_seventy_five_keep_their_counts() {
    let counts = [
        (1.0, 1),
        (2.0, 4),
        (3.0, 9),
        (4.0, 12),
        (5.0, 21),
        (6.0, 32),
        (7.0, 37),
        (9.0, 69),
        (13.0, 137),
        (17.0, 225),
        (20.0, 316),
        (25.0, 489),
        (30.0, 716),
        (35.0, 973),
        (40.0, 1264),
        (45.0, 1597),
        (50.0, 1976),
        (60.0, 2828),
        (75.0, 4421),
    ];
    for (size, count) in counts {
        assert_eq!(click(RGB8, &tip(size, 1.0, true)).len(), count, "{size} px");
    }
}

#[test]
fn pencil_paints_the_pixels_the_eraser_erases() {
    for (fmt, size) in [(RGB8, 100.0), (RGB8, 500.0), (RGB16, 75.0)] {
        assert_eq!(click(fmt, &tip(size, 1.0, false)), click(fmt, &tip(size, 1.0, true)), "{size} px");
    }
}

/// The pixels whose centre lies within `size / 2` of the tip's grid centre, counted in doubled
/// offsets (odd for an even size, even for an odd one).
pub(crate) fn plain_disc(size: i32) -> usize {
    let offsets = || (-size - 2..=size + 2).filter(move |k| (k - size).rem_euclid(2) == 1);
    offsets().flat_map(|a| offsets().map(move |b| a * a + b * b)).filter(|&d2| d2 <= size * size).count()
}

#[test]
fn unmeasured_modes_and_sizes_keep_the_plain_disc() {
    // Grayscale was not measured at 100 px, nor RGB at 101 px.
    assert_eq!(click(GRAY8, &tip(100.0, 1.0, false)).len(), plain_disc(100));
    assert_eq!(click(RGB8, &tip(101.0, 1.0, true)).len(), plain_disc(101));
    assert!(click(RGB8, &tip(100.0, 1.0, true)).len() > plain_disc(100));
}
