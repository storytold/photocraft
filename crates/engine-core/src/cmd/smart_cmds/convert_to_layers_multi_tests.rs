//! #18470: Layer ▸ Smart Objects ▸ Convert to Layers with several smart objects selected converts
//! all of them in one history step, leaves other selected layers untouched, makes the last result
//! active, and honours an explicit `layer` parameter by converting only that layer.

use photocraft_doc::{LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const CONVERT: &str = "layer.smartObjects.convertToLayers";

fn paint_active(s: &mut Session, rect: Rect, color: [f32; 4]) {
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(rect, &color);
        Ok(())
    })
    .unwrap();
}

fn make_one_layer_smart(s: &mut Session, name: &str, rect: Rect, color: [f32; 4]) -> LayerId {
    s.execute("layer.new.layer", json!({"name": name})).unwrap();
    paint_active(s, rect, color);
    let id = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    LayerId(id)
}

fn make_two_layer_smart(s: &mut Session, name: &str, rect: Rect) -> LayerId {
    s.execute("layer.new.layer", json!({"name": format!("{name}-a")})).unwrap();
    let a = s.active().unwrap().active_layer.unwrap();
    paint_active(s, rect, [1.0, 0.0, 0.0, 1.0]);
    s.execute("layer.new.layer", json!({"name": format!("{name}-b")})).unwrap();
    let b = s.active().unwrap().active_layer.unwrap();
    paint_active(s, rect, [0.0, 0.0, 1.0, 1.0]);
    crate::layer_multi_cmds::set_selection(s, vec![a, b], Some(b), None).unwrap();
    let id = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layer": id, "name": name})).unwrap();
    LayerId(id)
}

fn history_len(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn smart_count(s: &Session) -> usize {
    s.active().unwrap().doc.walk().into_iter().filter(|(_, _, l)| matches!(l.content, LayerContent::Smart(_))).count()
}

#[test]
fn converts_several_selected_smart_objects_in_one_history_step() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    let one = make_one_layer_smart(&mut s, "SingleSO", Rect::new(2, 2, 12, 12), [1.0, 0.2, 0.1, 1.0]);
    let two = make_two_layer_smart(&mut s, "MultiSO", Rect::new(16, 4, 28, 16));
    assert_eq!(smart_count(&s), 2);

    crate::layer_multi_cmds::set_selection(&mut s, vec![one, two], Some(two), None).unwrap();
    let before = history_len(&s);
    let r = s.execute(CONVERT, json!({})).unwrap();

    assert_eq!(smart_count(&s), 0, "both selected smart objects are converted");
    assert_eq!(history_len(&s), before + 1, "one history step");
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Convert Smart Object to Layers"));

    let layers = s.active().unwrap().doc.layers.as_slice();
    let single = layers.iter().find(|l| l.name == "SingleSO").expect("one-layer smart object unpacked");
    assert!(matches!(single.content, LayerContent::Raster(_)), "one-layer smart object becomes a pixel layer");
    // The group takes "<smart object name> - Smart Object Group" (#18467, measured).
    let group = layers.iter().find(|l| l.name == "MultiSO - Smart Object Group").expect("two-layer smart object unpacked");
    assert!(matches!(group.content, LayerContent::Group(_)), "two-layer smart object becomes a group");
    assert_eq!(s.active().unwrap().active_layer, Some(group.id), "the last result becomes active");
    assert_eq!(r["layer"].as_u64(), Some(group.id.0));

    // One undo restores both smart objects.
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(smart_count(&s), 2, "undo restores both smart objects in one step");
    assert!(s.active().unwrap().doc.layer(one).is_some());
    assert!(s.active().unwrap().doc.layer(two).is_some());
}

#[test]
fn leaves_selected_non_smart_layers_untouched() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    let so1 = make_one_layer_smart(&mut s, "SO1", Rect::new(2, 2, 10, 10), [0.9, 0.1, 0.1, 1.0]);
    s.execute("layer.new.layer", json!({"name": "PixelKeep"})).unwrap();
    let pixel = s.active().unwrap().active_layer.unwrap();
    paint_active(&mut s, Rect::new(12, 2, 20, 10), [0.1, 0.9, 0.1, 1.0]);
    let pixel_before = s.active().unwrap().doc.layer(pixel).unwrap().clone();
    let so2 = make_one_layer_smart(&mut s, "SO2", Rect::new(22, 2, 30, 10), [0.1, 0.1, 0.9, 1.0]);

    crate::layer_multi_cmds::set_selection(&mut s, vec![so1, pixel, so2], Some(so2), None).unwrap();
    let before = history_len(&s);
    s.execute(CONVERT, json!({})).unwrap();

    assert_eq!(smart_count(&s), 0, "both smart objects converted");
    assert_eq!(history_len(&s), before + 1, "one history step");
    assert_eq!(s.active().unwrap().doc.layer(pixel), Some(&pixel_before), "selected pixel layer stays as it was");
}

#[test]
fn explicit_layer_param_converts_only_that_layer() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    let so1 = make_one_layer_smart(&mut s, "SO1", Rect::new(2, 2, 10, 10), [0.9, 0.1, 0.1, 1.0]);
    let so2 = make_one_layer_smart(&mut s, "SO2", Rect::new(14, 2, 22, 10), [0.1, 0.1, 0.9, 1.0]);

    crate::layer_multi_cmds::set_selection(&mut s, vec![so1, so2], Some(so2), None).unwrap();
    s.execute(CONVERT, json!({"layer": so1.0})).unwrap();

    assert_eq!(smart_count(&s), 1, "only the named smart object was converted");
    assert!(s.active().unwrap().doc.layer(so1).is_none(), "named smart object replaced");
    assert!(matches!(&s.active().unwrap().doc.layer(so2).unwrap().content, LayerContent::Smart(_)), "other selected smart object stays smart");
}

#[test]
fn failure_on_one_selected_smart_object_leaves_document_and_history_unchanged() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    let ok_so = make_one_layer_smart(&mut s, "GoodSO", Rect::new(2, 2, 10, 10), [0.8, 0.2, 0.2, 1.0]);
    let warped_so = make_one_layer_smart(&mut s, "WarpedSO", Rect::new(14, 2, 24, 12), [0.2, 0.2, 0.8, 1.0]);
    s.execute("edit.transform.warp", json!({"layer": warped_so.0, "style": "arc", "bend": 25})).unwrap();

    crate::layer_multi_cmds::set_selection(&mut s, vec![ok_so, warped_so], Some(ok_so), None).unwrap();
    let before = history_len(&s);
    let doc_before = s.active().unwrap().doc.clone();
    assert!(s.execute(CONVERT, json!({})).is_err(), "warped smart object refuses the multi-layer convert");
    assert_eq!(history_len(&s), before, "no history step on refusal");
    assert!(s.active().unwrap().doc == doc_before, "neither smart object was modified");
}

/// A smart object and a copy of it. Both hold the same contents, so their layers decode to the same stored ids.
fn smart_object_and_copy(two_layers: bool) -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    let rect = Rect::new(2, 2, 12, 12);
    let so = if two_layers { make_two_layer_smart(&mut s, "SO", rect) } else { make_one_layer_smart(&mut s, "SO", rect, [1.0, 0.0, 0.0, 1.0]) };
    crate::layer_multi_cmds::set_selection(&mut s, vec![so], Some(so), None).unwrap();
    s.execute("layer.duplicate", json!({})).unwrap();
    let copy = s.active().unwrap().active_layer.unwrap();
    (s, so, copy)
}

fn assert_distinct(ids: &[LayerId], case: &str) {
    let distinct: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!(distinct.len(), ids.len(), "{case}: every layer has its own id, {ids:?}");
}

fn layer_ids(s: &Session) -> Vec<LayerId> {
    s.active().unwrap().doc.walk().into_iter().map(|(_, _, l)| l.id).collect()
}

#[test]
fn copies_of_one_smart_object_unpack_to_layers_with_their_own_ids() {
    for two_layers in [true, false] {
        let case = if two_layers { "two layers inside" } else { "one layer inside" };

        let (mut s, so, copy) = smart_object_and_copy(two_layers);
        crate::layer_multi_cmds::set_selection(&mut s, vec![so, copy], Some(copy), None).unwrap();
        let reply = s.execute(CONVERT, json!({})).unwrap();
        assert_eq!(smart_count(&s), 0, "{case}: both copies are converted");
        assert_distinct(&layer_ids(&s), case);
        let reported: Vec<LayerId> = reply["layers"].as_array().unwrap().iter().map(|id| LayerId(id.as_u64().unwrap())).collect();
        assert_eq!(reported.len(), 2, "{case}: one result per copy");
        assert_distinct(&reported, &format!("{case}, the reported results"));

        // One copy at a time, each named by `layer`.
        let (mut s, so, copy) = smart_object_and_copy(two_layers);
        s.execute(CONVERT, json!({"layer": so.0})).unwrap();
        s.execute(CONVERT, json!({"layer": copy.0})).unwrap();
        assert_eq!(smart_count(&s), 0, "{case}: both copies are converted, one at a time");
        assert_distinct(&layer_ids(&s), &format!("{case}, one at a time"));
    }
}

/// Selects `ids` and links them.
fn link(s: &mut Session, ids: Vec<LayerId>) {
    let active = ids.last().copied();
    crate::layer_multi_cmds::set_selection(s, ids, active, None).unwrap();
    s.execute("layer.linkLayers", json!({"linked": true})).unwrap();
}

/// Linked layers inside a smart object stay linked to each other once it is converted, but each converted copy gets
/// links of its own, none shared with the other copy or with layers already linked in the document: otherwise moving
/// a layer of one tree would move the matching layer of the other, or an unrelated layer.
#[test]
fn converted_copies_keep_their_inner_links_apart() {
    for together in [true, false] {
        let case = if together { "converted together" } else { "converted one at a time" };
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
        s.execute("layer.new.layer", json!({"name": "inner-a"})).unwrap();
        let a = s.active().unwrap().active_layer.unwrap();
        paint_active(&mut s, Rect::new(2, 2, 12, 12), [1.0, 0.0, 0.0, 1.0]);
        s.execute("layer.new.layer", json!({"name": "inner-b"})).unwrap();
        let b = s.active().unwrap().active_layer.unwrap();
        paint_active(&mut s, Rect::new(4, 4, 14, 14), [0.0, 0.0, 1.0, 1.0]);
        link(&mut s, vec![a, b]);
        let so = LayerId(s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap());
        s.execute("layer.setProps", json!({"layer": so.0, "name": "SO"})).unwrap();
        // A pair linked in the document once the smart object holds the other link.
        s.execute("layer.new.layer", json!({"name": "outer-a"})).unwrap();
        let outer_a = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.new.layer", json!({"name": "outer-b"})).unwrap();
        let outer_b = s.active().unwrap().active_layer.unwrap();
        link(&mut s, vec![outer_a, outer_b]);
        crate::layer_multi_cmds::set_selection(&mut s, vec![so], Some(so), None).unwrap();
        s.execute("layer.duplicate", json!({})).unwrap();
        let copy = s.active().unwrap().active_layer.unwrap();
        if together {
            crate::layer_multi_cmds::set_selection(&mut s, vec![so, copy], Some(copy), None).unwrap();
            s.execute(CONVERT, json!({})).unwrap();
        } else {
            s.execute(CONVERT, json!({"layer": so.0})).unwrap();
            s.execute(CONVERT, json!({"layer": copy.0})).unwrap();
        }

        let doc = &s.active().unwrap().doc;
        let outer = doc.layer(outer_a).unwrap().link_group;
        assert!(outer.is_some() && doc.layer(outer_b).unwrap().link_group == outer, "{case}: the document's pair stays linked");
        let trees: Vec<Vec<Option<u64>>> = doc
            .layers
            .iter()
            .filter(|l| l.name.starts_with("SO"))
            .map(|g| g.children().expect("two layers unpack to a group").iter().map(|c| c.link_group).collect())
            .collect();
        assert_eq!(trees.len(), 2, "{case}: both copies are unpacked");
        for tree in &trees {
            assert!(tree[0].is_some() && tree.iter().all(|g| *g == tree[0]), "{case}: the layers inside stay linked together, {trees:?}");
            assert_ne!(tree[0], outer, "{case}: no link with the document's pair, {trees:?} vs {outer:?}");
        }
        assert_ne!(trees[0][0], trees[1][0], "{case}: each copy has its own link, {trees:?}");
    }
}

/// #27810: Convert to Layers on an untagged CMYK smart object in a new CMYK document, which carries the built-in
/// CMYK profile the contents are taken in, keeps the inks exactly: nothing is converted, as the object's own
/// render converts nothing.
mod untagged_cmyk_contents {
    use std::sync::Arc;

    use photocraft_color::{ColorMode, SampleType};
    use photocraft_doc::{Document, Layer, LayerContent, SmartObject, SmartSource};
    use photocraft_geom::{Affine, Size};
    use serde_json::json;

    use crate::Session;

    const BLACK: [f32; 5] = [0.0, 0.0, 0.0, 1.0, 1.0];

    /// A CMYK document of `profile` (`file.new`'s) holding a smart object whose contents are an untagged CMYK document
    /// with a pure black ink pixel at (1, 1).
    fn session_with_untagged_contents(profile: &str) -> Session {
        let mut contents = Document::new("contents", Size::new(4, 4), ColorMode::Cmyk, SampleType::U8);
        assert!(contents.icc_profile.is_none());
        let mut ink = Layer::raster("Ink", contents.pixel_format());
        ink.surface_mut().unwrap().write_pixel(1, 1, &BLACK);
        contents.layers.push(ink);
        let source = SmartSource::Embedded { file_name: "contents.pcraft".into(), bytes: Arc::new(crate::smart_cmds::encode_source(&contents).unwrap()) };
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "mode": "cmyk", "profile": profile})).unwrap();
        s.edit("Place", |doc, _| {
            let id = doc.insert_above(None, Layer::new("Contents", LayerContent::Smart(SmartObject::new(source.clone(), Affine::IDENTITY, None))));
            assert!(doc.layer(id).is_some());
            Ok(())
        })
        .unwrap();
        s
    }

    /// The ink values at (1, 1) of the layers that are not the Background.
    fn unpacked_inks(s: &Session) -> Vec<[f32; 5]> {
        let doc = &s.active().unwrap().doc;
        doc.walk()
            .into_iter()
            .filter(|(_, _, l)| !doc.is_background(l.id))
            .filter_map(|(_, _, l)| {
                l.surface().map(|surface| {
                    let mut px = [0.0; 5];
                    surface.read_pixel(1, 1, &mut px);
                    px
                })
            })
            .collect()
    }

    #[test]
    fn untagged_cmyk_contents_keep_their_inks_in_a_new_cmyk_document() {
        for profile in ["working", "none"] {
            let mut s = session_with_untagged_contents(profile);
            let layer = s.active().unwrap().doc.layers.iter().find(|l| l.name == "Contents").unwrap().id;
            s.execute("layer.select", json!({"layer": layer.0})).unwrap();
            s.execute("layer.smartObjects.convertToLayers", json!({})).unwrap();
            assert_eq!(unpacked_inks(&s), vec![BLACK], "{profile}");
        }
    }
}
