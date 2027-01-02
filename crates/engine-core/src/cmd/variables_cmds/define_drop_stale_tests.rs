//! #34801: `image.variables.define` drops data set values of renamed or deleted variables so a later variable of the
//! same name does not inherit stale values.

use super::*;
use photocraft_geom::Rect;

fn session_with_two_layers() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let (l1, l2) = s
        .edit("setup", |doc, _| {
            let fmt = doc.pixel_format();
            let mut one = Layer::raster("one", fmt);
            one.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 4, 4), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
            let mut two = Layer::raster("two", fmt);
            two.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 4, 4), &photocraft_raster::from_rgba(&fmt, [0.0, 1.0, 0.0, 1.0]));
            let ids = (one.id, two.id);
            doc.layers.push(one);
            doc.layers.push(two);
            Ok(ids)
        })
        .unwrap();
    s.execute("image.variables.define", json!({"defs": [{"name": "A", "layer": l1.0, "type": "visibility"}]})).unwrap();
    s.execute("image.variables.dataSets", json!({"dataSets": [{"name": "Set 1", "values": [{"variable": "A", "kind": "visibility", "value": false}]}]}))
        .unwrap();
    (s, l1, l2)
}

#[test]
fn renaming_a_variable_in_define_drops_its_old_data_set_values() {
    let (mut s, l1, l2) = session_with_two_layers();

    // Step 2: rename A -> B (both without and with dataSets, as the dialog OK sends).
    s.execute(
        "image.variables.define",
        json!({
            "defs": [{"name": "B", "layer": l1.0, "type": "visibility"}],
            "dataSets": [{"name": "Set 1", "values": [{"variable": "A", "kind": "visibility", "value": false}]}],
        }),
    )
    .unwrap();
    assert!(s.active().unwrap().doc.variables.data_sets[0].values.is_empty());

    // Step 3: define a new variable named A on layer 2.
    s.execute(
        "image.variables.define",
        json!({"defs": [
            {"name": "B", "layer": l1.0, "type": "visibility"},
            {"name": "A", "layer": l2.0, "type": "visibility"},
        ]}),
    )
    .unwrap();

    // Step 4: apply the data set; layer 2 stays visible because no value exists for A.
    s.execute("image.applyDataSet", json!({"name": "Set 1"})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(doc.layer(l2).unwrap().visible);
    assert!(doc.variables.data_sets[0].values.is_empty());
}

#[test]
fn deleting_a_variable_in_define_drops_its_data_set_values() {
    let (mut s, _l1, l2) = session_with_two_layers();

    // Step 2: delete A in Define (without sending dataSets).
    s.execute("image.variables.define", json!({"defs": []})).unwrap();
    assert!(s.active().unwrap().doc.variables.data_sets[0].values.is_empty());

    // Step 3 & 4: define a new A on layer 2 and apply the data set; layer 2 stays untouched.
    s.execute("image.variables.define", json!({"defs": [{"name": "A", "layer": l2.0, "type": "visibility"}]})).unwrap();
    s.execute("image.applyDataSet", json!({"name": "Set 1"})).unwrap();
    assert!(s.active().unwrap().doc.layer(l2).unwrap().visible);
}
