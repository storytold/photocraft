//! #18656: the Layers panel and number keys share the master opacity History name.

use craft::behavior::IconId;
use craft::ui::canvas::OpacityDigit;
use photocraft_engine::Session;
use serde_json::json;

use crate::{PhotocraftApp, state::Tool};

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    app
}

fn assert_history(app: &PhotocraftApp, before: usize, name: &str) {
    let history = &app.session.active().unwrap().history;
    assert_eq!(history.past_len(), before + 1, "one edit adds one state");
    assert_eq!(history.entries().last().map(String::as_str), Some(name));
    assert_eq!(history.undo_label(), Some(name));
    let undo = crate::menus::base_rows(app).into_iter().find(|row| row.command.id == "edit.undo").unwrap();
    assert_eq!(undo.label, format!("Undo {name}"));
    assert_eq!(super::step_icon(name), IconId::new("layers"));
}

#[test]
fn panel_opacity_and_fill_use_their_history_names() {
    for (key, name) in [("opacity", "Master Opacity Change"), ("fill", "Fill Opacity Change")] {
        let mut app = app();
        let before = app.session.active().unwrap().history.past_len();
        let (command, params) = crate::panels::options_bar::pct_action(&json!({}), key, 40.0, None);
        app.run(&command, params).unwrap();
        assert_history(&app, before, name);
    }
}

#[test]
fn a_panel_opacity_drag_keeps_one_master_opacity_state() {
    let mut app = app();
    let before = app.session.active().unwrap().history.past_len();
    for value in [80.0, 60.0, 40.0] {
        let (command, params) = crate::panels::options_bar::pct_action(&json!({}), "opacity", value, Some("layer-opacity-slider:1".into()));
        app.run(&command, params).unwrap();
    }
    assert_history(&app, before, "Master Opacity Change");
}

#[test]
fn move_tool_number_keys_use_the_same_opacity_and_fill_names() {
    for (digit, name) in [(OpacityDigit::OpacityFive, "Master Opacity Change"), (OpacityDigit::SecondThree, "Fill Opacity Change")] {
        let mut app = app();
        let before = app.session.active().unwrap().history.past_len();
        let fired = crate::input::blend_keys::test_fired(digit.into());
        assert!(crate::input::opacity_keys::fired(&mut app, &fired));
        assert_history(&app, before, name);
    }
}
