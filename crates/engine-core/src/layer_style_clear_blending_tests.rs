use photocraft_color::BlendMode;
use serde_json::json;

#[test]
fn clear_resets_blending_even_without_effects_and_undo_restores_both_layers() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let [a, b] = [(); 2].map(|_| {
        s.execute("layer.new.layer", json!({})).unwrap();
        s.active().unwrap().active_layer.unwrap()
    });
    s.execute("layer.layerStyle.stroke", json!({"layer":a.0,"size":2})).unwrap();
    s.execute("layer.layerStyle.blendingOptions", json!({"layer":a.0,"blendIf":[{"channel":"gray","underlying":[0,128]}]})).unwrap();
    s.edit("blend", |doc, _| {
        let l = doc.layer_mut(a).unwrap();
        l.blend = BlendMode::Multiply;
        l.fill_opacity = 0.6;
        l.advanced.knockout = photocraft_doc::Knockout::Deep;
        l.excluded_channels = 2;
        doc.layer_mut(b).unwrap().opacity = 0.4;
        Ok(())
    })
    .unwrap();
    s.execute("layer.select", json!({"layers":[a.0,b.0]})).unwrap();
    let before = s.active().unwrap().doc.clone();
    s.execute("layer.layerStyle.clear", json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.history.undo_label(), Some("Clear Layer Style"));
    for id in [a, b] {
        let l = st.doc.layer(id).unwrap();
        assert!(l.effects.items.is_empty());
        assert_eq!((l.blend, l.opacity, l.fill_opacity), (BlendMode::Normal, 1.0, 1.0));
        assert!(l.advanced.is_default() && l.blend_if.is_default());
        assert_eq!(l.excluded_channels, 0);
    }
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.layers, before.layers);
    s.execute("layer.layerStyle.clear", json!({"layer":a.0,"effect":0})).unwrap();
    let l = s.active().unwrap().doc.layer(a).unwrap();
    assert!(l.effects.items.is_empty());
    assert_eq!(l.blend, BlendMode::Multiply);
    assert!(!l.blend_if.is_default());
}

#[test]
fn clearing_a_group_preserves_its_blending() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":8,"height":8})).unwrap();
    s.execute("layer.new.group", json!({})).unwrap();
    s.execute("layer.setProps", json!({"opacity":0.5})).unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size":2})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    let before = s.active().unwrap().doc.clone();
    s.execute("layer.layerStyle.clear", json!({})).unwrap();
    let group = s.active().unwrap().doc.layer(id).unwrap();
    let old = before.layer(id).unwrap();
    assert!(group.effects.items.is_empty());
    assert_eq!((group.blend, group.opacity), (old.blend, old.opacity));
}
