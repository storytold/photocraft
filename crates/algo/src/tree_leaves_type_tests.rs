//! #32279: Filter › Render › Tree `leaves_type` (1–16) chooses the leaf shape when `default_leaves` is off,
//! leaves every tree identical when `default_leaves` is on or `leaves_type` is `None`, keeps bare trees bare,
//! and gives Oak a denser crown with shape 1.

use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::render2::{LEAF_TYPES, TreeSpec, composite, leaf_type_prims, tree};

fn render_surface(spec: &TreeSpec) -> Surface {
    let area = Rect::new(0, 0, 160, 160);
    let prims = tree(spec, area);
    let mut surface = Surface::new(PixelFormat::RGBA8);
    composite(&mut surface, &prims, area, None);
    surface
}

fn opaque_pixels(surface: &Surface) -> usize {
    (0..160).flat_map(|y| (0..160).map(move |x| (x, y))).filter(|&(x, y)| surface.rgba(x, y)[3] > 0.06).count()
}

#[test]
fn default_leaves_on_ignores_leaves_type_and_omitted_leaves_type_keeps_tree_shape() {
    let area = Rect::new(0, 0, 160, 160);
    for base_tree_type in [1, 2, 3, 7] {
        let base = TreeSpec { base_tree_type, default_leaves: true, leaves_type: None, ..Default::default() };
        let baseline = tree(&base, area);
        for leaves_type in [1, 5, 9, LEAF_TYPES] {
            let with_type = TreeSpec { leaves_type: Some(leaves_type), ..base.clone() };
            assert_eq!(tree(&with_type, area), baseline, "default_leaves=true must ignore leaves_type={leaves_type} on tree {base_tree_type}");
        }
    }

    // With default_leaves=false and leaves_type=None, recorded steps keep each tree's own leaf shape.
    let oak = TreeSpec { base_tree_type: 1, default_leaves: false, leaves_type: None, ..Default::default() };
    let maple = TreeSpec { base_tree_type: 2, default_leaves: false, leaves_type: None, ..Default::default() };
    let pine = TreeSpec { base_tree_type: 3, default_leaves: false, leaves_type: None, ..Default::default() };
    assert!(render_surface(&oak) != render_surface(&maple));
    assert!(render_surface(&oak) != render_surface(&pine));
}

#[test]
fn all_sixteen_leaf_types_are_distinct_and_shape_one_gives_oak_a_denser_crown() {
    let default_oak = render_surface(&TreeSpec { base_tree_type: 1, default_leaves: true, ..Default::default() });
    let mut renders: Vec<Surface> = Vec::with_capacity(LEAF_TYPES as usize);
    let mut icons = Vec::with_capacity(LEAF_TYPES as usize);

    for leaves_type in 1..=LEAF_TYPES {
        let icon = leaf_type_prims(leaves_type, (0.0, 0.0), 10.0, 0.0, [0.2, 0.6, 0.2, 1.0], [0.1, 0.4, 0.1, 1.0]);
        assert!(!icon.is_empty(), "leaf type {leaves_type} must produce primitives");
        for prim in &icon {
            assert!(!prim.bounds().is_empty(), "leaf type {leaves_type} must have finite non-empty bounds");
        }
        icons.push(icon);

        let spec = TreeSpec { base_tree_type: 1, default_leaves: false, leaves_type: Some(leaves_type), ..Default::default() };
        renders.push(render_surface(&spec));
    }

    // Oak with Default Leaves off and Leaves Type 1 gets a denser crown than Oak's default.
    assert!(
        opaque_pixels(&renders[0]) > opaque_pixels(&default_oak),
        "Oak with leaves_type=1 ({} px) should have a denser crown than default Oak ({} px)",
        opaque_pixels(&renders[0]),
        opaque_pixels(&default_oak),
    );

    // Every pair among the 16 leaf shapes produces distinct rendered output and distinct preview geometry.
    for i in 0..renders.len() {
        for j in (i + 1)..renders.len() {
            assert_ne!(icons[i], icons[j], "leaf type {} and {} must have distinct preview primitives", i + 1, j + 1);
            assert!(renders[i] != renders[j], "leaf type {} and {} must render distinct Oak crowns", i + 1, j + 1);
        }
    }
}

#[test]
fn bare_trees_stay_bare_and_out_of_range_values_clamp() {
    let area = Rect::new(0, 0, 160, 160);
    // Bare Winter Tree (#13) and Dead Tree (#30) have Leaf::None and stay bare even with custom leaves_type.
    for bare in [13, 30] {
        let base = TreeSpec { base_tree_type: bare, default_leaves: true, ..Default::default() };
        let baseline = tree(&base, area);
        for leaves_type in [1, 5, 9, LEAF_TYPES] {
            let custom = TreeSpec { base_tree_type: bare, default_leaves: false, leaves_type: Some(leaves_type), ..Default::default() };
            assert_eq!(tree(&custom, area), baseline, "bare tree {bare} must stay bare with leaves_type={leaves_type}");
        }
    }

    // Out-of-range leaves_type values clamp cleanly to 1..=LEAF_TYPES.
    let first = tree(&TreeSpec { base_tree_type: 1, default_leaves: false, leaves_type: Some(1), ..Default::default() }, area);
    let zero = tree(&TreeSpec { base_tree_type: 1, default_leaves: false, leaves_type: Some(0), ..Default::default() }, area);
    let last = tree(&TreeSpec { base_tree_type: 1, default_leaves: false, leaves_type: Some(LEAF_TYPES), ..Default::default() }, area);
    let over = tree(&TreeSpec { base_tree_type: 1, default_leaves: false, leaves_type: Some(99), ..Default::default() }, area);
    assert_eq!(zero, first);
    assert_eq!(over, last);
}

#[test]
fn needle_blossom_and_palm_trees_keep_existing_renderers_and_custom_color() {
    let area = Rect::new(0, 0, 160, 160);
    // Pine (#3, needles), Palm (#4, fronds) and Cherry Blossom (#7, blossoms) are unmeasured (#32279)
    // and must keep their existing renderers and custom leaves_color when default_leaves is off.
    for tree_type in [3, 4, 7] {
        let custom_color = [0.85, 0.2, 0.15, 1.0];
        let without_type = TreeSpec { base_tree_type: tree_type, default_leaves: false, leaves_color: custom_color, leaves_type: None, ..Default::default() };
        let baseline = tree(&without_type, area);
        let default_on = TreeSpec { default_leaves: true, ..without_type.clone() };
        assert_ne!(baseline, tree(&default_on, area), "tree {tree_type} still applies custom leaves_color when default_leaves is false");
        for leaves_type in [1, 5, LEAF_TYPES] {
            let with_type = TreeSpec { leaves_type: Some(leaves_type), ..without_type.clone() };
            assert_eq!(tree(&with_type, area), baseline, "tree {tree_type} must keep its existing renderer with leaves_type={leaves_type}");
        }
    }
}
