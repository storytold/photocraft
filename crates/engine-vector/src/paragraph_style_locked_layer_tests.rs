//! #29180: a paragraph style that text on a fully locked layer uses changes only with `unlock`.

use super::*;

/// A document with the paragraph style "Strong" and two type layers in it, the first one inside a group. The group, the
/// layer in it, the other layer and the style.
fn session() -> (Session, u64, u64, u64, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    let style = s.execute("type.paragraphStyle.new", json!({"name": "Strong", "fromSelection": false, "attrs": {"size": 20}})).unwrap()["id"].as_u64().unwrap();
    let mut layers = Vec::new();
    for _ in 0..2 {
        let layer = s.execute("type.create", json!({"x": 5, "y": 50, "text": "Aa"})).unwrap()["layer"].as_u64().unwrap();
        s.execute("type.paragraphStyle.apply", json!({"id": style, "layer": layer, "clearOverrides": true})).unwrap();
        layers.push(layer);
    }
    s.execute("layer.select", json!({"layer": layers[0]})).unwrap();
    s.execute("layer.new.groupFromLayers", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    let group = doc.path_of(LayerId(layers[0])).and_then(|path| doc.layer_at(&path[..1])).unwrap().id.0;
    (s, group, layers[0], layers[1], style)
}

fn lock(s: &mut Session, layer: u64) {
    s.edit("Lock", |doc, _| {
        let locks = &mut doc.layer_mut(LayerId(layer)).unwrap().locks;
        (locks.all, locks.position) = (true, true);
        Ok(())
    })
    .unwrap();
}

/// The locks of the three layers, the two texts, the styles and the number of history states.
fn state(s: &Session, layers: [u64; 3]) -> Value {
    let st = s.active().unwrap();
    let layer = |id: u64| st.doc.layer(LayerId(id)).unwrap();
    let runs = |id: u64| text_of(&st.doc, LayerId(id)).unwrap().runs.clone();
    json!([layers.map(|id| layer(id).locks), runs(layers[1]), runs(layers[2]), st.doc.text_styles, st.history.past_len()])
}

fn size(s: &Session, layer: u64) -> f32 {
    text_of(&s.active().unwrap().doc, LayerId(layer)).unwrap().runs[0].style.size_pt
}

#[test]
fn a_locked_layers_style_changes_only_with_unlock_as_one_step() {
    // Locked through its group, and Basic Paragraph, which the style builds on.
    for by_group in [false, true] {
        for basic in [false, true] {
            let (mut s, group, inner, other, style) = session();
            let layers = [group, inner, other];
            lock(&mut s, if by_group { group } else { inner });
            let name = s.active().unwrap().doc.layer(LayerId(inner)).unwrap().name.clone();
            let id = if basic { 0 } else { style };
            let params = json!({"id": id, "attrs": {"size": 30, "tracking": 50}});
            let before = state(&s, layers);
            let refused = s.execute("type.paragraphStyle.set", params.clone()).unwrap_err().to_string();
            assert!(refused.contains(&name) && refused.contains("locked"), "{refused}");
            assert_eq!(state(&s, layers), before);

            let mut allowed = params;
            allowed["unlock"] = json!(true);
            s.execute("type.paragraphStyle.set", allowed).unwrap();
            let doc = &s.active().unwrap().doc;
            let locks = doc.effective_locks(LayerId(inner));
            assert!(!locks.all && locks.position, "only Lock All comes off");
            let tracking = |id: u64| text_of(doc, LayerId(id)).unwrap().runs[0].style.tracking;
            assert_eq!((tracking(inner), tracking(other)), (50.0, 50.0));
            s.execute("edit.undo", json!({})).unwrap();
            assert_eq!(state(&s, layers), before, "one Undo restores the locks, the style and the text");
        }
    }
}

#[test]
fn what_reaches_no_locked_text_is_not_refused() {
    let (mut s, _, inner, other, style) = session();
    let unused = s.execute("type.paragraphStyle.new", json!({"fromSelection": false})).unwrap()["id"].as_u64().unwrap();
    lock(&mut s, other);
    // A new name, the size it has, and a size of Basic Paragraph that the style overrides.
    for params in [json!({"id": style, "name": "Loud"}), json!({"id": style, "attrs": {"size_pt": 20}}), json!({"id": 0, "attrs": {"size": 33}})] {
        s.execute("type.paragraphStyle.set", params).unwrap();
    }
    s.execute("type.paragraphStyle.set", json!({"id": unused, "attrs": {"size": 30}})).unwrap();
    s.execute("type.paragraphStyle.apply", json!({"id": unused, "layer": inner, "clearOverrides": true})).unwrap();
    s.execute("type.paragraphStyle.set", json!({"id": unused, "attrs": {"size": 40}})).unwrap();
    assert_eq!((size(&s, inner), size(&s, other)), (40.0, 20.0));
    assert!(s.active().unwrap().doc.layer(LayerId(other)).unwrap().locks.all);
}

#[test]
fn a_refused_call_leaves_a_floating_selection_floating() {
    let (mut s, group, inner, other, style) = session();
    let layers = [group, inner, other];
    lock(&mut s, inner);
    // The white Background has the pixels to float.
    let background = s.active().unwrap().doc.layers[0].id.0;
    s.execute("layer.select", json!({"layer": background})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    s.execute("select.float", json!({"dx": 15, "dy": 0})).unwrap();
    let before = state(&s, layers);
    s.execute("type.paragraphStyle.set", json!({"id": style, "attrs": {"size": 30}})).unwrap_err();
    assert!(s.active().unwrap().floating.is_some(), "the piece still floats");
    assert_eq!(state(&s, layers), before, "dropping it would be a history state");
}
