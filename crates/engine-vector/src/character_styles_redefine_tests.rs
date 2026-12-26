//! #27586: Redefine stores the text's basic formatting in the character style, also what the text does not override.

use photocraft_doc::text::CharStyle;
use photocraft_doc::text_styles::StyleAttrs;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::Session;

/// A type layer that uses a character style which sets only a colour.
fn session() -> (Session, u64, u32) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 200, "background": "transparent"})).unwrap();
    let layer = s.execute("type.create", json!({"x": 10, "y": 80, "text": "Hello world", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    let style = s.execute("type.characterStyle.new", json!({"attrs": {"color": "#c80000"}, "fromSelection": false})).unwrap()["id"].as_u64().unwrap();
    s.execute("type.characterStyle.apply", json!({"id": style, "layer": layer})).unwrap();
    (s, layer, style as u32)
}

fn runs(s: &Session, layer: u64) -> Vec<CharStyle> {
    match &s.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.char_runs().into_iter().map(|r| r.style).collect(),
        other => panic!("not type: {other:?}"),
    }
}

fn attrs(s: &Session, style: u32) -> StyleAttrs {
    s.active().unwrap().doc.text_styles.char_style(style).unwrap().attrs.clone()
}

fn overridden(s: &mut Session, layer: u64) -> Value {
    s.execute("type.characterStyle.list", json!({"layer": layer})).unwrap()["current"]["characterOverride"].clone()
}

#[test]
fn redefine_stores_the_basic_formatting_the_text_does_not_override() {
    let (mut s, layer, style) = session();
    assert_eq!(attrs(&s, style).len(), 1, "the style sets a colour alone");
    s.execute("type.setStyle", json!({"layer": layer, "size": 30, "fauxBold": true})).unwrap();
    assert_eq!(overridden(&mut s, layer), true);
    let before = runs(&s, layer);
    s.execute("type.characterStyle.redefine", json!({"layer": layer})).unwrap();

    let now = attrs(&s, style);
    let text = serde_json::to_value(&before[0]).unwrap();
    for key in ["font_family", "font_style", "size_pt", "kerning", "tracking", "color"] {
        assert_eq!(now.get(key), Some(&text[key]), "{key}");
    }
    assert_eq!(now.get("leading_pt"), Some(&Value::Null), "automatic leading is stored as automatic");
    assert_eq!(now.get("faux_bold"), Some(&json!(true)), "an override outside the basic attributes");
    for key in ["horizontal_scale", "baseline_shift_pt", "language", "underline"] {
        assert!(!now.contains_key(key), "{key} was not overridden");
    }
    assert_eq!(runs(&s, layer), before, "the text looks the same");
    assert_eq!(overridden(&mut s, layer), false);
}

/// What the text took from its paragraph style becomes the character style's own, a fixed leading as well.
#[test]
fn a_redefined_style_brings_the_formatting_to_other_text() {
    let (mut s, layer, style) = session();
    let paragraph = json!({"attrs": {"size_pt": 24.0, "leading_pt": 40.0, "tracking": 50.0}, "fromSelection": false});
    let paragraph = s.execute("type.paragraphStyle.new", paragraph).unwrap()["id"].clone();
    s.execute("type.paragraphStyle.apply", json!({"id": paragraph, "layer": layer})).unwrap();
    s.execute("type.setStyle", json!({"layer": layer, "italic": true})).unwrap();
    let source = runs(&s, layer);
    s.execute("type.characterStyle.redefine", json!({"layer": layer})).unwrap();
    assert_eq!(runs(&s, layer), source, "the text looks the same");

    let other = s.execute("type.create", json!({"x": 10, "y": 160, "text": "Other", "size": 9})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.characterStyle.apply", json!({"id": style, "layer": other, "clearOverrides": true})).unwrap();
    let got = &runs(&s, other)[0];
    assert_eq!((got.size_pt, got.leading_pt, got.tracking, got.italic), (24.0, Some(40.0), 50.0, true));
    assert_eq!(got.color, source[0].color);
}

#[test]
fn redefine_without_overrides_leaves_the_style_as_it_was() {
    let (mut s, layer, style) = session();
    s.execute("type.characterStyle.apply", json!({"id": style, "layer": layer, "clearOverrides": true})).unwrap();
    assert_eq!(overridden(&mut s, layer), false);
    let before = (attrs(&s, style), runs(&s, layer));
    s.execute("type.characterStyle.redefine", json!({"layer": layer})).unwrap();
    assert_eq!((attrs(&s, style), runs(&s, layer)), before);
}

/// The text differs from the other style, but overrides nothing of its own.
#[test]
fn redefining_another_style_from_text_without_overrides_stores_the_difference_alone() {
    let (mut s, layer, _) = session();
    let other = s.execute("type.characterStyle.new", json!({"attrs": {"color": "#0000c8"}, "fromSelection": false})).unwrap()["id"].as_u64().unwrap() as u32;
    assert_eq!(overridden(&mut s, layer), false);
    let color = runs(&s, layer)[0].color;
    s.execute("type.characterStyle.redefine", json!({"id": other, "layer": layer})).unwrap();
    assert_eq!(Value::Object(attrs(&s, other)), json!({"color": color}));
}

/// Other text that uses the style would take on what the first run got from its paragraph.
#[test]
fn redefine_over_differently_formatted_runs_stores_the_overrides_alone() {
    let (mut s, layer, style) = session();
    s.execute("type.setStyle", json!({"layer": layer, "range": [0, 5], "fauxBold": true})).unwrap();
    s.execute("type.setStyle", json!({"layer": layer, "range": [5, 11], "size": 30})).unwrap();
    s.execute("type.characterStyle.redefine", json!({"layer": layer})).unwrap();
    let now = attrs(&s, style);
    assert_eq!(now.get("faux_bold"), Some(&json!(true)));
    assert!(!now.contains_key("tracking") && !now.contains_key("leading_pt"), "{now:?}");

    s.execute("type.characterStyle.redefine", json!({"layer": layer, "range": [5, 11]})).unwrap();
    let now = attrs(&s, style);
    assert!(now.contains_key("tracking") && now.contains_key("leading_pt"), "an evenly formatted range: {now:?}");
}

#[test]
fn redefining_another_style_the_text_already_matches_leaves_it_as_it_was() {
    let (mut s, layer, _) = session();
    let other = s.execute("type.characterStyle.new", json!({"attrs": {"color": "#0000c8"}, "fromSelection": false})).unwrap()["id"].as_u64().unwrap() as u32;
    s.execute("type.setStyle", json!({"layer": layer, "color": "#0000c8"})).unwrap();
    assert_eq!(overridden(&mut s, layer), true);
    let before = attrs(&s, other);
    s.execute("type.characterStyle.redefine", json!({"id": other, "layer": layer})).unwrap();
    assert_eq!(attrs(&s, other), before);
}

/// The first paragraph takes its size from its paragraph style. The second must not get it from the character style.
#[test]
fn redefine_keeps_the_size_of_a_second_paragraph() {
    let (mut s, _, style) = session();
    let layer = s.execute("type.create", json!({"x": 10, "y": 120, "text": "One\nTwo", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.characterStyle.apply", json!({"id": style, "layer": layer, "clearOverrides": true})).unwrap();
    let paragraph = s.execute("type.paragraphStyle.new", json!({"attrs": {"size_pt": 24.0}, "fromSelection": false})).unwrap()["id"].clone();
    s.execute("type.paragraphStyle.apply", json!({"id": paragraph, "layer": layer, "range": [0, 1]})).unwrap();
    let sizes = |s: &Session| runs(s, layer).iter().map(|r| r.size_pt).collect::<Vec<_>>();
    let before = sizes(&s);
    assert_ne!(before.first(), before.last());
    // Without overrides, then with one that both paragraphs share.
    for faux_bold in [false, true] {
        s.execute("type.setStyle", json!({"layer": layer, "fauxBold": faux_bold})).unwrap();
        assert_eq!(overridden(&mut s, layer), faux_bold);
        s.execute("type.characterStyle.redefine", json!({"layer": layer})).unwrap();
        assert_eq!(sizes(&s), before);
    }
}

#[test]
fn redefining_a_paragraph_style_still_stores_the_overrides_alone() {
    let (mut s, layer, _) = session();
    s.execute("type.characterStyle.apply", json!({"id": 0, "layer": layer, "clearOverrides": true})).unwrap();
    let id = s.execute("type.paragraphStyle.new", json!({"attrs": {"size_pt": 24.0}, "fromSelection": false})).unwrap()["id"].as_u64().unwrap() as u32;
    s.execute("type.paragraphStyle.apply", json!({"id": id, "layer": layer, "clearOverrides": true})).unwrap();
    s.execute("type.setStyle", json!({"layer": layer, "tracking": 80})).unwrap();
    s.execute("type.paragraphStyle.redefine", json!({"layer": layer})).unwrap();
    let style = s.active().unwrap().doc.text_styles.para_style(id).unwrap().clone();
    assert_eq!(Value::Object(style.char_attrs), json!({"size_pt": 24.0, "tracking": 80.0}));
}

#[test]
fn redefine_without_a_style_in_use_changes_nothing() {
    let (mut s, layer, style) = session();
    s.execute("type.characterStyle.apply", json!({"id": 0, "layer": layer})).unwrap();
    let before = (attrs(&s, style), runs(&s, layer));
    assert!(s.execute("type.characterStyle.redefine", json!({"layer": layer})).is_err());
    assert_eq!((attrs(&s, style), runs(&s, layer)), before);
}
