//! #27847: the Attribute filter counts a type layer without text as empty.

use craft::layers::ui::filter::{FilterBy, LayerAttribute};
use serde_json::json;

use super::tests::{filter, listed};

/// Empty lists the type layers without a visible character next to the empty pixel layer; Not Empty
/// lists the ones with text, outside the canvas too, and the empty group. The same after a PSD round
/// trip.
#[test]
fn a_type_layer_without_text_is_empty() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
    for (name, text, x) in [("NoText", "", 5), ("Space", " ", 5), ("Break", " \n\t", 5), ("Hello", "Hello", 5), ("OffCanvas", "Off", -500)] {
        s.execute("type.create", json!({"text": text, "x": x, "y": 30})).unwrap();
        s.execute("layer.setProps", json!({"name": name})).unwrap();
    }
    s.execute("layer.new.group", json!({"name": "Empty Group"})).unwrap();
    let doc = &s.active().unwrap().doc;
    let out = photocraft_io::export(doc, "psd", &photocraft_io::ExportOptions::default()).unwrap();
    let reopened = photocraft_io::import("types.psd", &out.bytes).unwrap().document;
    for doc in [doc.as_ref(), &reopened] {
        let rows = |attribute| listed(doc, &filter(FilterBy::Attribute, |f| f.attribute = attribute));
        assert_eq!(rows(LayerAttribute::Empty), ["Break", "Space", "NoText", "Empty"]);
        assert_eq!(rows(LayerAttribute::NotEmpty), ["Empty Group", "OffCanvas", "Hello", "Background"]);
    }
}
