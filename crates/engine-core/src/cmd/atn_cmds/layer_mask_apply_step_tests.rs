use photocraft_geom::Rect;

use super::*;

fn mask_channel_ref() -> D {
    D::Reference(vec![ReferenceItem::Enumerated { class: class("Chnl"), type_id: code("Chnl"), value: code("Msk ") }])
}

fn delete_action_file(event: AtnEvent, descriptor: Descriptor) -> Vec<u8> {
    atn::write(&AtnFile {
        name: UnicodeString::new_nul("Mask"),
        actions: vec![AtnAction {
            name: UnicodeString::new_nul("Step"),
            items: vec![AtnItem { event, dictionary: b"Dlt ".to_vec(), descriptor: Some(descriptor), ..Default::default() }],
            ..Default::default()
        }],
        ..Default::default()
    })
    .unwrap()
}

/// A 120 x 80 document with a 40 x 40 red square at (60, 10) and a mask that reveals only x < 80.
fn masked_square_session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 80, "background": "transparent"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Square"})).unwrap();
    s.edit("paint", |doc, _| {
        doc.layers[1].surface_mut().unwrap().fill_rect(Rect::new(60, 10, 100, 50), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 80, "height": 80})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    s
}

#[test]
fn delete_mask_with_apply_true_imports_and_plays_as_apply() {
    for event in [AtnEvent::Code(*b"Dlt "), AtnEvent::Name("delete".into())] {
        let descriptor = desc("null").with("null", mask_channel_ref()).with("Aply", D::Boolean(true));
        let bytes = delete_action_file(event, descriptor);
        let loaded = import(&bytes).unwrap();
        assert!(loaded.unsupported.is_empty());
        assert_eq!(loaded.actions[0].steps.len(), 1);
        assert_eq!(loaded.actions[0].steps[0].command, "layer.layerMask.apply");
        assert_eq!(loaded.actions[0].steps[0].params, json!({}));

        let mut s = masked_square_session();
        let res = s.execute("actions.load", json!({"data": photocraft_paint::tile::b64_encode(&bytes)})).unwrap();
        assert_eq!(res["unsupported"], json!([]));
        let play = s.execute("actions.play", json!({"action": res["actions"][0]})).unwrap();
        assert!(play.get("failed").is_none(), "{play}");

        let doc = &s.active().unwrap().doc;
        let layer = &doc.layers[1];
        assert!(layer.mask.is_none());
        let surf = layer.surface().unwrap();
        assert_eq!(surf.content_bounds(), Rect::new(60, 10, 80, 50));
        assert_eq!(surf.pixel(70, 25), vec![1.0, 0.0, 0.0, 1.0]);
        assert_eq!(surf.pixel(90, 25), vec![0.0, 0.0, 0.0, 0.0]);
    }
}

#[test]
fn delete_mask_without_apply_or_with_apply_false_stays_delete() {
    let cases = [desc("null").with("null", mask_channel_ref()), desc("null").with("null", mask_channel_ref()).with("Aply", D::Boolean(false))];
    for descriptor in cases {
        let bytes = delete_action_file(AtnEvent::Code(*b"Dlt "), descriptor);
        let loaded = import(&bytes).unwrap();
        assert!(loaded.unsupported.is_empty());
        assert_eq!(loaded.actions[0].steps[0].command, "layer.layerMask.delete");

        let mut s = masked_square_session();
        let res = s.execute("actions.load", json!({"data": photocraft_paint::tile::b64_encode(&bytes)})).unwrap();
        let play = s.execute("actions.play", json!({"action": res["actions"][0]})).unwrap();
        assert!(play.get("failed").is_none(), "{play}");

        let doc = &s.active().unwrap().doc;
        let layer = &doc.layers[1];
        assert!(layer.mask.is_none());
        let surf = layer.surface().unwrap();
        assert_eq!(surf.content_bounds(), Rect::new(60, 10, 100, 50));
        assert_eq!(surf.pixel(90, 25), vec![1.0, 0.0, 0.0, 1.0]);
    }
}

#[test]
fn recorded_apply_layer_mask_saves_to_atn_and_reads_back_as_apply() {
    let mut recorder = masked_square_session();
    recorder.execute("actions.record", json!({"name": "Apply Mask", "set": "Masks"})).unwrap();
    recorder.execute("layer.layerMask.apply", json!({})).unwrap();
    recorder.execute("actions.stop", json!({})).unwrap();

    let saved = recorder.execute("actions.save", json!({"action": "Apply Mask"})).unwrap();
    let raw = photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap();
    let parsed = atn::parse(&raw).unwrap();
    let item = &parsed.actions[0].items[0];
    assert_eq!(item.event, AtnEvent::Code(*b"Dlt "));
    let d = item.descriptor.as_ref().unwrap();
    assert_eq!(d.get("null"), Some(&mask_channel_ref()));
    assert_eq!(d.get("Aply"), Some(&D::Boolean(true)));

    let mut replay = masked_square_session();
    let res = replay.execute("actions.load", json!({"data": saved["data"]})).unwrap();
    assert_eq!(res["unsupported"], json!([]));
    let play = replay.execute("actions.play", json!({"action": res["actions"][0]})).unwrap();
    assert!(play.get("failed").is_none(), "{play}");

    let doc = &replay.active().unwrap().doc;
    let layer = &doc.layers[1];
    assert!(layer.mask.is_none());
    assert_eq!(layer.surface().unwrap().content_bounds(), Rect::new(60, 10, 80, 50));
}

/// A step that names a layer keeps it as a PhotoCraft step, so it applies that layer's mask and not the active layer's.
#[test]
fn apply_on_a_named_layer_saves_and_plays_on_that_layer() {
    let mut s = masked_square_session();
    s.execute("actions.record", json!({"name": "Apply Mask", "set": "Masks"})).unwrap();
    s.execute("layer.layerMask.apply", json!({"layer": "Square"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let saved = s.execute("actions.save", json!({"action": "Apply Mask"})).unwrap();

    let mut replay = masked_square_session();
    replay.execute("layer.new.layer", json!({"name": "Other"})).unwrap();
    replay.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
    replay.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    let res = replay.execute("actions.load", json!({"data": saved["data"]})).unwrap();
    assert_eq!(res["unsupported"], json!([]));
    let play = replay.execute("actions.play", json!({"action": res["actions"][0]})).unwrap();
    assert!(play.get("failed").is_none(), "{play}");
    let masked = |name: &str| replay.active().unwrap().doc.layers.iter().find(|l| l.name == name).unwrap().mask.is_some();
    assert!(!masked("Square"), "the named layer's mask is applied");
    assert!(masked("Other"), "the active layer keeps its mask");
}

#[test]
fn unmeasured_apply_targets_and_explicit_layer_param_are_not_silently_dropped() {
    // Current-channel (`Trgt`) delete without `Aply` or with `Aply: false` stays Delete.
    for descriptor in [desc("null").with("null", target_ref("Chnl")), desc("null").with("null", target_ref("Chnl")).with("Aply", D::Boolean(false))] {
        let loaded = import(&delete_action_file(AtnEvent::Code(*b"Dlt "), descriptor)).unwrap();
        assert!(loaded.unsupported.is_empty());
        assert_eq!(loaded.actions[0].steps[0].command, "layer.layerMask.delete");
    }

    // Current-channel (`Trgt`) with `Aply: true` is unmeasured, and non-boolean `Aply` is unknown:
    // neither may silently turn into Delete.
    for descriptor in [
        desc("null").with("null", target_ref("Chnl")).with("Aply", D::Boolean(true)),
        desc("null").with("null", mask_channel_ref()).with("Aply", D::Integer(1)),
    ] {
        let loaded = import(&delete_action_file(AtnEvent::Code(*b"Dlt "), descriptor)).unwrap();
        assert_eq!(loaded.unsupported.len(), 1);
        assert_eq!(loaded.actions[0].steps[0].command, PHOTOSHOP_STEP);
    }

    // Exporting `layer.layerMask.apply` with an explicit layer target must not silently drop it.
    assert!(export_item("layer.layerMask.apply", &json!({"layer": "Other"}), "Apply").is_none());
}
