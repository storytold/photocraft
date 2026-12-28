//! #17817: Tool Presets › Convert to Brush Preset turns a Brush tool preset into a brush preset of the same name at the
//! end of the brush presets, with its brush and stored colour, and keeps the tool preset.

use serde_json::{Value, json};

use crate::Session;
use crate::presets::PresetsExt;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s
}

fn convert(s: &mut Session, preset: &str) -> crate::Result<Value> {
    s.execute("tool.presets.convert", json!({ "preset": preset }))
}

fn last_brush_preset(s: &Session) -> photocraft_paint::BrushPreset {
    s.tools.presets.last().expect("the brush presets are not empty").clone()
}

fn brush_preset_names(s: &Session) -> Vec<String> {
    s.tools.presets.iter().map(|p| p.name.clone()).collect()
}

#[test]
fn a_brush_preset_with_colour_converts_and_leaves_the_session_alone() {
    let mut s = session();
    s.tools.brush.size = 37.0;
    s.tools.brush.hardness = 0.4;
    s.tools.foreground = [0.2, 0.4, 0.6, 1.0];
    s.execute("tool.presets.new", json!({"name": "Soft Blue", "tool": "brush", "includeColor": true})).unwrap();
    // The session moves on from what the preset stored.
    s.tools.brush.size = 5.0;
    s.tools.brush.hardness = 1.0;
    s.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    s.tools.current_preset = Some("Hard Round".into());
    let tool_presets = s.presets().tool_presets.clone();
    let brush = (*s.tools.brush).clone();
    let count = s.tools.presets.len();

    let r = convert(&mut s, "Soft Blue").unwrap();

    assert_eq!(s.tools.presets.len(), count + 1, "one brush preset is added: {r}");
    let added = last_brush_preset(&s);
    assert_eq!(added.name, "Soft Blue", "the brush preset takes the tool preset's name, at the end: {r}");
    assert_eq!(r["name"], json!(added.name), "the reply names the new brush preset");
    assert_eq!(added.brush.size, 37.0, "the stored brush's size, not the current one");
    assert_eq!(added.brush.hardness, 0.4, "the stored brush's hardness, not the current one");
    assert_eq!(added.brush.color, [0.2, 0.4, 0.6, 1.0], "the stored colour becomes the brush preset's colour");
    assert!(added.captures.color, "picking the brush preset brings the colour, as the tool preset did");
    assert!(!added.builtin, "a converted preset is the user's own");
    assert_eq!(s.presets().tool_presets, tool_presets, "the tool presets stay as they were");
    assert_eq!(*s.tools.brush, brush, "the current brush is not changed");
    assert_eq!(s.tools.foreground, [1.0, 0.0, 0.0, 1.0], "the foreground is not changed");
    assert_eq!(s.tools.current_preset.as_deref(), Some("Hard Round"), "the current brush preset is not changed");
}

#[test]
fn a_brush_preset_without_colour_does_not_capture_the_colour() {
    let mut s = session();
    s.execute("tool.presets.new", json!({"name": "Plain", "tool": "brush"})).unwrap();
    convert(&mut s, "Plain").unwrap();
    let added = last_brush_preset(&s);
    assert_eq!(added.name, "Plain");
    assert!(!added.captures.color, "with no stored colour, picking the brush preset keeps the foreground");
}

#[test]
fn a_partial_stored_brush_is_laid_over_the_current_brush() {
    let mut s = session();
    s.tools.brush.spacing = 0.4;
    s.tools.brush.angle = 25.0;
    s.execute("tool.presets.new", json!({"name": "Big Soft", "tool": "brush", "options": {"brush": {"size": 80.0, "hardness": 0.0}}})).unwrap();
    convert(&mut s, "Big Soft").unwrap();
    let added = last_brush_preset(&s);
    assert_eq!(added.brush.size, 80.0, "the stored size is used");
    assert_eq!(added.brush.hardness, 0.0, "the stored hardness is used");
    assert_eq!(added.brush.spacing, s.tools.brush.spacing, "what the preset did not store comes from the current brush");
    assert_eq!(added.brush.angle, s.tools.brush.angle, "what the preset did not store comes from the current brush");
}

#[test]
fn a_taken_name_is_numbered_and_the_earlier_presets_stay() {
    let mut s = session();
    s.execute("tool.presets.new", json!({"name": "Dry Ink", "tool": "Brush"})).unwrap();
    // A brush preset of the same name in another case: the brush library finds presets by name ignoring case.
    let taken = photocraft_paint::BrushPreset {
        name: "dry ink".into(),
        brush: photocraft_paint::BrushSettings::default(),
        builtin: false,
        group: String::new(),
        folder: Vec::new(),
        captures: Default::default(),
    };
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(taken);
    let before: Vec<_> = s.tools.presets.iter().cloned().collect();

    let first = convert(&mut s, "Dry Ink").unwrap();
    let second = convert(&mut s, "Dry Ink").unwrap();

    let first = first["name"].as_str().unwrap().to_string();
    let second = second["name"].as_str().unwrap().to_string();
    assert!(first.starts_with("Dry Ink ") && second.starts_with("Dry Ink "), "both are numbered after the name: {first:?}, {second:?}");
    assert_ne!(first.to_ascii_lowercase(), second.to_ascii_lowercase(), "each run gives a name of its own");
    let names = brush_preset_names(&s);
    assert_eq!(names[names.len() - 2..], [first, second], "the new presets are last, in the order converted");
    assert_eq!(s.tools.presets[..before.len()], before[..], "the earlier brush presets are untouched");
}

#[test]
fn unknown_missing_and_other_tools_presets_are_refused() {
    let mut s = session();
    s.execute("tool.presets.new", json!({"name": "Rubber", "tool": "backgrounderaser"})).unwrap();
    let before = brush_preset_names(&s);
    for preset in ["No Such Preset", "Healing 30 px", "Crop Keeping Pixels", "Rubber"] {
        assert!(convert(&mut s, preset).is_err(), "{preset:?} does not convert");
        assert_eq!(brush_preset_names(&s), before, "a refused {preset:?} adds no brush preset");
    }
    assert!(s.execute("tool.presets.convert", json!({})).is_err(), "the preset is required");
    assert_eq!(brush_preset_names(&s), before, "a refused call adds no brush preset");
}

#[test]
fn converting_a_duplicate_uses_the_requested_occurrence() {
    let mut s = session();
    s.execute("tool.presets.new", json!({"name": "Ink", "tool": "brush", "options": {"brush": {"size": 20.0}}})).unwrap();
    let mut duplicate = s.presets().tool_presets.iter().find(|p| p.name == "Ink").unwrap().clone();
    duplicate.options["brush"]["size"] = json!(80.0);
    s.presets_mut().tool_presets.push(duplicate);
    s.execute("tool.presets.convert", json!({"preset": "Ink", "occurrence": 1})).unwrap();
    assert_eq!(last_brush_preset(&s).brush.size, 80.0);
    convert(&mut s, "Ink").unwrap();
    assert_eq!(last_brush_preset(&s).brush.size, 20.0);
}
