//! #18463: Convert to Smart Object moves a single layer's opacity into the contents and leaves the
//! new smart object at 100 %, with the layer's blend mode on both the smart object and the contents.

use photocraft_color::BlendMode;
use photocraft_doc::{LayerContent, SmartSource};
use photocraft_geom::Rect;
use serde_json::json;

use super::*;

fn paint_active(s: &mut Session, color: [f32; 4]) {
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(8, 6, 40, 30), &color);
        Ok(())
    })
    .unwrap();
}

fn flat_at(s: &Session, x: i32, y: i32) -> [f32; 4] {
    let doc = &s.active().unwrap().doc;
    let buf = photocraft_compose::render(doc, doc.bounds());
    let w = doc.size.width as usize;
    let i = ((y - doc.bounds().y0) as usize) * w + ((x - doc.bounds().x0) as usize);
    buf.px[i]
}

fn convert_one(s: &mut Session) -> LayerId {
    let id = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    LayerId(id)
}

fn inner_doc(s: &Session, id: LayerId) -> Document {
    let LayerContent::Smart(sm) = &s.active().unwrap().doc.layer(id).unwrap().content else {
        panic!("expected a smart object");
    };
    let SmartSource::Embedded { file_name, bytes } = &sm.source else {
        panic!("expected embedded contents");
    };
    decode_source(file_name, bytes, None).unwrap()
}

#[test]
fn single_layer_opacity_moves_inside_and_smart_object_stays_at_full_opacity() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_active(&mut s, [0.8, 0.2, 0.1, 1.0]);
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setProps", json!({"layer": id, "opacity": 0.5, "blend": "multiply"})).unwrap();

    let before = flat_at(&s, 20, 18);
    let so = convert_one(&mut s);
    let layer = s.active().unwrap().doc.layer(so).unwrap();
    assert!((layer.opacity - 1.0).abs() < 1e-6, "smart object opacity is 100 %");
    assert_eq!(layer.blend, BlendMode::Multiply, "smart object keeps the layer's blend");

    let inner = inner_doc(&s, so);
    assert_eq!(inner.layers.len(), 1);
    assert!((inner.layers[0].opacity - 0.5).abs() < 1e-6, "contents keep the layer's opacity");
    assert_eq!(inner.layers[0].blend, BlendMode::Multiply, "contents keep the layer's blend");

    let after = flat_at(&s, 20, 18);
    for c in 0..4 {
        assert!((after[c] - before[c]).abs() < 2.0 / 255.0, "composite unchanged channel {c}: {before:?} -> {after:?}");
    }
}

#[test]
fn several_selected_layers_keep_their_own_opacity_inside() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({"name": "A"})).unwrap();
    let a = s.active().unwrap().active_layer.unwrap();
    paint_active(&mut s, [1.0, 0.0, 0.0, 1.0]);
    s.execute("layer.setProps", json!({"layer": a, "opacity": 0.4})).unwrap();
    s.execute("layer.new.layer", json!({"name": "B"})).unwrap();
    let b = s.active().unwrap().active_layer.unwrap();
    paint_active(&mut s, [0.0, 1.0, 0.0, 1.0]);
    s.execute("layer.setProps", json!({"layer": b, "opacity": 0.7, "blend": "screen"})).unwrap();

    crate::layer_multi_cmds::set_selection(&mut s, vec![a, b], Some(b), None).unwrap();
    let so = convert_one(&mut s);
    let layer = s.active().unwrap().doc.layer(so).unwrap();
    assert!((layer.opacity - 1.0).abs() < 1e-6, "combined smart object stays at 100 %");
    assert_eq!(layer.blend, BlendMode::Normal);

    let inner = inner_doc(&s, so);
    assert_eq!(inner.layers.len(), 2);
    let (bottom, top) = (&inner.layers[0], &inner.layers[1]);
    assert!((bottom.opacity - 0.4).abs() < 1e-6, "bottom layer keeps its opacity");
    assert!((top.opacity - 0.7).abs() < 1e-6, "top layer keeps its opacity");
    assert_eq!(top.blend, BlendMode::Screen);
}

#[test]
fn full_opacity_layer_stays_at_full_opacity_inside_and_out() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_active(&mut s, [0.2, 0.6, 0.9, 1.0]);
    let so = convert_one(&mut s);
    let layer = s.active().unwrap().doc.layer(so).unwrap();
    assert!((layer.opacity - 1.0).abs() < 1e-6);
    let inner = inner_doc(&s, so);
    assert!((inner.layers[0].opacity - 1.0).abs() < 1e-6);
}

#[test]
fn zero_opacity_layer_still_converts_and_keeps_its_opacity_inside() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_active(&mut s, [0.8, 0.2, 0.1, 1.0]);
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setProps", json!({"layer": id, "opacity": 0.0})).unwrap();
    let so = convert_one(&mut s);
    let inner = inner_doc(&s, so);
    assert!(inner.layers[0].opacity.abs() < 1e-6, "contents keep 0 % opacity");
    assert!(inner.size.width < 64 && inner.size.height < 48, "contents are cropped to the painted pixels");
}

#[test]
fn a_comp_saved_before_conversion_keeps_its_effective_opacity() {
    use photocraft_doc::{CompAppearance, CompLayerState, LayerComp};
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_active(&mut s, [0.8, 0.2, 0.1, 1.0]);
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setProps", json!({"layer": id, "opacity": 0.6})).unwrap();
    s.edit("comps", |doc, _| {
        let l = doc.layer(id).unwrap();
        let state = |opacity| CompLayerState {
            layer: id,
            visible: Some(true),
            position: None,
            appearance: Some(CompAppearance { blend: l.blend, opacity, fill_opacity: l.fill_opacity, effects: l.effects.clone() }),
        };
        let comp = |cid, opacity| LayerComp {
            id: cid,
            name: format!("Comp {cid}"),
            comment: String::new(),
            apply_visibility: true,
            apply_position: false,
            apply_appearance: true,
            states: vec![state(opacity)],
        };
        doc.layer_comps = vec![comp(1, 0.6), comp(2, 0.3)];
        Ok(())
    })
    .unwrap();
    let so = convert_one(&mut s);
    let doc = &s.active().unwrap().doc;
    let inside = inner_doc(&s, so).layers[0].opacity;
    for (comp, saved) in doc.layer_comps.iter().zip([0.6, 0.3]) {
        let a = comp.states[0].appearance.as_ref().unwrap();
        assert_eq!(comp.states[0].layer, so, "the comp follows the smart object");
        assert!((a.opacity * inside - saved).abs() < 1e-5, "{}: {} x {inside} should stay {saved}", comp.name, a.opacity);
    }
}

fn comp_with_opacity(id: LayerId, opacity: f32) -> photocraft_doc::LayerComp {
    use photocraft_doc::{CompAppearance, CompLayerState, LayerComp};
    LayerComp {
        id: 1,
        name: "Comp 1".into(),
        comment: String::new(),
        apply_visibility: true,
        apply_position: false,
        apply_appearance: true,
        states: vec![CompLayerState {
            layer: id,
            visible: Some(true),
            position: None,
            appearance: Some(CompAppearance { blend: BlendMode::Normal, opacity, fill_opacity: 1.0, effects: Default::default() }),
        }],
    }
}

/// Applying the comp after conversion must show the layer at its saved opacity.
fn effective_saved_opacity(s: &Session, so: LayerId) -> f32 {
    let doc = &s.active().unwrap().doc;
    let a = doc.layer_comps[0].states[0].appearance.as_ref().unwrap();
    assert_eq!(doc.layer_comps[0].states[0].layer, so, "the comp follows the smart object");
    a.opacity * inner_doc(s, so).layers[0].opacity
}

#[test]
fn a_comp_with_a_higher_opacity_than_the_layer_can_still_restore_it() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_active(&mut s, [0.8, 0.2, 0.1, 1.0]);
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setProps", json!({"layer": id, "opacity": 0.5})).unwrap();
    s.edit("comps", |doc, _| {
        doc.layer_comps = vec![comp_with_opacity(id, 0.9)];
        Ok(())
    })
    .unwrap();
    let so = convert_one(&mut s);
    assert!((effective_saved_opacity(&s, so) - 0.9).abs() < 1e-5, "the saved 90 % is reachable");
}

#[test]
fn a_comp_can_show_a_layer_converted_at_zero_opacity() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_active(&mut s, [0.8, 0.2, 0.1, 1.0]);
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setProps", json!({"layer": id, "opacity": 0.0})).unwrap();
    s.edit("comps", |doc, _| {
        doc.layer_comps = vec![comp_with_opacity(id, 0.8)];
        Ok(())
    })
    .unwrap();
    let so = convert_one(&mut s);
    assert!((effective_saved_opacity(&s, so) - 0.8).abs() < 1e-5, "the saved 80 % is reachable");
}

/// Dissolve was not measured, and its coverage test is not the same once inside the contents and
/// again on the smart object: a Dissolve layer keeps its opacity on the smart object, as before.
#[test]
fn a_dissolve_layer_keeps_its_opacity_on_the_smart_object() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_active(&mut s, [0.8, 0.2, 0.1, 1.0]);
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setProps", json!({"layer": id, "opacity": 0.1, "blend": "dissolve"})).unwrap();

    let so = convert_one(&mut s);
    let layer = s.active().unwrap().doc.layer(so).unwrap();
    assert!((layer.opacity - 0.1).abs() < 1e-6, "the smart object keeps the Dissolve layer's opacity: {}", layer.opacity);
    assert_eq!(layer.blend, BlendMode::Dissolve);
    let inner = inner_doc(&s, so);
    assert!(inner.layers[0].opacity > layer.opacity, "the contents are not dissolved a second time");
}

/// A contents layer whose blend matches the smart object's folds back into one layer on Convert
/// to Layers only where that changes nothing: below 100 % fill a special fill blend mixes inside
/// the contents only, so the result stays a group.
#[test]
fn convert_to_layers_keeps_a_matching_blend_below_full_fill_in_a_group() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_active(&mut s, [0.8, 0.8, 0.8, 1.0]);
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setProps", json!({"layer": id, "blend": "colordodge"})).unwrap();
    s.edit("fill", |doc, _| {
        doc.layer_mut(id).unwrap().fill_opacity = 0.5;
        Ok(())
    })
    .unwrap();
    let so = convert_one(&mut s);
    assert_eq!(inner_doc(&s, so).layers[0].blend, BlendMode::ColorDodge, "the contents keep the blend (#18463)");
    let out = s.execute("layer.smartObjects.convertToLayers", json!({"layer": so.0})).unwrap();
    assert_eq!(out["group"], true, "the matching blend at 50 % fill can't fold: {out}");
}
