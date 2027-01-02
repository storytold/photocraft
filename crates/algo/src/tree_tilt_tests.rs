//! #32281: Camera Tilt (0–24, default 0) changes the view of a tree while keeping the foot of the
//! trunk anchored in place across all four tree kinds (branching, conifer, palm and bamboo).

use super::render2::*;
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

const CANVAS: Rect = Rect::new(0, 0, 240, 240);

/// Representative `baseTreeType` for each of the four habits (Branching, Conifer, Palm, Bamboo),
/// plus Weeping Willow whose branches droop past the trunk foot.
const KINDS: [(u32, &str); 5] = [(1, "Oak (branching)"), (3, "Pine (conifer)"), (4, "Palm"), (8, "Bamboo"), (6, "Weeping Willow (drooping branching)")];

fn raster(spec: &TreeSpec, area: Rect) -> (Surface, Vec<f32>) {
    let mut surface = Surface::new(PixelFormat::RGBA8);
    composite(&mut surface, &tree(spec, area), area, None);
    let px = surface.read_region(area);
    (surface, px)
}

fn trunk_foot(prims: &[Prim]) -> (f32, f32, f32) {
    match prims[0].shape {
        Shape::Capsule { a, ra, .. } => (a.0, a.1, ra),
        Shape::Ellipse { c, rx, .. } => (c.0, c.1, rx),
    }
}

fn all_finite(prims: &[Prim]) -> bool {
    prims.iter().all(|p| match p.shape {
        Shape::Capsule { a, b, ra, rb } => a.0.is_finite() && a.1.is_finite() && b.0.is_finite() && b.1.is_finite() && ra.is_finite() && rb.is_finite(),
        Shape::Ellipse { c, rx, ry, angle } => c.0.is_finite() && c.1.is_finite() && rx.is_finite() && ry.is_finite() && angle.is_finite(),
    })
}

#[test]
fn tilt_zero_matches_default_bit_for_bit() {
    for (kind, name) in KINDS {
        let base = TreeSpec { base_tree_type: kind, ..Default::default() };
        let explicit_zero = TreeSpec { tilt: 0.0, ..base.clone() };
        let p_base = tree(&base, CANVAS);
        let p_zero = tree(&explicit_zero, CANVAS);
        assert_eq!(p_base, p_zero, "{name}: tilt 0 differs from default");
        assert_eq!(raster(&base, CANVAS).1, raster(&explicit_zero, CANVAS).1, "{name}: pixels differ at tilt 0");
    }
}

#[test]
fn tilt_changes_view_and_keeps_trunk_foot_anchored_for_all_four_kinds() {
    for (kind, name) in KINDS {
        let s0 = TreeSpec { base_tree_type: kind, tilt: 0.0, ..Default::default() };
        let s12 = TreeSpec { tilt: 12.0, ..s0.clone() };
        let s24 = TreeSpec { tilt: 24.0, ..s0.clone() };

        let (p0, p12, p24) = (tree(&s0, CANVAS), tree(&s12, CANVAS), tree(&s24, CANVAS));
        let ((surf0, px0), (surf12, px12), (surf24, px24)) = (raster(&s0, CANVAS), raster(&s12, CANVAS), raster(&s24, CANVAS));

        // Larger tilt visibly changes the rendered tree and foreshortens its height.
        assert_ne!(px0, px12, "{name}: tilt 12 did not change pixels");
        assert_ne!(px12, px24, "{name}: tilt 24 did not change pixels vs 12");
        assert_ne!(px0, px24, "{name}: tilt 24 did not change pixels vs 0");

        let (b0, b12, b24) = (surf0.content_bounds(), surf12.content_bounds(), surf24.content_bounds());
        assert!(b12.height() < b0.height(), "{name}: tilt 12 should foreshorten height ({b12:?} vs {b0:?})");
        assert!(b24.height() < b12.height(), "{name}: tilt 24 should foreshorten further ({b24:?} vs {b12:?})");

        // The foot of the trunk stays in place across tilt values.
        let (f0, f12, f24) = (trunk_foot(&p0), trunk_foot(&p12), trunk_foot(&p24));
        assert!((f0.0 - f12.0).abs() < 1e-4 && (f0.1 - f12.1).abs() < 1e-4, "{name}: foot moved at tilt 12 ({f0:?} -> {f12:?})");
        assert!((f0.0 - f24.0).abs() < 1e-4 && (f0.1 - f24.1).abs() < 1e-4, "{name}: foot moved at tilt 24 ({f0:?} -> {f24:?})");
        assert!((f0.2 - f24.2).abs() < 1e-4, "{name}: trunk base radius changed at tilt 24 ({f0:?} -> {f24:?})");
    }
}

#[test]
fn tilt_handles_extremes_and_tiny_canvas_without_nan() {
    for area in [CANVAS, Rect::new(0, 0, 1, 1), Rect::EMPTY] {
        for tilt in [0.0, 24.0, -10.0, 99.0, f32::NAN, f32::INFINITY] {
            let spec = TreeSpec { base_tree_type: 1, tilt, ..Default::default() };
            let prims = tree(&spec, area);
            assert!(all_finite(&prims), "non-finite primitive for area={area:?} tilt={tilt}");
        }
    }
    // Out-of-range tilt clamps cleanly to 0..=24.
    assert_eq!(tree(&TreeSpec { tilt: -5.0, ..Default::default() }, CANVAS), tree(&TreeSpec { tilt: 0.0, ..Default::default() }, CANVAS));
    assert_eq!(tree(&TreeSpec { tilt: 99.0, ..Default::default() }, CANVAS), tree(&TreeSpec { tilt: 24.0, ..Default::default() }, CANVAS));
}
