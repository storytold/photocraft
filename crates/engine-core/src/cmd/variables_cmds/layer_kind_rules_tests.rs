//! #26715: Define refuses a variable type the reference application does not offer for the layer's kind, any variable on
//! the Background layer, and a second variable of one type on a layer. A refusal changes nothing.

use super::*;
use photocraft_doc::{Artboard, FilterLayer, ShapeLayer, SmartObject, TextLayer};
use photocraft_geom::Rect;

const DEFINE: &str = "image.variables.define";
/// Each type as Define takes it and as the error names it.
const TYPES: [(&str, &str); 3] = [("visibility", "Visibility"), ("pixelReplacement", "Pixel Replacement"), ("textReplacement", "Text Replacement")];

/// A white document with `layers` above its Background layer.
fn session(layers: Vec<Layer>) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.edit("setup", |doc, _| {
        doc.layers.extend(layers);
        Ok(())
    })
    .unwrap();
    s
}

fn pixel_layer(name: &str) -> Layer {
    Layer::raster(name, photocraft_color::PixelFormat::RGBA8)
}

fn red() -> Fill {
    Fill::Solid(photocraft_doc::Color::rgb(1.0, 0.0, 0.0))
}

fn define(s: &mut Session, defs: &[(&str, LayerId, &str)]) -> std::result::Result<Value, String> {
    let defs: Vec<Value> = defs.iter().map(|(name, layer, ty)| json!({"name": name, "layer": layer.0, "type": ty})).collect();
    s.execute(DEFINE, json!({ "defs": defs })).map_err(|e| e.to_string())
}

/// Defines each type alone on `layer` of a document that already holds a variable: a type in `offered` is stored, any
/// other is refused by an error naming the layer and the type, with the stored variables as they were.
fn check(layer: Layer, offered: &[&str]) {
    let (id, name) = (layer.id, layer.name.clone());
    let kept = pixel_layer("kept");
    let kept_id = kept.id;
    let mut s = session(vec![kept, layer]);
    for (ty, label) in TYPES {
        define(&mut s, &[("before", kept_id, "visibility")]).unwrap();
        let state = |s: &Session| (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        let before = state(&s);
        let result = define(&mut s, &[("v", id, ty)]);
        if offered.contains(&ty) {
            assert_eq!(result.unwrap()["defs"][0]["type"], ty, "{name}");
        } else {
            let error = result.expect_err(&format!("{label} on {name}"));
            assert!(error.contains(&name) && error.contains(label), "{error}");
            assert!(state(&s) == before, "{label} on {name} changes nothing");
        }
    }
}

#[test]
fn each_layer_kind_takes_only_the_types_offered_for_it() {
    let group = Layer::group("group layer", vec![pixel_layer("inside")]);
    let smart = SmartObject::new(SmartSource::Embedded { file_name: "a.pcraft".into(), bytes: Arc::default() }, Affine::IDENTITY, None);
    check(pixel_layer("pixel layer"), &["visibility", "pixelReplacement"]);
    check(Layer::new("solid fill", LayerContent::Fill(red())), &["visibility", "pixelReplacement"]);
    check(Layer::new("shape layer", LayerContent::Shape(ShapeLayer { fill: Some(red()), ..Default::default() })), &["visibility", "pixelReplacement"]);
    check(Layer::new("text layer", LayerContent::Text(TextLayer { text: "Old".into(), ..Default::default() })), &["visibility", "textReplacement"]);
    check(Layer::new("levels layer", LayerContent::Adjustment(Adjustment::identity_levels())), &["visibility"]);
    check(Layer::new("smart layer", LayerContent::Smart(smart)), &["visibility"]);
    check(group, &["visibility"]);
    // Not measured apart from text: only a text layer holds one.
    let blur = FilterLayer { command: "filter.blur.gaussianBlur".into(), params: Value::Null };
    check(Layer::new("filter layer", LayerContent::Filter(blur)), &["visibility", "pixelReplacement"]);
}

#[test]
fn a_locked_hidden_or_grouped_pixel_layer_takes_the_types_of_a_pixel_layer() {
    let mut locked = pixel_layer("locked");
    locked.locks.all = true;
    let mut hidden = pixel_layer("hidden");
    hidden.visible = false;
    let inside = pixel_layer("inside");
    let ids = [locked.id, hidden.id, inside.id];
    let mut s = session(vec![locked, hidden, Layer::group("group", vec![inside])]);
    for id in ids {
        define(&mut s, &[("show", id, "visibility"), ("image", id, "pixelReplacement")]).unwrap();
        assert_eq!(s.active().unwrap().doc.variables.defs.len(), 2);
    }
}

#[test]
fn the_background_layer_takes_no_variable() {
    let mut s = session(Vec::new());
    let background = s.active().unwrap().doc.background().unwrap().id;
    for (ty, label) in TYPES {
        let error = define(&mut s, &[("v", background, ty)]).expect_err(label);
        assert!(error.contains("Background") && error.contains(label), "{error}");
        assert!(s.active().unwrap().doc.variables.defs.is_empty());
    }
}

#[test]
fn a_layer_takes_one_variable_of_each_type() {
    let (one, two) = (pixel_layer("one"), pixel_layer("two"));
    let (a, b) = (one.id, two.id);
    let mut s = session(vec![one, two]);
    define(&mut s, &[("A", a, "visibility"), ("B", b, "visibility"), ("C", a, "pixelReplacement")]).unwrap();
    let before = s.active().unwrap().doc.variables.clone();
    for second in ["B", "A"] {
        let error = define(&mut s, &[("A", a, "visibility"), (second, a, "visibility")]).unwrap_err();
        assert!(error.contains("one") && error.contains("Visibility"), "{second}: {error}");
    }
    // Another method makes no other type.
    let images = ["fit", "fill"].map(|method| json!({"name": method, "layer": a.0, "type": "pixelReplacement", "method": method}));
    let error = s.execute(DEFINE, json!({ "defs": images })).unwrap_err().to_string();
    assert!(error.contains("one") && error.contains("Pixel Replacement"), "{error}");
    assert_eq!(s.active().unwrap().doc.variables, before);
}

/// An older file can hold a variable Define refuses now: it opens, lists it, and takes a Define without it.
#[test]
fn a_stored_variable_that_is_no_longer_offered_can_be_removed() {
    let pixels = pixel_layer("pixels");
    let id = pixels.id;
    let mut older = Document::clone(&session(vec![pixels]).active().unwrap().doc);
    let background = older.background().unwrap().id;
    older.variables.defs = vec![
        VariableDef { name: "old".into(), layer: background, kind: VarKind::Visibility },
        VariableDef { name: "good".into(), layer: id, kind: VarKind::Visibility },
    ];
    let file = photocraft_format::save_to_bytes(&older, &Default::default()).unwrap();
    let mut s = crate::session();
    s.add_document(photocraft_format::load_from_bytes(&file).unwrap(), None);
    let listed = s.execute("variables.list", json!({})).unwrap()["defs"].clone();
    assert_eq!(listed.as_array().unwrap().len(), 2, "{listed}");
    assert!(s.execute(DEFINE, json!({"defs": listed})).is_err(), "the old variable is not defined again");
    s.execute(DEFINE, json!({"defs": [listed[1]]})).unwrap();
    assert_eq!(s.active().unwrap().doc.variables.defs.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["good"]);
}

/// The kinds the types were not measured for take every type, as before.
#[test]
fn layer_kinds_without_a_measured_rule_take_every_type() {
    let mut board = Layer::group("artboard", Vec::new());
    if let LayerContent::Group(g) = &mut board.content {
        g.artboard = Some(Artboard::new(Rect::new(0, 0, 8, 8)));
    }
    let curves = Layer::new("curves", LayerContent::Adjustment(Adjustment::identity_curves()));
    for layer in [board, curves] {
        check(layer, &["visibility", "pixelReplacement", "textReplacement"]);
    }
}

fn painted_layer(name: &str) -> Layer {
    let mut layer = pixel_layer(name);
    layer.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 8, 8), &[1.0, 0.0, 0.0, 1.0]);
    layer
}

fn text_artwork() -> Layer {
    let cache = painted_layer("ink").surface().cloned();
    Layer::new("Type artwork", LayerContent::Text(TextLayer { text: "Art".into(), cache, ..Default::default() }))
}

fn conversion_session(art: Layer, visibility: LayerId, replacement: LayerId, ty: &str) -> (Session, LayerId) {
    let base = painted_layer("Base");
    let base_id = base.id;
    let mut s = session(vec![base, art]);
    define(&mut s, &[("base", base_id, "visibility"), ("art", visibility, "visibility"), ("replacement", replacement, ty)]).unwrap();
    let replacement_value = if ty == "textReplacement" { json!({"kind": "text", "value": "New"}) } else { json!({"kind": "pixels", "value": "art.png"}) };
    let values = [
        json!({"variable": "base", "kind": "visibility", "value": true}),
        json!({"variable": "art", "kind": "visibility", "value": false}),
        merged(json!({"variable": "replacement"}), replacement_value),
    ];
    s.execute("image.variables.dataSets", json!({"dataSets": [{"name": "Set", "values": values}]})).unwrap();
    (s, base_id)
}

fn redefine_listed_variables(s: &mut Session, expected: &[(&str, LayerId)]) {
    let listed = s.execute("variables.list", json!({})).unwrap();
    s.execute(DEFINE, json!({"defs": listed["defs"], "dataSets": listed["dataSets"]})).unwrap();
    let defs: Vec<_> = listed["defs"].as_array().unwrap().iter().map(|d| (d["name"].as_str().unwrap(), LayerId(d["layer"].as_u64().unwrap()))).collect();
    assert_eq!(defs, expected);
    let values: Vec<_> = listed["dataSets"][0]["values"].as_array().unwrap().iter().map(|v| v["variable"].as_str().unwrap()).collect();
    assert_eq!(values, expected.iter().map(|(name, _)| *name).collect::<Vec<_>>());
}

#[test]
fn mockup_conversion_keeps_artwork_visibility_and_drops_replacements() {
    let pixels = painted_layer("Pixel artwork");
    let pixel_id = pixels.id;
    let text = text_artwork();
    let text_id = text.id;
    let child = painted_layer("Inside artwork");
    let child_id = child.id;
    let group = Layer::group("Grouped artwork", vec![child]);
    for (art, replacement, ty) in [(pixels, pixel_id, "pixelReplacement"), (text, text_id, "textReplacement"), (group, child_id, "pixelReplacement")] {
        let id = art.id;
        let (mut s, base) = conversion_session(art, id, replacement, ty);
        let before = s.active().unwrap().doc.variables.clone();
        s.execute("layer.select", json!({"layers": [base.0, id.0]})).unwrap();
        let result = s.execute("layer.convertToMockup", json!({})).unwrap();
        let mockup = LayerId(result["layer"].as_u64().unwrap());
        assert!(s.undo());
        assert_eq!(s.active().unwrap().doc.variables, before);
        assert!(s.redo());
        redefine_listed_variables(&mut s, &[("base", base), ("art", mockup)]);
    }
}

#[test]
fn drawing_a_frame_around_a_layer_keeps_visibility_and_drops_replacements() {
    let path = crate::vector_cmds::shape_path(&json!({"kind": "rect", "rect": [0, 0, 8, 8]})).unwrap();
    let cache = painted_layer("ink").surface().cloned();
    let shape = Layer::new("Shape artwork", LayerContent::Shape(ShapeLayer { path, fill: Some(red()), cache, ..Default::default() }));
    for (art, ty) in [(painted_layer("Pixel artwork"), "pixelReplacement"), (text_artwork(), "textReplacement"), (shape, "pixelReplacement")] {
        let id = art.id;
        let (mut s, base) = conversion_session(art, id, id, ty);
        s.execute("layer.new.frame", json!({"layer": id.0, "x": 0, "y": 0, "width": 8, "height": 8})).unwrap();
        assert!(matches!(s.active().unwrap().doc.layer(id).unwrap().content, LayerContent::Smart(_)));
        redefine_listed_variables(&mut s, &[("base", base), ("art", id)]);
    }
}

#[test]
fn moving_pixels_into_a_frame_drops_pixel_replacement_and_copying_keeps_it_on_the_source() {
    let art = painted_layer("Pixel artwork");
    let id = art.id;
    let (mut s, base) = conversion_session(art, id, id, "pixelReplacement");
    let result = s.execute("layer.new.frame", json!({"x": 0, "y": 0, "width": 8, "height": 8})).unwrap();
    let frame = result["layer"].as_u64().unwrap();
    s.execute("layer.frame.setContent", json!({"layer": frame, "content": id.0, "copy": true})).unwrap();
    redefine_listed_variables(&mut s, &[("base", base), ("art", id), ("replacement", id)]);
    let before = s.active().unwrap().doc.variables.clone();
    assert!(s.execute("layer.frame.setContent", json!({"layer": frame, "content": id.0})).is_err());
    assert_eq!(s.active().unwrap().doc.variables, before);
    s.edit("Lock frame", |doc, _| {
        doc.layer_mut(LayerId(frame)).unwrap().locks.all = true;
        Ok(())
    })
    .unwrap();
    let move_into_frame = json!({"layer": frame, "content": id.0, "replace": true});
    let locked = s.active().unwrap().doc.clone();
    assert!(s.execute("layer.frame.setContent", move_into_frame.clone()).unwrap_err().to_string().contains("locked"));
    assert!(s.active().unwrap().doc == locked);
    assert!(s.undo());
    s.execute("layer.frame.setContent", move_into_frame).unwrap();
    redefine_listed_variables(&mut s, &[("base", base), ("art", id)]);
}

#[test]
fn frame_from_layers_drops_the_variables_of_layers_moved_into_the_contents() {
    for art in [painted_layer("Painted artwork"), pixel_layer("Empty artwork")] {
        let id = art.id;
        let (mut s, base) = conversion_session(art, id, id, "pixelReplacement");
        let before = s.active().unwrap().doc.variables.clone();
        s.execute("layer.new.frameFromLayers", json!({"layer": id.0})).unwrap();
        assert!(s.undo());
        assert_eq!(s.active().unwrap().doc.variables, before);
        assert!(s.redo());
        redefine_listed_variables(&mut s, &[("base", base)]);
    }
}

/// A refused Define leaves a floating selection floating: the piece is not dropped (which would move the pixels and
/// the selection in a Move step), and the definitions and data sets stay as they were. An accepted one drops it first.
#[test]
fn a_refused_define_leaves_a_floating_piece_floating() {
    let painted = pixel_layer("painted");
    let id = painted.id;
    let mut s = session(vec![painted]);
    s.edit("setup", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(2, 2, 10, 10), &[0.1, 0.3, 0.9, 1.0]);
        Ok(())
    })
    .unwrap();
    define(&mut s, &[("kept", id, "visibility")]).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 3, "dy": 0})).unwrap();
    let state = |s: &Session| (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    let before = state(&s);
    let floating = |s: &Session| crate::float_cmds::floating(s.active().unwrap()).is_some();
    assert!(floating(&s));

    let refused = [
        define(&mut s, &[("text", id, "textReplacement")]),
        define(&mut s, &[("once", id, "visibility"), ("twice", id, "visibility")]),
        s.execute(DEFINE, json!({"defs": [{"name": "later", "layer": id.0, "type": "visibility"}], "dataSets": [{"values": []}]})).map_err(|e| e.to_string()),
    ];
    for (i, result) in refused.into_iter().enumerate() {
        result.expect_err(&format!("definition {i}"));
        assert!(floating(&s), "definition {i}: the piece still floats");
        assert!(state(&s) == before, "definition {i}: no Move step, and the document is as it was");
    }

    define(&mut s, &[("kept", id, "visibility")]).unwrap();
    assert!(!floating(&s), "an accepted definition drops the piece first");
}

/// Replacing a frame's image takes its variables and their data set values along, in the step of the replacement; the
/// variable of the layer that becomes the image, and those of other layers, stay.
#[test]
fn replacing_a_frames_image_drops_the_variables_of_the_old_image() {
    let (old, incoming) = (painted_layer("Old image"), painted_layer("New image"));
    let (old_id, incoming_id) = (old.id, incoming.id);
    let (mut s, base) = conversion_session(old, old_id, old_id, "pixelReplacement");
    s.edit("setup", |doc, _| {
        doc.layers.push(incoming);
        Ok(())
    })
    .unwrap();
    let listed = s.execute("variables.list", json!({})).unwrap();
    let mut defs = listed["defs"].as_array().unwrap().clone();
    defs.push(json!({"name": "incoming", "layer": incoming_id.0, "type": "visibility"}));
    let mut sets = listed["dataSets"].clone();
    sets[0]["values"].as_array_mut().unwrap().push(json!({"variable": "incoming", "kind": "visibility", "value": true}));
    s.execute(DEFINE, json!({"defs": defs, "dataSets": sets})).unwrap();
    // Framing the layer drops its Pixel Replacement variable; its Visibility variable `art` is bound to the frame's image.
    let frame = s.execute("layer.new.frame", json!({"layer": old_id.0, "x": 0, "y": 0, "width": 8, "height": 8})).unwrap()["layer"].as_u64().unwrap();
    let before = s.active().unwrap().doc.variables.clone();
    assert_eq!(before.defs.len(), 3);

    s.execute("layer.frame.setContent", json!({"layer": frame, "content": incoming_id.0, "replace": true})).unwrap();
    let after = &s.active().unwrap().doc.variables;
    let names: Vec<_> = after.defs.iter().map(|d| (d.name.as_str(), d.layer)).collect();
    assert_eq!(names, [("base", base), ("incoming", incoming_id)], "the replaced image's variables are gone, the new image's stays");
    let valued: Vec<_> = after.data_sets[0].values.iter().map(|v| v.variable.as_str()).collect();
    assert_eq!(valued, ["base", "incoming"], "and so are their values");

    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.variables, before, "Undo brings back the definitions and the values");
    assert!(s.redo());
    redefine_listed_variables_of(&mut s, &["base", "incoming"]);
}

fn redefine_listed_variables_of(s: &mut Session, names: &[&str]) {
    let listed = s.execute("variables.list", json!({})).unwrap();
    s.execute(DEFINE, json!({"defs": listed["defs"], "dataSets": listed["dataSets"]})).unwrap();
    let defs: Vec<_> = listed["defs"].as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap()).collect();
    assert_eq!(defs, names);
}
