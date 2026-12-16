//! #19840: Convert All takes `remove`, which deletes the converted tool presets and only those; with no tool preset
//! to convert it stays enabled, is refused with the alert's text and changes nothing.

use serde_json::json;

use crate::Session;
use crate::presets::PresetsExt;
use crate::presets::tools::NOTHING_TO_CONVERT;

const COMMAND: &str = "tool.presets.convertAll";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s
}

fn tool_preset_names(s: &Session) -> Vec<String> {
    s.presets().tool_presets.iter().map(|t| t.name.clone()).collect()
}

/// Presets of tools that convert, between presets of tools that do not (a user Healing Brush and Background Eraser
/// preset among them, which the reference keeps); returns the names of the ones that convert.
fn mixed_presets(s: &mut Session) -> Vec<String> {
    let presets = [
        ("Mine brush", "brush", true),
        ("Mine healing", "healing", false),
        ("Mine pencil", "pencil", true),
        ("Mine background eraser", "backgroundEraser", false),
        ("Mine dodge", "dodge", true),
        ("Mine crop", "crop", false),
    ];
    let mut converting = Vec::new();
    for (name, tool, converts) in presets {
        s.execute("tool.presets.new", json!({"name": name, "tool": tool, "options": {}})).unwrap();
        if converts {
            converting.push(name.to_string());
        }
    }
    converting
}

#[test]
fn remove_deletes_exactly_the_converted_tool_presets() {
    let mut s = session();
    let converting = mixed_presets(&mut s);
    let before = tool_preset_names(&s);
    let brushes = s.tools.presets.len();

    let r = s.execute(COMMAND, json!({"remove": true})).unwrap();
    assert_eq!(s.tools.presets.len(), brushes + converting.len(), "the brush presets are made first: {r}");
    let kept: Vec<String> = before.iter().filter(|n| !converting.contains(n)).cloned().collect();
    assert_eq!(tool_preset_names(&s), kept, "only the converted tool presets are gone, the others keep their order");
    assert!(kept.iter().any(|n| n == "Mine healing") && kept.iter().any(|n| n == "Mine background eraser"), "{kept:?}");
    assert_eq!(r["removed"], json!(converting), "the reply names the deleted tool presets");
}

#[test]
fn without_remove_the_tool_presets_stay() {
    let mut s = session();
    mixed_presets(&mut s);
    let before = tool_preset_names(&s);
    for params in [json!({}), json!({"remove": false}), json!({"remove": null})] {
        let r = s.execute(COMMAND, params.clone()).unwrap();
        assert_eq!(tool_preset_names(&s), before, "{params}: the tool presets stay");
        assert_eq!(r["removed"], json!([]), "{params}: {r}");
    }
}

#[test]
fn with_nothing_to_convert_it_stays_enabled_and_is_refused_with_the_alert_text() {
    let mut s = session();
    s.execute("tool.presets.new", json!({"name": "Mine healing", "tool": "healing", "options": {}})).unwrap();
    let (tool_presets, brushes) = (s.presets().tool_presets.clone(), s.tools.presets.to_vec());
    assert!(s.is_enabled(COMMAND), "the entry stays enabled with only presets that do not convert");
    for remove in [false, true] {
        let err = s.execute(COMMAND, json!({"remove": remove})).unwrap_err().to_string();
        assert!(err.contains(NOTHING_TO_CONVERT), "remove {remove}: {err}");
        assert_eq!(s.presets().tool_presets, tool_presets, "remove {remove}: the tool presets are unchanged");
        assert_eq!(s.tools.presets.to_vec(), brushes, "remove {remove}: the brush presets are unchanged");
    }
}

#[test]
fn a_remove_that_is_not_a_bool_is_refused_before_anything_changes() {
    let mut s = session();
    mixed_presets(&mut s);
    let (before, brushes) = (tool_preset_names(&s), s.tools.presets.len());
    for bad in [json!("yes"), json!(1), json!([true])] {
        assert!(s.execute(COMMAND, json!({"remove": bad})).is_err(), "{bad}");
        assert_eq!(tool_preset_names(&s), before, "{bad}");
        assert_eq!(s.tools.presets.len(), brushes, "{bad}");
    }
}

#[test]
fn a_refused_conversion_removes_nothing() {
    let mut s = session();
    mixed_presets(&mut s);
    // A stored colour choosing the preset would refuse: Convert All refuses as a whole.
    s.execute("tool.presets.new", json!({"name": "Odd one", "tool": "brush", "options": {"foreground": "#ff0000"}})).unwrap();
    let (before, brushes) = (tool_preset_names(&s), s.tools.presets.len());
    assert!(s.execute(COMMAND, json!({"remove": true})).is_err());
    assert_eq!(tool_preset_names(&s), before, "no tool preset is deleted");
    assert_eq!(s.tools.presets.len(), brushes, "no brush preset is added");
}
