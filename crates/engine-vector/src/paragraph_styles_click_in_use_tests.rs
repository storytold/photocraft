//! #31485: applying the paragraph style that the text already has records no history state.

use photocraft_doc::{LayerContent, LayerId, TextLayer};
use serde_json::{Value, json};

fn text<'a>(s: &'a crate::Session, layer: &Value) -> &'a TextLayer {
    let id = LayerId(layer.as_u64().unwrap());
    let LayerContent::Text(t) = &s.active().unwrap().doc.layer(id).unwrap().content else { panic!("a type layer") };
    t
}

/// The stored paragraph style of "One", of "Two" and of the empty paragraph after them.
fn stored(s: &crate::Session, layer: &Value) -> [u32; 3] {
    let runs = text(s, layer).paragraph_runs();
    let mut at = 0;
    let start = |len: usize| {
        at += len;
        at - len
    };
    let starts: Vec<usize> = runs.iter().map(|r| r.len).map(start).collect();
    [0, 4, 8].map(|byte| {
        let run = starts.iter().rposition(|start| *start <= byte).unwrap();
        runs[run].style.style_sheet.unwrap_or(0)
    })
}

/// Applies a style and returns whether that recorded a history state, which it does exactly when the text changes.
fn apply(s: &mut crate::Session, params: &Value) -> bool {
    let before = s.active().unwrap();
    let (steps, doc) = (before.history.past_len(), before.doc.clone());
    s.execute("type.paragraphStyle.apply", params.clone()).unwrap();
    let after = s.active().unwrap();
    let recorded = after.history.past_len() - steps;
    assert_eq!(recorded, usize::from(after.doc.layers != doc.layers), "{params}");
    recorded == 1
}

#[test]
fn only_an_apply_that_changes_a_paragraph_records_a_state() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
    let other = s.execute("type.create", json!({"text": "Other", "x": 8, "y": 150})).unwrap()["layer"].clone();
    let layer = s.execute("type.create", json!({"text": "One\nTwo\n", "x": 8, "y": 25, "size": 24})).unwrap()["layer"].clone();
    let [a, b] = ["A", "B"].map(|name| {
        let style = json!({"name": name, "attrs": {"align": "center", "size": 20}});
        s.execute("type.paragraphStyle.new", style).unwrap()["id"].as_u64().unwrap() as u32
    });

    // (parameters, whether they change a paragraph, the paragraphs' styles afterwards)
    let cases = [
        (json!({"id": 0}), false, [0, 0, 0]),
        (json!({"id": a}), true, [a, a, a]),
        (json!({"id": a}), false, [a, a, a]),
        // A text edit in the second paragraph, with a selection and with a caret.
        (json!({"id": b, "range": [4, 7]}), true, [a, b, a]),
        (json!({"id": b, "range": [4, 7]}), false, [a, b, a]),
        (json!({"id": b, "range": [5, 5]}), false, [a, b, a]),
        // A caret at the end reaches the empty paragraph and the one above.
        (json!({"id": b, "range": [8, 8]}), true, [a, b, b]),
        (json!({"id": a, "range": [8, 8]}), true, [a, a, a]),
        (json!({"id": b, "range": [8, 8]}), true, [a, b, b]),
        // Only the empty paragraph differs for the whole layer.
        (json!({"id": a, "range": [4, 7]}), true, [a, a, b]),
        (json!({"id": a}), true, [a, a, a]),
    ];
    for (i, (params, changes, styles)) in cases.into_iter().enumerate() {
        assert_eq!((apply(&mut s, &params), stored(&s, &layer)), (changes, styles), "case {i}: {params}");
    }

    // One of the two selected layers differs.
    s.execute("layer.select", json!({"layer": other, "mode": "add"})).unwrap();
    assert!(apply(&mut s, &json!({"id": a})));
    assert_eq!(text(&s, &other).paragraph_runs()[0].style.style_sheet, Some(a));
    assert!(!apply(&mut s, &json!({"id": a})));

    assert!(apply(&mut s, &json!({"id": a, "clearOverrides": true, "layer": layer})));
    assert!(text(&s, &layer).char_runs().iter().all(|r| r.style.size_pt == 20.0), "the local size is removed");

    // A deleted line break leaves both styles in one paragraph: a click makes them one.
    apply(&mut s, &json!({"id": b, "layer": layer, "range": [4, 7]}));
    s.execute("type.edit", json!({"layer": layer, "replace": {"start": 3, "end": 4, "text": ""}})).unwrap();
    assert_eq!(text(&s, &layer).paragraph_runs().iter().map(|r| r.len).collect::<Vec<_>>(), [3, 4, 0]);
    assert!(apply(&mut s, &json!({"id": a, "layer": layer})));
    assert_eq!(text(&s, &layer).paragraph_runs().len(), 1);
}
