//! #26719: one variable can drive several layers. `image.variables.define` takes the variable's name again for
//! another layer with the same type, `variables.list` names every layer of it, and a data set's one value reaches
//! each of them. Another type under the name, or the same layer twice, stays refused.

use super::*;
use photocraft_doc::{Locks, TextLayer};

const DEFINE: &str = "image.variables.define";

/// A 64x48 document with two grey pixel layers ("left" over x 0..16, "right" over x 32..48) and two type layers.
fn session() -> (Session, [LayerId; 2], [LayerId; 2]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    let ids = s
        .edit("setup", |doc, _| {
            let fmt = doc.pixel_format();
            let grey = photocraft_raster::from_rgba(&fmt, [0.5, 0.5, 0.5, 1.0]);
            let mut left = Layer::raster("left", fmt);
            left.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 16, 16), &grey);
            let mut right = Layer::raster("right", fmt);
            right.surface_mut().unwrap().fill_rect(Rect::new(32, 0, 48, 16), &grey);
            let head = Layer::new("head", LayerContent::Text(TextLayer { text: "Old head".into(), ..Default::default() }));
            let foot = Layer::new("foot", LayerContent::Text(TextLayer { text: "Old foot".into(), ..Default::default() }));
            let ids = ([left.id, right.id], [head.id, foot.id]);
            doc.layers.extend([left, right, head, foot]);
            Ok(ids)
        })
        .unwrap();
    (s, ids.0, ids.1)
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn text_of(s: &Session, id: LayerId) -> String {
    match &doc(s).layer(id).unwrap().content {
        LayerContent::Text(t) => t.text.clone(),
        _ => panic!("not a type layer"),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn pixel(s: &Session, x: i32, y: i32) -> [u8; 4] {
    let flat = crate::file_cmds::flattened(doc(s), photocraft_color::PixelFormat::RGBA8);
    let mut px = [[0u8; 4]; 1];
    flat.read_rgba8_into(Rect::new(x, y, x + 1, y + 1), &mut px);
    px[0]
}

/// Writes a blue 8x8 PNG.
#[cfg(not(target_arch = "wasm32"))]
fn write_blue_png(path: &std::path::Path) {
    let mut src = crate::session();
    src.execute("file.new", json!({"width": 8, "height": 8, "background": "#0000ff"})).unwrap();
    let bytes = photocraft_io::export(&src.active().unwrap().doc, "png", &photocraft_io::ExportOptions::default()).unwrap().bytes;
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn define_takes_one_name_for_several_layers_of_one_type_and_list_names_them_all() {
    let (mut s, [left, right], [head, _]) = session();
    let listed = s
        .execute(
            DEFINE,
            json!({"defs": [
                {"name": "Show", "layer": left.0, "type": "visibility"},
                {"name": "Other", "layer": head.0, "type": "visibility"},
                {"name": "Show", "layer": right.0, "type": "visibility"},
            ]}),
        )
        .unwrap();
    let shared: Vec<&Value> = listed["defs"].as_array().unwrap().iter().filter(|d| d["name"] == "Show").collect();
    assert_eq!(shared.len(), 2, "one entry per layer: {listed}");
    for def in &shared {
        assert_eq!(def["layers"], json!([left.0, right.0]), "every layer of the variable, in the order linked");
    }
    let other = listed["defs"].as_array().unwrap().iter().find(|d| d["name"] == "Other").unwrap();
    assert_eq!(other["layers"], json!([head.0]));
    // What `variables.list` gives back is what define takes: the shared variable survives the round trip.
    let again = s.execute(DEFINE, json!({"defs": listed["defs"]})).unwrap();
    assert_eq!(again["defs"], listed["defs"]);
}

#[test]
fn a_name_of_another_type_or_the_same_layer_twice_is_still_refused() {
    let (mut s, [left, right], _) = session();
    s.execute(DEFINE, json!({"defs": [{"name": "Show", "layer": left.0, "type": "visibility"}]})).unwrap();
    let before = doc(&s).variables.clone();
    let other_type = s.execute(
        DEFINE,
        json!({"defs": [{"name": "Show", "layer": left.0, "type": "visibility"}, {"name": "Show", "layer": right.0, "type": "pixelReplacement"}]}),
    );
    assert!(other_type.is_err(), "a second type under one name: {other_type:?}");
    let twice =
        s.execute(DEFINE, json!({"defs": [{"name": "Show", "layer": left.0, "type": "visibility"}, {"name": "Show", "layer": left.0, "type": "visibility"}]}));
    assert!(twice.is_err(), "the same layer twice: {twice:?}");
    assert_eq!(doc(&s).variables, before, "a refused define changes nothing");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_data_set_value_reaches_every_linked_layer() {
    let (mut s, [left, right], [head, foot]) = session();
    let dir = tempfile::tempdir().unwrap();
    let blue = dir.path().join("blue.png");
    write_blue_png(&blue);
    s.execute(
        DEFINE,
        json!({
            "defs": [
                {"name": "Show", "layer": head.0, "type": "visibility"},
                {"name": "Show", "layer": foot.0, "type": "visibility"},
                {"name": "Line", "layer": head.0, "type": "textReplacement"},
                {"name": "Line", "layer": foot.0, "type": "textReplacement"},
                {"name": "Photo", "layer": left.0, "type": "pixelReplacement", "method": "conform"},
                {"name": "Photo", "layer": right.0, "type": "pixelReplacement", "method": "conform"},
            ],
            "dataSets": [{"name": "One", "values": [
                {"variable": "Show", "kind": "visibility", "value": false},
                {"variable": "Line", "kind": "text", "value": "New"},
                {"variable": "Photo", "kind": "pixels", "value": blue},
            ]}],
        }),
    )
    .unwrap();
    let grey = pixel(&s, 8, 8);
    assert_eq!(pixel(&s, 40, 8), grey, "both pixel layers start alike");
    s.execute("image.applyDataSet", json!({"name": "One"})).unwrap();
    for id in [head, foot] {
        assert!(!doc(&s).layer(id).unwrap().visible, "visibility reaches each linked layer");
        assert_eq!(text_of(&s, id), "New", "text reaches each linked layer");
    }
    let (now_left, now_right) = (pixel(&s, 8, 8), pixel(&s, 40, 8));
    assert_ne!(now_left, grey, "the first linked pixel layer was replaced");
    assert_eq!(now_right, now_left, "the second linked pixel layer took the same image");
    assert!(now_left[2] > now_left[0], "the replacement is the blue image: {now_left:?}");
}

#[test]
fn locked_text_on_any_linked_layer_refuses_the_set() {
    let (mut s, _, [head, foot]) = session();
    s.execute(
        DEFINE,
        json!({
            "defs": [{"name": "Line", "layer": head.0, "type": "textReplacement"}, {"name": "Line", "layer": foot.0, "type": "textReplacement"}],
            "dataSets": [{"name": "One", "values": [{"variable": "Line", "kind": "text", "value": "New"}]}],
        }),
    )
    .unwrap();
    s.edit("lock", |doc, _| {
        doc.layer_mut(foot).unwrap().locks = Locks { all: true, ..Locks::default() };
        Ok(())
    })
    .unwrap();
    let refused = s.execute("image.applyDataSet", json!({"name": "One"}));
    assert!(refused.is_err(), "the second linked layer is locked: {refused:?}");
    assert_eq!((text_of(&s, head), text_of(&s, foot)), ("Old head".to_string(), "Old foot".to_string()), "nothing of the set is applied");
}

#[test]
fn a_data_file_has_one_column_for_a_shared_variable() {
    let (mut s, [left, right], [head, _]) = session();
    s.execute(
        DEFINE,
        json!({"defs": [
            {"name": "Show", "layer": left.0, "type": "visibility"},
            {"name": "Show", "layer": right.0, "type": "visibility"},
            {"name": "Line", "layer": head.0, "type": "textReplacement"},
        ]}),
    )
    .unwrap();
    import_data_sets_text(&mut s, "Show,Line\nfalse,Hello\n", &json!({})).unwrap();
    let sets = &doc(&s).variables.data_sets;
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0].values.iter().map(|v| v.variable.as_str()).collect::<Vec<_>>(), ["Show", "Line"]);
    // A column per layer is one name too many, as before for any repeated name.
    assert!(import_data_sets_text(&mut s, "Show,Show,Line\nfalse,false,Hello\n", &json!({})).is_err());
}

#[test]
fn todays_one_layer_form_loads_unchanged_and_a_shared_variable_survives_a_save() {
    // The variables of a document saved before this change: one definition per name.
    let saved = r#"{"defs":[{"name":"Show","layer":7,"kind":{"type":"visibility"}},{"name":"Line","layer":9,"kind":{"type":"textReplacement"}}],
        "data_sets":[{"name":"One","values":[{"variable":"Show","kind":"visibility","value":false}]}],"active":0}"#;
    let vars: Variables = serde_json::from_str(saved).unwrap();
    assert_eq!(vars.defs.iter().map(|d| (d.name.as_str(), d.layer.0)).collect::<Vec<_>>(), [("Show", 7), ("Line", 9)]);
    assert!(matches!(vars.defs[0].kind, VarKind::Visibility) && matches!(vars.defs[1].kind, VarKind::TextReplacement));
    assert_eq!((vars.data_sets.len(), vars.active), (1, Some(0)));

    let (mut s, [left, right], _) = session();
    s.execute(DEFINE, json!({"defs": [{"name": "Show", "layer": left.0, "type": "visibility"}, {"name": "Show", "layer": right.0, "type": "visibility"}]}))
        .unwrap();
    let bytes = crate::smart_cmds::encode_source(doc(&s)).unwrap();
    let back = crate::smart_cmds::decode_source("shared.pcraft", &bytes).unwrap();
    let layers: Vec<LayerId> = back.variables.defs_named("Show").map(|d| d.layer).collect();
    assert_eq!(layers.len(), 2, "one entry per layer in the file: {:?}", back.variables.defs);
    assert_ne!(layers[0], layers[1]);
    assert!(layers.iter().all(|id| back.layer(*id).is_some()), "each entry names a layer of the loaded document");
}

/// `n` empty raster layers added to the document, and their ids.
fn many_layers(s: &mut Session, n: usize) -> Vec<LayerId> {
    s.edit("setup", |doc, _| {
        let fmt = doc.pixel_format();
        let layers: Vec<Layer> = (0..n).map(|i| Layer::raster(format!("many{i}"), fmt)).collect();
        let ids = layers.iter().map(|l| l.id).collect();
        doc.layers.extend(layers);
        Ok(ids)
    })
    .unwrap()
}

fn one_name(name: &str, ids: &[LayerId]) -> Value {
    json!({"defs": ids.iter().map(|id| json!({"name": name, "layer": id.0, "type": "visibility"})).collect::<Vec<_>>()})
}

#[test]
fn a_listing_of_many_distinct_names_names_each_layer_once() {
    let (mut s, ..) = session();
    let ids = many_layers(&mut s, 300);
    let defs: Vec<Value> = ids.iter().enumerate().map(|(i, id)| json!({"name": format!("v{i}"), "layer": id.0, "type": "visibility"})).collect();
    let listed = s.execute(DEFINE, json!({"defs": defs})).unwrap();
    for (def, id) in listed["defs"].as_array().unwrap().iter().zip(&ids) {
        assert_eq!(def["layers"], json!([id.0]));
    }
}

#[test]
fn a_listing_at_the_limit_names_every_layer_and_one_more_is_refused_before_the_edit() {
    let (mut s, ..) = session();
    let ids = many_layers(&mut s, 1001);
    let refused = s.execute(DEFINE, one_name("Big", &ids));
    assert!(refused.is_err(), "the listing would name {} layers: {refused:?}", 1001 * 1001);
    assert!(doc(&s).variables.defs.is_empty(), "a refused define commits nothing");
    let listed = s.execute(DEFINE, one_name("Big", &ids[..1000])).unwrap();
    let defs = listed["defs"].as_array().unwrap();
    assert_eq!(defs.len(), 1000);
    assert!(defs.iter().all(|d| d["layers"].as_array().map(Vec::len) == Some(1000)), "exactly at the limit every def still names every layer");
}

#[test]
fn a_file_variable_too_large_to_list_is_counted_and_the_others_are_listed() {
    let (mut s, [left, right], _) = session();
    s.edit("file with one huge shared variable", |doc, _| {
        let def = |name: &str, layer: u64| VariableDef { name: name.into(), layer: LayerId(layer), kind: VarKind::Visibility };
        doc.variables.defs = (0..1001).map(|i| def("Big", 1_000_000 + i)).collect();
        doc.variables.defs.extend([def("Small", left.0), def("Small", right.0)]);
        Ok(())
    })
    .unwrap();
    let listed = s.execute("variables.list", json!({})).unwrap();
    let defs = listed["defs"].as_array().unwrap();
    let (big, small): (Vec<&Value>, Vec<&Value>) = defs.iter().partition(|d| d["name"] == "Big");
    assert_eq!(big.len(), 1001);
    assert!(big.iter().all(|d| d.get("layers").is_none() && d["layerCount"] == 1001), "counted, not expanded");
    assert!(small.iter().all(|d| d["layers"] == json!([left.0, right.0])), "a variable that fits is listed in full");
}
