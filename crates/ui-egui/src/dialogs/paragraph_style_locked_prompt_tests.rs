use egui::{Key, Modifiers};
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::character_style_options_dialog_tests::{SETTLE, Window, call, click, has, is_open, key, pointer, row, set, state, window};

const QUESTION: &str = "Some type layers that use this style, or their groups, are locked. Unlock them and continue?";

fn locked(h: &Window, layer: u64) -> bool {
    h.state().session.active().unwrap().doc.effective_locks(LayerId(layer)).all
}

/// The styles panel with its style's only type layer locked and another layer active.
fn with_locked_layer() -> (Window, u64, u32) {
    let (mut h, layer, style) = window(true);
    let app = h.state_mut();
    app.run("layer.select", json!({"layer": layer, "mode": "replace"})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    h.run_steps(SETTLE);
    assert!(locked(&h, layer));
    (h, layer, style)
}

fn double_click(h: &mut Window) {
    let at = row(h, "Strong");
    pointer(h, at, Modifiers::NONE, 2);
}

#[test]
fn the_options_ask_before_they_open_and_only_ok_unlocks() {
    let (mut h, layer, _) = with_locked_layer();
    let before = state(&h, layer);
    for no in ["No", "Escape"] {
        double_click(&mut h);
        assert!(has(&h, QUESTION) && !is_open(&h), "{no}");
        if no == "No" {
            click(&mut h, "No")
        } else {
            key(&mut h, Key::Escape)
        }
        assert!(!has(&h, QUESTION) && !is_open(&h), "{no}");
        assert!(state(&h, layer) == before && locked(&h, layer), "{no}");
    }
    for ok in [false, true] {
        double_click(&mut h);
        click(&mut h, "Yes");
        assert!(is_open(&h));
        set(&mut h, "attrs", json!({"size_pt": 40.0})).unwrap();
        assert!(state(&h, layer) == before && locked(&h, layer), "nothing changes before OK");
        click(&mut h, if ok { "OK" } else { "Cancel" });
        assert!(!is_open(&h));
        assert_eq!((state(&h, layer) != before, locked(&h, layer)), (ok, !ok));
    }
    assert_eq!(state(&h, layer).2, before.2 + 1, "unlocking and restyling are one step");
}

#[test]
fn automation_sees_and_answers_the_question() {
    let (mut h, layer, style) = with_locked_layer();
    // The colour picker needs the options, so it asks as well.
    let ways: [(&str, Value); 2] = [
        ("ui.menu.invoke", json!({"id": "window.panel.paragraphStyles", "params": {"options": style}})),
        ("ui.dialog.open", json!({"kind": "colorPicker", "textStyle": {"kind": "paragraph", "id": style}})),
    ];
    for (method, params) in ways {
        let reply = call(&mut h, method, params).to_string();
        h.run_steps(SETTLE);
        assert!(has(&h, QUESTION) && !is_open(&h), "{method}: {reply}");
        let question = h.state().framework.dialogs.stack().top().unwrap().value().to_string();
        assert!(reply.contains(&format!("\"{question}\"")), "{method} replies with the question's id {question}: {reply}");
        let listed = call(&mut h, "ui.inspect", json!({}))["result"]["dialogs"].to_string();
        assert!(listed.contains(QUESTION) && listed.contains(&format!("\"{question}\"")), "{listed}");
        call(&mut h, "ui.dialog.set", json!({"dialog": "top", "field": "choice", "value": "yes"}));
        call(&mut h, "ui.dialog.confirm", json!({"dialog": "top"}));
        h.run_steps(SETTLE);
        assert!(is_open(&h) && locked(&h, layer), "{method}");
        click(&mut h, "Cancel");
    }
}
