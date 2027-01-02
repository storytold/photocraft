//! #30528: Layer › Layer Style › Create Layer splits an Inner Bevel into two clipped layers
//! (Shadows over Highlights), carrying each pass's blend mode and opacity, while other bevel
//! styles keep their single layer.

use photocraft_doc::{BlendMode, Effect};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

fn make_session() -> Session {
    make_session_with_edge(1.0, 8)
}

fn make_session_with_edge(edge_alpha: f32, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 36, "depth": depth, "background": "transparent"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Card"})).unwrap();
    s.edit("paint", |doc, active| {
        let fmt = doc.pixel_format();
        let id = active.unwrap();
        let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
        let mut data = Vec::with_capacity(48 * 36 * fmt.channels());
        for y in 0..36 {
            for x in 0..48 {
                let px = if (10..38).contains(&x) && (8..28).contains(&y) {
                    let alpha = if (12..36).contains(&x) && (10..26).contains(&y) { 1.0 } else { edge_alpha };
                    [0.25, 0.55, 0.85, alpha]
                } else {
                    [0.0; 4]
                };
                data.extend(photocraft_raster::from_rgba(&fmt, px));
            }
        }
        surf.write_region(Rect::new(0, 0, 48, 36), &data);
        Ok(())
    })
    .unwrap();
    s
}

fn max_channel_diff(a: &photocraft_compose::Buffer, b: &photocraft_compose::Buffer) -> f32 {
    a.px.iter()
        .zip(&b.px)
        .map(|(p, q)| (0..3).map(|c| (p[c] * p[3] - q[c] * q[3]).abs()).fold(0.0_f32, f32::max).max((p[3] - q[3]).abs()))
        .fold(0.0_f32, f32::max)
}

#[test]
fn inner_bevel_splits_into_two_clipped_layers_and_preserves_composite() {
    let mut s = make_session();
    s.execute("layer.layerStyle.bevelEmboss", json!({"style": "inner", "size": 6, "depth": 200, "highlightOpacity": 75, "shadowOpacity": 75})).unwrap();

    let src_id = s.active().unwrap().active_layer.unwrap();
    let before = photocraft_compose::flatten(&s.active().unwrap().doc);
    let n0 = s.active().unwrap().doc.layers.len();

    let r = s.execute("layer.layerStyle.createLayer", json!({})).unwrap();
    assert_eq!(r["layers"], json!(2));

    let st = s.active().unwrap();
    assert_eq!(st.active_layer, Some(src_id), "source layer stays active");
    assert_eq!(st.history.undo_label(), Some("Create Layers"));

    let d = &st.doc;
    assert_eq!(d.layers.len(), n0 + 2);
    let i = d.layers.iter().position(|l| l.id == src_id).unwrap();
    assert!(d.layers[i].effects.items.is_empty(), "source layer loses its effects");

    let highlights = &d.layers[i + 1];
    let shadows = &d.layers[i + 2];
    assert_eq!(highlights.name, "Card's Inner Bevel Highlights");
    assert!(highlights.clipped);
    assert_eq!(highlights.blend, BlendMode::Screen);
    assert!((highlights.opacity - 0.75).abs() < 1e-4);

    assert_eq!(shadows.name, "Card's Inner Bevel Shadows");
    assert!(shadows.clipped);
    assert_eq!(shadows.blend, BlendMode::Multiply);
    assert!((shadows.opacity - 0.75).abs() < 1e-4);

    let after = photocraft_compose::flatten(d);
    let worst = max_channel_diff(&before, &after);
    assert!(worst <= 2.0 / 255.0, "composite changed by {:.2} levels", worst * 255.0);

    // One undo removes both created layers and restores the bevel on the source.
    s.execute("edit.undo", json!({})).unwrap();
    let d = &s.active().unwrap().doc;
    assert_eq!(d.layers.len(), n0);
    assert!(matches!(d.layer(src_id).unwrap().effects.items.as_slice(), [Effect::BevelEmboss(_)]));
}

#[test]
fn inner_bevel_preserves_custom_blend_modes_and_zero_opacity() {
    let mut s = make_session();
    s.execute(
        "layer.layerStyle.bevelEmboss",
        json!({
            "style": "inner",
            "size": 5,
            "depth": 180,
            "highlightBlend": "Linear Dodge (Add)",
            "highlightColor": "#ffe0a0",
            "highlightOpacity": 60,
            "shadowBlend": "Color Burn",
            "shadowColor": "#201040",
            "shadowOpacity": 45
        }),
    )
    .unwrap();
    let src_id = s.active().unwrap().active_layer.unwrap();
    let before = photocraft_compose::flatten(&s.active().unwrap().doc);

    let r = s.execute("layer.layerStyle.createLayer", json!({})).unwrap();
    assert_eq!(r["layers"], json!(2));

    let d = &s.active().unwrap().doc;
    let i = d.layers.iter().position(|l| l.id == src_id).unwrap();
    assert_eq!(d.layers[i + 1].blend, BlendMode::LinearDodge);
    assert!((d.layers[i + 1].opacity - 0.60).abs() < 1e-4);
    assert_eq!(d.layers[i + 2].blend, BlendMode::ColorBurn);
    assert!((d.layers[i + 2].opacity - 0.45).abs() < 1e-4);

    let after = photocraft_compose::flatten(d);
    let worst = max_channel_diff(&before, &after);
    assert!(worst <= 2.0 / 255.0, "custom blend modes composite changed by {:.2} levels", worst * 255.0);

    // Zero highlight opacity or zero shadow opacity still produces both layers with matching composite.
    for (hi, sh) in [(0, 80), (80, 0)] {
        let mut s = make_session();
        s.execute("layer.layerStyle.bevelEmboss", json!({"style": "inner", "size": 5, "depth": 150, "highlightOpacity": hi, "shadowOpacity": sh})).unwrap();
        let src_id = s.active().unwrap().active_layer.unwrap();
        let before = photocraft_compose::flatten(&s.active().unwrap().doc);
        let r = s.execute("layer.layerStyle.createLayer", json!({})).unwrap();
        assert_eq!(r["layers"], json!(2));
        let d = &s.active().unwrap().doc;
        let i = d.layers.iter().position(|l| l.id == src_id).unwrap();
        assert!((d.layers[i + 1].opacity - hi as f32 / 100.0).abs() < 1e-4);
        assert!((d.layers[i + 2].opacity - sh as f32 / 100.0).abs() < 1e-4);
        let after = photocraft_compose::flatten(d);
        let worst = max_channel_diff(&before, &after);
        assert!(worst <= 2.0 / 255.0, "zero-opacity ({hi}/{sh}) composite changed by {:.2} levels", worst * 255.0);
    }
}

#[test]
fn inner_bevel_combined_with_other_effects_keeps_paint_order() {
    let mut s = make_session();
    s.execute("layer.layerStyle.dropShadow", json!({"blend": "normal", "distance": 3, "size": 2, "opacity": 60})).unwrap();
    s.execute("layer.layerStyle.colorOverlay", json!({"color": "#ff8000", "opacity": 40, "add": true})).unwrap();
    s.execute("layer.layerStyle.bevelEmboss", json!({"style": "inner", "size": 5, "depth": 180, "highlightOpacity": 70, "shadowOpacity": 70})).unwrap();
    let src_id = s.active().unwrap().active_layer.unwrap();
    let before = photocraft_compose::flatten(&s.active().unwrap().doc);

    let r = s.execute("layer.layerStyle.createLayer", json!({})).unwrap();
    assert_eq!(r["layers"], json!(4));

    let d = &s.active().unwrap().doc;
    let i = d.layers.iter().position(|l| l.id == src_id).unwrap();
    assert_eq!(d.layers[i - 1].name, "Card's Drop Shadow");
    assert!(!d.layers[i - 1].clipped);
    assert_eq!(d.layers[i + 1].name, "Card's Color Overlay");
    assert!(d.layers[i + 1].clipped);
    assert_eq!(d.layers[i + 2].name, "Card's Inner Bevel Highlights");
    assert!(d.layers[i + 2].clipped);
    assert_eq!(d.layers[i + 3].name, "Card's Inner Bevel Shadows");
    assert!(d.layers[i + 3].clipped);

    let after = photocraft_compose::flatten(d);
    let worst = max_channel_diff(&before, &after);
    assert!(worst <= 2.0 / 255.0, "combined effects composite changed by {:.2} levels", worst * 255.0);
}

fn assert_translucent_bevel_matches(mut s: Session, highlight_blend: &str, shadow_blend: &str, highlight_opacity: u32, shadow_opacity: u32) {
    let plain = photocraft_compose::flatten(&s.active().unwrap().doc);
    s.execute(
        "layer.layerStyle.bevelEmboss",
        json!({
            "style": "inner", "size": 6, "depth": 200,
            "highlightBlend": highlight_blend, "shadowBlend": shadow_blend,
            "highlightOpacity": highlight_opacity, "shadowOpacity": shadow_opacity,
        }),
    )
    .unwrap();
    let before = photocraft_compose::flatten(&s.active().unwrap().doc);
    assert!(plain.px.iter().zip(&before.px).any(|(p, q)| p[3] > 0.0 && p[3] < 1.0 && (p[0] - q[0]).abs() > 0.1));

    let result = s.execute("layer.layerStyle.createLayer", json!({})).unwrap();
    assert_eq!(result["layers"], json!(2));
    let doc = &s.active().unwrap().doc;
    for layer in &doc.layers[doc.layers.len() - 2..] {
        assert_eq!(layer.surface().unwrap().rgba(0, 0)[3], 0.0, "{} paints outside the source shape", layer.name);
    }
    let after = photocraft_compose::flatten(doc);
    let worst = max_channel_diff(&before, &after);
    let depth = doc.depth.bits();
    assert!(
        worst <= 2.0 / 255.0,
        "{depth}-bit {highlight_blend} {highlight_opacity}% / {shadow_blend} {shadow_opacity}% changed by {:.2} levels",
        worst * 255.0
    );
}

#[test]
fn inner_bevel_preserves_translucent_edges() {
    assert_translucent_bevel_matches(make_session_with_edge(0.5, 8), "Screen", "Multiply", 75, 0);
    assert_translucent_bevel_matches(make_session_with_edge(0.5, 8), "Screen", "Multiply", 0, 75);
}

#[test]
fn inner_bevel_preserves_dissolve_on_translucent_edges() {
    for depth in [8, 16, 32] {
        assert_translucent_bevel_matches(make_session_with_edge(0.5, depth), "Dissolve", "Multiply", 75, 0);
        assert_translucent_bevel_matches(make_session_with_edge(0.5, depth), "Screen", "Dissolve", 0, 75);
    }
}

#[test]
fn inner_bevel_of_clipped_source_keeps_its_own_edge_coverage() {
    assert_translucent_bevel_matches(clipped_source_session(8), "Screen", "Multiply", 0, 75);
}

/// A session whose source layer (alpha 0.5 on its two-pixel rim) is clipped to a half-transparent
/// base.
fn clipped_source_session(depth: u32) -> Session {
    let mut s = make_session_with_edge(0.5, depth);
    s.edit("paint clipping base", |doc, active| {
        let bounds = doc.bounds();
        doc.layers[0].surface_mut().unwrap().fill_rect(bounds, &[0.25, 0.55, 0.85, 0.5]);
        doc.layer_mut(active.unwrap()).unwrap().clipped = true;
        Ok(())
    })
    .unwrap();
    s
}

/// A Dissolve pass of an already-clipped source stores coverage within the source shape: opaque
/// interior pixels stay within 2 levels of the live render and the rim picks the same pixels. A
/// selected rim pixel shows the full bevel colour, not the live mix by the source's alpha, so
/// only whether it changed is compared there.
fn assert_clipped_dissolve_matches(depth: u32, highlight_blend: &str, shadow_blend: &str, highlight_opacity: u32, shadow_opacity: u32) {
    let mut s = clipped_source_session(depth);
    let plain = photocraft_compose::flatten(&s.active().unwrap().doc);
    s.execute(
        "layer.layerStyle.bevelEmboss",
        json!({
            "style": "inner", "size": 6, "depth": 200,
            "highlightBlend": highlight_blend, "shadowBlend": shadow_blend,
            "highlightOpacity": highlight_opacity, "shadowOpacity": shadow_opacity,
        }),
    )
    .unwrap();
    let before = photocraft_compose::flatten(&s.active().unwrap().doc);
    assert_eq!(s.execute("layer.layerStyle.createLayer", json!({})).unwrap()["layers"], json!(2));
    let doc = &s.active().unwrap().doc;
    let after = photocraft_compose::flatten(doc);
    assert_eq!(before.rect, after.rect);

    let premultiplied = |b: &photocraft_compose::Buffer, q: usize, c: usize| b.px[q][c] * b.px[q][3];
    let changed = |b: &photocraft_compose::Buffer, q: usize| (0..3).any(|c| (premultiplied(b, q, c) - premultiplied(&plain, q, c)).abs() > 0.05);
    let width = before.rect.width() as usize;
    let (mut interior_changed, mut rim_changed) = (0, 0);
    for q in 0..before.px.len() {
        let x = before.rect.x0 + (q % width) as i32;
        let y = before.rect.y0 + (q / width) as i32;
        if (12..36).contains(&x) && (10..26).contains(&y) {
            let worst =
                (0..3).map(|c| (premultiplied(&before, q, c) - premultiplied(&after, q, c)).abs()).fold((before.px[q][3] - after.px[q][3]).abs(), f32::max);
            assert!(worst <= 2.0 / 255.0, "{depth}-bit interior pixel ({x}, {y}) changed by {:.2} levels", worst * 255.0);
            interior_changed += usize::from(changed(&before, q));
        } else if (10..38).contains(&x) && (8..28).contains(&y) {
            assert_eq!(changed(&before, q), changed(&after, q), "{depth}-bit rim pixel ({x}, {y}) picks a different Dissolve pixel");
            rim_changed += usize::from(changed(&before, q));
        }
    }
    assert!(interior_changed > 0 && rim_changed > 0, "the Dissolve pass must paint interior ({interior_changed}) and rim ({rim_changed}) pixels");
}

#[test]
fn inner_bevel_dissolve_of_clipped_source_selects_the_live_pixels() {
    for depth in [8, 16, 32] {
        assert_clipped_dissolve_matches(depth, "Dissolve", "Multiply", 75, 0);
        assert_clipped_dissolve_matches(depth, "Screen", "Dissolve", 0, 75);
    }
}

#[test]
fn other_bevel_styles_stay_single_layer() {
    for (style, expect_below) in [("outer", true), ("emboss", true), ("pillow", true), ("stroke", false)] {
        let mut s = make_session();
        if style == "stroke" {
            s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "inside", "color": "#ffffff"})).unwrap();
        }
        s.execute("layer.layerStyle.bevelEmboss", json!({"style": style, "size": 5, "depth": 150})).unwrap();
        let src_id = s.active().unwrap().active_layer.unwrap();
        let expected_layers = if style == "stroke" { 2 } else { 1 };
        let r = s.execute("layer.layerStyle.createLayer", json!({})).unwrap();
        assert_eq!(r["layers"], json!(expected_layers), "style {style}");

        let d = &s.active().unwrap().doc;
        let bevel_layers: Vec<_> = d.layers.iter().filter(|l| l.name.contains("Bevel")).collect();
        assert_eq!(bevel_layers.len(), 1, "style {style} stays a single bevel layer");
        assert_eq!(bevel_layers[0].name, "Card's Bevel & Emboss", "style {style}");
        let i = d.layers.iter().position(|l| l.id == src_id).unwrap();
        let bi = d.layers.iter().position(|l| l.id == bevel_layers[0].id).unwrap();
        assert_eq!(bi < i, expect_below, "style {style} position");
    }
}
