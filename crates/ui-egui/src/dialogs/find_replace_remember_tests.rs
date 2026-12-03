//! Find and Replace Text remembers Find What and Change To across openings (#18271).

use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;

use super::params;

const COMMAND: &str = "edit.findAndReplaceText";

fn app_with_type() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("type.create", json!({"text": "hello", "x": 8.0, "y": 24.0})).unwrap();
    app
}

#[test]
fn find_and_replace_text_params_are_remembered() {
    let mut app = app_with_type();
    let spec = photocraft_engine::commands::find(COMMAND).expect("command is registered");
    let rows = params(&mut app, COMMAND, spec.params);
    let find = rows.iter().find(|p| p.key == "find").expect("Find What");
    let replace = rows.iter().find(|p| p.key == "replace").expect("Change To");
    assert!(find.is_remembered(), "Find What stays across openings");
    assert!(replace.is_remembered(), "Change To stays across openings");
}

#[test]
fn other_command_text_params_stay_not_remembered() {
    let mut app = app_with_type();
    let spec = photocraft_engine::commands::find("edit.defineBrushPreset").expect("command is registered");
    let rows = params(&mut app, "edit.defineBrushPreset", spec.params);
    for row in rows.iter().filter(|p| matches!(p.kind, craft::ui::patterns::form_dialogs::ParamKind::Text { .. })) {
        assert!(!row.is_remembered(), "{} must not be remembered", row.key);
    }
}
