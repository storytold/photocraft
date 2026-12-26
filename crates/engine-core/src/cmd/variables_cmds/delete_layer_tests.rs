//! #26707: deleting a layer removes the variables bound to it in the same history step, and the data set values
//! that named them; Undo brings them back. Duplicating does not copy variables and renaming keeps them. A variable
//! a document still holds for a missing layer does not stop Define from being confirmed.

use super::*;
use photocraft_geom::Rect;

/// A document with the pixel layers "a" and "b" (and "hidden", not visible), each bound to a Visibility variable
/// of its own name, and one data set with a value for each.
fn session() -> (Session, LayerId, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let ids = s
        .edit("setup", |doc, _| {
            let fmt = doc.pixel_format();
            let mut layers = ["a", "b", "hidden"].map(|name| Layer::raster(name, fmt));
            for layer in &mut layers {
                layer.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 4, 4), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
            }
            layers[2].visible = false;
            let ids = (layers[0].id, layers[1].id, layers[2].id);
            doc.layers.extend(layers);
            Ok(ids)
        })
        .unwrap();
    let (a, b, hidden) = ids;
    s.execute(
        "image.variables.define",
        json!({"defs": [
            {"name": "a", "layer": a.0, "type": "visibility"},
            {"name": "b", "layer": b.0, "type": "visibility"},
            {"name": "hidden", "layer": hidden.0, "type": "visibility"},
        ]}),
    )
    .unwrap();
    s.execute(
        "image.variables.dataSets",
        json!({"dataSets": [{"name": "Set 1", "values": [
            {"variable": "a", "kind": "visibility", "value": false},
            {"variable": "b", "kind": "visibility", "value": false},
            {"variable": "hidden", "kind": "visibility", "value": true},
        ]}]}),
    )
    .unwrap();
    (s, a, b, hidden)
}

fn names(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.variables.defs.iter().map(|d| d.name.clone()).collect()
}

fn set_values(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.variables.data_sets[0].values.iter().map(|v| v.variable.clone()).collect()
}

#[test]
fn deleting_a_layer_removes_its_variables_in_the_same_step() {
    let (mut s, a, _, _) = session();
    let steps = s.active().unwrap().history.past_len();
    s.execute("layer.delete", json!({"layer": a.0})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    assert!(!names(&s).contains(&"a".to_string()), "{:?}", names(&s));
    assert!(names(&s).contains(&"b".to_string()));
    assert!(!set_values(&s).contains(&"a".to_string()), "{:?}", set_values(&s));
    s.execute("edit.undo", json!({})).unwrap();
    assert!(names(&s).contains(&"a".to_string()));
    assert!(set_values(&s).contains(&"a".to_string()));
}

#[test]
fn a_deleted_group_and_several_selected_layers_take_their_variables() {
    let (mut s, a, b, _) = session();
    s.execute("layer.select", json!({"layers": [a.0, b.0]})).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().doc.layers.iter().find(|l| l.children().is_some()).unwrap().id;
    s.execute("layer.delete", json!({"layer": group.0})).unwrap();
    assert_eq!(names(&s), ["hidden"]);

    let (mut s, a, b, _) = session();
    s.execute("layer.select", json!({"layers": [a.0, b.0]})).unwrap();
    s.execute("layer.delete", json!({})).unwrap();
    assert_eq!(names(&s), ["hidden"]);
    assert_eq!(set_values(&s), ["hidden"]);
}

#[test]
fn delete_hidden_layers_takes_their_variables() {
    let (mut s, ..) = session();
    s.execute("layer.delete.hiddenLayers", json!({})).unwrap();
    assert_eq!(names(&s), ["a", "b"]);
    assert!(!set_values(&s).contains(&"hidden".to_string()));
}

#[test]
fn duplicating_does_not_copy_variables_and_renaming_keeps_them() {
    let (mut s, a, _, _) = session();
    let before = s.active().unwrap().doc.variables.clone();
    s.execute("layer.duplicate", json!({"layer": a.0})).unwrap();
    s.execute("layer.renameLayer", json!({"layer": a.0, "name": "renamed"})).unwrap();
    assert_eq!(s.active().unwrap().doc.variables, before);
}

#[test]
fn define_drops_a_variable_held_for_a_missing_layer_instead_of_failing() {
    let (mut s, a, b, _) = session();
    // An older file: the variable outlived its layer.
    s.edit("older file", |doc, _| {
        doc.remove(a).unwrap();
        Ok(())
    })
    .unwrap();
    s.execute(
        "image.variables.define",
        json!({"defs": [{"name": "a", "layer": a.0, "type": "visibility"}, {"name": "b", "layer": b.0, "type": "visibility"}]}),
    )
    .unwrap();
    assert_eq!(names(&s), ["b"]);
    // A layer the document never bound is still refused.
    let unknown = s.execute("image.variables.define", json!({"defs": [{"name": "x", "layer": 999_999, "type": "visibility"}]}));
    assert!(unknown.is_err(), "{unknown:?}");
    assert_eq!(names(&s), ["b"]);
}

/// Loses `layer` outside a layer delete, as an older file does: its variable stays behind.
fn lose(s: &mut Session, layer: LayerId) {
    s.edit("older file", |doc, _| {
        doc.remove(layer).unwrap();
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_delete_drops_only_the_variables_of_the_layers_it_removed() {
    let (mut s, a, b, _) = session();
    lose(&mut s, a);
    // No layer is empty: the delete removes none and keeps the older file's variable.
    s.execute("file.scripts.deleteAllEmptyLayers", json!({})).unwrap();
    assert_eq!(names(&s), ["a", "b", "hidden"]);
    s.execute("layer.delete", json!({"layer": b.0})).unwrap();
    assert_eq!(names(&s), ["a", "hidden"]);
    assert!(set_values(&s).contains(&"a".to_string()), "{:?}", set_values(&s));
}

#[test]
fn define_drops_a_renamed_variable_held_for_a_missing_layer() {
    let (mut s, a, b, _) = session();
    lose(&mut s, a);
    s.execute(
        "image.variables.define",
        json!({"defs": [{"name": "renamed", "layer": a.0, "type": "visibility"}, {"name": "b", "layer": b.0, "type": "visibility"}]}),
    )
    .unwrap();
    assert_eq!(names(&s), ["b"]);
}

#[test]
fn define_drops_the_values_of_a_variable_held_for_a_missing_layer() {
    let (mut s, a, b, hidden) = session();
    lose(&mut s, a);
    s.execute(
        "image.variables.define",
        json!({"defs": [{"name": "a", "layer": a.0, "type": "visibility"}, {"name": "b", "layer": b.0, "type": "visibility"}]}),
    )
    .unwrap();
    assert!(!set_values(&s).contains(&"a".to_string()), "{:?}", set_values(&s));
    // A later variable of the same name starts with no values from the old one.
    s.execute(
        "image.variables.define",
        json!({"defs": [{"name": "b", "layer": b.0, "type": "visibility"}, {"name": "a", "layer": hidden.0, "type": "visibility"}]}),
    )
    .unwrap();
    assert!(!set_values(&s).contains(&"a".to_string()), "{:?}", set_values(&s));
    assert!(set_values(&s).contains(&"b".to_string()));
}

#[test]
fn define_with_data_sets_drops_the_values_of_a_missing_layer_in_one_step() {
    let (mut s, a, b, _) = session();
    lose(&mut s, a);
    let before = s.active().unwrap().doc.variables.clone();
    let steps = s.active().unwrap().history.past_len();
    // As the dialog's OK does: both pages, the values of the lost layer's variable included.
    s.execute(
        "image.variables.define",
        json!({
            "defs": [{"name": "a", "layer": a.0, "type": "visibility"}, {"name": "b", "layer": b.0, "type": "visibility"}],
            "dataSets": [{"name": "Set 1", "values": [
                {"variable": "a", "kind": "visibility", "value": false},
                {"variable": "b", "kind": "visibility", "value": true},
            ]}],
        }),
    )
    .unwrap();
    assert_eq!((names(&s), set_values(&s)), (vec!["b".to_string()], vec!["b".to_string()]));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.variables, before);
}
