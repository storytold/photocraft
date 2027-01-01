//! Measured changes to dark shapes and diagonal texture under Smudge Stick (#28501).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 128, 128);

fn smudge(s: &Surface, length: f32, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::SmudgeStick);
    e.set("strokeLength", length);
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, B, B, None, tile, Some(B)).read_region(B)
}

fn gray() -> Surface {
    Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false))
}

#[test]
fn dark_checks_spread_with_length_and_the_remaining_lights_stay_crisp() {
    let mut s = gray();
    for y in 0..16 {
        for x in 0..16 {
            if (x + y) % 2 == 1 {
                s.fill_rect(Rect::new(8 * x, 8 * y, 8 * x + 8, 8 * y + 8), &[1.0]);
            }
        }
    }
    let mean = |length| {
        let p = smudge(&s, length, 128);
        let middle = || p.as_chunks::<128>().0[8..120].iter().flat_map(|row| &row[8..120]);
        assert!(middle().any(|&v| v == 1.0));
        assert!(middle().all(|&v| v < 0.15 || v == 1.0));
        middle().sum::<f32>() / (112.0 * 112.0)
    };
    let (short, usual, long) = (mean(0.0), mean(2.0), mean(10.0));
    assert!(short < 0.3 && short > usual && usual > long && long > 0.08, "{short} {usual} {long}");
    assert!(smudge(&s, 10.0, 128) == smudge(&s, 10.0, 17));
}

#[test]
fn long_streaks_run_down_to_the_right_in_dark_and_middle_tones() {
    for value in [0.0, 0.5] {
        let mut s = gray();
        s.fill_rect(B, &[value]);
        let out = smudge(&s, 10.0, 128);
        // Strides to the next pixel on either diagonal, away from row ends.
        let change = |stride: usize| {
            let mut sum = 0.0;
            for y in 0..127 {
                for x in 1..127 {
                    let i = 128 * y + x;
                    sum += (out[i] - out[i + stride]).abs();
                }
            }
            sum / (127.0 * 126.0)
        };
        assert!(change(127) > 0.005 && change(129) < change(127) * 0.4);
        let mean = out.iter().sum::<f32>() / out.len() as f32;
        if value > 0.0 {
            assert!((0.39..0.46).contains(&mean));
        } else {
            assert!((0.01..0.06).contains(&mean));
        }
    }
}

#[test]
fn the_light_end_of_a_ramp_keeps_its_highlight_cut_at_the_defaults() {
    // One level per column from 128 to 255.
    let mut s = gray();
    for x in 0..128 {
        s.fill_rect(Rect::new(x, 0, x + 1, 128), &[(128 + x) as f32 / 255.0]);
    }
    let e = GalleryEffect::new(GalleryFilter::SmudgeStick);
    let out = apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, B, B, None, 128, Some(B)).read_region(B);
    let (mut sum, mut n) = (0.0, 0.0);
    for y in 8..120 {
        // Source levels 201 to 222, where the lift cut measured in #28520 applies.
        for x in 73..95 {
            let own = (128 + x) as f32 / 255.0;
            let lift = ((own - 0.787) / 0.213).clamp(0.0, 1.0);
            let old = (own * 0.8275 + lift).min(1.0);
            let diff = out[128 * y + x] - old;
            assert!(diff.abs() < 0.04, "{x},{y}: {} vs {old}", out[128 * y + x]);
            sum += diff;
            n += 1.0;
        }
    }
    assert!((sum / n).abs() < 0.02, "{}", sum / n);
}

#[test]
fn the_colour_stored_under_transparency_does_not_darken_a_light_shapes_edge() {
    // The layer is cleared to transparent black, which must not spread into the shape.
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(Rect::new(40, 40, 100, 100), &[1.0, 1.0, 1.0, 1.0]);
    for length in [0.0, 10.0] {
        let out = smudge(&s, length, 128);
        for (x, y) in [(40, 40), (40, 70), (70, 40), (99, 99), (41, 41), (70, 70)] {
            let p = &out[4 * (128 * y + x)..][..4];
            assert!(p[0] > 0.6 && p[3] == 1.0, "{length} {x},{y}: {p:?}");
        }
    }
    assert!(smudge(&s, 10.0, 128) == smudge(&s, 10.0, 17));
}

#[test]
fn equal_brightness_colours_keep_a_sharp_boundary_and_their_alpha() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(B, &[0.8, 0.2, 0.2, 0.5]);
    s.fill_rect(Rect::new(64, 0, 128, 128), &[0.2, 0.8, 0.2, 1.0]);
    let out = smudge(&s, 10.0, 128);
    let src = s.read_region(B);
    for (p, q) in out.as_chunks::<4>().0.iter().zip(src.as_chunks::<4>().0) {
        assert_eq!(p[3], q[3]);
        assert!((p[0] / p[1] - q[0] / q[1]).abs() < 0.1);
        assert!((p[2] / p[1] - q[2] / q[1]).abs() < 0.1);
    }
}
