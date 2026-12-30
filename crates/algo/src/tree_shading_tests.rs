use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::render2::{Prim, Shape, TreeSpec, composite, tree};

fn luma(c: [f32; 4]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn render_rgba(prims: &[Prim], area: Rect) -> Vec<[f32; 4]> {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    composite(&mut surface, prims, area, None);
    let raw = surface.read_region(area);
    raw.as_chunks::<4>().0.to_vec()
}

fn ellipse_leaves(prims: &[Prim]) -> Vec<&Prim> {
    prims.iter().filter(|p| matches!(p.shape, Shape::Ellipse { .. })).collect()
}

#[test]
fn flat_shading_branches_switches_trunk_between_two_tone_and_flat() {
    let area = Rect::new(0, 0, 240, 240);
    for light_direction in [1, 3, 5] {
        let shaded_spec = TreeSpec { light_direction, leaves_amount: 0.0, flat_shading_branches: false, ..Default::default() };
        let flat_spec = TreeSpec { flat_shading_branches: true, ..shaded_spec.clone() };

        let shaded_px = render_rgba(&tree(&shaded_spec, area), area);
        let flat_px = render_rgba(&tree(&flat_spec, area), area);

        // Sample opaque pixels along a horizontal band across the lower trunk.
        let w = area.width() as usize;
        let sample_row = |px: &[[f32; 4]]| -> Vec<(usize, f32)> {
            (185..205)
                .flat_map(|y| {
                    (0..w).filter_map(move |x| {
                        let p = px[y * w + x];
                        (p[3] > 0.99).then_some((x, luma(p)))
                    })
                })
                .collect()
        };

        let shaded_trunk = sample_row(&shaded_px);
        let flat_trunk = sample_row(&flat_px);
        assert!(shaded_trunk.len() > 20, "expected opaque trunk pixels at light_direction={light_direction}");
        assert_eq!(shaded_trunk.len(), flat_trunk.len(), "flat_shading_branches should not change trunk width");

        let min_x = shaded_trunk.iter().map(|&(x, _)| x).min().unwrap();
        let max_x = shaded_trunk.iter().map(|&(x, _)| x).max().unwrap();
        let mid_x = (min_x + max_x) / 2;

        let mean = |xs: &[(usize, f32)], pred: &dyn Fn(usize) -> bool| -> f32 {
            let mut sum = 0.0;
            let mut n = 0usize;
            for &(x, l) in xs {
                if pred(x) {
                    sum += l;
                    n += 1;
                }
            }
            sum / n.max(1) as f32
        };

        let left_luma = mean(&shaded_trunk, &|x| x < mid_x);
        let right_luma = mean(&shaded_trunk, &|x| x > mid_x);
        if light_direction == 5 {
            assert!(right_luma > left_luma * 1.15, "right side should be brighter for right light: left={left_luma}, right={right_luma}");
        } else {
            assert!(left_luma > right_luma * 1.15, "left side should be brighter for light_direction={light_direction}: left={left_luma}, right={right_luma}");
        }

        let flat_min = flat_trunk.iter().map(|&(_, l)| l).fold(f32::INFINITY, f32::min);
        let flat_max = flat_trunk.iter().map(|&(_, l)| l).fold(f32::NEG_INFINITY, f32::max);
        assert!(flat_max - flat_min < 1e-4, "flat_shading_branches should give one even colour, got spread {}", flat_max - flat_min);
    }
}

#[test]
fn enhance_contrast_leaves_widens_leaf_brightness_range() {
    let area = Rect::new(0, 0, 240, 240);
    let base = tree(&TreeSpec::default(), area);
    let contrast = tree(&TreeSpec { enhance_contrast_leaves: true, ..Default::default() }, area);

    let spread = |prims: &[Prim]| -> (f32, f32) {
        let leaves = ellipse_leaves(prims);
        assert!(!leaves.is_empty());
        let lo = leaves.iter().map(|p| luma(p.c0)).fold(f32::INFINITY, f32::min);
        let hi = leaves.iter().map(|p| luma(p.c0)).fold(f32::NEG_INFINITY, f32::max);
        (lo, hi)
    };

    let (base_lo, base_hi) = spread(&base);
    let (con_lo, con_hi) = spread(&contrast);
    assert!(con_hi - con_lo > (base_hi - base_lo) * 1.25, "contrast spread {} should exceed base {}", con_hi - con_lo, base_hi - base_lo);
    assert!(con_lo < base_lo, "dark leaves should get darker: {con_lo} vs {base_lo}");
    assert!(con_hi > base_hi, "lit leaves should get brighter: {con_hi} vs {base_hi}");
}

#[test]
fn flat_shading_leaves_and_legacy_alias_make_leaves_uniform() {
    let area = Rect::new(0, 0, 240, 240);
    let defaults: TreeSpec = serde_json::from_str("{}").unwrap();
    assert!(!defaults.flat_shading_leaves);
    assert!(!defaults.enhance_contrast_leaves);
    assert!(!defaults.flat_shading_branches);
    assert!(!defaults.leaves_rotation_lock);

    let via_alias: TreeSpec = serde_json::from_str(r#"{"flatShading": true}"#).unwrap();
    let via_new: TreeSpec = serde_json::from_str(r#"{"flatShadingLeaves": true}"#).unwrap();
    assert_eq!(via_alias, via_new);
    assert!(via_alias.flat_shading_leaves);

    let flat = tree(&via_alias, area);
    let leaves = ellipse_leaves(&flat);
    assert!(!leaves.is_empty());
    let first = leaves[0].c0;
    for leaf in &leaves {
        assert_eq!(leaf.c0, first, "all flat-shaded leaves should share one colour");
        assert_eq!(leaf.c1, first, "flat-shaded leaves should have no centre-to-rim gradient");
    }

    // With all four options on, leaves stay flat and uniform.
    let all_on = tree(
        &TreeSpec { flat_shading_leaves: true, enhance_contrast_leaves: true, flat_shading_branches: true, leaves_rotation_lock: true, ..Default::default() },
        area,
    );
    let all_on_leaves = ellipse_leaves(&all_on);
    for leaf in &all_on_leaves {
        assert_eq!(leaf.c0, first);
        assert_eq!(leaf.c1, first);
    }
}

#[test]
fn leaves_rotation_lock_gives_all_leaves_the_same_direction() {
    let area = Rect::new(0, 0, 240, 240);
    let unlocked = tree(&TreeSpec::default(), area);
    let locked = tree(&TreeSpec { leaves_rotation_lock: true, ..Default::default() }, area);

    let angles = |prims: &[Prim]| -> Vec<f32> {
        prims
            .iter()
            .filter_map(|p| match p.shape {
                Shape::Ellipse { angle, .. } => Some(angle),
                Shape::Capsule { .. } => None,
            })
            .collect()
    };

    let u = angles(&unlocked);
    let l = angles(&locked);
    assert_eq!(u.len(), l.len());
    assert!(u.len() > 20);
    let u_spread = u.iter().copied().fold(f32::NEG_INFINITY, f32::max) - u.iter().copied().fold(f32::INFINITY, f32::min);
    assert!(u_spread > 0.5, "unlocked leaves should vary in angle, got spread {u_spread}");
    assert!(l.iter().all(|&a| (a - l[0]).abs() < 1e-6), "locked leaves should all share one angle");
}

#[test]
fn shading_and_rotation_flags_do_not_change_tree_shape_or_leaf_places() {
    let area = Rect::new(0, 0, 200, 200);
    let base_spec = TreeSpec::default();
    let base_prims = tree(&base_spec, area);
    let base_rgba = render_rgba(&base_prims, area);

    // Leaf shading and branch flat shading must leave every leaf position and the alpha silhouette unchanged.
    for variant in [
        TreeSpec { flat_shading_leaves: true, ..base_spec.clone() },
        TreeSpec { enhance_contrast_leaves: true, ..base_spec.clone() },
        TreeSpec { flat_shading_branches: true, ..base_spec.clone() },
    ] {
        let var_prims = tree(&variant, area);
        let var_rgba = render_rgba(&var_prims, area);
        let max_alpha_diff = base_rgba.iter().zip(&var_rgba).map(|(a, b)| (a[3] - b[3]).abs()).fold(0.0f32, f32::max);
        assert!(max_alpha_diff < 1e-4, "variant {variant:?} changed tree alpha silhouette by {max_alpha_diff}");

        let base_centers: Vec<(f32, f32)> = {
            let mut v: Vec<(f32, f32)> = ellipse_leaves(&base_prims)
                .into_iter()
                .filter_map(|p| match p.shape {
                    Shape::Ellipse { c, .. } => Some(c),
                    Shape::Capsule { .. } => None,
                })
                .collect();
            v.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
            v
        };
        let var_centers: Vec<(f32, f32)> = {
            let mut v: Vec<(f32, f32)> = ellipse_leaves(&var_prims)
                .into_iter()
                .filter_map(|p| match p.shape {
                    Shape::Ellipse { c, .. } => Some(c),
                    Shape::Capsule { .. } => None,
                })
                .collect();
            v.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
            v
        };
        assert_eq!(base_centers, var_centers, "variant {variant:?} moved leaf positions");
    }

    // Rotation lock must keep the same number of leaves and keep every leaf at the same place
    // (allowing only the tiny bounding-box rescale from rotating outermost leaf ellipses).
    let locked_prims = tree(&TreeSpec { leaves_rotation_lock: true, ..base_spec }, area);
    let mut base_centers: Vec<(f32, f32)> = ellipse_leaves(&base_prims)
        .into_iter()
        .filter_map(|p| match p.shape {
            Shape::Ellipse { c, .. } => Some(c),
            Shape::Capsule { .. } => None,
        })
        .collect();
    let mut locked_centers: Vec<(f32, f32)> = ellipse_leaves(&locked_prims)
        .into_iter()
        .filter_map(|p| match p.shape {
            Shape::Ellipse { c, .. } => Some(c),
            Shape::Capsule { .. } => None,
        })
        .collect();
    assert_eq!(base_centers.len(), locked_centers.len());
    base_centers.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    locked_centers.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let max_shift = base_centers.iter().zip(&locked_centers).map(|(a, b)| (a.0 - b.0).hypot(a.1 - b.1)).fold(0.0f32, f32::max);
    assert!(max_shift < 2.0, "leaves_rotation_lock shifted leaf centers by {max_shift} px");
}
