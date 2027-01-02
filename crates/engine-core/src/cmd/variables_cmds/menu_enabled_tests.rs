//! #26708: Image > Variables follows the document, even with the Background selected.

use serde_json::json;

#[test]
fn variables_follow_the_layers_and_definitions_in_the_document() {
    let mut s = crate::session();
    let enabled = |s: &crate::Session| (s.is_enabled("image.variables.define"), s.is_enabled("image.variables.dataSets"));
    assert_eq!(enabled(&s), (false, false));
    s.execute("file.new", json!({"width": 4, "height": 4, "background": "white"})).unwrap();
    let background = s.active().unwrap().doc.background().unwrap().id;
    assert_eq!(enabled(&s), (false, false), "Background alone");

    s.execute("layer.new.layer", json!({})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    assert_eq!(s.active().unwrap().active_layer, Some(background));
    assert_eq!(enabled(&s), (true, false), "a layer but no definitions");
    s.execute("image.variables.define", json!({"defs": [{"name": "show", "layer": layer.0, "type": "visibility"}]})).unwrap();
    assert_eq!(enabled(&s), (true, true));
    s.execute("image.variables.dataSets", json!({"dataSets": [{"name": "Example"}]})).unwrap();
    s.execute("image.variables.define", json!({"defs": []})).unwrap();
    assert_eq!(enabled(&s), (true, false), "a retained data set is not a definition");
}
