//! #31170: a Gradient tool preset stores the gradient itself, and choosing the preset brings it back.

use serde_json::{Value, json};

use crate::Session;
use crate::presets::PresetsExt;

fn current(s: &mut Session) -> Value {
    s.execute("gradient.presets.list", json!({})).unwrap()["current"].clone()
}

fn choose_foreground_to_background(s: &mut Session) {
    s.execute("gradient.presets.select", json!({"applyToLayer": false, "stops": [[0, "foreground"], [1, "background"]]})).unwrap();
}

/// A blue to yellow gradient, half transparent at its end, saved as the preset "Sky"; the tool then has another one.
fn saved() -> (Session, Value) {
    let mut s = crate::session();
    let stops = json!({"applyToLayer": false, "stops": [[0, "#0000ff"], [1, "#ffff00"]], "transparency": [[0, 100], [1, 50]]});
    s.execute("gradient.presets.select", stops).unwrap();
    let gradient = current(&mut s);
    s.execute("tool.presets.new", json!({"name": "Sky", "tool": "gradient", "options": {"toolOptions": {"gradient_style": "radial"}}})).unwrap();
    choose_foreground_to_background(&mut s);
    assert_ne!(current(&mut s), gradient);
    (s, gradient)
}

#[test]
fn choosing_a_gradient_preset_brings_its_gradient_back_without_a_history_state() {
    let (mut s, gradient) = saved();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.newFillLayer.gradient", json!({})).unwrap();
    let fill = |s: &Session| {
        let d = s.active().unwrap();
        d.doc.layer(d.active_layer.unwrap()).unwrap().content.clone()
    };
    let (before, past) = (fill(&s), s.active().unwrap().history.past_len());
    s.execute("tool.presets.select", json!({"preset": "Sky"})).unwrap();
    assert_eq!(current(&mut s), gradient);
    assert_eq!(s.active().unwrap().history.past_len(), past);
    assert_eq!(fill(&s), before, "the selected gradient fill layer keeps its own gradient");
}

/// The preset holds the stops, not a name: deleting the gradient from the Gradients panel and restarting change nothing.
#[test]
fn the_gradient_survives_its_deletion_and_a_restart() {
    let mut s = crate::session();
    s.execute("gradient.presets.select", json!({"applyToLayer": false, "preset": "Green_01"})).unwrap();
    let gradient = current(&mut s);
    s.execute("tool.presets.new", json!({"name": "Green", "tool": "gradient"})).unwrap();
    s.execute("gradient.presets.edit", json!({"action": "delete", "preset": "Green_01"})).unwrap();
    choose_foreground_to_background(&mut s);
    let file = s.presets().to_saved_json(&s);

    let mut restarted = crate::session();
    restarted.load_saved_presets_json(file);
    assert!(restarted.execute("gradient.presets.select", json!({"preset": "Green_01"})).is_err());
    restarted.execute("tool.presets.select", json!({"preset": "Green"})).unwrap();
    assert_eq!(current(&mut restarted), gradient);
}

/// The built-in presets and the ones older builds saved hold no gradient; another tool's preset has none to apply.
#[test]
fn presets_without_a_gradient_of_their_own_leave_the_current_one() {
    let (mut s, _) = saved();
    let stored = s.presets().tool_presets.iter().find(|t| t.name == "Sky").unwrap().options["gradient"].clone();
    s.presets_mut().tool_presets.push(super::ToolPreset { name: "Old".into(), tool: "gradient".into(), options: json!({"toolOptions": {}}) });
    s.execute("tool.presets.new", json!({"name": "Hand", "tool": "hand", "options": {"gradient": stored}})).unwrap();
    let before = current(&mut s);
    for name in ["Radial Gradient", "Reflected Gradient", "Old", "Hand"] {
        s.execute("tool.presets.select", json!({"preset": name})).unwrap();
        assert_eq!(current(&mut s), before, "{name}");
    }
}

#[test]
fn a_damaged_gradient_is_refused_and_changes_nothing() {
    let damaged = [
        json!("blue"),
        json!({"name": "x"}),
        json!({"name": "x", "stops": []}),
        json!({"name": "x", "stops": [[0.0, {"rgb": [1e100, 0.0, 0.0]}], [1.0, "background"]]}),
        json!({"name": "x", "stops": [[0.0, {"rgb": [255.0, 0.0, 0.0]}], [1.0, "background"]]}),
        json!({"name": "x", "stops": [[0.0, "foreground"], [1.0, "background"]], "opacity": [[0.0, 1e100]]}),
    ];
    for gradient in damaged {
        let (mut s, _) = saved();
        let options = json!({"gradient": gradient, "foreground": [0.1, 0.2, 0.3]});
        s.execute("tool.presets.new", json!({"name": "Bad", "tool": "gradient", "options": options})).unwrap();
        let (before, color) = (current(&mut s), s.tools.foreground);
        assert!(s.execute("tool.presets.select", json!({"preset": "Bad"})).is_err(), "{gradient}");
        assert_eq!(current(&mut s), before, "{gradient}");
        assert_eq!(s.tools.foreground, color, "{gradient}");
    }
}
