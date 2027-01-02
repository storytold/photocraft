use super::*;
use crate::presets::PresetsExt;
use serde_json::json;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

fn effects(s: &Session) -> Vec<Effect> {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().effects.items.clone()
}

/// #8639: Stroke Emboss bevels the outline of the layer with its Stroke effect, shading only
/// the stroke, not the layer; without a stroke it shows nothing, as in Photoshop.
#[test]
fn stroke_emboss_shades_the_stroke_band_only() {
    let render = |stroke: bool, bevel: Option<&str>| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 120, "height": 90, "background": "#d8d8d8"})).unwrap();
        s.execute("shape.create", json!({"kind": "rect", "rect": [30, 25, 60, 40], "fill": "#3f6fd8"})).unwrap();
        if stroke {
            s.execute("layer.layerStyle.stroke", json!({"size": 10, "position": "outside", "color": "#c0c0c0"})).unwrap();
        }
        if let Some(style) = bevel {
            s.execute("layer.layerStyle.bevelEmboss", json!({"style": style, "size": 6, "depth": 200, "highlightOpacity": 75, "shadowOpacity": 75})).unwrap();
        }
        let d = &s.active().unwrap().doc;
        photocraft_compose::render(d, d.bounds()).into_px()
    };
    let at = |px: &[[f32; 4]], x: usize, y: usize| px[y * 120 + x];
    let (plain, embossed) = (render(true, None), render(true, Some("stroke")));
    // #24006: an outside stroke embosses outward from the shape's own edge across the stroke
    // band (rows 15..25 above the shape and 65..75 below it; flat it is 0.753): on the top band
    // the highlight is strongest next to the shape (row 25) and fades toward the outer edge
    // (row 15); on the bottom band the shadow is strongest next to the shape (row 65) and fades
    // outward (row 75). The emboss stays in the stroke band.
    let flat = at(&plain, 60, 23)[0];
    let (near_top, far_top) = (at(&embossed, 60, 23)[0], at(&embossed, 60, 16)[0]);
    let (near_bottom, far_bottom) = (at(&embossed, 60, 66)[0], at(&embossed, 60, 73)[0]);
    assert!(near_top > far_top + 0.05, "the top band's highlight is next to the shape, fading outward: near {near_top}, far {far_top}");
    assert!(near_top > flat + 0.05, "the top band is lit next to the shape: {near_top} vs flat {flat}");
    assert!(near_bottom < far_bottom - 0.05, "the bottom band's shadow is next to the shape, fading outward: near {near_bottom}, far {far_bottom}");
    assert!(near_bottom < flat - 0.05, "the bottom band is shaded next to the shape: {near_bottom} vs flat {flat}");
    // …while the layer's own pixels and the backdrop stay as they were (an Inner Bevel would
    // shade the rectangle's edge).
    for (x, y) in [(32, 30), (60, 45), (87, 62), (5, 5)] {
        assert_eq!(at(&embossed, x, y), at(&plain, x, y), "({x}, {y})");
    }
    assert_ne!(at(&render(true, Some("inner")), 32, 30), at(&plain, 32, 30), "the old fallback shaded the layer");
    // No stroke, nothing to emboss.
    let (a, b) = (render(false, Some("stroke")), render(false, None));
    let worst = a.iter().zip(&b).flat_map(|(p, q)| p.iter().zip(q).map(|(x, y)| (x - y).abs())).fold(0.0f32, f32::max);
    // Equal but for float rounding: an effect sends the layer through the effects compositor.
    assert!(worst < 1e-6, "{worst}");
}

#[test]
fn bevel_command_sets_technique_contour_and_texture() {
    let mut s = session();
    s.execute("layer.layerStyle.bevelEmboss", json!({"style": "pillow", "technique": "chiselHard", "contour": true, "contourRange": 70, "texture": "Bubbles", "textureDepth": -200, "textureInvert": true})).unwrap();
    let fx = effects(&s);
    let Effect::BevelEmboss(b) = &fx[0] else { panic!("{fx:?}") };
    assert_eq!((b.style, b.technique), (photocraft_doc::BevelStyle::PillowEmboss, BevelTechnique::ChiselHard));
    assert!((b.contour.as_ref().unwrap().range - 0.7).abs() < 1e-6);
    let t = b.texture.as_ref().unwrap();
    assert_eq!((t.name.as_str(), t.depth, t.invert), ("Bubbles", -2.0, true));
}

/// #6698 review: a glow's Range runs 1..100 %, as its slider and Photoshop's do. A 0 is
/// held at the 1 % floor, and 100 is kept.
#[test]
fn glow_range_is_held_to_one_through_one_hundred() {
    for kind in ["outerGlow", "innerGlow"] {
        for (sent, kept) in [(0.0, 0.01), (-5.0, 0.01), (1.0, 0.01), (50.0, 0.5), (100.0, 1.0), (250.0, 1.0)] {
            let mut s = session();
            s.execute(&format!("layer.layerStyle.{kind}"), json!({"range": sent})).unwrap();
            let range = match &effects(&s)[0] {
                Effect::OuterGlow(g) | Effect::InnerGlow(g) => g.range,
                other => panic!("{other:?}"),
            };
            assert!((range - kept).abs() < 1e-6, "{kind} range {sent} kept as {range}, not {kept}");
        }
    }
    let doc = |id: &str| specs().into_iter().find(|c| c.id == id).map(|c| c.params).unwrap_or_default();
    assert!(doc("layer.layerStyle.outerGlow").contains(r#""range":1..100=50"#));
    assert!(doc("layer.layerStyle.innerGlow").contains(r#""range":1..100=50"#));
}

#[test]
fn bevel_gloss_anti_alias_is_a_param() {
    let mut s = session();
    s.execute("layer.layerStyle.bevelEmboss", json!({"glossContour": "Ring - Double", "glossAntiAlias": true})).unwrap();
    let Effect::BevelEmboss(b) = &effects(&s)[0] else { panic!() };
    assert!(b.gloss_anti_alias);
    s.execute("layer.layerStyle.bevelEmboss", json!({"glossAntiAlias": false})).unwrap();
    let Effect::BevelEmboss(b) = &effects(&s)[0] else { panic!() };
    assert!(!b.gloss_anti_alias);
}

#[test]
fn stroke_overprint_is_a_param() {
    let mut s = session();
    s.execute("layer.layerStyle.stroke", json!({"size": 4, "overprint": true})).unwrap();
    let Effect::Stroke(st) = &effects(&s)[0] else { panic!() };
    assert!(st.overprint);
    s.execute("layer.layerStyle.stroke", json!({"overprint": false})).unwrap();
    let Effect::Stroke(st) = &effects(&s)[0] else { panic!() };
    assert!(!st.overprint);
}

#[test]
fn bevel_shading_fields_are_independent_and_preserved_on_partial_edits() {
    let mut s = session();
    s.execute(
        "layer.layerStyle.bevelEmboss",
        json!({
            "highlightBlend": "Normal", "highlightColor": "#ff0000", "highlightOpacity": 35,
            "shadowBlend": "Color Burn", "shadowColor": "#0000ff", "shadowOpacity": 60
        }),
    )
    .unwrap();
    let fx = effects(&s);
    let Effect::BevelEmboss(bevel) = &fx[0] else { panic!("{fx:?}") };
    assert_eq!(bevel.highlight.blend, BlendMode::Normal);
    assert_eq!(bevel.highlight_color, Color::rgb(1.0, 0.0, 0.0));
    assert!((bevel.highlight.opacity - 0.35).abs() < 0.001);
    assert_eq!(bevel.shadow.blend, BlendMode::ColorBurn);
    assert_eq!(bevel.shadow_color, Color::rgb(0.0, 0.0, 1.0));
    assert!((bevel.shadow.opacity - 0.60).abs() < 0.001);

    let mut changed = fx[0].clone();
    overlay_effect(&mut changed, &json!({"size": 12}));
    let Effect::BevelEmboss(partial) = &changed else { panic!("expected bevel") };
    assert_eq!(partial.highlight, bevel.highlight);
    assert_eq!(partial.highlight_color, bevel.highlight_color);
    assert_eq!(partial.shadow, bevel.shadow);
    assert_eq!(partial.shadow_color, bevel.shadow_color);

    overlay_effect(&mut changed, &json!({"highlightOpacity": 120, "shadowOpacity": -30}));
    let Effect::BevelEmboss(limits) = &changed else { panic!("expected bevel") };
    assert_eq!((limits.highlight.opacity, limits.shadow.opacity), (1.0, 0.0));
}

#[test]
fn every_style_command_adds_its_effect() {
    for kind in ["dropShadow", "innerShadow", "outerGlow", "innerGlow", "stroke", "colorOverlay", "gradientOverlay", "bevelEmboss", "satin"] {
        let mut s = session();
        s.execute(&format!("layer.layerStyle.{kind}"), json!({})).unwrap();
        let fx = effects(&s);
        assert_eq!(fx.len(), 1, "{kind}");
        assert!(fx[0].enabled());
    }
}

#[test]
fn params_are_applied_and_replace_or_add() {
    let mut s = session();
    s.execute("layer.layerStyle.stroke", json!({"size": 7, "position": "inside", "color": "#00ff00", "opacity": 50})).unwrap();
    match &effects(&s)[0] {
        Effect::Stroke(st) => {
            assert_eq!(st.size, 7.0);
            assert_eq!(st.position, StrokePosition::Inside);
            assert_eq!(st.common.opacity, 0.5);
            assert_eq!(st.paint, FxPaint::Color(Color::rgb(0.0, 1.0, 0.0)));
        }
        other => panic!("{other:?}"),
    }
    s.execute("layer.layerStyle.stroke", json!({"size": 2})).unwrap();
    assert_eq!(effects(&s).len(), 1, "replaces");
    s.execute("layer.layerStyle.stroke", json!({"size": 4, "add": true})).unwrap();
    assert_eq!(effects(&s).len(), 2, "adds a second instance");
    s.execute("layer.layerStyle.dropShadow", json!({"blend": "normal", "distance": 12})).unwrap();
    assert!(matches!(&effects(&s)[2], Effect::DropShadow(sh) if sh.common.blend == BlendMode::Normal && sh.distance == 12.0));
}

/// The gradient overlay and the gradient stroke keep their scale in Photoshop's 10-150 %.
#[test]
fn gradient_overlay_and_stroke_scale_stay_in_range() {
    let scale = |s: &Session| match &effects(s)[0] {
        Effect::GradientOverlay { gradient, .. } => gradient.scale,
        Effect::Stroke(st) => match &st.paint {
            FxPaint::Gradient(g) => g.scale,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    for (cmd, p, want) in [
        ("gradientOverlay", json!({"scale": 1000}), 1.5),
        ("gradientOverlay", json!({"scale": 1}), 0.1),
        ("gradientOverlay", json!({"scale": 80}), 0.8),
        ("stroke", json!({"from": "#000000", "to": "#ffffff", "scale": -50}), 0.1),
        ("stroke", json!({"from": "#000000", "to": "#ffffff", "scale": 0}), 0.1),
        ("stroke", json!({"from": "#000000", "to": "#ffffff", "scale": 400}), 1.5),
    ] {
        let mut s = session();
        s.execute(&format!("layer.layerStyle.{cmd}"), p.clone()).unwrap();
        assert!((scale(&s) - want).abs() < 1e-6, "{cmd} {p}: {}", scale(&s));
    }
    // Beyond f32 range is refused before any edit (commands.rs), not clamped.
    let err = session().execute("layer.layerStyle.gradientOverlay", json!({"scale": 1e39})).unwrap_err();
    assert!(format!("{err:?}").contains("finite 32-bit"), "{err:?}");
}

#[test]
fn clear_and_undo() {
    let mut s = session();
    s.execute("layer.layerStyle.colorOverlay", json!({"color": "#ff0000"})).unwrap();
    s.execute("layer.layerStyle.clear", json!({})).unwrap();
    assert!(effects(&s).is_empty());
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(effects(&s).len(), 1);
}

#[test]
fn style_mutations_discard_only_preserved_effect_blocks_and_undo_restores_them() {
    for action in ["clear", "delete", "replace", "add-delete"] {
        let mut s = session();
        if action != "add-delete" {
            s.execute("layer.layerStyle.stroke", json!({"size": 3})).unwrap();
        }
        let id = s.active().unwrap().active_layer.unwrap();
        s.edit("seed opaque PSD style", |doc, _| {
            let l = doc.layer_mut(id).unwrap();
            l.effects.psd_raw = Some(std::sync::Arc::new(vec![0, 0, 0, 1]));
            l.psd_blocks.push((*b"lrFX", std::sync::Arc::new(vec![1, 2, 3])));
            l.psd_blocks.push((*b"lmfx", std::sync::Arc::new(vec![4, 5, 6])));
            l.psd_blocks.push((*b"lyvr", std::sync::Arc::new(vec![7, 8, 9])));
            Ok(())
        })
        .unwrap();
        match action {
            "clear" => {
                s.execute("layer.layerStyle.clear", json!({})).unwrap();
            }
            "delete" => {
                s.execute("layer.layerStyle.clear", json!({"effect": 0})).unwrap();
            }
            "add-delete" => {
                s.execute("layer.layerStyle.stroke", json!({"size": 3})).unwrap();
                s.execute("layer.layerStyle.clear", json!({"effect": 0})).unwrap();
            }
            _ => {
                s.execute("layer.layerStyle.replace", json!({"layer": id.0, "effects": []})).unwrap();
            }
        }
        let l = s.active().unwrap().doc.layer(id).unwrap();
        assert!(l.effects.psd_raw.is_none(), "{action}");
        assert!(!l.psd_blocks.iter().any(|(k, _)| matches!(k, b"lrFX" | b"lmfx")), "{action}");
        assert!(l.psd_blocks.iter().any(|(k, _)| k == b"lyvr"), "unrelated metadata survives {action}");
        s.execute("edit.undo", json!({})).unwrap();
        let l = s.active().unwrap().doc.layer(id).unwrap();
        assert!(l.effects.psd_raw.is_some(), "undo restores opaque modern style for {action}");
        assert!(l.psd_blocks.iter().any(|(k, _)| k == b"lrFX"), "undo restores legacy style for {action}");
        assert!(l.psd_blocks.iter().any(|(k, _)| k == b"lmfx"), "undo restores modern style for {action}");
        assert!(l.psd_blocks.iter().any(|(k, _)| k == b"lyvr"), "undo retains unrelated metadata for {action}");
    }
}

#[test]
fn clear_selected_layers_includes_opaque_style_and_preserves_unrelated_layers_and_blocks() {
    let mut s = session();
    let decoded = s.active().unwrap().active_layer.unwrap();
    let opaque = s.execute("layer.new.layer", json!({"name": "Opaque style"})).unwrap()["layer"].as_u64().unwrap();
    let legacy = s.execute("layer.new.layer", json!({"name": "Legacy-only style"})).unwrap()["layer"].as_u64().unwrap();
    let group = s.execute("layer.new.group", json!({"name": "Opaque group"})).unwrap()["layer"].as_u64().unwrap();
    let untouched = s.execute("layer.new.layer", json!({"name": "Untouched"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.layerStyle.stroke", json!({"layer": decoded.0, "size": 3})).unwrap();
    s.edit("seed opaque PSD style", |doc, _| {
        let layer = doc.layer_mut(photocraft_doc::LayerId(opaque)).unwrap();
        layer.effects.psd_raw = Some(std::sync::Arc::new(vec![1, 2, 3]));
        layer.psd_blocks.push((*b"lrFX", std::sync::Arc::new(vec![4, 5])));
        layer.psd_blocks.push((*b"lyvr", std::sync::Arc::new(vec![6, 7])));
        doc.layer_mut(photocraft_doc::LayerId(legacy)).unwrap().psd_blocks.push((*b"lmfx", std::sync::Arc::new(vec![10, 11])));
        doc.layer_mut(photocraft_doc::LayerId(group)).unwrap().effects.psd_raw = Some(std::sync::Arc::new(vec![12, 13]));
        doc.layer_mut(photocraft_doc::LayerId(untouched)).unwrap().psd_blocks.push((*b"lmfx", std::sync::Arc::new(vec![8, 9])));
        Ok(())
    })
    .unwrap();
    s.execute("layer.select", json!({"layer": decoded.0, "mode": "replace"})).unwrap();
    s.execute("layer.select", json!({"layer": opaque, "mode": "add"})).unwrap();
    s.execute("layer.select", json!({"layer": legacy, "mode": "add"})).unwrap();
    s.execute("layer.select", json!({"layer": group, "mode": "add"})).unwrap();
    s.execute("layer.layerStyle.clear", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(doc.layer(decoded).unwrap().effects.items.is_empty());
    let opaque_after = doc.layer(photocraft_doc::LayerId(opaque)).unwrap();
    assert!(opaque_after.effects.psd_raw.is_none());
    assert!(!opaque_after.psd_blocks.iter().any(|(k, _)| matches!(k, b"lrFX" | b"lmfx")));
    assert!(opaque_after.psd_blocks.iter().any(|(k, b)| k == b"lyvr" && b.as_ref() == &[6, 7]));
    assert!(!doc.layer(photocraft_doc::LayerId(legacy)).unwrap().psd_blocks.iter().any(|(k, _)| matches!(k, b"lrFX" | b"lmfx")));
    assert_eq!(doc.layer(photocraft_doc::LayerId(group)).unwrap().effects.psd_raw.as_deref().map(|b| b.as_slice()), Some(&[12, 13][..]));
    assert!(doc.layer(photocraft_doc::LayerId(untouched)).unwrap().psd_blocks.iter().any(|(k, b)| k == b"lmfx" && b.as_ref() == &[8, 9]));
}

#[test]
fn unchanged_empty_replace_preserves_opaque_style_blocks() {
    let mut s = session();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("seed opaque PSD style", |doc, _| {
        let l = doc.layer_mut(id).unwrap();
        l.effects.psd_raw = Some(std::sync::Arc::new(vec![0, 0, 0, 1]));
        l.psd_blocks.push((*b"lrFX", std::sync::Arc::new(vec![1, 2, 3])));
        l.psd_blocks.push((*b"lmfx", std::sync::Arc::new(vec![4, 5, 6])));
        l.psd_blocks.push((*b"lyvr", std::sync::Arc::new(vec![7, 8, 9])));
        Ok(())
    })
    .unwrap();
    s.execute("layer.layerStyle.replace", json!({"layer": id.0, "blendingOptions": {}, "effects": []})).unwrap();
    let l = s.active().unwrap().doc.layer(id).unwrap();
    assert!(l.effects.psd_raw.is_some());
    assert!(l.psd_blocks.iter().any(|(k, _)| k == b"lrFX"));
    assert!(l.psd_blocks.iter().any(|(k, _)| k == b"lmfx"));
    assert!(l.psd_blocks.iter().any(|(k, _)| k == b"lyvr"));
}

/// A legacy `lrFX` block kept beside a modern style goes with the style it described: it parses to nothing for a bevel,
/// so the export could not tell the style was cleared and would write the bevel back.
#[test]
fn clearing_the_style_drops_the_kept_legacy_block() {
    let mut s = session();
    s.execute("layer.layerStyle.colorOverlay", json!({"color": "#ff0000"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("Keep lrFX", |doc, _| {
        doc.layer_mut(id).unwrap().psd_blocks.push((*b"lrFX", std::sync::Arc::new(vec![0, 0, 0, 0])));
        Ok(())
    })
    .unwrap();
    s.execute("layer.layerStyle.clear", json!({})).unwrap();
    let d = s.active().unwrap();
    assert!(!d.doc.layer(id).unwrap().psd_blocks.iter().any(|(k, _)| k == b"lrFX"));
}

/// The same for a single effect deleted, and for one moved or copied by its index: the kept legacy block of the layer
/// that lost an effect, and of the layer that got one, is dropped.
#[test]
fn deleting_or_moving_one_effect_drops_the_kept_legacy_block() {
    let has_lrfx = |s: &Session, id| s.active().unwrap().doc.layer(id).unwrap().psd_blocks.iter().any(|(k, _)| k == b"lrFX");
    let keep = |s: &mut Session, id| {
        s.edit("Keep lrFX", |doc, _| {
            doc.layer_mut(id).unwrap().psd_blocks.push((*b"lrFX", std::sync::Arc::new(vec![0, 0, 0, 0])));
            Ok(())
        })
        .unwrap();
    };
    let mut s = session();
    s.execute("layer.layerStyle.colorOverlay", json!({"color": "#ff0000"})).unwrap();
    let from = s.active().unwrap().active_layer.unwrap();
    let to = s.execute("layer.new.layer", json!({"name": "Target"})).unwrap()["layer"].as_u64().unwrap();
    let to = photocraft_doc::LayerId(to);
    keep(&mut s, from);
    keep(&mut s, to);
    s.execute("layer.layerStyle.transferEffects", json!({"from": from.0, "to": to.0, "effect": 0})).unwrap();
    assert!(!has_lrfx(&s, from), "the source lost its block");
    assert!(!has_lrfx(&s, to), "the destination lost its block");
    s.execute("layer.layerStyle.colorOverlay", json!({"layer": from.0, "color": "#00ff00"})).unwrap();
    keep(&mut s, from);
    s.execute("layer.layerStyle.clear", json!({"layer": from.0, "effect": 0})).unwrap();
    assert!(!has_lrfx(&s, from), "Delete Effect dropped it");
}

/// #3102: an effect row dropped on the Delete button deletes only that effect, in one step.
#[test]
fn clear_one_effect_by_index() {
    let mut s = session();
    s.execute("layer.layerStyle.dropShadow", json!({})).unwrap();
    s.execute("layer.layerStyle.colorOverlay", json!({"color": "#ff0000"})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap().0;
    s.edit("Keep legacy effects", |doc, _| {
        let layer = doc.layer_mut(photocraft_doc::LayerId(layer)).unwrap();
        layer.psd_blocks.push((*b"lrFX", std::sync::Arc::new(vec![0, 0, 0, 0])));
        Ok(())
    })
    .unwrap();
    // Stored in the canonical list order, so the overlay is row 0 and the shadow row 1.
    s.execute("layer.layerStyle.clear", json!({"layer": layer, "effect": 0})).unwrap();
    assert!(matches!(effects(&s)[..], [Effect::DropShadow(_)]));
    let kept_legacy = |s: &Session| s.active().unwrap().doc.layer(photocraft_doc::LayerId(layer)).unwrap().psd_blocks.iter().any(|(key, _)| key == b"lrFX");
    assert!(!kept_legacy(&s));
    for bad in [json!({"effect": 5}), json!({"effect": -1}), json!({"effect": "x"}), json!({"effect": 0, "layer": u64::MAX})] {
        assert!(s.execute("layer.layerStyle.clear", bad).is_err());
    }
    assert_eq!(effects(&s).len(), 1, "bad params change nothing");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(effects(&s).len(), 2);
    assert!(kept_legacy(&s));
}

/// A misspelled key is refused before anything changes, and a right call edits the layer it names,
/// not the active one. One row per effect command, with keys of its own. Inner Shadow and Stroke skip
/// the misspelled key: their docs don't name every key yet, so the check leaves them out.
#[test]
fn a_style_command_refuses_a_typo_and_edits_only_the_layer_it_names() {
    type Holds = fn(&Effect) -> bool;
    let green = json!([0.0, 1.0, 0.0]);
    let rows: [(&str, Value, Holds); 10] = [
        ("dropShadow", json!({"distance": 14}), |e| matches!(e, Effect::DropShadow(s) if s.distance == 14.0 && !s.common.enabled)),
        ("innerShadow", json!({"choke": 25}), |e| matches!(e, Effect::InnerShadow(s) if s.spread == 0.25 && !s.common.enabled)),
        (
            "stroke",
            json!({"size": 4, "position": "outside"}),
            |e| matches!(e, Effect::Stroke(s) if (s.size, s.position) == (4.0, StrokePosition::Outside) && !s.common.enabled),
        ),
        ("innerGlow", json!({"source": "center", "choke": 25, "color": green}), |e| {
            matches!(e, Effect::InnerGlow(g) if g.source == GlowSource::Center && g.spread == 0.25 && !g.common.enabled
                && matches!(&g.paint, FxPaint::Color(c) if c.to_rgb() == [0.0, 1.0, 0.0]))
        }),
        ("outerGlow", json!({"antiAlias": true, "technique": "precise", "range": 25, "color": green}), |e| {
            matches!(e, Effect::OuterGlow(g) if g.anti_alias && g.technique == GlowTechnique::Precise && g.range == 0.25 && !g.common.enabled
                && matches!(&g.paint, FxPaint::Color(c) if c.to_rgb() == [0.0, 1.0, 0.0]))
        }),
        (
            "satin",
            json!({"distance": 11, "invert": false, "antiAlias": false}),
            |e| matches!(e, Effect::Satin(s) if s.distance == 11.0 && !s.invert && !s.anti_alias && !s.common.enabled),
        ),
        (
            "bevelEmboss",
            json!({"size": 12, "depth": 200, "useGlobalLight": false}),
            |e| matches!(e, Effect::BevelEmboss(b) if (b.size, b.depth) == (12.0, 2.0) && !b.enabled && !b.use_global_light),
        ),
        ("colorOverlay", json!({"color": green, "opacity": 25, "blend": "Multiply"}), |e| {
            matches!(e, Effect::ColorOverlay { common, color }
                if (common.enabled, common.opacity, common.blend) == (false, 0.25, BlendMode::Multiply) && color.to_rgb() == [0.0, 1.0, 0.0])
        }),
        ("gradientOverlay", json!({"scale": 125, "offset": [0.25, -0.5], "dither": true}), |e| {
            matches!(e, Effect::GradientOverlay { common, gradient, dither: true, .. }
                if !common.enabled && (gradient.scale, gradient.offset) == (1.25, (0.25, -0.5)))
        }),
        (
            "patternOverlay",
            json!({"pattern": "Checkerboard", "scale": 125}),
            |e| matches!(e, Effect::PatternOverlay { common, scale, .. } if !common.enabled && *scale == 1.25),
        ),
    ];
    let mut s = session();
    s.execute("layer.new.layer", json!({"name": "Target"})).unwrap();
    let target = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.layerStyle.colorOverlay", json!({"color": "#ff0000"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    for (kind, mut params, holds) in rows {
        let cmd = format!("layer.layerStyle.{kind}");
        let state = s.active().unwrap();
        let (before, history, active) = (state.doc.clone(), state.history.past_len(), state.active_layer);
        params["layer"] = if matches!(kind, "satin" | "gradientOverlay") { json!({"name": "Target"}) } else { json!(target.0) };
        params["enabled"] = json!(false);
        if kind == "colorOverlay" {
            // The target has one already.
            params["add"] = json!(true);
        }
        if !matches!(kind, "innerShadow" | "stroke") {
            let mut typo = params.clone();
            typo["zzTypo"] = json!(1);
            let err = s.execute(&cmd, typo).unwrap_err().to_string();
            assert!(err.contains("unknown parameter `zzTypo`") && err.contains("enabled"), "{kind}: names the right keys: {err}");
        }
        let state = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&state.doc, &before), "{kind}: a refused call changes nothing");
        assert_eq!(state.history.past_len(), history, "{kind}");

        let result = s.execute(&cmd, params).unwrap();
        assert_eq!(result["layer"], json!(target.0), "{kind}");
        let state = s.active().unwrap();
        assert_eq!((state.active_layer, state.history.past_len()), (active, history + 1), "{kind}");
        let items = &state.doc.layer(target).unwrap().effects.items;
        let old = &before.layer(target).unwrap().effects.items;
        assert_eq!(items.len(), old.len() + 1, "{kind}: one effect more");
        assert!(old.iter().all(|e| items.contains(e)), "{kind}: the others stay as they were");
        assert!(items.iter().any(holds), "{kind}: {items:?}");
        assert!(effects(&s).is_empty(), "{kind}: the active layer is not the target");
    }
}

/// #14878, #14917, #14944, #14977: an effect the document already carries keeps the values it was
/// read with. The Layer Style dialog's OK goes through `layer.layerStyle.replace` with the effect's
/// own snapshot; absent params leave it alone, whatever the factory values are.
#[test]
fn stored_effects_keep_their_own_values_through_replace() {
    let stored: Vec<(&str, Effect)> = [
        ("dropShadow", json!({"opacity": 75, "distance": 5, "size": 5})),
        ("innerGlow", json!({"opacity": 75, "color": "#ffffbe", "size": 5})),
        ("outerGlow", json!({"opacity": 75, "color": "#ffffbe", "size": 5})),
        ("satin", json!({"angle": 19, "distance": 11, "size": 14})),
        ("innerShadow", json!({"opacity": 40, "distance": 9, "size": 2})),
        ("stroke", json!({"size": 6, "position": "outside"})),
        ("colorOverlay", json!({"color": "#12ab34", "opacity": 40})),
        ("bevelEmboss", json!({"size": 5, "highlightOpacity": 75, "shadowOpacity": 75})),
    ]
    .into_iter()
    .map(|(kind, params)| (kind, effect_from_params(kind, &params).unwrap()))
    .collect();
    for (kind, fx) in &stored {
        assert_ne!(fx, &effect_from_params(kind, &json!({})).unwrap(), "{kind}: not the factory values");
    }
    let list: Vec<Value> = stored.iter().map(|(kind, fx)| json!({"kind": kind, "params": {}, "fx": fx})).collect();
    let mut s = session();
    s.execute("layer.layerStyle.replace", json!({"effects": list})).unwrap();
    let mut want: Vec<Effect> = stored.into_iter().map(|(_, fx)| fx).collect();
    photocraft_doc::sort_effects_canonical(&mut want);
    assert_eq!(effects(&s), want);
}

#[test]
fn color_overlay_renders() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    s.execute("layer.layerStyle.colorOverlay", json!({"color": "#ff0000"})).unwrap();
    let px: Vec<f32> = serde_json::from_value(s.execute("document.pixel", json!({"x": 3, "y": 3})).unwrap()).unwrap();
    assert!(px[0] > 0.99 && px[1] < 0.01, "{px:?}");
}

#[test]
fn gradient_styles_parse() {
    assert_eq!(gradient_style("Radial"), GradientStyle::Radial);
    assert_eq!(gradient_style("diamond"), GradientStyle::Diamond);
    assert_eq!(gradient_style("?"), GradientStyle::Linear);
}

fn snapshot(fx: &Effect) -> Value {
    serde_json::to_value(fx).unwrap()
}

#[test]
fn every_kind_has_factory_defaults() {
    for kind in ["dropShadow", "innerShadow", "outerGlow", "innerGlow", "stroke", "colorOverlay", "gradientOverlay", "patternOverlay", "satin", "bevelEmboss"] {
        assert!(effect_defaults(kind).as_object().is_some_and(|o| !o.is_empty()), "{kind}");
        assert!(effect_from_params(kind, &json!({})).is_some(), "{kind}");
    }
    assert!(effect_from_params("nope", &json!({})).is_none());
}

#[test]
fn replace_builds_edits_and_preserves_instances() {
    let mut s = session();
    // Two strokes: the first edits a snapshot (params overlay), the second is fresh.
    let first = Effect::Stroke(StrokeFx {
        common: photocraft_doc::FxCommon::new(BlendMode::Normal, 1.0),
        size: 7.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Gradient(Gradient { stops: vec![(0.0, Color::rgb(0.0, 0.0, 1.0)), (1.0, Color::WHITE)], ..Gradient::default() }),
        overprint: false,
        fill: Default::default(),
    });
    let r = s
        .execute(
            "layer.layerStyle.replace",
            json!({"effects": [
                {"kind": "stroke", "fx": snapshot(&first), "params": {"opacity": 50}},
                {"kind": "stroke", "params": {"size": 2, "color": "#ffffff"}},
            ]}),
        )
        .unwrap();
    assert_eq!(r["effects"], 2);
    let fx = effects(&s);
    assert_eq!(fx.len(), 2, "order preserved");
    match (&fx[0], &fx[1]) {
        (Effect::Stroke(a), Effect::Stroke(b)) => {
            assert_eq!(a.common.opacity, 0.5);
            // The overlay must not clobber the gradient paint it doesn't model.
            assert!(matches!(&a.paint, FxPaint::Gradient(g) if g.stops.len() == 2 && g.stops[0].1 == Color::rgb(0.0, 0.0, 1.0)));
            assert_eq!(b.size, 2.0);
            assert_eq!(b.paint, FxPaint::Color(Color::rgb(1.0, 1.0, 1.0)));
        }
        other => panic!("{other:?}"),
    }
    // Replacing with an empty list clears the layer.
    s.execute("layer.layerStyle.replace", json!({"effects": []})).unwrap();
    assert!(effects(&s).is_empty());
}

#[test]
fn replace_rejects_bad_entries_gracefully() {
    let mut s = session();
    let stroke = Effect::Stroke(StrokeFx {
        common: photocraft_doc::FxCommon::new(BlendMode::Normal, 1.0),
        size: 3.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Color(Color::BLACK),
        overprint: false,
        fill: Default::default(),
    });
    for p in [
        json!({}),
        json!({"effects": "nope"}),
        json!({"effects": [{"params": {}}]}),
        json!({"effects": [{"kind": "nope"}]}),
        json!({"effects": [{"kind": "stroke", "fx": {"Bogus": {}}}]}),
        json!({"effects": [{"kind": "stroke", "fx": 3}]}),
        json!({"effects": [{"kind": "dropShadow", "fx": snapshot(&stroke)}]}),
        json!({"effects": [{"kind": "stroke", "fx": snapshot(&stroke), "params": "nope"}]}),
    ] {
        assert!(s.execute("layer.layerStyle.replace", p).is_err());
    }
    // A long list is refused, not run.
    let many: Vec<_> = (0..257).map(|_| json!({"kind": "stroke"})).collect();
    assert!(s.execute("layer.layerStyle.replace", json!({"effects": many})).is_err());
    assert!(effects(&s).is_empty(), "nothing was applied");
}

#[test]
fn contour_and_noise_params_edit_existing_effects() {
    let mut s = session();
    s.execute("layer.layerStyle.dropShadow", json!({})).unwrap();
    let before = effects(&s);
    let Effect::DropShadow(_) = &before[0] else { panic!("{before:?}") };
    let fx0 = snapshot(&before[0]);
    // Unknown contour names are carried, not clobbered to Linear.
    s.execute("layer.layerStyle.replace", json!({"effects": [{"kind": "dropShadow", "fx": fx0, "params": {"contour": "Cone", "noise": 30}}]})).unwrap();
    let fx = effects(&s);
    let Effect::DropShadow(sh) = &fx[0] else { panic!("{fx:?}") };
    assert_eq!(sh.contour, builtin_contour("Cone").unwrap(), "known preset applies");
    assert!((sh.noise - 0.3).abs() < 1e-6, "noise in percent");
    // An imported contour with an unknown name survives the same round trip.
    let imported = Contour::Custom {
        name: "Photoshop contour".into(),
        points: vec![photocraft_doc::adjust::CurvePoint { input: 0.0, output: 1.0 }, photocraft_doc::adjust::CurvePoint { input: 1.0, output: 0.0 }],
        corners: vec![],
    };
    let mut carried = before[0].clone();
    if let Effect::DropShadow(c) = &mut carried {
        c.contour = imported.clone();
    }
    overlay_effect(&mut carried, &json!({"contour": "Photoshop contour"}));
    let Effect::DropShadow(after) = &carried else { panic!() };
    assert_eq!(after.contour, imported);
    // Linear applies by name.
    let mut back = carried;
    overlay_effect(&mut back, &json!({"contour": "Linear"}));
    let Effect::DropShadow(lin) = &back else { panic!() };
    assert_eq!(lin.contour, Contour::Linear);
}

#[test]
fn contour_presets_match_photoshop() {
    // Photoshop 27.11, measured through Satin: Cone and Cone − Inverted Satins are identical,
    // and Gaussian reads 0.36 at 0.5 through Satin but 0.64 as the preset curve (glows, gloss).
    let lut = |name: &str| {
        let Some(Contour::Custom { points, corners, .. }) = builtin_contour(name) else { panic!("{name}") };
        photocraft_compose::adjust::contour_curve_lut(&points, &corners)
    };
    let satin = |name: &str| photocraft_compose::effects::satin_lut(&builtin_contour(name).unwrap()).unwrap();
    let at = |l: &[f32], x: f32| l[(x * (l.len() - 1) as f32).round() as usize];
    let (cone, inverted) = (satin("Cone"), satin("Cone - Inverted"));
    for x in [0.1, 0.25, 0.5, 0.8] {
        assert!((at(&cone, x) - at(&inverted, x)).abs() < 0.03, "{x}: {} vs {}", at(&cone, x), at(&inverted, x));
    }
    assert!((at(&satin("Gaussian"), 0.5) - 0.36).abs() < 0.04, "{}", at(&satin("Gaussian"), 0.5));
    assert!((at(&lut("Gaussian"), 0.5) - 0.64).abs() < 0.03, "{}", at(&lut("Gaussian"), 0.5));
    assert!((at(&lut("Cove - Deep"), 0.0) - 0.26).abs() < 0.02, "Cove - Deep starts above zero");
}

/// #5177: a Gradient Overlay (and a gradient stroke) takes any number of colour stops and
/// transparency stops, replacing From/To; bad lists are refused, not silently dropped.
#[test]
fn gradient_overlay_takes_explicit_stops() {
    let mut s = session();
    let stops = json!([[0.0, "#ff0000"], [0.5, "#00ff00"], [1.0, "#0000ff"]]);
    s.execute("layer.layerStyle.gradientOverlay", json!({"stops": stops, "opacityStops": [[0, 100], [1, 50]]})).unwrap();
    let Effect::GradientOverlay { gradient, .. } = &effects(&s)[0] else { panic!() };
    assert_eq!(gradient.stops.len(), 3);
    assert_eq!(gradient.stops[1], (0.5, photocraft_color::Color::rgb(0.0, 1.0, 0.0)));
    assert_eq!(gradient.opacity_stops, vec![(0.0, 1.0), (1.0, 0.5)]);
    // Editing the same overlay: new stops replace the list (sorted), unsorted input is sorted,
    // and a geometry-only edit keeps the three stops.
    s.execute("layer.layerStyle.gradientOverlay", json!({"stops": [[1.0, "#ffffff"], [0.25, [0.0, 0.0, 0.0]]], "opacityStops": []})).unwrap();
    let Effect::GradientOverlay { gradient, .. } = &effects(&s)[0] else { panic!() };
    assert_eq!(gradient.stops.iter().map(|s| s.0).collect::<Vec<_>>(), vec![0.25, 1.0]);
    assert!(gradient.opacity_stops.is_empty(), "[] means opaque");
    s.execute("layer.layerStyle.gradientOverlay", json!({"stops": stops})).unwrap();
    // The dialog's path: the snapshot plus a geometry edit keeps the three stops.
    let fx = serde_json::to_value(&effects(&s)[0]).unwrap();
    s.execute("layer.layerStyle.replace", json!({"effects": [{"kind": "gradientOverlay", "fx": fx, "params": {"angle": 45}}]})).unwrap();
    let Effect::GradientOverlay { gradient, .. } = &effects(&s)[0] else { panic!() };
    assert_eq!((gradient.stops.len(), gradient.angle), (3, 45.0));
    let e = s.execute("layer.layerStyle.replace", json!({"effects": [{"kind": "gradientOverlay", "params": {"stops": [[0, "#ff0000"]]}}]})).unwrap_err();
    assert!(matches!(e, EngineError::BadParams { .. }), "{e}");
    // A gradient stroke takes stops too.
    s.execute("layer.layerStyle.stroke", json!({"size": 4, "stops": [[0, "#ff0000"], [0.5, "#00ff00"], [1, "#0000ff"]]})).unwrap();
    assert!(effects(&s).iter().any(|e| matches!(e, Effect::Stroke(st) if matches!(&st.paint, FxPaint::Gradient(g) if g.stops.len() == 3))));
    // Malformed lists are errors and change nothing.
    for bad in [
        json!({"stops": "red"}),
        json!({"stops": [[0, "#ff0000"]]}),
        json!({"stops": [[0, "#ff0000"], ["x", "#0000ff"]]}),
        json!({"stops": [[0, "#ff0000"], [1, 7]]}),
        json!({"stops": [[0, "#ff0000"], [f64::NAN, "#0000ff"]]}),
        json!({"stops": vec![json!([0, "#ff0000"]); 257]}),
        json!({"opacityStops": [[0, 100]]}),
        json!({"opacityStops": [[0, "x"], [1, 1]]}),
    ] {
        let e = s.execute("layer.layerStyle.gradientOverlay", bad.clone()).unwrap_err();
        assert!(matches!(e, EngineError::BadParams { .. }), "{bad}: {e}");
    }
    // The gradient overlay sits below the stroke in the canonical list, so it is the last row.
    let items = effects(&s);
    let Some(Effect::GradientOverlay { gradient, .. }) = items.last() else { panic!() };
    assert_eq!(gradient.stops.len(), 3, "a refused edit keeps the gradient");
    // Positions outside 0..1 are clamped.
    s.execute("layer.layerStyle.gradientOverlay", json!({"stops": [[-1, "#000000"], [2, "#ffffff"]]})).unwrap();
    let items = effects(&s);
    let Some(Effect::GradientOverlay { gradient, .. }) = items.last() else { panic!() };
    assert_eq!(gradient.stops.iter().map(|s| s.0).collect::<Vec<_>>(), vec![0.0, 1.0]);
}

#[test]
fn gradient_overlay_method_matches_photoshop() {
    // Photoshop 27.11, Classic Gradient Overlay #000000 → #ffffff (Smoothness 100 %): 0.037 at
    // t = 1/16 and 0.5 in the middle; straight stops would give 0.0625.
    let mut s = session();
    s.execute("layer.layerStyle.gradientOverlay", json!({"from": "#000000", "to": "#ffffff", "method": "classic"})).unwrap();
    let Effect::GradientOverlay { gradient, .. } = &effects(&s)[0] else { panic!() };
    let at = |t: f32| {
        let w = gradient.stops.windows(2).find(|w| t >= w[0].0 && t <= w[1].0).unwrap();
        let u = (t - w[0].0) / (w[1].0 - w[0].0).max(1e-6);
        w[0].1.to_rgb()[0] + (w[1].1.to_rgb()[0] - w[0].1.to_rgb()[0]) * u
    };
    assert!((at(1.0 / 16.0) - 0.037).abs() < 0.004, "{}", at(1.0 / 16.0));
    assert!((at(0.5) - 0.5).abs() < 0.004, "{}", at(0.5));
    // Without a method the two stops stay as they are.
    s.execute("layer.layerStyle.gradientOverlay", json!({"from": "#000000", "to": "#ffffff", "add": true})).unwrap();
    let plain = effects(&s).iter().filter(|e| matches!(e, Effect::GradientOverlay { gradient, .. } if gradient.stops.len() == 2)).count();
    assert_eq!(plain, 1, "the added overlay keeps its two stops");
}

#[test]
fn contour_presets_and_custom_curves_apply_in_one_undo_step() {
    let mut s = session();
    // Picking Cone: the preset's own curve, its points corners, in one undo step.
    s.execute("layer.layerStyle.dropShadow", json!({"contour": "Cone", "antiAlias": true})).unwrap();
    let Effect::DropShadow(sh) = &effects(&s)[0] else { panic!() };
    assert_eq!(sh.contour, builtin_contour("Cone").unwrap());
    assert!(sh.contour.is_corner(1) && sh.anti_alias);
    let Contour::Custom { points, corners, .. } = &sh.contour else { panic!() };
    let lut = photocraft_compose::adjust::contour_curve_lut(points, corners);
    let at = |x: f32| lut[(x * (lut.len() - 1) as f32).round() as usize];
    // Photoshop's measured Cone: 0 at both ends, a 0.99 peak at 0.5, symmetric.
    assert!(at(0.0).abs() < 1e-3 && at(1.0).abs() < 1e-3 && at(0.5) > 0.98, "a Λ: {} {} {}", at(0.0), at(0.5), at(1.0));
    assert!((at(0.25) - at(0.75)).abs() < 0.03, "symmetric: {} vs {}", at(0.25), at(0.75));
    assert_eq!(contour_param(&sh.contour), json!("Cone"));
    s.execute("edit.undo", json!({})).unwrap();
    assert!(effects(&s).is_empty(), "one undo removes it");

    // An edited curve (the Contour Editor's param) round trips exactly, in every effect.
    let curve = json!({"name": "Mine", "points": [[0.0, 0.2], [0.4, 0.9], [1.0, 0.1]], "corners": [false, true, false]});
    for kind in ["dropShadow", "innerShadow", "outerGlow", "innerGlow", "satin"] {
        let mut fx = fresh_effect(kind).unwrap();
        overlay_effect(&mut fx, &json!({"contour": curve}));
        let v = values(&fx, "contour");
        assert_eq!(v, curve, "{kind}");
    }
    let mut bevel = fresh_effect("bevelEmboss").unwrap();
    overlay_effect(&mut bevel, &json!({"contour": true, "contourName": curve, "glossContour": "Ring"}));
    let Effect::BevelEmboss(b) = &bevel else { panic!() };
    assert_eq!(contour_param(&b.contour.as_ref().unwrap().contour), curve);
    assert_eq!(b.gloss_contour, builtin_contour("Ring").unwrap());
    // Malformed curves leave the contour alone.
    for bad in [json!({"points": [[0.5, 0.5]]}), json!({"points": [[0.0, "x"], [1.0, 1.0]]}), json!({"points": "no"}), json!(7)] {
        let mut fx = fresh_effect("dropShadow").unwrap();
        overlay_effect(&mut fx, &json!({"contour": bad}));
        assert_eq!(values(&fx, "contour"), json!("Linear"));
    }

    // `.shc` round trip of a curve with a corner.
    let mine = contour_from_param(&curve).unwrap();
    let back = contours_from_shc(&contour_to_shc(&mine).unwrap()).unwrap();
    let back = contour_from_param(&back[0]).unwrap();
    let Contour::Custom { points, corners, .. } = &back else { panic!() };
    assert_eq!(corners, &vec![false, true, false]);
    assert!((points[1].input - 0.4).abs() < 0.003 && (points[1].output - 0.9).abs() < 0.003, "{points:?}");
}

fn values(fx: &Effect, key: &str) -> Value {
    let c = match fx {
        Effect::DropShadow(s) | Effect::InnerShadow(s) => &s.contour,
        Effect::OuterGlow(g) | Effect::InnerGlow(g) => &g.contour,
        Effect::Satin(s) => &s.contour,
        _ => panic!("{key}: no contour"),
    };
    contour_param(c)
}

#[test]
fn make_default_then_reset_restores_it() {
    let mut s = session();
    // Factory default first: Reset without a saved default gives the factory set.
    let r = s.execute("layer.layerStyle.defaultFor", json!({"kind": "stroke"})).unwrap();
    assert_eq!(r["user"], json!(false));
    assert_eq!(r["params"]["size"], json!(1));
    s.execute(
        "layer.layerStyle.makeDefault",
        json!({"kind": "stroke", "params": {"size": 9, "position": "inside", "blend": "Normal", "opacity": 100, "color": "#000000"}}),
    )
    .unwrap();
    let r = s.execute("layer.layerStyle.defaultFor", json!({"kind": "stroke"})).unwrap();
    assert_eq!(r["user"], json!(true));
    assert_eq!(r["params"]["size"], json!(9));
    // The same for every effect: the factory set first, then the saved one.
    for kind in ["dropShadow", "innerShadow", "outerGlow", "innerGlow", "colorOverlay", "gradientOverlay", "patternOverlay", "satin", "bevelEmboss"] {
        let factory = s.execute("layer.layerStyle.defaultFor", json!({"kind": kind})).unwrap();
        assert_eq!(factory, json!({"params": effect_defaults(kind), "user": false}), "{kind}");
        s.execute("layer.layerStyle.makeDefault", json!({"kind": kind, "params": {"opacity": 12}})).unwrap();
        let saved = s.execute("layer.layerStyle.defaultFor", json!({"kind": kind})).unwrap();
        assert_eq!((&saved["user"], &saved["params"]["opacity"]), (&json!(true), &json!(12)), "{kind}");
    }
    // Bad kinds and params are graceful errors.
    assert!(s.execute("layer.layerStyle.makeDefault", json!({"kind": "nope", "params": {}})).is_err());
    assert!(s.execute("layer.layerStyle.makeDefault", json!({"kind": "stroke", "params": "x"})).is_err());
    assert!(s.execute("layer.layerStyle.defaultFor", json!({"kind": "nope"})).is_err());
}

/// #7765: a stroke built without params was red, while the dialog's factory default was
/// black. Both now give Photoshop's Reset to Default: 1 px, inside, Normal, 100 %, black.
#[test]
fn fresh_effects_match_the_dialog_factory_defaults() {
    for kind in ["dropShadow", "innerShadow", "outerGlow", "innerGlow", "stroke", "colorOverlay", "gradientOverlay", "patternOverlay", "satin", "bevelEmboss"] {
        let bare = effect_from_params(kind, &json!({})).unwrap();
        let dialog = effect_from_params(kind, &effect_defaults(kind)).unwrap();
        assert_eq!(bare, dialog, "{kind}");
    }
    let Some(Effect::Stroke(st)) = effect_from_params("stroke", &json!({})) else { panic!("no stroke") };
    assert_eq!((st.size, st.position, st.common.blend, st.common.opacity), (1.0, StrokePosition::Inside, BlendMode::Normal, 1.0));
    assert_eq!(st.paint, FxPaint::Color(Color::BLACK));
    // The commands without params store that effect, with the measured values (#14878, #14917,
    // #14944, #14977, #25679).
    let mut s = session();
    for kind in ["dropShadow", "innerGlow", "outerGlow", "satin", "bevelEmboss"] {
        s.execute(&format!("layer.layerStyle.{kind}"), json!({})).unwrap();
        assert!(effects(&s).contains(&effect_from_params(kind, &json!({})).unwrap()), "{kind}: {:?}", effects(&s));
    }
    let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
    for fx in effects(&s) {
        let holds = match &fx {
            Effect::DropShadow(x) => near(x.common.opacity, 0.35) && (x.angle, x.distance, x.size) == (120.0, 3.0, 7.0) && x.knocks_out,
            Effect::InnerGlow(g) => near(g.common.opacity, 0.35) && (g.source, g.size) == (GlowSource::Edge, 7.0) && near(g.range, 0.5),
            Effect::OuterGlow(g) => near(g.common.opacity, 0.35) && (g.technique, g.size) == (GlowTechnique::Softer, 7.0) && near(g.range, 0.5),
            Effect::Satin(x) => near(x.common.opacity, 0.5) && (x.angle, x.distance, x.size) == (90.0, 50.0, 80.0) && x.anti_alias && x.invert,
            Effect::BevelEmboss(b) => (b.size, b.depth) == (7.0, 1.0) && near(b.highlight.opacity, 0.5) && near(b.shadow.opacity, 0.5),
            _ => false,
        };
        assert!(holds, "{fx:?}");
    }
}

#[test]
fn layer_style_defaults_persist_with_presets() {
    let mut s = session();
    s.execute("layer.layerStyle.makeDefault", json!({"kind": "stroke", "params": {"size": 9}})).unwrap();
    let blob = s.presets().to_json(&s);
    let mut t = crate::session();
    t.load_presets_json(blob);
    let r = t.execute("layer.layerStyle.defaultFor", json!({"kind": "stroke"})).unwrap();
    assert_eq!(r["user"], json!(true));
    assert_eq!(r["params"]["size"], json!(9));
}

#[test]
fn unchanged_dense_imported_stops_roundtrip_without_edit_limit_regression() {
    let mut s = session();
    let gradient = Gradient { stops: (0..300).map(|i| (i as f32 / 299.0, Color::rgb(i as f32 / 777.0, 0.123456, 0.9))).collect(), ..Gradient::default() };
    let fx = Effect::GradientOverlay { common: FxCommon::new(BlendMode::Normal, 1.0), gradient: gradient.clone(), dither: false, interpolation: None };
    let stops: Vec<_> = gradient.stops.iter().map(|(t, c)| json!([t, c])).collect();
    s.execute("layer.layerStyle.replace", json!({"effects":[{"kind":"gradientOverlay","fx":fx,"params":{"stops":stops}}]})).unwrap();
    let doc = s.active().unwrap();
    let saved = &doc.doc.layer(doc.active_layer.unwrap()).unwrap().effects.items[0];
    assert_eq!(saved, &fx);
    let mut edited = stops;
    edited[1] = json!([0.01, "#ffffff"]);
    assert!(s.execute("layer.layerStyle.replace", json!({"effects":[{"kind":"gradientOverlay","fx":fx,"params":{"stops":edited}}]})).is_err());
}

/// A gradient stroke takes `shapeburst`, still takes the other styles, and an unknown style
/// is refused instead of drawing Linear (#14999).
#[test]
fn stroke_gradient_style_takes_shape_burst_and_refuses_unknown_names() {
    let mut s = session();
    s.execute("layer.layerStyle.stroke", json!({"size": 8, "from": "#000000", "to": "#ffffff", "style": "shapeburst"})).unwrap();
    let style = |s: &Session| match &effects(s)[0] {
        Effect::Stroke(StrokeFx { paint: FxPaint::Gradient(g), .. }) => g.style,
        other => panic!("not a gradient stroke: {other:?}"),
    };
    assert_eq!(style(&s), GradientStyle::ShapeBurst);
    s.execute("layer.layerStyle.stroke", json!({"size": 8, "from": "#000000", "to": "#ffffff", "style": "Diamond"})).unwrap();
    assert_eq!(style(&s), GradientStyle::Diamond);
    let before = effects(&s);
    let err = s.execute("layer.layerStyle.stroke", json!({"size": 3, "from": "#000000", "to": "#ffffff", "style": "shape-burst"})).unwrap_err();
    assert!(err.to_string().contains("style"), "{err}");
    assert_eq!(effects(&s), before, "a refused command changes nothing");
    // The gradient overlay keeps reading an unknown name as Linear.
    s.execute("layer.layerStyle.gradientOverlay", json!({"style": "shapeburst"})).unwrap();
}

/// #16766: Fill Type Pattern on a new stroke takes the first library pattern when none is named, with its Scale and
/// Link with Layer; the pattern goes into the document, and the stroke paints its band.
#[test]
fn stroke_fill_type_pattern_takes_a_library_pattern_and_renders() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 90, "background": "#ffffff"})).unwrap();
    s.execute("shape.create", json!({"kind": "rect", "rect": [30, 25, 60, 40], "fill": "#3f6fd8"})).unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 10, "position": "outside", "fillType": "pattern", "patternScale": 50, "link": false})).unwrap();
    let Effect::Stroke(st) = &effects(&s)[0] else { panic!("no stroke") };
    let FxPaint::Pattern { id, scale, .. } = &st.paint else { panic!("not a pattern stroke: {:?}", st.paint) };
    assert!(!id.is_empty(), "the pattern is resolved");
    assert_eq!(*scale, 0.5);
    assert!(!st.fill.link, "Link with Layer");
    let doc = &s.active().unwrap().doc;
    assert!(doc.patterns.iter().any(|p| &p.id == id), "the pattern goes into the document");
    // The stroke covers rows 15..25 above the shape: it is painted there, over the white backdrop.
    let px = photocraft_compose::render(doc, doc.bounds()).into_px();
    assert_ne!(px[20 * 120 + 60], [1.0, 1.0, 1.0, 1.0], "the pattern stroke paints its band");
    assert_eq!(px[5 * 120 + 60], [1.0, 1.0, 1.0, 1.0], "nothing beyond the stroke");

    // A named pattern, and one that does not exist is refused without a change.
    s.execute("layer.layerStyle.stroke", json!({"fillType": "pattern", "pattern": "Checkerboard"})).unwrap();
    let before = effects(&s);
    assert!(matches!(&before[0], Effect::Stroke(StrokeFx { paint: FxPaint::Pattern { id, .. }, .. }) if !id.is_empty()));
    assert!(s.execute("layer.layerStyle.stroke", json!({"fillType": "pattern", "pattern": "No Such Pattern"})).is_err());
    assert!(s.execute("layer.layerStyle.stroke", json!({"fillType": "texture"})).is_err(), "an unknown Fill Type is refused");
    assert_eq!(effects(&s), before, "a refused command changes nothing");
}

/// #16766: a gradient stroke takes Shape Burst, Align with Layer, Dither and a Method; the Method keeps the editable
/// stops apart from the baked ones, as a Gradient Overlay's does.
#[test]
fn stroke_fill_type_gradient_takes_align_dither_and_method() {
    let mut s = session();
    let params =
        json!({"fillType": "gradient", "from": "#ff0000", "to": "#0000ff", "style": "shapeburst", "align": false, "dither": true, "method": "perceptual"});
    s.execute("layer.layerStyle.stroke", params).unwrap();
    let Effect::Stroke(st) = &effects(&s)[0] else { panic!("no stroke") };
    let FxPaint::Gradient(g) = &st.paint else { panic!("not a gradient stroke: {:?}", st.paint) };
    assert_eq!(g.style, GradientStyle::ShapeBurst);
    assert!(!g.align, "Align with Layer");
    assert!(st.fill.dither, "Dither");
    let source = st.fill.interpolation.as_ref().expect("the Method is recorded");
    assert_eq!(source.method, "perceptual");
    assert_eq!(source.stops.iter().map(|s| s.1).collect::<Vec<_>>(), vec![Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.0, 0.0, 1.0)]);
    assert!(g.stops.len() > 2, "the method bakes the curve the compositors draw");

    // An edit of the geometry alone, as the dialog sends it, keeps the baked curve and the record.
    let snapshot = serde_json::to_value(&effects(&s)[0]).unwrap();
    s.execute("layer.layerStyle.replace", json!({"effects": [{"kind": "stroke", "fx": snapshot, "params": {"fillType": "gradient", "reverse": true}}]}))
        .unwrap();
    let Effect::Stroke(edited) = &effects(&s)[0] else { panic!("no stroke") };
    let FxPaint::Gradient(after) = &edited.paint else { panic!("not a gradient stroke: {:?}", edited.paint) };
    assert!(after.reverse);
    assert_eq!((&after.stops, after.style, &edited.fill), (&g.stops, g.style, &st.fill));
}
/// A stroke's `pattern` is ignored when another Fill Type is explicit, and is only accepted as a string: an unrelated
/// edit keeps a missing imported pattern without re-resolving it, an explicit non-pattern Fill Type does not resolve
/// `pattern`, and a number is refused instead of taking the default pattern (#24408 review, #35389).
#[test]
fn stroke_pattern_param_needs_the_fill_type_and_a_string() {
    let mut s = session();
    let missing = Effect::Stroke(StrokeFx {
        common: photocraft_doc::FxCommon::new(BlendMode::Normal, 1.0),
        size: 3.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Pattern { name: "Gone".into(), id: "gone".into(), scale: 1.0 },
        overprint: false,
        fill: Default::default(),
    });
    let replace = |s: &mut Session, params: Value| {
        s.execute("layer.layerStyle.replace", json!({"effects": [{"kind": "stroke", "fx": snapshot(&missing), "params": params}]}))
    };
    // An unrelated edit without `pattern` keeps the missing imported pattern without re-resolving it.
    replace(&mut s, json!({"size": 5})).unwrap();
    assert!(matches!(&effects(&s)[0], Effect::Stroke(StrokeFx { paint: FxPaint::Pattern { id, .. }, .. }) if id == "gone"));
    // An explicit non-pattern Fill Type ignores `pattern` instead of trying to resolve it.
    replace(&mut s, json!({"fillType": "color", "color": "#112233", "pattern": "Other"})).unwrap();
    assert!(matches!(&effects(&s)[0], Effect::Stroke(StrokeFx { paint: FxPaint::Color(_), .. })));
    // Without `fillType`, naming a missing pattern is refused instead of silently keeping the old one.
    let before = effects(&s);
    assert!(replace(&mut s, json!({"pattern": "Other"})).is_err());
    assert!(replace(&mut s, json!({"fillType": "pattern", "pattern": 3})).is_err());
    assert!(s.execute("layer.layerStyle.stroke", json!({"fillType": "pattern", "pattern": 3})).is_err());
    assert!(s.execute("layer.layerStyle.stroke", json!({"pattern": 3})).is_err());
    assert_eq!(effects(&s), before, "a refused command changes nothing");
}

/// #35389: `pattern` and `patternScale` without `fillType` build or update a pattern stroke instead of being silently
/// ignored on both new/colour strokes and existing pattern strokes.
#[test]
fn stroke_pattern_and_scale_work_without_fill_type() {
    let mut s = session();
    // New stroke with `pattern`, `patternScale`, `link` and `phaseX`/`phaseY`, omitting `fillType`.
    s.execute("layer.layerStyle.stroke", json!({"size": 6, "pattern": "Checkerboard", "patternScale": 50, "link": false, "phaseX": 12, "phaseY": -7})).unwrap();
    let Effect::Stroke(st) = &effects(&s)[0] else { panic!("no stroke") };
    let FxPaint::Pattern { name, id, scale } = &st.paint else { panic!("expected pattern stroke, got {:?}", st.paint) };
    assert_eq!(name, "Checkerboard");
    assert!(!id.is_empty());
    assert_eq!(*scale, 0.5);
    assert!(!st.fill.link);
    assert_eq!(st.fill.phase, (12.0, -7.0));
    assert!(s.active().unwrap().doc.patterns.iter().any(|p| p.id == *id), "resolved pattern is copied into the document");

    // Unknown pattern without `fillType` is refused without changing the layer.
    let before = effects(&s);
    assert!(s.execute("layer.layerStyle.stroke", json!({"pattern": "No Such Pattern"})).is_err());
    assert_eq!(effects(&s), before, "a refused command changes nothing");

    // `patternScale` alone without `fillType` on a new stroke takes the default library pattern at that scale.
    s.execute("layer.layerStyle.stroke", json!({"size": 4, "patternScale": 25})).unwrap();
    let Effect::Stroke(st) = &effects(&s)[0] else { panic!("no stroke") };
    let FxPaint::Pattern { id: default_id, scale, .. } = &st.paint else { panic!("expected pattern stroke, got {:?}", st.paint) };
    assert!(!default_id.is_empty());
    assert_eq!(*scale, 0.25);

    // Editing an existing pattern stroke via `replace` without `fillType`: `pattern` switches the pattern (preserving
    // scale), and `patternScale` updates scale (preserving an existing pattern without re-resolving it).
    let existing_pattern = Effect::Stroke(StrokeFx {
        common: photocraft_doc::FxCommon::new(BlendMode::Normal, 1.0),
        size: 3.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Pattern { name: "Gone".into(), id: "gone".into(), scale: 0.75 },
        overprint: false,
        fill: Default::default(),
    });
    s.execute("layer.layerStyle.replace", json!({"effects": [{"kind": "stroke", "fx": snapshot(&existing_pattern), "params": {"patternScale": 150}}]}))
        .unwrap();
    let Effect::Stroke(st) = &effects(&s)[0] else { panic!("no stroke") };
    assert!(matches!(&st.paint, FxPaint::Pattern { id, scale, .. } if id == "gone" && (*scale - 1.5).abs() < 1e-6), "got {:?}", st.paint);

    s.execute("layer.layerStyle.replace", json!({"effects": [{"kind": "stroke", "fx": snapshot(&existing_pattern), "params": {"pattern": "Checkerboard"}}]}))
        .unwrap();
    let Effect::Stroke(st) = &effects(&s)[0] else { panic!("no stroke") };
    assert!(
        matches!(&st.paint, FxPaint::Pattern { name, id, scale } if name == "Checkerboard" && !id.is_empty() && (*scale - 0.75).abs() < 1e-6),
        "got {:?}",
        st.paint
    );

    // Editing an existing colour stroke via `replace` without `fillType` switches it to a pattern stroke.
    let existing_color = Effect::Stroke(StrokeFx {
        common: photocraft_doc::FxCommon::new(BlendMode::Normal, 1.0),
        size: 3.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Color(Color::rgb(1.0, 0.0, 0.0)),
        overprint: false,
        fill: Default::default(),
    });
    s.execute(
        "layer.layerStyle.replace",
        json!({"effects": [{"kind": "stroke", "fx": snapshot(&existing_color), "params": {"pattern": "Checkerboard", "patternScale": 200}}]}),
    )
    .unwrap();
    let Effect::Stroke(st) = &effects(&s)[0] else { panic!("no stroke") };
    assert!(
        matches!(&st.paint, FxPaint::Pattern { name, id, scale } if name == "Checkerboard" && !id.is_empty() && (*scale - 2.0).abs() < 1e-6),
        "got {:?}",
        st.paint
    );
}

/// The stored order is Photoshop's canonical list order: each kind's rank is its place in
/// `CANONICAL_KINDS` (the dialog's list), so the two tables cannot drift apart.
#[test]
fn canonical_ranks_match_the_kind_list() {
    for (i, kind) in photocraft_doc::CANONICAL_KINDS.iter().enumerate() {
        let fx = effect_from_params(kind, &Value::Null).unwrap_or_else(|| panic!("no default for {kind}"));
        assert_eq!(fx.canonical_rank(), i, "{kind} sits at place {i}");
    }
}

/// Effects are stored in Photoshop's canonical list order — drop shadow last — whatever order
/// they were added in, so the Layers panel's rows and the Layer Style dialog always agree.
#[test]
fn effects_are_stored_in_canonical_order_not_add_order() {
    let mut s = session();
    // Added shadow-first, overlay-last: the reverse of Photoshop's list.
    s.execute("layer.layerStyle.dropShadow", json!({})).unwrap();
    s.execute("layer.layerStyle.colorOverlay", json!({"color": "#ff8000"})).unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 2})).unwrap();
    assert_eq!(effects(&s).iter().map(Effect::label).collect::<Vec<_>>(), ["Stroke", "Color Overlay", "Drop Shadow"]);

    // Several instances of one kind keep their add order within the kind (strokes share coverage
    // in that order, as in Photoshop).
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "add": true})).unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 4, "add": true})).unwrap();
    let sizes: Vec<f32> = effects(&s)
        .iter()
        .filter_map(|e| match e {
            Effect::Stroke(st) => Some(st.size),
            _ => None,
        })
        .collect();
    assert_eq!(sizes, [2.0, 3.0, 4.0]);

    // A `replace` payload in any order is stored canonically too — opening the dialog and
    // pressing OK puts an older file's list back in order.
    s.execute(
        "layer.layerStyle.replace",
        json!({"effects": [
            {"kind": "dropShadow", "params": {}},
            {"kind": "satin", "params": {}},
            {"kind": "stroke", "params": {"size": 2}},
        ]}),
    )
    .unwrap();
    assert_eq!(effects(&s).iter().map(Effect::label).collect::<Vec<_>>(), ["Stroke", "Satin", "Drop Shadow"]);
}

/// An imported pattern stroke that names no pattern, committed with an unrelated edit while no usable pattern is
/// available: the edit applies and the stroke stays as it was, instead of the whole replace being refused; a stroke
/// switched to Pattern still needs one (#24408 review).
#[test]
fn replace_keeps_an_unresolved_pattern_stroke_it_was_not_asked_to_change() {
    let mut s = session();
    s.patterns.items.clear();
    let unresolved = Effect::Stroke(StrokeFx {
        common: photocraft_doc::FxCommon::new(BlendMode::Normal, 1.0),
        size: 3.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Pattern { name: String::new(), id: String::new(), scale: 1.0 },
        overprint: false,
        fill: Default::default(),
    });
    s.execute("layer.layerStyle.replace", json!({"effects": [{"kind": "stroke", "fx": snapshot(&unresolved), "params": {"fillType": "pattern", "size": 5}}]}))
        .unwrap();
    let fx = effects(&s);
    let [Effect::Stroke(st)] = fx.as_slice() else { panic!("one stroke: {fx:?}") };
    let st = st.clone();
    assert_eq!(st.size, 5.0, "the edit applies");
    assert!(matches!(&st.paint, FxPaint::Pattern { name, id, .. } if name.is_empty() && id.is_empty()), "the stroke keeps its paint: {:?}", st.paint);

    let colored = Effect::Stroke(StrokeFx { paint: FxPaint::Color(Color::BLACK), ..st });
    assert!(
        s.execute("layer.layerStyle.replace", json!({"effects": [{"kind": "stroke", "fx": snapshot(&colored), "params": {"fillType": "pattern"}}]})).is_err(),
        "a stroke switched to Pattern with no pattern to take is still refused"
    );
}
