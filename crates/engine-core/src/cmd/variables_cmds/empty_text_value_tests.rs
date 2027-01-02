use super::*;
use photocraft_doc::TextLayer;

fn setup(value: &str) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "transparent"})).unwrap();
    let badge = s.active().unwrap().doc.layers[0].id;
    let title = s.execute("type.create", json!({"x": 4, "y": 32, "size": 20, "text": "Alpha\nLine2"})).unwrap()["layer"].clone();
    s.execute("type.edit", json!({"layer": title, "runs": [{"start": 0, "end": 5, "color": "#0000FF"}]})).unwrap();
    s.execute(
        "image.variables.define",
        json!({"defs": [
            {"name": "title", "layer": title, "type": "textReplacement"},
            {"name": "show", "layer": badge.0, "type": "visibility"}
        ]}),
    )
    .unwrap();
    s.execute(
        "image.variables.dataSets",
        json!({"dataSets": [{"name": "row", "values": [
            {"variable": "title", "kind": "text", "value": value},
            {"variable": "show", "kind": "visibility", "value": false}
        ]}]}),
    )
    .unwrap();
    (s, badge)
}

fn title(doc: &Document) -> &TextLayer {
    doc.layers
        .iter()
        .find_map(|layer| match &layer.content {
            LayerContent::Text(t) => Some(t),
            _ => None,
        })
        .expect("title layer")
}

#[test]
fn empty_text_preserves_styled_pixels_and_applies_other_values_in_one_step() {
    let (mut s, badge) = setup("");
    let state = s.active().unwrap();
    let before = title(&state.doc).clone();
    assert!(before.runs.len() > 1);
    let pixels = photocraft_compose::render(&state.doc, state.doc.bounds());
    assert!(pixels.px.iter().any(|p| p[3] > 0.0));
    let steps = state.history.entries().len();
    s.execute("image.applyDataSet", json!({"name": "row"})).unwrap();
    let state = s.active().unwrap();
    let after = title(&state.doc);
    assert_eq!(after.text, before.text);
    assert_eq!(after.runs, before.runs);
    assert_eq!(after.paragraphs, before.paragraphs);
    assert_eq!(photocraft_compose::render(&state.doc, state.doc.bounds()).px, pixels.px);
    assert!(!state.doc.layer(badge).unwrap().visible);
    assert_eq!(state.history.entries().len(), steps + 1);
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layer(badge).unwrap().visible);
}

#[test]
fn empty_text_exports_the_current_title() {
    let (mut s, _) = setup("");
    let dir = tempfile::tempdir().unwrap();
    let out = s.execute("file.export.dataSetsAsFiles", json!({"dir": dir.path()})).unwrap();
    let path = out["files"][0].as_str().unwrap();
    let exported = photocraft_io::import(path, &std::fs::read(path).unwrap()).unwrap().document;
    assert_eq!(title(&exported).text, title(&s.active().unwrap().doc).text);
}

#[test]
fn whitespace_is_a_replacement() {
    for value in ["   ", "\n"] {
        let (mut s, _) = setup(value);
        s.execute("image.applyDataSet", json!({"name": "row"})).unwrap();
        assert_eq!(title(&s.active().unwrap().doc).text, value);
    }
}
