use serde_json::json;

#[test]
fn reveal_all_menu_distinguishes_a_background_from_a_single_regular_layer() {
    let mut s = crate::session();
    assert!(!s.is_enabled("image.revealAll"));
    s.execute("file.new", json!({"width": 20, "height": 20, "background": "white"})).unwrap();
    assert!(!s.is_enabled("image.revealAll"));
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    assert!(s.is_enabled("image.revealAll"));
}

#[test]
fn an_empty_hidden_locked_group_above_the_background_still_enables_reveal_all() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 20, "background": "white"})).unwrap();
    s.execute("layer.new.group", json!({})).unwrap();
    s.edit("Hide and lock", |doc, active| {
        let group = doc.layer_mut(active.unwrap()).unwrap();
        group.visible = false;
        group.locks.all = true;
        Ok(())
    })
    .unwrap();
    assert!(s.is_enabled("image.revealAll"));
}
