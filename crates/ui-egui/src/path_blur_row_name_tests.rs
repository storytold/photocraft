//! #31528: the row of a Path Blur smart filter in the Layers panel reads "Blur Gallery".

use serde_json::json;

use crate::layers_panel_nodes::{harness, row_drawn};

#[test]
fn the_row_has_the_name_of_the_gallery() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 32, "height": 24, "background": "#808080"})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("filter.blurGallery.pathBlur", json!({})).unwrap();
    s.execute("filter.blurGallery.irisBlur", json!({})).unwrap();
    let st = s.active().unwrap();
    let photocraft_doc::LayerContent::Smart(smart) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    assert_eq!(crate::smart_ui::filter_label(&smart.smart_filters[0]), "Path Blur", "in the title of its Blending Options");
    let h = harness(s);
    let drawn = ["Blur Gallery", "Iris Blur", "Path Blur"].map(|name| row_drawn(&h, name));
    assert_eq!(drawn, [true, true, false]);
}
