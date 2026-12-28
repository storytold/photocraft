//! #25694 – BUG-BEVEL-EMBOSS-OUTER-BAND-ONE-PIXEL-SHORT.
//!
//! Our rule: an outer Smooth bevel shades `size` pixels outside the shape, reaching one pixel past
//! the last pixel the blur raised, as an outer Chisel bevel does.

use super::bevel::bevel_maps_for;
use super::*;

const N: usize = 40;
const SIZE: usize = 7;

fn shape() -> Map {
    let mut m = Map::new(N, N, 0.0);
    for y in 15..25 {
        for x in 15..25 {
            m.v[y * N + x] = 1.0;
        }
    }
    m
}

fn outer_smooth() -> Bevel {
    Bevel {
        enabled: true,
        style: BevelStyle::OuterBevel,
        technique: BevelTechnique::Smooth,
        depth: 1.0,
        up: true,
        size: SIZE as f32,
        soften: 0.0,
        angle: 90.0,
        altitude: 30.0,
        use_global_light: false,
        gloss_contour: Contour::Linear,
        gloss_anti_alias: false,
        highlight: photocraft_doc::FxCommon::new(BlendMode::Screen, 1.0),
        highlight_color: photocraft_color::Color::WHITE,
        shadow: photocraft_doc::FxCommon::new(BlendMode::Multiply, 1.0),
        shadow_color: photocraft_color::Color::BLACK,
        contour: None,
        texture: None,
    }
}

#[test]
fn outer_smooth_bevel_band_is_size_pixels_wide() {
    let tex = TextureCtx { rect: Rect::new(0, 0, 1, 1), patterns: &[], anchor: (0.0, 0.0) };
    let (maps, paint) = bevel_maps(&shape(), &outer_smooth(), &GlobalLight::default(), &tex, &PreparedPatterns::new(&[], PREPARED_PATTERN_BYTES));
    assert_eq!(paint, BevelPaint::Outer);
    let at = |m: &Map, x: usize, y: usize| m.v[y * N + x];
    // Light from the top: highlight above the shape, shadow below it, `SIZE` rows each.
    assert!(at(&maps[0], 20, 15 - SIZE) > 0.0, "highlight misses the outermost row");
    assert_eq!(at(&maps[0], 20, 14 - SIZE), 0.0);
    assert!(at(&maps[1], 20, 24 + SIZE) > 0.0, "shadow misses the outermost row");
    assert_eq!(at(&maps[1], 20, 25 + SIZE), 0.0);
}

/// Rows above the shape (top edge at y = 15) that the highlight shades.
fn highlight_rows(b: &Bevel, stroke_band: bool) -> usize {
    let tex = TextureCtx { rect: Rect::new(0, 0, 1, 1), patterns: &[], anchor: (0.0, 0.0) };
    let (maps, _) = bevel_maps_for(&shape(), b, &GlobalLight::default(), &tex, &PreparedPatterns::new(&[], PREPARED_PATTERN_BYTES), stroke_band);
    (0..15).filter(|y| maps[0].v[y * N + 20] > 0.0).count()
}

#[test]
fn outer_smooth_bevel_band_is_not_wider_than_size_for_even_sizes() {
    for size in [4.0, 6.0] {
        let b = Bevel { size, ..outer_smooth() };
        assert_eq!(highlight_rows(&b, false), size as usize, "size {size}");
    }
    assert_eq!(highlight_rows(&outer_smooth(), false), SIZE);
}

#[test]
fn softened_outer_smooth_bevel_does_not_reach_past() {
    let soft = Bevel { soften: 2.0, ..outer_smooth() };
    assert!(!bevel_geom(&soft).reach_past);
    assert!(bevel_geom(&outer_smooth()).reach_past);
}

#[test]
fn stroke_emboss_band_keeps_its_smooth_reach() {
    assert_eq!(highlight_rows(&outer_smooth(), true), SIZE - 1);
}
