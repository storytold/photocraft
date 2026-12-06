//! #14264: opt-in RGB8-to-Gray adjustment removal is atomic, narrow and script-safe.
use super::*;
use photocraft_doc::{Adjustment, LayerId, TextLayer};

fn fixture(depth: u32) -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "depth": depth, "background": "#c81e1e"})).unwrap();
    s.execute("edit.assignProfile", json!({"profile": "srgb"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Placed pixels"})).unwrap();
    s.edit("placed pixels", |doc, active| {
        let bounds = doc.bounds();
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(bounds, &[0.2, 0.3, 0.8, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let smart = s.active().unwrap().active_layer.unwrap();
    let hue = s
        .edit("fixture", |doc, active| {
            let hue = Layer::new("Hue/Saturation", LayerContent::Adjustment(Adjustment::default_hue_saturation()));
            let id = hue.id;
            doc.layers.push(Layer::group(
                "Keep group",
                vec![
                    Layer::new("Type", LayerContent::Text(TextLayer::default())),
                    Layer::new("Levels", LayerContent::Adjustment(Adjustment::identity_levels())),
                    hue,
                ],
            ));
            *active = Some(id);
            Ok(id)
        })
        .unwrap();
    (s, hue, smart)
}

#[test]
fn discard_removes_only_hue_saturation_and_undo_restores_one_edit() {
    let (mut s, hue, smart) = fixture(8);
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    s.execute("edit.convertToProfile", json!({"profile": "sgray", "adjustmentLayers": "discard"})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.mode, ColorMode::Grayscale);
    assert!(st.doc.layer(hue).is_none());
    assert!(matches!(st.doc.layer(smart).unwrap().content, LayerContent::Smart(_)));
    let group = st.doc.layers.last().unwrap();
    assert_eq!(group.name, "Keep group");
    let children = group.children().unwrap();
    assert_eq!(children.len(), 2);
    assert!(matches!(children[0].content, LayerContent::Text(_)));
    assert!(matches!(children[1].content, LayerContent::Adjustment(Adjustment::Levels { .. })));
    assert!(st.active_layer.is_some_and(|id| st.doc.layer(id).is_some()));
    assert_eq!(st.history.past_len(), steps + 1);
    assert_eq!(st.history.entries().last().map(String::as_str), Some("Convert to Profile"));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(*s.active().unwrap().doc, *before);
    assert_eq!(s.active().unwrap().active_layer, Some(hue));
}

#[test]
fn scripts_keep_adjustments_by_default_and_explicitly() {
    for choice in [None, Some("keep")] {
        let (mut s, hue, _) = fixture(8);
        let mut p = json!({"profile": "sgray"});
        if let Some(choice) = choice {
            p["adjustmentLayers"] = json!(choice);
        }
        s.execute("edit.convertToProfile", p).unwrap();
        assert!(s.active().unwrap().doc.layer(hue).is_some());
    }
}

#[test]
fn discard_and_warning_stay_out_of_unmeasured_modes_and_depths() {
    for (depth, profile) in [(8, "adobe-rgb-compat"), (8, "lab-d50"), (8, "coated-cmyk"), (16, "sgray"), (32, "sgray")] {
        let (mut s, hue, _) = fixture(depth);
        let p = json!({"profile": profile, "adjustmentLayers": "discard"});
        assert!(!convert_profile_needs_adjustment_warning(&s, &p).unwrap(), "{depth} {profile}");
        s.execute("edit.convertToProfile", p).unwrap();
        assert!(s.active().unwrap().doc.layer(hue).is_some(), "{depth} {profile}");
    }
    let (mut s, hue, _) = fixture(8);
    s.execute("edit.convertToProfile", json!({"profile": "sgray"})).unwrap();
    let p = json!({"profile": "gray-gamma-2.2", "adjustmentLayers": "discard"});
    assert!(!convert_profile_needs_adjustment_warning(&s, &p).unwrap());
    s.execute("edit.convertToProfile", p).unwrap();
    assert!(s.active().unwrap().doc.layer(hue).is_some());
}

#[test]
fn destination_is_the_resolved_working_space_not_the_profile_id() {
    let (mut s, _, _) = fixture(8);
    s.execute("edit.colorSettings", json!({"workingGray": "sgray"})).unwrap();
    assert!(convert_profile_needs_adjustment_warning(&s, &json!({"profile": "working-gray"})).unwrap());
    assert!(!convert_profile_needs_adjustment_warning(&s, &json!({"profile": "working-rgb"})).unwrap());
    assert!(!convert_profile_needs_adjustment_warning(&s, &json!({"profile": "sgray", "flatten": true})).unwrap());
}

#[test]
fn malformed_adjustment_options_fail_before_any_edit() {
    for value in [json!(null), json!(true), json!(0), json!([]), json!({}), json!("all"), json!("Discard")] {
        let (mut s, _, _) = fixture(8);
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.past_len();
        let error = s.execute("edit.convertToProfile", json!({"profile": "sgray", "adjustmentLayers": value})).unwrap_err();
        assert!(error.to_string().contains("adjustmentLayers"), "{error}");
        assert_eq!(*s.active().unwrap().doc, *before);
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }
}

#[test]
fn flatten_uses_the_existing_source_composite_and_one_background() {
    let (mut s, _, _) = fixture(8);
    let before = s.active().unwrap().doc.clone();
    let (mut expected, _, _) = fixture(8);
    expected.execute("edit.convertToProfile", json!({"profile": "sgray", "flatten": true})).unwrap();
    s.execute("edit.convertToProfile", json!({"profile": "sgray", "flatten": true, "adjustmentLayers": "discard"})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.layers.len(), 1);
    assert!(doc.background().is_some());
    assert_eq!(photocraft_compose::flatten(doc).px, photocraft_compose::flatten(&expected.active().unwrap().doc).px);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(*s.active().unwrap().doc, *before);
}

#[test]
fn failure_after_discard_does_not_commit_layer_removal() {
    let (mut s, hue, smart) = fixture(8);
    s.edit("break placed source", |doc, _| {
        let LayerContent::Smart(object) = &mut doc.layer_mut(smart).unwrap().content else { panic!("placed fixture") };
        object.source = photocraft_doc::SmartSource::Embedded { file_name: "broken.png".into(), bytes: Arc::new(b"not a PNG".to_vec()) };
        object.cache = None;
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    assert!(s.execute("edit.convertToProfile", json!({"profile": "sgray", "adjustmentLayers": "discard", "rasterizePlaced": true})).is_err());
    assert!(s.active().unwrap().doc.layer(hue).is_some());
    assert_eq!(*s.active().unwrap().doc, *before);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}
