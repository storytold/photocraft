//! #19578: Paste Text Attributes applies the copied text's character attributes to the selected
//! text without changing the characters, and leaves attributes unchanged when no attributes are
//! carried or when only a bare caret is active.

use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::Session;

fn doc_session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120})).unwrap();
    s
}

fn text_layer(s: &Session, id: u64) -> &photocraft_doc::TextLayer {
    match &s.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
        LayerContent::Text(t) => t,
        other => panic!("expected type layer, got {other:?}"),
    }
}

#[test]
fn paste_text_attributes_replaces_selection_style_without_changing_characters() {
    let mut s = doc_session();
    let id = s
        .execute(
            "type.create",
            json!({
                "text": "wrold",
                "x": 10,
                "y": 50,
                "size": 24,
                "fauxBold": false,
                "fauxItalic": false,
                "underline": false,
            }),
        )
        .unwrap()["layer"]
        .as_u64()
        .unwrap();

    // Make the text Faux Bold + larger + underlined, then paste the regular attributes back onto all chars.
    s.execute("type.setStyle", json!({"layer": id, "fauxBold": true, "size": 36, "underline": true})).unwrap();
    assert!(text_layer(&s, id).char_runs()[0].style.faux_bold);

    s.execute(
        "type.pasteTextAttributes",
        json!({
            "layer": id,
            "range": [0, 5],
            "style": {
                "size": 24,
                "fauxBold": false,
                "fauxItalic": false,
                "underline": false,
            }
        }),
    )
    .unwrap();

    let t = text_layer(&s, id);
    assert_eq!(t.text, "wrold", "characters stay unchanged");
    assert_eq!(t.char_runs().len(), 1);
    let st = &t.char_runs()[0].style;
    assert!(!st.faux_bold, "Faux Bold cleared by pasted regular attributes");
    assert!(!st.underline);
    assert!((st.size_pt - 24.0).abs() < 1e-4);
}

#[test]
fn paste_text_attributes_from_source_layer_styles_only_selected_range() {
    let mut s = doc_session();
    let src = s
        .execute(
            "type.create",
            json!({
                "text": "Source",
                "x": 10,
                "y": 40,
                "size": 40,
                "color": "#ff0000",
                "fauxItalic": true,
                "tracking": 120,
            }),
        )
        .unwrap()["layer"]
        .as_u64()
        .unwrap();
    let dst = s
        .execute(
            "type.create",
            json!({
                "text": "Hello World",
                "x": 10,
                "y": 90,
                "size": 18,
                "color": "#0000ff",
                "fauxItalic": false,
            }),
        )
        .unwrap()["layer"]
        .as_u64()
        .unwrap();

    s.execute(
        "type.pasteTextAttributes",
        json!({
            "layer": dst,
            "range": [6, 11],
            "fromLayer": src,
        }),
    )
    .unwrap();

    let t = text_layer(&s, dst);
    assert_eq!(t.text, "Hello World", "characters stay unchanged");
    let runs = t.char_runs();
    assert_eq!(runs.len(), 2, "only the selected slice changes: {runs:?}");
    assert_eq!(runs[0].len, 6);
    assert!(!runs[0].style.faux_italic);
    assert!((runs[0].style.size_pt - 18.0).abs() < 1e-4);
    assert_eq!(runs[1].len, 5);
    assert!(runs[1].style.faux_italic);
    assert!((runs[1].style.size_pt - 40.0).abs() < 1e-4);
    assert!((runs[1].style.tracking - 120.0).abs() < 1e-4);
}

#[test]
fn paste_text_attributes_without_attributes_or_with_empty_range_keeps_selection_unchanged() {
    let mut s = doc_session();
    let id = s.execute("type.create", json!({"text": "Hello", "x": 10, "y": 50, "size": 30, "fauxBold": true})).unwrap()["layer"].as_u64().unwrap();
    let before_entries = s.active().unwrap().history.entries();

    // Plain clipboard text carries no attributes: selection keeps its attributes.
    s.execute("type.pasteTextAttributes", json!({"layer": id, "range": [0, 5]})).unwrap();
    assert!(text_layer(&s, id).char_runs()[0].style.faux_bold);
    assert_eq!(s.active().unwrap().history.entries(), before_entries, "no-op leaves history alone");

    // Bare caret (empty range) keeps existing attributes unchanged.
    s.execute("type.pasteTextAttributes", json!({"layer": id, "range": [2, 2], "style": {"fauxBold": false, "size": 12}})).unwrap();
    assert!(text_layer(&s, id).char_runs()[0].style.faux_bold);
    assert!((text_layer(&s, id).char_runs()[0].style.size_pt - 30.0).abs() < 1e-4);
    assert_eq!(s.active().unwrap().history.entries(), before_entries);
}

#[test]
fn paste_text_attributes_coalesces_with_live_edit_session() {
    let mut s = doc_session();
    let id = s.execute("type.create", json!({"text": "Hello", "x": 10, "y": 50, "size": 24})).unwrap()["layer"].as_u64().unwrap();
    let before = s.active().unwrap().history.entries().len();

    s.execute("type.edit", json!({"layer": id, "replace": {"start": 5, "end": 5, "text": "!"}, "coalesce": "edit-1"})).unwrap();
    s.execute("type.pasteTextAttributes", json!({"layer": id, "range": [0, 6], "style": {"fauxBold": true}, "coalesce": "edit-1"})).unwrap();

    assert_eq!(s.active().unwrap().history.entries().len(), before + 1, "coalesces into the edit session's single history state");
    assert_eq!(text_layer(&s, id).text, "Hello!");
    assert!(text_layer(&s, id).char_runs()[0].style.faux_bold);
}

#[test]
fn paste_text_attributes_rejects_invalid_metrics_and_replaces_supplied_feature_maps() {
    let mut s = doc_session();
    let id = s
        .execute(
            "type.create",
            json!({
                "text": "Hello",
                "x": 10,
                "y": 50,
                "size": 24,
                "features": {"liga": 0, "dlig": 1},
                "variations": {"wght": 700.0}
            }),
        )
        .unwrap()["layer"]
        .as_u64()
        .unwrap();

    // Invalid metric values fail even when no other valid character property is present.
    assert!(s.execute("type.pasteTextAttributes", json!({"layer": id, "range": [0, 5], "style": {"size": "bad"}})).is_err());
    assert!(s.execute("type.pasteTextAttributes", json!({"layer": id, "range": [0, 5], "style": {"baseline": "bogus"}})).is_err());
    assert!(s.execute("type.pasteTextAttributes", json!({"layer": id, "range": [0, 5], "style": {"size": "bad"}, "metricsAsShown": true})).is_err());

    // Supplying non-empty features/variations replaces existing maps rather than merging stale entries.
    s.execute(
        "type.pasteTextAttributes",
        json!({
            "layer": id,
            "range": [0, 5],
            "style": {"features": {"smcp": 1}, "variations": {"wdth": 85.0}}
        }),
    )
    .unwrap();
    let style = &text_layer(&s, id).char_runs()[0].style;
    assert_eq!(style.features.len(), 1);
    assert_eq!(style.features[0].tag, "smcp");
    assert_eq!(style.features[0].value, 1);
    assert_eq!(style.variations.len(), 1);
    assert_eq!(style.variations[0].axis, "wdth");
    assert!((style.variations[0].value - 85.0).abs() < 1e-4);

    // Omitting features/variations preserves the target's existing maps.
    s.execute("type.pasteTextAttributes", json!({"layer": id, "range": [0, 5], "style": {"fauxBold": true}})).unwrap();
    let style = &text_layer(&s, id).char_runs()[0].style;
    assert!(style.faux_bold);
    assert_eq!(style.features.len(), 1);
    assert_eq!(style.features[0].tag, "smcp");
    assert_eq!(style.variations.len(), 1);
    assert_eq!(style.variations[0].axis, "wdth");
}
