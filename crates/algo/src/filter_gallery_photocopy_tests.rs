use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const BLACK: [f32; 3] = [0.0; 3];
const WHITE: [f32; 3] = [1.0; 3];
/// Red of the Background the tests use; the Foreground is black, so red runs from 0 (full ink) to this.
const PAPER: f32 = 0.2;

/// `left` and `right` meet in the middle of a 128 px wide image: the red channel along a row.
fn across_edge(left: [f32; 3], right: [f32; 3], detail: f32, darkness: f32) -> Vec<f32> {
    let b = Rect::new(0, 0, 128, 16);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in b.y0..b.y1 {
        for x in b.x0..b.x1 {
            let [r, g, b] = if x < 64 { left } else { right };
            s.write_pixel(x, y, &[r, g, b, 1.0]);
        }
    }
    let mut e = GalleryEffect::new(GalleryFilter::Photocopy);
    e.set("detail", detail);
    e.set("darkness", darkness);
    e.background = [PAPER, 0.6, 0.8, 1.0];
    let fp = FilterParams::FilterGallery { effects: vec![e] };
    let out = apply_tiled(&s, &fp, b, b, None, 256, Some(b)).read_region(b);
    out.as_chunks::<4>().0.iter().skip(8 * 128).take(128).map(|p| p[0]).collect()
}

fn is_paper(v: f32) -> bool {
    (v - PAPER).abs() < 1e-6
}

#[test]
fn photocopy_inks_only_the_darker_side_of_edges() {
    for darkness in [1.0, 8.0, 50.0] {
        let row = across_edge(BLACK, WHITE, 7.0, darkness);
        assert!(is_paper(row[0]), "flat black stays paper at {darkness}: {}", row[0]);
        assert!(row[64..].iter().all(|&v| is_paper(v)), "the lighter side stays paper at {darkness}");
        assert!(row[63] < 0.1, "a band beside the edge at {darkness}: {}", row[63]);
    }
    assert!(across_edge(BLACK, WHITE, 7.0, 1.0).iter().all(|&v| v > 0.01), "Darkness 1 never reaches the Foreground");
}

#[test]
fn photocopy_detail_sets_the_width_of_the_bands() {
    let width = |detail: f32| across_edge(BLACK, WHITE, detail, 8.0).iter().filter(|&&v| !is_paper(v)).count();
    let (thin, medium, wide) = (width(1.0), width(7.0), width(24.0));
    assert!((1..=2).contains(&thin), "Detail 1 draws a thin outline: {thin}");
    assert!(thin < medium && medium < wide, "{thin} {medium} {wide}");
}

#[test]
fn photocopy_draws_nothing_between_colors_of_equal_average() {
    let row = across_edge([0.8, 0.2, 0.2], [0.2, 0.8, 0.2], 7.0, 50.0);
    assert!(row.iter().all(|&v| is_paper(v)), "{row:?}");
}
