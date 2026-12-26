//! Ocean Ripple's Ripple Magnitude (#28766): the shift grows much faster than the value and
//! drags the content toward the top left.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 320;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);
/// Far enough from the border that no shift is cut off there.
const INNER: Rect = Rect::new(104, 104, 216, 216);

/// Red holds a pixel's x and green its y, so an output pixel names where it was read from.
/// Alpha differs from pixel to pixel too, so alpha read from a displaced position shows.
fn coordinates() -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U16, true));
    for y in 0..SIDE {
        for x in 0..SIDE {
            let alpha = 0.25 + 0.5 * ((x * 7 + y * 13) % SIDE) as f32 / SIDE as f32;
            s.write_pixel(x, y, &[x as f32 / SIDE as f32, y as f32 / SIDE as f32, 0.5, alpha]);
        }
    }
    s
}

fn ripple(s: &Surface, magnitude: f32, tile: i32) -> Vec<f32> {
    let mut effect = GalleryEffect::new(GalleryFilter::OceanRipple);
    effect.set("rippleMagnitude", magnitude);
    let params = FilterParams::FilterGallery { effects: vec![effect] };
    apply_tiled(s, &params, INNER, BOUNDS, None, tile, Some(BOUNDS)).read_region(INNER)
}

/// Mean distance per axis and mean offset (x, y) of the pixels read, in pixels.
fn shift(before: &[f32], after: &[f32]) -> (f32, [f32; 2]) {
    let (mut distance, mut offset, mut n) = (0.0, [0.0, 0.0], 0.0);
    for (a, b) in before.as_chunks::<4>().0.iter().zip(after.as_chunks::<4>().0) {
        let (dx, dy) = ((b[0] - a[0]) * SIDE as f32, (b[1] - a[1]) * SIDE as f32);
        distance += (dx.abs() + dy.abs()) / 2.0;
        offset = [offset[0] + dx, offset[1] + dy];
        n += 1.0;
    }
    (distance / n, [offset[0] / n, offset[1] / n])
}

fn close(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
}

/// The expected values were measured in the reference application on a 256 px ramp (#31706).
#[test]
fn coordinate_ramp_tracks_peak_and_mean_at_both_ends_of_the_range() {
    let bounds = Rect::new(0, 0, 256, 256);
    let s = coordinates();
    let before = s.read_region(bounds);
    for (magnitude, expected_peak, expected_mean) in [(1.0, 2.0, 0.5), (9.0, 15.0, 4.0), (20.0, 99.0, 26.5)] {
        let mut effect = GalleryEffect::new(GalleryFilter::OceanRipple);
        effect.set("rippleMagnitude", magnitude);
        let params = FilterParams::FilterGallery { effects: vec![effect] };
        let after = apply_tiled(&s, &params, bounds, bounds, None, 256, Some(bounds)).read_region(bounds);
        let (mean, drift) = shift(&before, &after);
        assert!((mean - expected_mean).abs() <= 0.1 * expected_mean + 0.1, "mean {mean} at {magnitude}");
        for axis in 0..2 {
            let peak = before.as_chunks::<4>().0.iter().zip(after.as_chunks::<4>().0).map(|(a, b)| (b[axis] - a[axis]).abs() * SIDE as f32).fold(0.0, f32::max);
            assert!((peak - expected_peak).abs() <= 0.05 * expected_peak + 0.3, "peak {peak} at {magnitude}");
            if magnitude == 20.0 {
                assert!((drift[axis] - 16.0).abs() < 2.0, "drift {drift:?}");
            }
        }
    }
}

#[test]
fn high_magnitude_shifts_far_more_and_drifts_top_left() {
    let s = coordinates();
    let before = s.read_region(INNER);
    let (default, _) = shift(&before, &ripple(&s, 9.0, SIDE));
    let (high, offset) = shift(&before, &ripple(&s, 20.0, SIDE));
    // Measured: about 4 px at the default 9 and about 26 px at 20.
    assert!((3.0..5.5).contains(&default), "average shift {default} at 9");
    assert!((22.0..31.0).contains(&high), "average shift {high} at 20");
    assert!(high > default * 4.0, "average shift {high} at 20, {default} at 9");
    // Content moves toward the top left when pixels are read from below and to the right.
    assert!(offset[0] > 1.0 && offset[1] > 1.0, "offset {offset:?}");
}

#[test]
fn magnitude_zero_keeps_the_picture_and_large_shifts_have_no_tile_seams() {
    let s = coordinates();
    let before = s.read_region(INNER);
    assert!(close(&ripple(&s, 0.0, SIDE), &before));

    let whole = ripple(&s, 20.0, SIDE);
    assert!(close(&ripple(&s, 20.0, 32), &whole), "tiles differ from one pass");
    assert!(whole.as_chunks::<4>().0.iter().zip(before.as_chunks::<4>().0).all(|(a, b)| a[3] == b[3]), "alpha changed");
}
