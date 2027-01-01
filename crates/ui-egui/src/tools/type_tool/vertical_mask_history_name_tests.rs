//! #29460: a Type Mask made with the Vertical Type Mask tool commits as one History state named
//! "Vertical Type Mask Tool", for point and paragraph text, whatever the text's orientation at
//! the commit and whether the user commits it or chooses another tool. A mask made with the
//! Horizontal Type Mask tool keeps "Type Mask Tool". While a mask is typed History lists no row
//! for it; cancelling adds no state.

use egui::Modifiers;
use serde_json::json;

use super::commit_tests::type_keys;
use super::{cancel, commit_with};
use crate::PhotocraftApp;
use crate::canvas::testing::{self, ToolEvent, tool_event};
use crate::panels::history::{current_key, shown_rows};
use crate::state::Tool;
use craft::ui::patterns::panels::HistoryKey;

fn new_app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.tool = tool;
    app
}

/// Opens a mask session (a click makes point text, a drag a paragraph box) and types "Mask" over
/// its placeholder.
fn type_mask(app: &mut PhotocraftApp, paragraph: bool) {
    let (from, to) = if paragraph { ((100.0, 100.0), (400.0, 300.0)) } else { ((100.0, 200.0), (100.0, 200.0)) };
    tool_event(app, ToolEvent::Down { x: from.0, y: from.1, pressure: 1.0 }, Modifiers::NONE);
    if paragraph {
        tool_event(app, ToolEvent::Move { x: to.0, y: to.1, pressure: 1.0 }, Modifiers::NONE);
    }
    tool_event(app, ToolEvent::Up { x: to.0, y: to.1 }, Modifiers::NONE);
    testing::frame(app);
    type_keys(app, "Mask");
    assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "a mask session is open");
}

/// The states the History panel lists up to the current one (no snapshot or redo rows), by name.
fn listed(app: &PhotocraftApp) -> Vec<String> {
    shown_rows(app).iter().filter(|r| matches!(r.key, HistoryKey::State(_)) && !r.redo).map(|r| r.label.as_str().to_string()).collect()
}

fn cases() -> impl Iterator<Item = (Tool, bool)> {
    [Tool::HorizontalTypeMask, Tool::VerticalTypeMask].into_iter().flat_map(|tool| [false, true].map(|paragraph| (tool, paragraph)))
}

#[test]
fn a_committed_mask_names_tool_vertical_or_type_mask_tool() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        let before = listed(&app);
        type_mask(&mut app, paragraph);
        commit_with(&mut app, Modifiers::NONE);
        assert!(app.ui.text_edit.is_none(), "{what}: the session ended");
        let after = listed(&app);
        assert_eq!(after[..before.len()], before[..], "{what}: the earlier rows stay");
        let want = if tool == Tool::VerticalTypeMask { "Vertical Type Mask Tool" } else { "Type Mask Tool" };
        assert_eq!(after[before.len()..], [want], "{what}: one row named after the tool");
        let last = shown_rows(&app).iter().rfind(|r| !r.redo).map(|r| r.key);
        assert_eq!(current_key(&app), last, "{what}: the mask's row is the current one");
    }
}

#[test]
fn the_name_follows_the_tool_not_the_orientation_at_commit() {
    // A vertical mask whose text is turned horizontal while editing keeps the vertical tool's name.
    let mut app = new_app(Tool::VerticalTypeMask);
    let before = listed(&app);
    type_mask(&mut app, false);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "type.orientation.horizontal", json!({})).unwrap();
    commit_with(&mut app, Modifiers::NONE);
    assert_eq!(listed(&app)[before.len()..], ["Vertical Type Mask Tool"], "turned horizontal");

    // A horizontal mask turned vertical while editing keeps "Type Mask Tool".
    let mut app = new_app(Tool::HorizontalTypeMask);
    let before = listed(&app);
    type_mask(&mut app, false);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "type.orientation.vertical", json!({})).unwrap();
    commit_with(&mut app, Modifiers::NONE);
    assert_eq!(listed(&app)[before.len()..], ["Type Mask Tool"], "turned vertical");
}

#[test]
fn the_name_survives_a_one_state_history_limit_and_a_character_toggle() {
    // With History States at 1 every recorded state drops the earlier ones, the mask's first state
    // included; the commit still names the tool that started the mask.
    for (tool, want) in [(Tool::VerticalTypeMask, "Vertical Type Mask Tool"), (Tool::HorizontalTypeMask, "Type Mask Tool")] {
        let mut app = new_app(tool);
        app.session.active_mut().unwrap().history.max_states = 1;
        type_mask(&mut app, false);
        // Typing leaves a bare caret, which the toggle ignores: select the typed text first.
        let ed = app.ui.text_edit.as_mut().unwrap();
        (ed.anchor, ed.caret) = (0, "Mask".chars().count());
        super::toggle_char_style(&mut app, super::CharToggle::FauxBold);
        let entries = app.session.active().unwrap().history.entries();
        assert_eq!(entries.last().map(String::as_str), Some("Set Character Style"), "{tool:?}: the toggle recorded a state: {entries:?}");
        assert_eq!(entries.len(), 1, "{tool:?}: the limit dropped the mask's first state: {entries:?}");
        commit_with(&mut app, Modifiers::NONE);
        assert!(app.ui.text_edit.is_none(), "{tool:?}: the session ended");
        let entries = app.session.active().unwrap().history.entries();
        assert_eq!(entries.last().map(String::as_str), Some(want), "{tool:?}: {entries:?}");
    }
}

#[test]
fn choosing_another_tool_keeps_the_vertical_mask_tool_name() {
    let mut app = new_app(Tool::VerticalTypeMask);
    let before = listed(&app);
    type_mask(&mut app, false);
    // The tool switch is what the frame does before committing (frame.rs's type_tool::commit).
    app.ui.tool = Tool::Move;
    commit_with(&mut app, Modifiers::NONE);
    assert_eq!(listed(&app)[before.len()..], ["Vertical Type Mask Tool"], "tool switched to Move");
}

#[test]
fn typing_lists_no_row_and_cancelling_adds_none_for_the_vertical_mask() {
    let mut app = new_app(Tool::VerticalTypeMask);
    let (before, current) = (listed(&app), current_key(&app));
    type_mask(&mut app, true);
    assert_eq!(listed(&app), before, "no row while the vertical mask is typed");
    assert_eq!(current_key(&app), current, "the current row stays the one before the mask");

    let mut app = new_app(Tool::VerticalTypeMask);
    let (before, states) = (listed(&app), app.session.active().unwrap().history.entries());
    type_mask(&mut app, false);
    cancel(&mut app);
    assert!(app.ui.text_edit.is_none(), "the session ended");
    assert_eq!(listed(&app), before, "no row after cancel");
    assert_eq!(app.session.active().unwrap().history.entries(), states, "no state after cancel");
}

#[test]
fn the_command_names_the_state_from_its_tool_parameter() {
    // A script can ask for the name too; without `tool` the state keeps "Type Mask Tool".
    let mut app = new_app(Tool::HorizontalTypeMask);
    let worker = app.run("type.create", json!({"text": "AB", "x": 150, "y": 100, "size": 48})).unwrap()["layer"].as_u64().unwrap();
    app.run("type.createSelection", json!({"layer": worker, "removeLayer": true, "tool": "verticalTypeMask"})).unwrap();
    let entries = app.session.active().unwrap().history.entries();
    assert_eq!(entries.last().map(String::as_str), Some("Vertical Type Mask Tool"), "{entries:?}");

    let worker = app.run("type.create", json!({"text": "AB", "x": 150, "y": 100, "size": 48})).unwrap()["layer"].as_u64().unwrap();
    app.run("type.createSelection", json!({"layer": worker, "removeLayer": true})).unwrap();
    let entries = app.session.active().unwrap().history.entries();
    assert_eq!(entries.last().map(String::as_str), Some("Type Mask Tool"), "{entries:?}");

    let worker = app.run("type.create", json!({"text": "AB", "x": 150, "y": 100, "size": 48})).unwrap()["layer"].as_u64().unwrap();
    let e = app.run("type.createSelection", json!({"layer": worker, "removeLayer": true, "tool": "bogus"})).unwrap_err();
    assert!(e.contains("tool must be"), "{e}");
}
