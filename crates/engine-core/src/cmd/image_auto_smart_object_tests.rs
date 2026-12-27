use super::*;

fn picture() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    crate::tests::fill_active(&mut s, None, "#786450");
    crate::tests::fill_active(&mut s, Some(Rect::new(8, 8, 16, 16)), "#a08264");
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s
}

fn smart(s: &Session) -> &photocraft_doc::SmartObject {
    let LayerContent::Smart(sm) = &active_layer(s).unwrap().content else { panic!("expected smart object") };
    sm
}

#[test]
fn auto_tone_changes_only_the_rendered_appearance() {
    let mut s = picture();
    let before = smart(&s).clone();
    let steps = s.active().unwrap().history.past_len();
    for command in ["image.autoTone", "image.autoContrast", "image.autoColor"] {
        assert!(s.is_enabled(command));
    }
    assert!(!s.is_enabled("layer.new.layerViaCut"));
    s.execute("image.autoTone", json!({})).unwrap();
    let after = smart(&s);
    assert_eq!(after.source, before.source);
    assert_eq!(after.contents_id, before.contents_id);
    assert!(after.smart_filters.is_empty());
    let cache = after.cache.as_ref().unwrap();
    assert_eq!(cache.rgba(2, 2)[..3], [0.0; 3]);
    assert_eq!(cache.rgba(12, 12)[..3], [1.0; 3]);
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Auto Tone"));
    assert!(s.undo());
    assert_eq!(smart(&s), &before);
}

#[test]
fn filtered_and_locked_smart_objects_keep_their_refusal() {
    for locked in [true, false] {
        let mut s = picture();
        if locked {
            s.execute("layer.lockLayers", json!({"all": true})).unwrap();
        } else {
            s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
        }
        let before = smart(&s).clone();
        assert!(!s.is_enabled("image.autoTone"));
        assert!(s.execute("image.autoTone", json!({})).is_err());
        assert_eq!(smart(&s), &before);
    }
}
