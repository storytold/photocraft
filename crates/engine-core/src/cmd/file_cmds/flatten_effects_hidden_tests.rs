//! #30008: hidden effects on a plain pixel layer disappear without being rendered.

use photocraft_doc::{Layer, LayerId, LayerMask};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const FLATTEN: &str = "file.scripts.flattenAllLayerEffects";

fn painted(hide_list: bool) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(6, 6, 18, 18)), "#ff8000");
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "outside", "color": "#000000"})).unwrap();
    s.edit("hide stroke", |doc, _| {
        let fx = &mut doc.layer_mut(id).unwrap().effects;
        fx.enabled = !hide_list;
        fx.items[0].set_enabled(hide_list);
        Ok(())
    })
    .unwrap();
    (s, id)
}

#[test]
fn flatten_removes_hidden_effects_without_changing_pixels_and_undo_restores_them() {
    for hide_list in [true, false] {
        let (mut s, id) = painted(hide_list);
        s.edit("psd blocks", |doc, _| {
            let l = doc.layer_mut(id).unwrap();
            for key in [*b"lmfx", *b"lrFX", *b"abcd"] {
                l.psd_blocks.push((key, std::sync::Arc::new(vec![1, 2, 3])));
            }
            Ok(())
        })
        .unwrap();
        let before = s.active().unwrap().doc.clone();
        let shown = photocraft_compose::render(&before, before.bounds());
        let steps = s.active().unwrap().history.past_len();

        let reply = s.execute(FLATTEN, json!({})).unwrap();
        let st = s.active().unwrap();
        let layer = st.doc.layer(id).unwrap();
        assert!(layer.effects.items.is_empty(), "whole list hidden: {hide_list}");
        assert!(layer.effects.enabled, "the switch stays on: {hide_list}");
        assert!(!layer.psd_blocks.iter().any(|(k, _)| matches!(k, b"lmfx" | b"lrFX")));
        assert!(layer.psd_blocks.iter().any(|(k, _)| k == b"abcd"));
        assert_eq!(reply["flattened"], 1);
        assert!(layer.content == before.layer(id).unwrap().content);
        assert!(photocraft_compose::render(&st.doc, st.doc.bounds()).px == shown.px);
        assert_eq!(st.history.past_len(), steps + 1);
        s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "outside", "color": "#00ff00"})).unwrap();
        let st = s.active().unwrap();
        assert!(photocraft_compose::render(&st.doc, st.doc.bounds()).px != shown.px, "a new effect shows: {hide_list}");
        assert!(s.undo());
        assert!(s.undo());
        let back = s.active().unwrap().doc.layer(id).unwrap().clone();
        assert_eq!(back.effects, before.layer(id).unwrap().effects);
        assert_eq!(back.psd_blocks, before.layer(id).unwrap().psd_blocks);
    }
}

#[test]
fn a_style_added_after_flattening_visible_effects_shows() {
    let (mut s, id) = painted(false);
    s.edit("show stroke", |doc, _| {
        let l = doc.layer_mut(id).unwrap();
        l.effects.items[0].set_enabled(true);
        // A legacy block that parses to no effects would otherwise stay and apply a second time.
        l.psd_blocks.push((*b"lrFX", std::sync::Arc::new(vec![0, 0, 0, 0])));
        l.psd_blocks.push((*b"abcd", std::sync::Arc::new(vec![1, 2, 3])));
        Ok(())
    })
    .unwrap();
    assert_eq!(s.execute(FLATTEN, json!({})).unwrap()["flattened"], 1);
    let st = s.active().unwrap();
    let layer = st.doc.layer(id).unwrap();
    assert!(!layer.psd_blocks.iter().any(|(k, _)| k == b"lrFX"));
    assert!(layer.psd_blocks.iter().any(|(k, _)| k == b"abcd"));
    let flat = photocraft_compose::render(&st.doc, st.doc.bounds());
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "outside", "color": "#00ff00"})).unwrap();
    let st = s.active().unwrap();
    assert!(photocraft_compose::render(&st.doc, st.doc.bounds()).px != flat.px);
}

#[test]
fn flatten_removes_hidden_effects_from_every_layer_of_a_clipped_run() {
    let (mut s, base) = painted(true);
    let mut run = Vec::new();
    s.edit("clipped run", |doc, _| {
        let fx = doc.layer(base).unwrap().effects.clone();
        for name in ["Middle", "Top"] {
            let mut clipped = Layer::raster(name, doc.pixel_format());
            clipped.clipped = true;
            clipped.effects = fx.clone();
            run.push(clipped.id);
            doc.layers.push(clipped);
        }
        Ok(())
    })
    .unwrap();

    assert_eq!(s.execute(FLATTEN, json!({})).unwrap()["flattened"], 2);
    let doc = &s.active().unwrap().doc;
    for id in run {
        let layer = doc.layer(id).unwrap();
        assert!(layer.clipped && layer.effects.items.is_empty(), "{}", layer.name);
    }
    assert!(!doc.layer(base).unwrap().effects.items.is_empty(), "the base keeps its hidden effects");
}

#[test]
fn hidden_effects_stay_on_a_clipping_base_masked_and_reduced_fill_layers_and_groups() {
    let (mut s, base) = painted(true);
    s.edit("other layers", |doc, _| {
        let fx = doc.layer(base).unwrap().effects.clone();
        let mut clipped = Layer::raster("Clipped", doc.pixel_format());
        clipped.clipped = true;
        clipped.visible = false;
        doc.layers.push(clipped);
        let mut masked = Layer::raster("Masked", doc.pixel_format());
        masked.mask = Some(LayerMask::reveal_all());
        masked.effects = fx.clone();
        doc.layers.push(masked);
        let mut faded = Layer::raster("Faded", doc.pixel_format());
        faded.fill_opacity = 0.5;
        faded.effects = fx.clone();
        doc.layers.push(faded);
        for enabled in [true, false] {
            let mut group = Layer::group("Group", vec![]);
            group.effects = fx.clone();
            group.effects.enabled = enabled;
            doc.layers.push(group);
        }
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap().doc.clone();
    assert_eq!(s.execute(FLATTEN, json!({})).unwrap()["flattened"], 0);
    assert!(s.active().unwrap().doc.layers == before.layers);
}
