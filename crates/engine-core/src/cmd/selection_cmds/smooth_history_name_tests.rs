//! #32010: Select › Modify › Smooth is named Smooth in the History panel.

use serde_json::{Value, json};

use crate::Session;

/// Smooths `rect` with `params`: the name of the one step that adds, and whether anything is still selected.
fn smooth(rect: Value, params: Value) -> (String, bool) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("select.rect", rect).unwrap();
    let steps = s.active().unwrap().history.entries().len();
    s.execute("select.modify.smooth", params).unwrap();
    let state = s.active().unwrap();
    let entries = state.history.entries();
    assert_eq!(entries.len(), steps + 1, "one step");
    let selected = selected(&s);
    (entries.last().unwrap().clone(), selected)
}

fn selected(s: &Session) -> bool {
    let doc = &s.active().unwrap().doc;
    doc.selection.as_ref().is_some_and(|mask| !mask.content_bounds().is_empty())
}

#[test]
fn smooth_names_its_step_smooth() {
    let rect = json!({"x": 10, "y": 10, "width": 40, "height": 40});
    for params in [json!({"radius": 4}), json!({"radius": 4, "applyAtCanvasBounds": true})] {
        assert_eq!(smooth(rect.clone(), params.clone()), ("Smooth".to_owned(), true), "{params}");
    }
}

#[test]
fn smooth_names_its_step_when_nothing_stays_selected() {
    let dot = json!({"x": 30, "y": 30, "width": 1, "height": 1});
    assert_eq!(smooth(dot, json!({"radius": 8})), ("Smooth".to_owned(), false));
}
