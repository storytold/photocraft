//! #25694 – BUG-BEVEL-EMBOSS-OUTER-BAND-ONE-PIXEL-SHORT.
//!
//! Our rule: an outer Smooth bevel shades `size` pixels outside the shape, reaching one pixel past
//! the last pixel the blur raised, as an outer Chisel bevel does.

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
