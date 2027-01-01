use photocraft_doc::{LayerId, SliceOrigin};
use photocraft_engine::Session;
use serde_json::json;

/// A layer "Art" with a stroke, a layer-based slice, a Visibility variable `v` and a Pixel Replacement variable
/// `pixels`, above a layer "Kept" with a Visibility variable `kept`, and one data set with a value for each.
fn art() -> (Session, LayerId) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    let kept = s.execute("layer.new.layer", json!({"name": "Kept"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.new.layer", json!({"name": "Art"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("paint.stroke", json!({"points": [[5, 10], [20, 10]], "size": 8, "hardness": 1.0, "color": "#ff0000"})).unwrap();
    s.execute("layer.newLayerBasedSlice", json!({})).unwrap();
    let defs = [
        json!({"name": "v", "layer": id.0, "type": "visibility"}),
        json!({"name": "pixels", "layer": id.0, "type": "pixelReplacement"}),
        json!({"name": "kept", "layer": kept, "type": "visibility"}),
    ];
    s.execute("image.variables.define", json!({"defs": defs})).unwrap();
    let values = [
        json!({"variable": "v", "kind": "visibility", "value": false}),
        json!({"variable": "pixels", "kind": "pixels", "value": "art.png"}),
        json!({"variable": "kept", "kind": "visibility", "value": true}),
    ];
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

/// The converted layer's slice, comps and Visibility variable follow it to the smart object. Its Pixel Replacement
/// variable, which a smart object can't have, goes with its data set value (#26715), and Undo brings it back; Define
/// with the variables listed then succeeds.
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
        let names: Vec<&str> = defs.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["v", "kept"], "{cmd}: only the Pixel Replacement variable goes");
        assert!(defs.iter().any(|(name, layer)| name == "v" && *layer == smart), "{cmd}: Visibility follows the layer: {defs:?}");
        assert_eq!(values, ["v", "kept"], "{cmd}: only the Pixel Replacement value goes");
        s.execute("edit.undo", json!({})).unwrap();
        assert!(references_point_at(&s, id), "{cmd}: undo restores the original references");
        assert_eq!(variables(&s), before, "{cmd}: undo brings the variables and their values back");
        s.execute("edit.redo", json!({})).unwrap();
        let listed = s.execute("variables.list", json!({})).unwrap()["defs"].clone();
        s.execute("image.variables.define", json!({"defs": listed})).unwrap_or_else(|e| panic!("{cmd}: Define with the listed variables: {e}"));
    }
}

/// The layers that move into the contents (several converted layers, the children of a converted group) keep no
/// variable; a converted group's own Visibility variable follows it, as one layer's does.
#[test]
fn layers_that_move_into_a_smart_object_lose_their_variables() {
    let (mut s, id) = art();
    let kept = s.active().unwrap().doc.variables.defs.iter().find(|d| d.name == "kept").unwrap().layer;
    s.execute("layer.select", json!({"layer": kept.0, "mode": "add"})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert_eq!(variables(&s), (vec![], vec![]), "several layers");

    s.execute("edit.undo", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
    let group = LayerId(s.execute("layer.groupLayers", json!({"name": "G"})).unwrap()["layer"].as_u64().unwrap());
    let mut defs = s.execute("variables.list", json!({})).unwrap()["defs"].clone();
    defs.as_array_mut().unwrap().push(json!({"name": "g", "layer": group.0, "type": "visibility"}));
    s.execute("image.variables.define", json!({"defs": defs})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let smart = s.active().unwrap().active_layer.unwrap();
    let (defs, _) = variables(&s);
    assert!(defs.iter().any(|(name, layer)| name == "g" && *layer == smart), "the group's own variable follows it: {defs:?}");
    assert!(defs.iter().all(|(name, _)| name == "g" || name == "kept"), "the child's variables go: {defs:?}");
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
