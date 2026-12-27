//! #31558: applying, clearing, changing and redefining a named paragraph style have the reference application's names in
//! History.

use photocraft_doc::text::TextAlign;
use photocraft_doc::{LayerContent, LayerId, TextLayer, TextStyles};
use serde_json::{Value, json};

use crate::Session;

/// A selected type layer with two paragraphs in the style "Body" (20 pt, centred).
fn styled() -> (Session, u64, Value) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    let layer = s.execute("type.create", json!({"x": 10, "y": 50, "text": "One two\nThree", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    let attrs = json!({"size": 20, "align": "center"});
    let style = s.execute("type.paragraphStyle.new", json!({"name": "Body", "attrs": attrs, "fromSelection": false})).unwrap()["id"].clone();
    let apply = json!({"id": style, "clearOverrides": true});
    assert_eq!(names(&mut s, "type.paragraphStyle.apply", apply), ["Apply named Paragraph Style"]);
    (s, layer, style)
}

/// Runs `cmd` and returns the names of the states it added.
fn names(s: &mut Session, cmd: &str, p: Value) -> Vec<String> {
    let before = s.active().unwrap().history.entries().len();
    s.execute(cmd, p).unwrap_or_else(|e| panic!("{cmd}: {e}"));
    s.active().unwrap().history.entries()[before..].to_vec()
}

fn look(s: &Session, layer: u64) -> (TextLayer, TextStyles) {
    let doc = &s.active().unwrap().doc;
    let LayerContent::Text(t) = &doc.layer(LayerId(layer)).unwrap().content else { panic!("a type layer") };
    (t.clone(), doc.text_styles.clone())
}

#[test]
fn clearing_and_changing_a_named_style_have_their_names() {
    let (mut s, layer, style) = styled();
    s.execute("type.setStyle", json!({"italic": true})).unwrap();
    assert_eq!(names(&mut s, "type.paragraphStyle.clearOverride", json!({})), ["Clear Paragraph Overrides"]);
    assert_eq!(names(&mut s, "type.paragraphStyle.set", json!({"id": style, "attrs": {"size": 30}})), ["Modify named Paragraph Style"]);

    // Not measured: a paragraph in Basic Paragraph among the cleared ones, a text edit, and a style of another layer.
    s.execute("type.paragraphStyle.apply", json!({"id": 0, "layer": layer, "range": [8, 13]})).unwrap();
    assert_eq!(names(&mut s, "type.paragraphStyle.clearOverride", json!({})), ["Clear Override"]);
    assert_eq!(names(&mut s, "type.paragraphStyle.clearOverride", json!({"layer": layer, "range": [0, 3]})), ["Clear Paragraph Overrides"]);
    let edit = json!({"layer": layer, "range": [0, 3], "coalesce": "type-1"});
    assert_eq!(names(&mut s, "type.paragraphStyle.clearOverride", edit), ["Clear Override"]);
    s.execute("type.create", json!({"x": 10, "y": 90, "text": "Second"})).unwrap();
    assert_eq!(names(&mut s, "type.paragraphStyle.set", json!({"id": style, "attrs": {"size": 40}})), ["Style Options"]);
    // Nor several layers at once.
    s.execute("layer.select", json!({"layer": layer, "mode": "add"})).unwrap();
    assert_eq!(names(&mut s, "type.paragraphStyle.apply", json!({"id": style})), ["Apply Paragraph Style"]);
}

#[test]
fn redefine_clears_the_overrides_and_then_modifies_the_style() {
    let (mut s, layer, style) = styled();
    let clean = look(&s, layer);
    // Without an override that the style takes, Redefine stays one state: the italic is past the text it samples.
    s.execute("type.setStyle", json!({"layer": layer, "range": [4, 7], "italic": true})).unwrap();
    assert_eq!(names(&mut s, "type.paragraphStyle.redefine", json!({"id": style})), ["Redefine Paragraph Style"]);
    s.execute("type.setStyle", json!({"align": "right"})).unwrap();
    let before = look(&s, layer);

    // A script's coalesce key keeps the one state from before #31558: the result to compare with.
    assert_eq!(names(&mut s, "type.paragraphStyle.redefine", json!({"id": style, "coalesce": "k"})), ["Redefine Paragraph Style"]);
    let one_state = look(&s, layer);
    assert!(s.undo());

    assert_eq!(names(&mut s, "type.paragraphStyle.redefine", json!({"id": style})), ["Clear Paragraph Overrides", "Modify named Paragraph Style"]);
    assert_eq!(look(&s, layer), one_state);
    assert_eq!(one_state.0.paragraph_runs()[0].style.align, TextAlign::Right);
    assert_ne!(one_state.1, before.1, "the style took the alignment");
    assert!(s.undo());
    let between = look(&s, layer);
    assert_eq!((between.0.char_runs(), between.0.paragraph_runs(), &between.1), (clean.0.char_runs(), clean.0.paragraph_runs(), &before.1));
    assert!(s.undo());
    assert_eq!(look(&s, layer), before);
}

/// The first state only clears: the sampled run goes on into the second paragraph, which is in a style that looks the same.
#[test]
fn clearing_for_redefine_leaves_the_other_paragraphs_style() {
    let (mut s, layer, style) = styled();
    let twin = json!({"name": "Twin", "attrs": {"size": 20, "align": "center"}, "fromSelection": false});
    let twin = s.execute("type.paragraphStyle.new", twin).unwrap()["id"].clone();
    s.execute("type.paragraphStyle.apply", json!({"id": twin, "layer": layer, "range": [8, 13]})).unwrap();
    s.execute("type.setStyle", json!({"align": "right"})).unwrap();
    let styles = |s: &Session| look(s, layer).0.paragraph_runs().iter().map(|run| json!(run.style.style_sheet)).collect::<Vec<_>>();
    assert_eq!(names(&mut s, "type.paragraphStyle.redefine", json!({"id": style})), ["Clear Paragraph Overrides", "Modify named Paragraph Style"]);
    assert!(styles(&s).iter().all(|id| *id == style), "both paragraphs are in the redefined style");
    assert!(s.undo());
    assert_eq!(styles(&s), [style, twin]);
}

/// The sampled run goes past the requested range into the second paragraph: its alignment override is not the request's
/// to clear, in the first state or in the last.
#[test]
fn clearing_for_redefine_keeps_the_overrides_outside_the_range() {
    let (mut s, layer, style) = styled();
    s.execute("type.setStyle", json!({"layer": layer, "range": [0, 3], "align": "right"})).unwrap();
    s.execute("type.setStyle", json!({"layer": layer, "range": [8, 13], "align": "left"})).unwrap();
    let aligns = |s: &Session| look(s, layer).0.paragraph_runs().iter().map(|run| run.style.align).collect::<Vec<_>>();
    assert_eq!(aligns(&s), [TextAlign::Right, TextAlign::Left]);
    let redefine = json!({"id": style, "layer": layer, "range": [0, 3]});
    assert_eq!(names(&mut s, "type.paragraphStyle.redefine", redefine), ["Clear Paragraph Overrides", "Modify named Paragraph Style"]);
    let last = look(&s, layer);
    assert_eq!(aligns(&s)[1], TextAlign::Left);
    assert!(s.undo());
    assert_eq!(aligns(&s)[1], TextAlign::Left, "the second paragraph keeps its override in the state between");
    assert!(s.redo());
    assert_eq!(look(&s, layer), last);
}

/// Not measured, so Redefine stays the one state it was, also with an override that the style takes.
#[test]
fn redefine_keeps_its_name_where_it_was_not_measured() {
    for case in ["another style", "a paragraph in Basic Paragraph", "a layer that is not active"] {
        let (mut s, layer, style) = styled();
        s.execute("type.setStyle", json!({"align": "right"})).unwrap();
        let mut p = json!({"id": style, "layer": layer});
        match case {
            "another style" => {
                let other = json!({"name": "Other", "attrs": {"size": 30}, "fromSelection": false});
                p["id"] = s.execute("type.paragraphStyle.new", other).unwrap()["id"].clone();
            }
            "a paragraph in Basic Paragraph" => {
                s.execute("type.paragraphStyle.apply", json!({"id": 0, "layer": layer, "range": [8, 13]})).unwrap();
            }
            _ => {
                s.execute("type.create", json!({"x": 10, "y": 90, "text": "Second"})).unwrap();
            }
        }
        assert_eq!(names(&mut s, "type.paragraphStyle.redefine", p), ["Redefine Paragraph Style"], "{case}");
    }
}
