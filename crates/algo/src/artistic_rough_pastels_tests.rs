//! Rough Pastels lays down colour only where the texture catches it (#28493).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 96, 96);

fn render(s: &Surface, e: &GalleryEffect, tile: i32) -> Vec<f32> {
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e.clone()] }, B, B, None, tile, Some(B)).read_region(B)
}

fn gray() -> Surface {
    Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false))
}

#[test]
fn relief_changes_the_coverage_of_the_same_stronger_colour() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(B, &[200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0, 0.6]);
    let input = s.read_region(B);
    let mut e = GalleryEffect::new(GalleryFilter::RoughPastels);
    let usual = render(&s, &e, 96);
    e.set("relief", 50.0);
    let high = render(&s, &e, 96);
    let count = |p: &[f32]| {
        let pixels = p.as_chunks::<4>().0;
        let mut bare = 0;
        let mut strong = 0;
        for &[r, g, b, a] in pixels {
            assert_eq!(a, input[3]);
            assert!(r >= input[0] && g <= input[1] && g == b);
            bare += usize::from(r == input[0] && g == input[1]);
            strong += usize::from(r > 0.90 && g < 0.11);
        }
        assert!((pixels.len() * 4 / 10..pixels.len() * 6 / 10).contains(&bare), "{bare}");
        strong
    };
    let (a, b) = (count(&usual), count(&high));
    assert!(a > 96 * 96 / 5 && b > a + 96 * 96 / 10, "{a} {b}");
}

#[test]
fn the_texture_frays_a_border_without_strokes_and_detail_extends_the_fringe() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(B, &[0.8, 0.2, 0.2, 1.0]);
    s.fill_rect(Rect::new(48, 0, 96, 96), &[0.2, 0.8, 0.2, 1.0]);
    let fringe = |detail| {
        let mut e = GalleryEffect::new(GalleryFilter::RoughPastels);
        e.set("strokeLength", 0.0);
        e.set("strokeDetail", detail);
        let out = render(&s, &e, 96);
        out.as_chunks::<4>().0.iter().enumerate().filter(|(i, p)| i % 96 < 48 && p[1] > 0.22).count()
    };
    let (low, high) = (fringe(1.0), fringe(20.0));
    assert!(low > 0 && high > low * 2, "{low} {high}");
}

#[test]
fn long_strokes_carry_colour_up_and_right_but_leave_the_unlit_pixels_alone() {
    let mut s = gray();
    s.fill_rect(Rect::new(36, 36, 60, 60), &[1.0]);
    let mut e = GalleryEffect::new(GalleryFilter::RoughPastels);
    e.set("strokeLength", 40.0);
    e.set("strokeDetail", 20.0);
    let out = render(&s, &e, 96);
    let lit = |x: usize| (20..36).flat_map(|y| &out[y * 96 + x..y * 96 + x + 16]).filter(|&&v| v > 0.0).count();
    assert!(lit(60) > lit(20) + 8 && lit(60) < 180);
    assert!(out == render(&s, &e, 23));
    e.set("invert", 1.0);
    let inverted = render(&s, &e, 96);
    assert!(inverted != out);
    e.set("invert", 0.0);
    e.set_choice("light", "top");
    assert!(render(&s, &e, 96) == inverted);
}

#[test]
fn zero_relief_preserves_every_pixel_and_defaults_keep_the_checker_crisp() {
    let mut s = gray();
    for y in (0..96).step_by(8) {
        for x in (0..96).step_by(8) {
            if (x + y) % 16 == 0 {
                s.fill_rect(Rect::new(x, y, x + 8, y + 8), &[1.0]);
            }
        }
    }
    let mut e = GalleryEffect::new(GalleryFilter::RoughPastels);
    let out = render(&s, &e, 96);
    e.set("relief", 0.0);
    let input = s.read_region(B);
    assert!(input == render(&s, &e, 96));
    let contrast = out.iter().map(|v| (v - 0.5).abs()).sum::<f32>() / out.len() as f32;
    assert!(contrast > 0.43 && out != input, "{contrast}");
}

#[test]
fn detail_deepens_gradual_transitions_in_the_pastel_pixels() {
    let mut s = gray();
    for x in 0..96 {
        s.fill_rect(Rect::new(x, 0, x + 1, 96), &[(x + 64) as f32 / 255.0]);
    }
    let median = |detail| {
        let mut e = GalleryEffect::new(GalleryFilter::RoughPastels);
        e.set("strokeDetail", detail);
        let mut shades: Vec<_> = render(&s, &e, 96).into_iter().skip(48).step_by(96).filter(|&v| v < 112.0 / 255.0).collect();
        shades.sort_by(f32::total_cmp);
        shades[shades.len() / 2]
    };
    assert!(median(20.0) + 0.15 < median(4.0));
}

#[test]
fn zero_relief_keeps_out_of_range_float_pixels_exactly() {
    let mut s = Surface::new(PixelFormat::RGBA32F);
    s.fill_rect(B, &[1.25, 0.25, -0.5, 1.0]);
    s.fill_rect(Rect::new(0, 0, 48, 96), &[0.5, 0.25, 0.75, 0.5]);
    let input = s.read_region(B);
    let mut e = GalleryEffect::new(GalleryFilter::RoughPastels);
    e.set("relief", 0.0);
    assert!(render(&s, &e, 96) == input);
    assert!(render(&s, &e, 23) == input);
    // An effect that does something still works on the same document.
    e.set("relief", 50.0);
    assert!(render(&s, &e, 96) != input);
}
