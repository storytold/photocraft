//! Poster Edges rounds brightness while preserving hue and inks the darker side (#28491).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 256, 32);

fn poster(s: &Surface, levels: f32, width: f32, intensity: f32, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::PosterEdges);
    e.set("posterization", levels);
    e.set("edgeThickness", width);
    e.set("edgeIntensity", intensity);
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, B, B, None, tile, Some(B)).read_region(B)
}

fn gray() -> Surface {
    Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false))
}

#[test]
fn the_ramp_has_coarse_steps_at_zero_and_fine_steps_at_six() {
    let mut s = gray();
    for x in 0..256 {
        s.fill_rect(Rect::new(x, 0, x + 1, 32), &[x as f32 / 255.0]);
    }
    let row = |levels| {
        let mut row = poster(&s, levels, 2.0, 1.0, 256);
        row.truncate(256);
        assert!(row.is_sorted());
        row
    };
    // Each band is a plateau; the one-pixel transitions between them only add in-between values.
    let plateaus = |levels| {
        let row = row(levels);
        let mut runs = 0;
        let mut len = 1;
        for pair in row.windows(2) {
            if (pair[1] - pair[0]).abs() < 1e-6 {
                len += 1;
                continue;
            }
            runs += usize::from(len >= 8);
            len = 1;
        }
        runs + usize::from(len >= 8)
    };
    assert_eq!(plateaus(0.0), 3);
    assert_eq!(plateaus(2.0), 9);
    let mut fine = row(6.0);
    fine.dedup();
    assert!(fine.len() > 120);
}

#[test]
fn a_fine_texture_inside_one_band_stays_flat() {
    let mut s = gray();
    for y in 0..32 {
        for x in 0..256 {
            let v = if (x + y) % 2 == 0 { 81.0 } else { 111.0 };
            s.fill_rect(Rect::new(x, y, x + 1, y + 1), &[v / 255.0]);
        }
    }
    // Both tones round to 96 at Posterization 2, and the checker's own 3x3 average
    // stays below the ink threshold, so the band must come out as one flat tone.
    let band = 96.0 / 255.0;
    for intensity in [0.0, 1.0] {
        let p = poster(&s, 2.0, 2.0, intensity, 256);
        assert!(p[8 * 256 + 20..8 * 256 + 230].iter().all(|&v| (v - band).abs() < 1e-5));
    }
}

#[test]
fn equal_peaks_have_no_line_and_orange_keeps_its_hue() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(B, &[0.8, 0.2, 0.2, 0.5]);
    s.fill_rect(Rect::new(64, 0, 128, 32), &[0.2, 0.8, 0.2, 1.0]);
    s.fill_rect(Rect::new(128, 0, 192, 32), &[0.2, 0.2, 0.8, 1.0]);
    s.fill_rect(Rect::new(192, 0, 256, 32), &[1.0, 0.5, 0.0, 1.0]);
    for levels in [0.0, 2.0, 6.0] {
        let out = poster(&s, levels, 2.0, 10.0, 256);
        let row = out.as_chunks::<4>().0;
        for x in [63, 64, 127, 128] {
            let [r, g, b, a] = row[x];
            assert_eq!(r.max(g).max(b), row[32][0]);
            assert!((r.min(g).min(b) * 4.0 - row[32][0]).abs() < 0.01);
            assert_eq!(a, s.pixel(x as i32, 0)[3]);
        }
        let [r, g, b, _] = row[224];
        assert!((g / r - 0.5).abs() < 0.01 && b == 0.0);
    }
}

#[test]
fn a_thicker_line_reaches_further_into_grey_and_leaves_white_clean() {
    let mut s = gray();
    s.fill_rect(B, &[0.5]);
    s.fill_rect(Rect::new(128, 0, 256, 32), &[1.0]);
    let render = |w, i| poster(&s, 2.0, w, i, 256);
    let soft = render(2.0, 0.0);
    let bold = render(2.0, 10.0);
    assert!(bold[126] + 0.1 < soft[126] && soft[126] < soft[110]);
    let thin = render(0.0, 1.0);
    let wide = render(10.0, 1.0);
    assert!(wide[122] + 0.05 < thin[122]);
    assert!(wide[129..150].iter().all(|&v| v == 1.0));
    assert!(wide == poster(&s, 2.0, 10.0, 1.0, 21));
}

#[test]
fn bold_lines_leave_small_white_checks_readable() {
    let mut s = gray();
    for y in 0..4 {
        for x in 0..32 {
            if (x + y) % 2 == 1 {
                s.fill_rect(Rect::new(8 * x, 8 * y, 8 * x + 8, 8 * y + 8), &[1.0]);
            }
        }
    }
    let p = poster(&s, 2.0, 2.0, 10.0, 256);
    assert!(p.iter().sum::<f32>() / p.len() as f32 > 0.35);
    assert!(p.contains(&0.0) && p.contains(&1.0));
}
