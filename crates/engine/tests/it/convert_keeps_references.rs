use photocraft_doc::{LayerId, SliceOrigin};
use photocraft_engine::Session;
use serde_json::json;

/// A layer "Art" with a stroke, a layer-based slice and a Visibility variable `v`, above a layer "Kept" with a
/// Visibility variable `kept`, and one data set with a value for each.
fn art() -> (Session, LayerId) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    let kept = s.execute("layer.new.layer", json!({"name": "Kept"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.new.layer", json!({"name": "Art"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("paint.stroke", json!({"points": [[5, 10], [20, 10]], "size": 8, "hardness": 1.0, "color": "#ff0000"})).unwrap();
    s.execute("layer.newLayerBasedSlice", json!({})).unwrap();
    let defs = [json!({"name": "v", "layer": id.0, "type": "visibility"}), json!({"name": "kept", "layer": kept, "type": "visibility"})];
    s.execute("image.variables.define", json!({"defs": defs})).unwrap();
    let values = [json!({"variable": "v", "kind": "visibility", "value": false}), json!({"variable": "kept", "kind": "visibility", "value": true})];
    s.execute("image.variables.dataSets", json!({"dataSets": [{"name": "Set 1", "values": values}]})).unwrap();
    (s, id)
}

fn references_point_at(s: &Session, id: LayerId) -> bool {
    let doc = &s.active().unwrap().doc;
    let slice = doc.slices.list.iter().any(|sl| sl.origin == SliceOrigin::Layer && sl.layer == Some(id));
    let comps = doc.layer_comps.iter().all(|c| c.states.iter().any(|st| st.layer == id));
    slice && comps
}

/// The names of the document's variables with their layers, and the variables the data set's values name.
fn variables(s: &Session) -> (Vec<(String, LayerId)>, Vec<String>) {
    let vars = &s.active().unwrap().doc.variables;
    (vars.defs.iter().map(|d| (d.name.clone(), d.layer)).collect(), vars.data_sets[0].values.iter().map(|v| v.variable.clone()).collect())
}

/// The converted layer's slice and comps follow it to the smart object. Its variables go, with their data set values,
/// as in the reference application (#26715), and Undo brings them back; Define with the variables listed then succeeds.
#[test]
fn converting_a_layer_keeps_its_slice_comps_and_variables() {
    for cmd in ["layer.smartObjects.convertToSmartObject", "filter.convertForSmartFilters"] {
        let (mut s, id) = art();
        s.execute("layerComp.new", json!({"name": "A", "visibility": true, "position": true, "appearance": true})).unwrap();
        let before = variables(&s);
        s.execute(cmd, json!({})).unwrap();
        let smart = s.active().unwrap().active_layer.unwrap();
        assert!(references_point_at(&s, smart), "{cmd} left references on the old layer");
        let (defs, values) = variables(&s);
        assert!(defs.iter().all(|(name, _)| name == "kept") && !defs.is_empty(), "{cmd}: only the other layer's variable stays: {defs:?}");
        assert_eq!(values, ["kept"], "{cmd}: the converted layer's value goes");
        s.execute("edit.undo", json!({})).unwrap();
        assert!(references_point_at(&s, id), "{cmd}: undo restores the original references");
        assert_eq!(variables(&s), before, "{cmd}: undo brings the variable and its value back");
        s.execute("edit.redo", json!({})).unwrap();
        let listed = s.execute("variables.list", json!({})).unwrap()["defs"].clone();
        s.execute("image.variables.define", json!({"defs": listed})).unwrap_or_else(|e| panic!("{cmd}: Define with the listed variables: {e}"));
    }
}

fn kept_id(s: &Session) -> LayerId {
    s.active().unwrap().doc.variables.defs.iter().find(|d| d.name == "kept").unwrap().layer
}

/// Also a layer inside a converted group, several layers converted together, Convert to Mockup's artwork, and a layer
/// put into a frame (#26715).
#[test]
fn every_layer_that_becomes_a_smart_object_loses_its_variables() {
    let names = |s: &Session| variables(s).0.into_iter().map(|(name, _)| name).collect::<Vec<_>>();

    let (mut s, _) = art();
    let group = s.execute("layer.groupLayers", json!({"name": "G"})).unwrap()["layer"].clone();
    let mut defs = s.execute("variables.list", json!({})).unwrap()["defs"].clone();
    defs.as_array_mut().unwrap().push(json!({"name": "g", "layer": group, "type": "visibility"}));
    s.execute("image.variables.define", json!({"defs": defs})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert_eq!(names(&s), ["kept"], "a group with a layer inside");

    let (mut s, _) = art();
    let kept = kept_id(&s);
    s.execute("layer.select", json!({"layer": kept.0, "mode": "add"})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert_eq!(variables(&s), (vec![], vec![]), "several layers");

    let (mut s, id) = art();
    let kept = kept_id(&s);
    s.execute("layer.select", json!({"layer": kept.0})).unwrap();
    s.execute("paint.stroke", json!({"points": [[5, 10], [20, 10]], "size": 8, "hardness": 1.0, "color": "#808080"})).unwrap();
    s.execute("layer.select", json!({"layer": id.0, "mode": "add"})).unwrap();
    s.execute("layer.convertToMockup", json!({})).unwrap();
    assert_eq!(names(&s), ["kept"], "the artwork of a mockup");

    let frame = json!({"x": 2, "y": 2, "width": 20, "height": 20});
    let (mut s, id) = art();
    let mut around = frame.clone();
    around["layer"] = json!(id.0);
    s.execute("layer.new.frame", around).unwrap();
    assert_eq!(names(&s), ["kept"], "a layer a new frame is drawn around");

    let (mut s, id) = art();
    let empty = s.execute("layer.new.frame", frame).unwrap()["layer"].clone();
    s.execute("layer.frame.setContent", json!({"layer": empty, "content": id.0, "copy": true})).unwrap();
    assert_eq!(names(&s), ["v", "kept"], "a copy leaves the layer as it is");
    let content = s.execute("layer.frame.info", json!({"layer": empty})).unwrap()["content"].clone();
    let mut defs = s.execute("variables.list", json!({})).unwrap()["defs"].clone();
    defs.as_array_mut().unwrap().push(json!({"name": "old", "layer": content, "type": "visibility"}));
    s.execute("image.variables.define", json!({"defs": defs})).unwrap();
    s.execute("layer.frame.setContent", json!({"layer": empty, "content": id.0, "replace": true})).unwrap();
    assert_eq!(names(&s), ["kept"], "a layer moved into a frame, and the content it replaces");

    let (mut s, id) = art();
    let before = variables(&s);
    s.execute("layer.new.frameFromLayers", json!({"layer": id.0})).unwrap();
    assert_eq!(variables(&s).1, ["kept"], "a painted layer a frame is made from, with its value");
    assert_eq!(names(&s), ["kept"]);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(variables(&s), before, "undo brings the variable and its value back");

    let (mut s, _) = art();
    let empty = s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap()["layer"].clone();
    let mut defs = s.execute("variables.list", json!({})).unwrap()["defs"].clone();
    defs.as_array_mut().unwrap().push(json!({"name": "e", "layer": empty, "type": "visibility"}));
    s.execute("image.variables.define", json!({"defs": defs})).unwrap();
    s.execute("layer.new.frameFromLayers", json!({"layer": empty})).unwrap();
    assert_eq!(names(&s), ["v", "kept"], "an empty layer a frame is made from");
}

#[test]
fn framing_with_one_undo_slot_restores_the_painted_layer_and_its_variables() {
    let (mut s, id) = art();
    s.edit_prefs(|p| p.performance.history_states = 2);
    let before = s.active().unwrap().doc.clone();
    let frame = s.execute("layer.new.frameFromLayers", json!({"layer": id.0})).unwrap();
    let framed = s.active().unwrap().doc.clone();
    assert!(framed.layer(LayerId(frame["layer"].as_u64().unwrap())).unwrap().frame.is_some());
    assert!(framed.layer(id).is_none());
    assert_eq!(variables(&s).1, ["kept"]);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Add Frame to Layers"));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc, before);
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc, framed);
}

#[test]
fn a_comp_does_not_put_the_converted_layers_style_on_the_smart_object() {
    let (mut s, _) = art();
    s.execute("layer.layerStyle.dropShadow", json!({})).unwrap();
    let r = s.execute("layerComp.new", json!({"name": "A", "visibility": true, "position": true, "appearance": true})).unwrap();
    let comp = r["comp"].as_u64().unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let smart = s.active().unwrap().active_layer.unwrap();
    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    assert!(s.active().unwrap().doc.layer(smart).unwrap().effects.items.is_empty(), "the style stays inside the smart object");
}
