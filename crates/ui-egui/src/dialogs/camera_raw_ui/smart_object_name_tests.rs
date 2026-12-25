//! #28614: a raw photo opened as a smart object names its layer after the file.

use photocraft_doc::LayerContent;
use serde_json::json;

use super::apply_raw_conversions;
use crate::{PhotocraftApp, Services};
use photocraft_engine::prefs::{RawColorSpace, RawDefaults};

#[test]
fn each_smart_object_is_named_after_its_file() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    let files = ["IMG_0001.CR2", "Harbour at dawn.v2.dng"];
    for file in files {
        app.session.execute("file.new", json!({"width": 8, "height": 6, "background": "white", "name": file})).unwrap();
    }
    for smart in [false, true] {
        let defaults = RawDefaults { color_space: RawColorSpace::ProPhoto, open_as_smart_object: smart, ..Default::default() };
        for (index, name) in ["IMG_0001", "Harbour at dawn.v2"].into_iter().enumerate() {
            let steps = app.session.documents()[index].history.past_len();
            apply_raw_conversions(&mut app, index, &defaults).unwrap();
            let st = &app.session.documents()[index];
            assert_eq!(st.doc.layers.len(), 1);
            let layer = &st.doc.layers[0];
            assert_eq!(matches!(layer.content, LayerContent::Smart(_)), smart);
            assert_eq!(st.doc.is_background(layer.id), !smart, "a Background unless it is a smart object");
            if smart {
                assert_eq!(layer.name, name);
                assert_eq!(st.history.past_len(), steps + 1, "one step, as before");
            }
        }
    }
}

/// File > Open as Smart Object names the layer itself and gives the document a title of its own.
#[test]
fn a_layer_with_a_name_keeps_it() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.session.execute("file.new", json!({"width": 8, "height": 6, "background": "transparent", "name": "Harbour-1"})).unwrap();
    app.session.execute("edit.fill", json!({"color": "#336699"})).unwrap();
    app.session.execute("layer.renameLayer", json!({"name": "Harbour"})).unwrap();
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let defaults = RawDefaults { color_space: RawColorSpace::ProPhoto, open_as_smart_object: true, ..Default::default() };
    apply_raw_conversions(&mut app, 0, &defaults).unwrap();
    assert_eq!(app.session.documents()[0].doc.layers[0].name, "Harbour");
}
