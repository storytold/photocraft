//! #29914: a Field Blur smart filter's row in the Layers panel reads "Blur Gallery", as in the reference.
//! Blending Options uses "Field Blur", and double-clicking the row opens the recorded command.

use photocraft_doc::SmartFilter;
use serde_json::json;

use crate::PhotocraftApp;

/// The stored smart filter after applying `command` to a smart object.
fn smart_filter(command: &str) -> SmartFilter {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run(command, json!({})).unwrap();
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let photocraft_doc::LayerContent::Smart(sm) = &layer.content else { panic!("a smart object") };
    sm.smart_filters.last().expect("the smart filter").clone()
}

#[test]
fn a_field_blur_row_reads_blur_gallery_and_keeps_its_command() {
    let filter = smart_filter("filter.blurGallery.fieldBlur");
    assert_eq!(crate::smart_ui::row_label(&filter), "Blur Gallery");
    assert_eq!(crate::smart_ui::filter_label(&filter), "Field Blur", "in the title of its Blending Options");
    assert_eq!(filter.command, "filter.blurGallery.fieldBlur");
}

#[test]
fn the_other_blur_gallery_rows_keep_their_names() {
    assert_eq!(crate::smart_ui::row_label(&smart_filter("filter.blurGallery.irisBlur")), "Iris Blur");
}
