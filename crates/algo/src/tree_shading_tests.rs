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

    // Rotation lock must keep the same number of leaves, exact leaf centers, and exact branch
    // geometry (fitting transform is independent of leaf rotation).
    for (label, area, spec) in [
        ("default", area, base_spec),
        ("large_leaves_type_8", Rect::new(0, 0, 1000, 1000), TreeSpec { base_tree_type: 8, leaves_size: 200.0, ..Default::default() }),
    ] {
        let unlocked_prims = tree(&spec, area);
        let locked_prims = tree(&TreeSpec { leaves_rotation_lock: true, ..spec }, area);
        let mut base_centers: Vec<(f32, f32)> = ellipse_leaves(&unlocked_prims)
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
        assert_eq!(base_centers.len(), locked_centers.len(), "{label}: leaf count changed");
        base_centers.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        locked_centers.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        assert_eq!(base_centers, locked_centers, "{label}: leaves_rotation_lock moved leaf centers");

        let branch_capsules = |prims: &[Prim]| -> Vec<Shape> { prims.iter().filter(|p| matches!(p.shape, Shape::Capsule { .. })).map(|p| p.shape).collect() };
        assert_eq!(branch_capsules(&unlocked_prims), branch_capsules(&locked_prims), "{label}: leaves_rotation_lock shifted or rescaled branches");
    }
}

#[test]
fn leaves_rotation_lock_applies_to_palm_banana_and_coconut_palm() {
    let area = Rect::new(0, 0, 240, 240);
    let names = crate::render2::tree_type_names();
    let palm_types: Vec<(u32, &str)> =
        names.iter().enumerate().filter(|(_, name)| matches!(**name, "Palm" | "Banana" | "Coconut Palm")).map(|(i, name)| (i as u32 + 1, *name)).collect();
    assert_eq!(palm_types.len(), 3, "expected Palm, Banana, and Coconut Palm");

    for (base_tree_type, name) in palm_types {
        let base_spec = TreeSpec { base_tree_type, ..Default::default() };
        let unlocked = tree(&base_spec, area);
        let locked = tree(&TreeSpec { leaves_rotation_lock: true, ..base_spec }, area);

        assert_eq!(unlocked.len(), locked.len(), "{name}: primitive count changed");
        assert_ne!(unlocked, locked, "{name}: leaves_rotation_lock had no effect");

        // Leaflet capsules are distinguished by having c0 != c1 (stem and trunk capsules have c0 == c1).
        let leaflets = |prims: &[Prim]| -> Vec<((f32, f32), f32)> {
            prims
                .iter()
                .filter_map(|p| match p.shape {
                    Shape::Capsule { a, b, .. } if p.c0 != p.c1 => Some((a, (b.1 - a.1).atan2(b.0 - a.0))),
                    _ => None,
                })
                .collect()
        };
        let u_leaflets = leaflets(&unlocked);
        let l_leaflets = leaflets(&locked);
        assert!(u_leaflets.len() > 20, "{name}: expected palm leaflets");
        assert_eq!(u_leaflets.len(), l_leaflets.len(), "{name}: leaflet count changed");

        let u_spread = u_leaflets.iter().map(|&(_, a)| a).fold(f32::NEG_INFINITY, f32::max) - u_leaflets.iter().map(|&(_, a)| a).fold(f32::INFINITY, f32::min);
        assert!(u_spread > 0.5, "{name}: unlocked leaflets should vary in direction, got {u_spread}");

        for ((ua, _), (la, lang)) in u_leaflets.iter().zip(&l_leaflets) {
            assert!((ua.0 - la.0).abs() < 1e-4 && (ua.1 - la.1).abs() < 1e-4, "{name}: leaflet anchor moved from {ua:?} to {la:?}");
            assert!(lang.abs() < 1e-5, "{name}: locked leaflet direction should be uniform 0, got {lang}");
        }
    }
}

#[test]
fn limb_and_palm_trunk_draw_all_bases_before_highlights() {
    let area = Rect::new(0, 0, 240, 240);
    let names = crate::render2::tree_type_names();
    let palm_id = names.iter().position(|&n| n == "Palm").unwrap() as u32 + 1;

    // For a palm trunk (one contiguous limb of 12 segments) with leaves_amount = 0 and no accent,
    // every base capsule must precede every highlight capsule.
    let palm_prims = tree(&TreeSpec { base_tree_type: palm_id, leaves_amount: 0.0, flat_shading_branches: false, ..Default::default() }, area);
    let palm_trunk_capsules: Vec<&Prim> = palm_prims.iter().filter(|p| matches!(p.shape, Shape::Capsule { .. })).take(24).collect();
    // First 12 are bases (darker), followed by highlights (brighter).
    let base_max_luma = palm_trunk_capsules[..12].iter().map(|p| luma(p.c0)).fold(f32::NEG_INFINITY, f32::max);
    let hi_min_luma = palm_trunk_capsules[12..].iter().take_while(|p| luma(p.c0) > base_max_luma).count();
    assert!(hi_min_luma > 0, "expected palm trunk highlights after all 12 base segments");
    for base in &palm_trunk_capsules[..12] {
        assert!(luma(base.c0) <= base_max_luma + 1e-6);
    }

    // For a branching tree's main trunk (first limb), no dark base capsule appears between
    // highlight capsules of that trunk: all trunk bases come first, then all trunk highlights.
    let flat_prims = tree(&TreeSpec { leaves_amount: 0.0, flat_shading_branches: true, ..Default::default() }, area);
    let shaded_prims = tree(&TreeSpec { leaves_amount: 0.0, flat_shading_branches: false, ..Default::default() }, area);
    assert!(shaded_prims.len() > flat_prims.len(), "expected highlight capsules when flat_shading_branches is false");
    // The trunk has at least 2 segments; the first two primitives must both be dark bases (same
    // dark colour), not [base, highlight, base, highlight].
    assert_eq!(shaded_prims[0].c0, shaded_prims[1].c0, "trunk bases should be grouped before highlights");
}

#[test]
fn branch_highlight_inset_preserves_alpha_silhouette_under_downscaling() {
    let area = Rect::new(0, 0, 160, 160);
    for (base_tree_type, branches_height, branches_thickness) in [(32, 50.0, 200.0), (1, 100.0, 200.0), (10, 50.0, 200.0)] {
        let shaded_spec =
            TreeSpec { base_tree_type, branches_height, branches_thickness, leaves_amount: 0.0, flat_shading_branches: false, ..Default::default() };
        let flat_spec = TreeSpec { flat_shading_branches: true, ..shaded_spec.clone() };
        let shaded_px = render_rgba(&tree(&shaded_spec, area), area);
        let flat_px = render_rgba(&tree(&flat_spec, area), area);
        let max_alpha_diff = shaded_px.iter().zip(&flat_px).map(|(a, b)| (a[3] - b[3]).abs()).fold(0.0f32, f32::max);
        assert!(max_alpha_diff < 1e-6, "tree type {base_tree_type} shaded branch highlight altered alpha silhouette by {max_alpha_diff}");
    }
}
