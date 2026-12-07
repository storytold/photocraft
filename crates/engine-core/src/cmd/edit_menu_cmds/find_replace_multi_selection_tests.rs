use super::*;

const COMMAND: &str = "edit.findAndReplaceText";

/// Bottom to top: five type layers with "cat" and a pixel layer between the fourth and the last.
fn doc() -> (Session, [LayerId; 6]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "depth": 8, "background": "white"})).unwrap();
    let mut add = |p: Value, cmd: &str| LayerId(s.execute(cmd, p).unwrap()["layer"].as_u64().unwrap());
    let l1 = add(json!({"text": "black cat", "x": 10, "y": 20, "size": 12}), "type.create");
    let l2 = add(json!({"text": "the black cat", "x": 10, "y": 60, "size": 12}), "type.create");
    let l3 = add(json!({"text": "vert cat", "x": 10, "y": 100, "size": 12}), "type.create");
    let l4 = add(json!({"text": "warp cat", "x": 10, "y": 140, "size": 12}), "type.create");
    let l5 = add(json!({"name": "pixels"}), "layer.new.layer");
    let l6 = add(json!({"text": "path cat", "x": 10, "y": 180, "size": 12}), "type.create");
    (s, [l1, l2, l3, l4, l5, l6])
}

/// Selects `layers` in this order; the last one is the active layer.
fn select(s: &mut Session, layers: &[LayerId]) {
    for (i, id) in layers.iter().enumerate() {
        let mode = if i == 0 { "replace" } else { "add" };
        s.execute("layer.select", json!({"layer": id.0, "mode": mode})).unwrap();
    }
}

fn text(s: &Session, id: LayerId) -> String {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.text.clone(),
        _ => panic!("not a type layer"),
    }
}

fn selection(s: &Session) -> (Option<LayerId>, Vec<LayerId>) {
    let st = s.active().unwrap();
    (st.active_layer, st.selected_layers().to_vec())
}

fn found(r: &Value) -> Option<LayerId> {
    r["found"]["layer"].as_u64().map(LayerId)
}

#[test]
fn change_all_replaces_in_every_selected_type_layer_and_no_other() {
    let (mut s, [l1, l2, l3, l4, _, l6]) = doc();
    select(&mut s, &[l2, l4]);
    let before = selection(&s);
    let steps = s.active().unwrap().history.past_len();
    let r = s.execute(COMMAND, json!({"find": "cat", "replace": "X", "allLayers": false})).unwrap();
    assert_eq!((r["count"].as_u64(), r["layers"].as_u64()), (Some(2), Some(2)), "{r}");
    assert!(text(&s, l2).ends_with('X') && text(&s, l4).ends_with('X'));
    for id in [l1, l3, l6] {
        assert!(text(&s, id).ends_with("cat"), "{id:?} is outside the selection");
    }
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "one history step");
    assert_eq!(selection(&s), before);
}

#[test]
fn find_next_walks_up_from_the_lowest_selected_layer_and_ends_on_the_whole_selection() {
    for order in [[3, 1, 4], [1, 4, 3]] {
        let (mut s, layers) = doc();
        let (l2, l4) = (layers[1], layers[3]);
        let picked: Vec<LayerId> = order.iter().map(|&i| layers[i]).collect();
        select(&mut s, &picked);
        let before = selection(&s);
        let p = json!({"find": "cat", "action": "find", "allLayers": false});

        let r = s.execute(COMMAND, p.clone()).unwrap();
        assert_eq!(found(&r), Some(l2), "{order:?}: {r}");
        assert_eq!(selection(&s), (Some(l2), vec![l2]), "only the match's layer is selected");
        let r = s.execute(COMMAND, p.clone()).unwrap();
        assert_eq!(found(&r), Some(l4), "{order:?}: {r}");
        assert_eq!(selection(&s), (Some(l4), vec![l4]));
        let r = s.execute(COMMAND, p.clone()).unwrap();
        assert!(r["found"].is_null(), "{order:?}: the pixel layer and unselected type are passed: {r}");
        assert_eq!(selection(&s), before, "{order:?}: the whole selection is back");
    }
}

#[test]
fn change_find_steps_through_the_selected_layers_only() {
    let (mut s, [l1, l2, l3, l4, _, l6]) = doc();
    select(&mut s, &[l2, l4]);
    let before = selection(&s);
    let p = |action: &str| json!({"find": "cat", "replace": "X", "action": action, "allLayers": false});
    assert_eq!(found(&s.execute(COMMAND, p("find")).unwrap()), Some(l2));
    let r = s.execute(COMMAND, p("changeFind")).unwrap();
    assert_eq!((r["changed"]["layer"].as_u64().map(LayerId), found(&r)), (Some(l2), Some(l4)), "{r}");
    let r = s.execute(COMMAND, p("changeFind")).unwrap();
    assert_eq!(r["changed"]["layer"].as_u64().map(LayerId), Some(l4), "{r}");
    assert!(r["found"].is_null(), "{r}");
    assert!(text(&s, l2).ends_with('X') && text(&s, l4).ends_with('X'));
    for id in [l1, l3, l6] {
        assert!(text(&s, id).ends_with("cat"), "{id:?} is outside the selection");
    }
    assert_eq!(selection(&s), before);
}

#[test]
fn a_saved_selection_does_not_widen_a_search_in_another_document() {
    let (mut s, [_, l2, _, l4, _, _]) = doc();
    select(&mut s, &[l2, l4]);
    let p = |action: &str| json!({"find": "cat", "replace": "X", "action": action, "allLayers": false});
    assert_eq!(found(&s.execute(COMMAND, p("find")).unwrap()), Some(l2));
    // A second document whose layers carry the same ids, with only L2 selected.
    let mut copy = (*s.active().unwrap().doc).clone();
    copy.id = photocraft_doc::DocId::fresh();
    s.add_document(copy, None);
    select(&mut s, &[l2]);
    let r = s.execute(COMMAND, p("changeAll")).unwrap();
    assert_eq!(r["count"].as_u64(), Some(1), "only the selected layer of this document: {r}");
    assert!(text(&s, l2).ends_with('X') && text(&s, l4).ends_with("cat"));
}

#[test]
fn selecting_again_after_a_match_replaces_the_saved_selection() {
    let (mut s, [_, l2, _, l4, _, l6]) = doc();
    select(&mut s, &[l2, l4]);
    let p = |action: &str| json!({"find": "cat", "replace": "X", "action": action, "allLayers": false});
    assert_eq!(found(&s.execute(COMMAND, p("find")).unwrap()), Some(l2));
    // The user selects another layer, then only the match's layer again.
    select(&mut s, &[l6]);
    select(&mut s, &[l2]);
    let r = s.execute(COMMAND, p("changeAll")).unwrap();
    assert_eq!(r["count"].as_u64(), Some(1), "only the layer the user selected: {r}");
    assert!(text(&s, l2).ends_with('X') && text(&s, l4).ends_with("cat") && text(&s, l6).ends_with("cat"));
}
