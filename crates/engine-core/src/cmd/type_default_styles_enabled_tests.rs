//! #18524: Save and Load Default Type Styles are enabled with any open document — a type
//! layer, a pixel layer or no layer selected — and greyed with none; without a type layer
//! active both are no-ops: no layer changes and no History state.

use serde_json::json;

use photocraft_doc::text::CharStyle;
use photocraft_doc::{LayerContent, LayerId};

use crate::Session;

/// A document with a type layer active and its id.
fn type_layer_active() -> (Session, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    let layer = s.execute("type.create", json!({"text": "Ab", "x": 40, "y": 120})).unwrap()["layer"].as_u64().unwrap();
    (s, layer)
}

/// A document with a type layer present but a pixel layer active; the type layer's id.
fn pixel_layer_active() -> (Session, u64) {
    let (mut s, text) = type_layer_active();
    s.execute("layer.new.layer", json!({})).unwrap();
    (s, text)
}

fn history_len(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

fn char_style(s: &Session, id: u64) -> CharStyle {
    match &s.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
        LayerContent::Text(t) => t.char_runs().first().unwrap().style.clone(),
        c => panic!("not a type layer: {}", c.kind_name()),
    }
}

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

/// Without a type layer active, Save is a no-op: nothing is stored, no History state, and a
/// previously stored default is kept.
#[test]
fn save_is_a_no_op_without_a_type_layer() {
    let (mut s, text) = pixel_layer_active();
    let before = history_len(&s);
    let r = s.execute("type.saveDefaultTypeStyles", json!({})).unwrap();
    assert_eq!(r["saved"], false, "{r}");
    assert!(s.type_defaults.is_none(), "nothing is stored");
    assert_eq!(history_len(&s), before, "no History state");
    // The same with no layer selected.
    s.set_active_layer(None);
    let r = s.execute("type.saveDefaultTypeStyles", json!({})).unwrap();
    assert_eq!(r["saved"], false, "{r}");
    assert!(s.type_defaults.is_none());
    assert_eq!(history_len(&s), before);
    // A save with a type layer active stores its styles; a later no-op keeps them.
    s.execute("layer.select", json!({"layer": text})).unwrap();
    s.execute("type.saveDefaultTypeStyles", json!({})).unwrap();
    assert!(s.type_defaults.is_some(), "saved from the type layer");
    let saved = s.type_defaults.clone().unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let before = history_len(&s);
    let r = s.execute("type.saveDefaultTypeStyles", json!({})).unwrap();
    assert_eq!(r["saved"], false, "{r}");
    assert_eq!(s.type_defaults.clone().unwrap(), saved, "the no-op keeps the stored default");
    assert_eq!(history_len(&s), before, "no History state");
}

/// Without a type layer active, Load is a no-op: no layer changes and no History state; with
/// a type layer active it still applies the stored defaults, and without stored defaults it
/// still errors.
#[test]
fn load_is_a_no_op_without_a_type_layer() {
    let (mut s, text) = pixel_layer_active();
    // Store defaults first, so the no-op is about the layer, not missing defaults.
    s.execute("layer.select", json!({"layer": text})).unwrap();
    s.execute("type.saveDefaultTypeStyles", json!({})).unwrap();
    assert!(s.type_defaults.is_some());
    // A pixel layer active: a no-op.
    s.execute("layer.new.layer", json!({})).unwrap();
    let before = history_len(&s);
    let style = char_style(&s, text);
    let r = s.execute("type.loadDefaultTypeStyles", json!({})).unwrap();
    assert_eq!(r["loaded"], false, "{r}");
    assert_eq!(history_len(&s), before, "no History state");
    assert_eq!(char_style(&s, text), style, "no layer changes");
    // The same with no layer selected.
    s.set_active_layer(None);
    let r = s.execute("type.loadDefaultTypeStyles", json!({})).unwrap();
    assert_eq!(r["loaded"], false, "{r}");
    assert_eq!(history_len(&s), before, "no History state");
    assert_eq!(char_style(&s, text), style, "no layer changes");
    // With a type layer active, Load still applies the stored defaults (today's behaviour).
    s.execute("layer.select", json!({"layer": text})).unwrap();
    s.execute("type.setStyle", json!({"size": 71})).unwrap();
    assert_ne!(char_style(&s, text).size_pt, style.size_pt, "changed before the load");
    s.execute("type.loadDefaultTypeStyles", json!({})).unwrap();
    assert_eq!(char_style(&s, text), style, "the stored default is applied");
    // With a type layer active but nothing stored, Load is still an error, as today.
    let (mut fresh, _) = type_layer_active();
    assert!(fresh.type_defaults.is_none());
    assert!(fresh.execute("type.loadDefaultTypeStyles", json!({})).is_err(), "no stored defaults");
}

/// Load still reaches every type layer it reached before: a type layer selected next to an
/// active pixel layer, and a type layer named with `layer`, both get the stored defaults.
#[test]
fn load_still_applies_to_selected_and_named_type_layers() {
    let (mut s, text) = pixel_layer_active();
    s.execute("layer.select", json!({"layer": text})).unwrap();
    s.execute("type.saveDefaultTypeStyles", json!({})).unwrap();
    let style = char_style(&s, text);
    s.execute("type.setStyle", json!({"size": 71})).unwrap();
    let pixel = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    // The type layer selected too, the pixel layer active.
    s.execute("layer.select", json!({"layer": text})).unwrap();
    s.execute("layer.select", json!({"layer": pixel, "mode": "add"})).unwrap();
    assert_eq!(s.active().unwrap().active_layer, Some(LayerId(pixel)));
    assert_ne!(char_style(&s, text), style, "changed before the load");
    s.execute("type.loadDefaultTypeStyles", json!({})).unwrap();
    assert_eq!(char_style(&s, text), style, "the selected type layer gets the defaults");
    // Only the pixel layer selected, the type layer named explicitly.
    s.execute("layer.select", json!({"layer": text})).unwrap();
    s.execute("type.setStyle", json!({"size": 71})).unwrap();
    s.execute("layer.select", json!({"layer": pixel})).unwrap();
    s.execute("type.loadDefaultTypeStyles", json!({"layer": text})).unwrap();
    assert_eq!(char_style(&s, text), style, "the named type layer gets the defaults");
}
