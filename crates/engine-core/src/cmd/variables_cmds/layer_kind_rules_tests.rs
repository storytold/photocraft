//! #26715: Define refuses a variable type the reference application does not offer for the layer's kind, any variable on
//! the Background layer, and a second variable of one type on a layer. A refusal changes nothing.

use super::*;
use photocraft_doc::{Artboard, FilterLayer, Frame, ShapeLayer, SmartObject, TextLayer};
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
    // The list sent back as it is still saves, so the data sets of an older document can be edited.
    s.execute(DEFINE, json!({"defs": listed})).unwrap();
    assert_eq!(s.active().unwrap().doc.variables.defs.len(), 2);
    // What the request adds beyond the stored variable is still refused: a second one on the Background, another type.
    let mut more = listed.as_array().unwrap().clone();
    more.push(json!({"name": "new", "layer": background.0, "type": "visibility"}));
    assert!(s.execute(DEFINE, json!({"defs": more})).is_err(), "a second variable on the Background");
    let mut other = listed.clone();
    other[0]["type"] = json!("pixelReplacement");
    assert!(s.execute(DEFINE, json!({"defs": other})).is_err(), "the stored variable with another type");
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
    // A framed pixel layer: not the pixel layer's rule.
    let mut framed = pixel_layer("framed");
    framed.frame = Some(Box::new(Frame { path: Default::default(), transform: Affine::IDENTITY, stroke: None }));
    for layer in [board, curves, framed] {
        check(layer, &["visibility", "pixelReplacement", "textReplacement"]);
    }
}

/// The refusal of a Define is refused before a floating selection drops: the piece floats on, the pixels, the selection
/// and the history stay as they were, whichever refusal it is.
#[test]
fn a_refused_define_leaves_a_floating_selection_floating() {
    let mut painted = pixel_layer("Badge");
    painted.surface_mut().unwrap().fill_rect(Rect::new(2, 2, 8, 8), &[1.0, 0.0, 0.0, 1.0]);
    let id = painted.id;
    let mut s = session(vec![painted]);
    let background = s.active().unwrap().doc.background().unwrap().id;
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 4, "dy": 3})).unwrap();

    let state = |s: &Session| {
        let st = s.active().unwrap();
        let piece = crate::float_cmds::floating(st).map(|f| (f.layer, f.offset));
        (piece, st.doc.clone(), st.doc.selection.clone(), st.history.past_len())
    };
    let before = state(&s);
    assert_eq!(before.0, Some((id, (4, 3))), "the piece floats");
    let defs = |defs: &[(&str, LayerId, &str)]| defs.iter().map(|(name, layer, ty)| json!({"name": name, "layer": layer.0, "type": ty})).collect::<Vec<_>>();
    let refused = [
        ("a type the layer does not take", json!({"defs": defs(&[("v", id, "textReplacement")])})),
        ("a variable on the Background", json!({"defs": defs(&[("v", background, "visibility")])})),
        ("a second variable of one type", json!({"defs": defs(&[("a", id, "visibility"), ("b", id, "visibility")])})),
        ("a duplicate name", json!({"defs": defs(&[("a", id, "visibility"), ("a", id, "pixelReplacement")])})),
        ("a layer the document does not have", json!({"defs": defs(&[("a", LayerId(9999), "visibility")])})),
        ("data sets that are no list", json!({"defs": [], "dataSets": 3})),
        ("no list of definitions", json!({})),
    ];
    for (what, params) in refused {
        assert!(s.execute(DEFINE, params).is_err(), "{what}");
        assert!(state(&s) == before, "{what}: the piece floats on and nothing else changed");
    }

    // What Define accepts drops the piece first, as before any other command.
    s.execute(DEFINE, json!({"defs": defs(&[("show", id, "visibility")])})).unwrap();
    let after = state(&s);
    assert_eq!(after.0, None);
    assert!(after.3 > before.3, "the drop and the edit are history states");
}

/// The refusal a Define gives is the sentence the app reads back, whatever the layer is called.
#[test]
fn the_refusal_text_reads_back_into_its_parts() {
    let names = ["Badge", "a `tick` and a {type}", "x` can't have a Visibility variable", "the Type layer `y", ""];
    for name in names {
        for var_type in ["Visibility", "Pixel Replacement", "Text Replacement"] {
            let (layer, var_type) = (name.to_string(), var_type.to_string());
            for refusal in [
                VariableRefusal::Background { layer: layer.clone(), var_type: var_type.clone() },
                VariableRefusal::Kind { kind: "Smart Object".into(), layer: layer.clone(), var_type: var_type.clone() },
                VariableRefusal::Duplicate { layer: layer.clone(), var_type: var_type.clone() },
            ] {
                let error = EngineError::BadParams { cmd: DEFINE.into(), msg: refusal.text() }.to_string();
                assert_eq!(variable_refusal_parts(&error), Some(("", refusal.clone())), "{error}");
                let nested = format!("action `A` step 2 failed: {error}");
                assert_eq!(variable_refusal_parts(&nested), Some(("action `A` step 2 failed: ", refusal)), "{nested}");
            }
        }
    }
    assert_eq!(variable_refusal_parts("duplicate variable `a`"), None);
    assert_eq!(variable_refusal_parts("the Pixel layer `a` can't have a Sparkle variable"), None);
    assert_eq!(variable_refusal_parts("x: the Pixel layer `a` can't have a Visibility variable"), None, "not a Define's");
}

/// What the engine's error says is what [`VariableRefusal`] words, for each of the three refusals.
#[test]
fn a_refused_define_names_the_layer_and_the_type_in_the_error() {
    let text = Layer::new("title", LayerContent::Text(TextLayer { text: "Old".into(), ..Default::default() }));
    let id = text.id;
    let mut s = session(vec![text]);
    let error = define(&mut s, &[("v", id, "pixelReplacement")]).unwrap_err();
    assert!(error.ends_with("the Type layer `title` can't have a Pixel Replacement variable"), "{error}");
    let (before, refusal) = variable_refusal_parts(&error).unwrap();
    assert_eq!(before, "");
    assert_eq!(refusal, VariableRefusal::Kind { kind: "Type".into(), layer: "title".into(), var_type: "Pixel Replacement".into() });
}
