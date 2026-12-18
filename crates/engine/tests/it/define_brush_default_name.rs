//! #14278 (Define Brush Preset runs the brush command of `photocraft-engine-paint`, so this runs here): without a
//! name, Define Brush Preset names the brush after the active document; a document still named "Untitled" or
//! "Untitled-<n>" keeps the "Sampled Brush N" numbering of #18228. `brush_default_name` is the name the dialog starts
//! from, and sending it back unchanged counts as the default.

use serde_json::{Value, json};

use photocraft_engine::Session;
use photocraft_engine::edit_menu_cmds::brush_default_name;

const DEFINE: &str = "edit.defineBrushPreset";

/// A session with one document named `name` that has a black rectangle on a layer, ready for Define Brush Preset.
fn session(name: Option<&str>) -> Session {
    let mut s = Session::new();
    let mut params = json!({"width": 40, "height": 30, "background": "#ffffff"});
    if let Some(name) = name {
        params["name"] = json!(name);
    }
    s.execute("file.new", params).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("BrushSrc", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(5, 5, 20, 15), &[0.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

/// Defines a brush with `params` and returns the name it was stored under.
fn define(s: &mut Session, params: Value) -> String {
    s.execute(DEFINE, params).unwrap();
    s.tools.current_preset.clone().expect("the new preset is the current brush")
}

#[test]
fn a_named_document_gives_its_name() {
    for name in ["BrushSrc", "Distinct"] {
        let mut s = session(Some(name));
        assert_eq!(brush_default_name(&s), name, "the dialog starts from the document's name");
        assert_eq!(define(&mut s, json!({})), name, "no name: the preset is named after the document");
    }
}

#[test]
fn an_untitled_document_keeps_the_sampled_brush_numbering() {
    for name in [None, Some("Untitled-7")] {
        let mut s = session(name);
        assert_eq!(brush_default_name(&s), "Sampled Brush 1", "{name:?}");
        assert_eq!(define(&mut s, json!({})), "Sampled Brush 1", "{name:?}");
    }
    // "Untitled-" alone or with letters is a name of its own.
    for name in ["Untitled-", "Untitled-x", "Untitled 2"] {
        assert_eq!(brush_default_name(&session(Some(name))), name, "{name}");
    }
}

#[test]
fn the_default_sent_back_unchanged_counts_as_the_default() {
    let mut s = session(None);
    let shown = brush_default_name(&s);
    assert_eq!(define(&mut s, json!({"name": shown})), "Sampled Brush 1", "OK on the prefilled name");
    assert_eq!(brush_default_name(&s), "Sampled Brush 2", "it raised the number, as the default does");
}

#[test]
fn a_typed_sampled_name_on_a_named_document_does_not_raise_the_number() {
    let mut s = session(Some("BrushSrc"));
    assert_eq!(define(&mut s, json!({"name": "Sampled Brush 1"})), "Sampled Brush 1");
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    assert_eq!(brush_default_name(&s), "Sampled Brush 2", "1 is taken by a preset, so it is skipped, not counted");
    assert_eq!(s.tools.sampled_brushes, 0, "a typed name is not a default");
}

#[test]
fn a_second_default_from_the_same_document_does_not_replace_the_first() {
    let mut s = session(Some("BrushSrc"));
    assert_eq!(define(&mut s, json!({})), "BrushSrc");
    assert_eq!(brush_default_name(&s), "BrushSrc 2", "the dialog starts from a free name");
    assert_eq!(define(&mut s, json!({})), "BrushSrc 2", "no name again: a new preset");
    let shown = brush_default_name(&s);
    assert_eq!(define(&mut s, json!({"name": shown})), "BrushSrc 3", "OK on the prefilled name: a new preset too");
    let names: Vec<&str> = s.tools.presets.iter().map(|b| b.name.as_str()).filter(|n| n.starts_with("BrushSrc")).collect();
    assert_eq!(names.len(), 3, "all three brushes are kept: {names:?}");
}

#[test]
fn a_document_name_with_spaces_does_not_replace_a_preset() {
    let mut s = session(Some("BrushSrc "));
    assert_eq!(define(&mut s, json!({"name": "BrushSrc"})), "BrushSrc");
    let shown = brush_default_name(&s);
    assert_ne!(shown.trim(), "BrushSrc", "the default is a name no preset has");
    assert_eq!(shown, shown.trim(), "the default is trimmed");
    assert_eq!(define(&mut s, json!({})), shown);
    let names: Vec<&str> = s.tools.presets.iter().map(|b| b.name.as_str()).filter(|n| n.starts_with("BrushSrc")).collect();
    assert_eq!(names.len(), 2, "both brushes are kept: {names:?}");
}

#[test]
fn a_document_named_like_the_sampled_default_does_not_raise_the_number() {
    let mut s = session(Some("Sampled Brush 1"));
    assert_eq!(define(&mut s, json!({})), "Sampled Brush 1");
    assert_eq!(s.tools.sampled_brushes, 0, "the name came from the document, not the numbering");
}
