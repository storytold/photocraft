use super::*;

#[test]
fn ungroup_keeps_the_other_selected_layer_with_either_active() {
    for group_active in [true, false] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
        let top = s.active().unwrap().active_layer.unwrap();
        let (group, first, second) = s.edit("setup", |doc, _| {
            let mut first = doc.layer(top).unwrap().duplicate();
            first.name = "Kid1".into();
            let mut second = first.duplicate();
            second.name = "Kid2".into();
            let ids = (first.id, second.id);
            let group = Layer::group("Group", vec![first, second]);
            let id = group.id;
            doc.layers.insert(doc.layers.len() - 1, group);
            Ok((id, ids.0, ids.1))
        }).unwrap();
        let active = if group_active { group } else { top };
        crate::layer_multi_cmds::reselect(&mut s, vec![group, top], Some(active));
        let before = s.active().unwrap().history.past_len();
        assert!(s.is_enabled("layer.ungroupLayers"));
        s.execute("layer.ungroupLayers", json!({})).unwrap();
        let d = s.active().unwrap();
        assert_eq!(d.history.past_len(), before + 1);
        assert!(d.doc.layer(group).is_none());
        assert_eq!(d.selected_layers(), [first, second, top]);
        assert!(d.doc.layers.iter().rev().take(3).map(|l| l.id).eq([top, second, first]));
        s.execute("edit.undo", json!({})).unwrap();
        let d = s.active().unwrap();
        assert!(d.doc.layer(group).unwrap().is_group());
        assert_eq!(d.selected_layers(), [group, top]);
    }
}

#[test]
fn removing_an_empty_group_keeps_the_selected_sibling() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    let sibling = s.active().unwrap().active_layer.unwrap();
    let group = s.edit("setup", |doc, _| {
        let empty = Layer::group("Empty", Vec::new());
        let group = empty.id;
        doc.layers.push(empty);
        doc.layers.push(Layer::raster("Unrelated", doc.pixel_format()));
        Ok(group)
    }).unwrap();
    crate::layer_multi_cmds::reselect(&mut s, vec![sibling, group], Some(sibling));
    s.execute("layer.ungroupLayers", json!({})).unwrap();
    let d = s.active().unwrap();
    assert!(d.doc.layer(group).is_none());
    assert_eq!(d.selected_layers(), [sibling]);
}
