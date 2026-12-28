//! #25690 - BUG-BEVEL-EMBOSS-ALTITUDE-ZERO-SHADOW.
//!
//! An inner bevel lit from the horizon (altitude 0) casts no shadow on the edge that faces away
//! from the light; the other altitudes and styles keep their shading.

use super::*;

const N: usize = 40;

fn bevel(style: BevelStyle, altitude: f32) -> Bevel {
    Bevel {
        enabled: true,
        style,
        technique: BevelTechnique::Smooth,
        depth: 1.0,
        up: true,
        size: 5.0,
        soften: 0.0,
        angle: 90.0,
        altitude,
        use_global_light: false,
        gloss_contour: Contour::Linear,
        gloss_anti_alias: false,
        highlight: photocraft_doc::FxCommon::new(BlendMode::Screen, 0.75),
        highlight_color: photocraft_color::Color::WHITE,
        shadow: photocraft_doc::FxCommon::new(BlendMode::Multiply, 0.75),
        shadow_color: photocraft_color::Color::BLACK,
        contour: None,
        texture: None,
    }
}

/// Highlight and shadow maps of a square covering 10..30, lit from the top.
fn maps(style: BevelStyle, altitude: f32) -> Vec<Map> {
    let mut shape = Map::new(N, N, 0.0);
    for y in 10..30 {
        for x in 10..30 {
            shape.v[y * N + x] = 1.0;
        }
    }
    let tex = TextureCtx { rect: Rect::new(0, 0, 1, 1), patterns: &[], anchor: (0.0, 0.0) };
    bevel_maps(&shape, &bevel(style, altitude), &GlobalLight::default(), &tex, &PreparedPatterns::new(&[], PREPARED_PATTERN_BYTES)).0
}

#[test]
fn altitude_zero_inner_bevel_does_not_darken_the_far_edge() {
    let m = maps(BevelStyle::InnerBevel, 0.0);
    // Bottom edge faces away from the light: no shadow anywhere on the layer.
    assert!(m[1].v.iter().all(|&v| v == 0.0));
    // The top edge facing the light is still lit.
    assert!(m[0].v[10 * N + 20] > 0.5);
}

#[test]
fn nonzero_altitude_still_shades_the_far_edge() {
    let m = maps(BevelStyle::InnerBevel, 30.0);
    assert!(m[1].v[29 * N + 20] > 0.5);
}

#[test]
fn altitude_zero_emboss_keeps_its_shadow() {
    let m = maps(BevelStyle::Emboss, 0.0);
    assert!(m[1].v.iter().any(|&v| v > 0.0));
}

#[test]
fn negative_altitude_inner_bevel_keeps_its_shadow() {
    let m = maps(BevelStyle::InnerBevel, -30.0);
    assert!(m[1].v[29 * N + 20] > 0.5);
}

#[test]
fn altitude_near_180_inner_bevel_keeps_its_shadow() {
    // sin(179.99°) is about 1.7e-4, but the altitude is not near 0: the light comes from the
    // bottom, so the top edge is the far edge and keeps the shading it had.
    let m = maps(BevelStyle::InnerBevel, 179.99);
    assert!(m[1].v[10 * N + 20] > 0.5);
}

#[test]
fn horizon_lit_covers_only_the_altitudes_near_zero() {
    assert!(horizon_lit(0.0));
    assert!(horizon_lit(0.05));
    assert!(!horizon_lit(0.06));
    assert!(!horizon_lit(-0.01));
    assert!(!horizon_lit(179.99));
    assert!(!horizon_lit(30.0));
}
