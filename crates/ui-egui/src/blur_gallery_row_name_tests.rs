//! #29914: a Field Blur smart filter's row in the Layers panel reads "Blur Gallery", as in the reference; the other
//! Blur Gallery filters keep their names, and the recorded command stays Field Blur, so a double-click opens it.

use serde_json::json;

use crate::PhotocraftApp;

/// A smart object with `command` applied as a smart filter, and the filter's row name.
fn row_name(command: &str) -> (String, String) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run(command, json!({})).unwrap();
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let photocraft_doc::LayerContent::Smart(sm) = &layer.content else { panic!("a smart object") };
    let filter = sm.smart_filters.last().expect("the smart filter");
    (crate::smart_ui::filter_label(filter), filter.command.clone())
}

#[test]
fn a_field_blur_row_reads_blur_gallery_and_keeps_its_command() {
    assert_eq!(row_name("filter.blurGallery.fieldBlur"), ("Blur Gallery".to_string(), "filter.blurGallery.fieldBlur".to_string()));
}

#[test]
fn the_other_blur_gallery_rows_keep_their_names() {
    assert_eq!(row_name("filter.blurGallery.irisBlur").0, "Iris Blur");
}
