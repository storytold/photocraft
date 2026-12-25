//! #18524: Save and Load Default Type Styles are enabled with any open document — a type
//! layer, a pixel layer or no layer selected — and greyed with none.

use serde_json::json;

/// Both entries are enabled with any open document and greyed with none.
#[test]
fn enabled_with_any_open_document_and_greyed_with_none() {
    let mut s = crate::session();
    assert!(!s.is_enabled("type.saveDefaultTypeStyles"), "no document");
    assert!(!s.is_enabled("type.loadDefaultTypeStyles"), "no document");
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    // A pixel (background) layer active: both enabled.
    assert!(s.is_enabled("type.saveDefaultTypeStyles"), "pixel layer active");
    assert!(s.is_enabled("type.loadDefaultTypeStyles"), "pixel layer active");
    // No layer selected: both enabled.
    s.set_active_layer(None);
    assert!(s.is_enabled("type.saveDefaultTypeStyles"), "no layer selected");
    assert!(s.is_enabled("type.loadDefaultTypeStyles"), "no layer selected");
    // A type layer active: both enabled.
    s.execute("type.create", json!({"text": "Ab", "x": 40, "y": 120})).unwrap();
    assert!(s.is_enabled("type.saveDefaultTypeStyles"), "type layer active");
    assert!(s.is_enabled("type.loadDefaultTypeStyles"), "type layer active");
}
