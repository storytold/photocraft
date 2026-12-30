//! Underpainting limits the texture and softening to the neighbourhood of edges (#28510).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(-16, -24, 144, 72);

fn paint(s: &Surface, e: &GalleryEffect, tile: i32) -> Vec<f32> {
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e.clone()] }, B, B, None, tile, Some(B)).read_region(B)
}

fn gray() -> Surface {
    Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false))
}

#[test]
fn maximum_relief_leaves_flat_colours_and_alpha_alone_across_tiles() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(B, &[0.78, 0.2, 0.2, 0.6]);
    s.fill_rect(Rect::new(64, -24, 144, 72), &[1.0; 4]);
    let input = s.read_region(B);
    let mut e = GalleryEffect::new(GalleryFilter::Underpainting);
    e.set("brushSize", 40.0);
    e.set("textureCoverage", 40.0);
    e.set("relief", 50.0);
    for kind in ["canvas", "brick", "burlap", "sandstone"] {
        assert!(e.set_choice("texture", kind));
        let out = paint(&s, &e, 160);
        assert!(input != out);
        for (i, (a, b)) in input.as_chunks::<4>().0.iter().zip(out.as_chunks::<4>().0).enumerate() {
            if !(40..120).contains(&(i % 160)) {
                assert_eq!(a, b, "{kind}");
            }
            assert_eq!(a[3], b[3]);
        }
        assert!(out == paint(&s, &e, 31), "{kind}");
    }
}

#[test]
fn coverage_widens_the_soft_edge_even_without_relief() {
    let mut s = gray();
    s.fill_rect(Rect::new(64, -24, 144, 72), &[1.0]);
    let width = |coverage| {
        let mut e = GalleryEffect::new(GalleryFilter::Underpainting);
        e.set("textureCoverage", coverage);
        e.set("relief", 0.0);
        let p = paint(&s, &e, 160);
        p[..80].iter().filter(|&&v| v > 0.0).count()
    };
    let (low, normal, high) = (width(0.0), width(16.0), width(40.0));
    assert!(low > 0 && low < normal && normal < high, "{low}, {normal}, {high}");
}

/// What the relief adds: the output minus the same effect with Relief 0.
fn streak(s: &Surface, e: &GalleryEffect) -> Vec<f32> {
    let mut flat = e.clone();
    flat.set("relief", 0.0);
    paint(s, e, 160).iter().zip(paint(s, &flat, 160)).map(|(a, b)| a - b).collect()
}

#[test]
fn canvas_streaks_run_along_a_horizontal_edge_and_invert_reverses_the_light() {
    let mut s = gray();
    s.fill_rect(Rect::new(-16, 24, 144, 72), &[1.0]);
    let mut e = GalleryEffect::new(GalleryFilter::Underpainting);
    let p = paint(&s, &e, 160);
    e.set("invert", 1.0);
    let opposite = paint(&s, &e, 160);
    assert!(opposite != p);
    e.set("invert", 0.0);
    e.set_choice("light", "bottom");
    assert!(opposite == paint(&s, &e, 160));
    // The shade is scaled by the distance to the edge, which is constant along an edge but falls
    // steeply across it. So look only along lines parallel to an edge, and divide each step
    // between neighbours by the line's own spread: what is left is how fast the texture varies.
    // Along the horizontal edge Canvas is stretched, so it must vary more slowly than along the
    // vertical edge.
    let mut vertical = gray();
    vertical.fill_rect(Rect::new(64, -24, 144, 72), &[1.0]);
    let (horizontal, vertical) = (streak(&s, &e), streak(&vertical, &e));
    let roughness = |streak: &[f32], start: usize, stride: usize, len: usize| {
        let line: Vec<f32> = (0..len).map(|k| streak[start + k * stride]).collect();
        let mean = line.iter().sum::<f32>() / len as f32;
        let spread = line.iter().map(|v| (v - mean).abs()).sum::<f32>();
        assert!(spread > 0.0);
        line.windows(2).map(|w| (w[0] - w[1]).abs()).sum::<f32>() / spread
    };
    // The edges lie at row 48 and column 80 of the 160 px wide region; stay clear of its borders.
    let along_x = (46..=50).map(|row| roughness(&horizontal, row * 160 + 20, 1, 120)).sum::<f32>();
    let along_y = (78..=82).map(|col| roughness(&vertical, 16 * 160 + col, 160, 64)).sum::<f32>();
    assert!(along_x < 0.45 * along_y, "{along_x} {along_y}");
}

#[test]
fn even_the_smallest_brush_softens_a_fine_checker() {
    let mut s = gray();
    for y in (-24..72).step_by(8) {
        for x in (-16..144).step_by(8) {
            if (x + y) % 16 == 0 {
                s.fill_rect(Rect::new(x, y, x + 8, y + 8), &[1.0]);
            }
        }
    }
    let contrast = |size| {
        let mut e = GalleryEffect::new(GalleryFilter::Underpainting);
        e.set("brushSize", size);
        let p = paint(&s, &e, 160);
        let m = p.iter().sum::<f32>() / p.len() as f32;
        (p.iter().map(|v| (v - m).powi(2)).sum::<f32>() / p.len() as f32).sqrt()
    };
    let (small, usual, large) = (contrast(0.0), contrast(6.0), contrast(40.0));
    assert!(small < 0.24 && (small - usual).abs() < 0.06 && large > usual + 0.07, "{small} {usual} {large}");
}
