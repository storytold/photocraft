//! #12089: an empty Type Mask session ends before another engine command runs, so its hidden
//! working layer and its "New Type Layer" state don't stay in the document. Measured in the
//! reference application: an empty mask, then Layer > New > Layer..., leaves History `New, New
//! Layer` and only Background and Layer 1. Sessions start through the canvas's tool events and
//! the commands run through the app's command entry point, as a menu item or automation does.

use egui::Modifiers;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use super::commit_tests::type_keys;
use super::commit_with;
use crate::PhotocraftApp;
use crate::canvas::testing::{self, ToolEvent, tool_event};
use crate::state::Tool;

const MASKS: [Tool; 2] = [Tool::HorizontalTypeMask, Tool::VerticalTypeMask];

fn new_app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.tool = tool;
    app
}

/// Opens a mask session with nothing in it: a click makes point text, a drag a paragraph box.
/// A placeholder, when the tool starts with one, is deleted.
fn empty_mask(app: &mut PhotocraftApp, paragraph: bool) {
    let (from, to) = if paragraph { ((100.0, 100.0), (400.0, 300.0)) } else { ((100.0, 200.0), (100.0, 200.0)) };
    tool_event(app, ToolEvent::Down { x: from.0, y: from.1, pressure: 1.0 }, Modifiers::NONE);
    if paragraph {
        tool_event(app, ToolEvent::Move { x: to.0, y: to.1, pressure: 1.0 }, Modifiers::NONE);
    }
    tool_event(app, ToolEvent::Up { x: to.0, y: to.1 }, Modifiers::NONE);
    testing::frame(app);
    if mask_text(app).is_some_and(|t| !t.is_empty()) {
        testing::key(app, egui::Key::Backspace, Modifiers::NONE);
    }
    assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "a mask session is open");
    assert_eq!(mask_text(app).as_deref(), Some(""), "with no text in it");
}

fn mask_text(app: &PhotocraftApp) -> Option<String> {
    let id = LayerId(app.ui.text_edit.as_ref()?.layer);
    super::current_text(app, id)
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

/// Every layer's id, and whether it is a type layer.
fn layers(app: &PhotocraftApp) -> Vec<(LayerId, bool)> {
    app.session.active().unwrap().doc.walk().into_iter().map(|(_, _, l)| (l.id, matches!(l.content, LayerContent::Text(_)))).collect()
}

fn cases() -> impl Iterator<Item = (Tool, bool)> {
    MASKS.into_iter().flat_map(|tool| [false, true].map(|paragraph| (tool, paragraph)))
}

#[test]
fn a_new_layer_after_an_empty_mask_leaves_only_the_new_layer() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        let (before, states) = (layers(&app), history(&app));
        empty_mask(&mut app, paragraph);
        app.run("layer.new.layer", json!({})).unwrap();
        assert!(app.ui.text_edit.is_none(), "{what}: the mask session ended");
        let after = layers(&app);
        assert_eq!(after.len(), before.len() + 1, "{what}: only the new layer was added: {after:?}");
        assert!(after.iter().all(|(_, text)| !text), "{what}: no type layer stays behind");
        let active = app.session.active().unwrap().active_layer;
        assert!(active.is_some_and(|id| !before.iter().any(|(b, _)| *b == id)), "{what}: the new layer is active");
        let now = history(&app);
        assert_eq!(now.len(), states.len() + 1, "{what}: one state added: {now:?}");
        assert_eq!(now[..states.len()], states[..], "{what}: the earlier states are kept");
        assert!(!now.iter().any(|s| s.contains("Type")), "{what}: no type state for the mask: {now:?}");
    }
}

/// An automation command run while the empty mask is open: `type.create` makes its own layer
/// and its own state, and the mask's working layer doesn't stay beside it.
#[test]
fn a_type_layer_made_by_automation_after_an_empty_mask_is_the_only_one() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        let (before, states) = (layers(&app), history(&app));
        empty_mask(&mut app, paragraph);
        let made = app.run("type.create", json!({"x": 300, "y": 300, "text": "Hi"})).unwrap();
        let made = made.get("layer").and_then(serde_json::Value::as_u64).map(LayerId);
        let after = layers(&app);
        assert_eq!(after.len(), before.len() + 1, "{what}: only the new type layer was added: {after:?}");
        let texts: Vec<LayerId> = after.iter().filter(|(_, text)| *text).map(|(id, _)| *id).collect();
        assert_eq!(texts.into_iter().map(Some).collect::<Vec<_>>(), vec![made], "{what}: the command's layer is the only type layer");
        assert_eq!(history(&app).len(), states.len() + 1, "{what}: one state added: {:?}", history(&app));
    }
}

/// A command that changes the active layer without a step of its own ends the empty mask too.
#[test]
fn selecting_another_layer_after_an_empty_mask_leaves_no_layer_behind() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        app.run("layer.new.layer", json!({})).unwrap();
        let (before, states) = (layers(&app), history(&app));
        empty_mask(&mut app, paragraph);
        app.run("layer.select", json!({"layer": before[0].0.0})).unwrap();
        // Another History state after the select can no longer undo the mask's.
        app.run("layer.new.layer", json!({})).unwrap();
        let after = layers(&app);
        assert_eq!(after.len(), before.len() + 1, "{what}: only the new layer was added: {after:?}");
        assert!(after.iter().all(|(_, text)| !text), "{what}: no type layer stays behind");
        assert!(!history(&app)[states.len()..].iter().any(|s| s.contains("Type")), "{what}: no type state: {:?}", history(&app));
    }
}

/// Typing and committing still goes through the session's own commands: an empty start that is
/// then typed into keeps its session, and the commit leaves the glyphs selected in one state.
#[test]
fn a_mask_typed_into_after_an_empty_start_still_becomes_the_selection() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        let (before, states) = (layers(&app), history(&app));
        empty_mask(&mut app, paragraph);
        type_keys(&mut app, "AB");
        assert_eq!(mask_text(&app).as_deref(), Some("AB"), "{what}: the session took the typing");
        commit_with(&mut app, Modifiers::NONE);
        let sel = app.session.active().unwrap().doc.selection.as_ref().map(|s| s.content_bounds());
        assert!(sel.is_some_and(|r| r.x1 > r.x0 && r.y1 > r.y0), "{what}: the glyphs are the selection: {sel:?}");
        assert_eq!(layers(&app), before, "{what}: no layer stays");
        assert_eq!(history(&app).len(), states.len() + 1, "{what}: one state");
    }
}

/// A query (`type.info`, `command.list`) and a colour pick (the Color panel's `tools.setColors`,
/// under its own coalesce key) don't change the document, so the empty mask stays open.
#[test]
fn a_query_or_a_colour_pick_keeps_an_empty_mask_open() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        empty_mask(&mut app, paragraph);
        let (layers_now, states) = (layers(&app), history(&app));
        app.run("command.list", json!({})).unwrap();
        app.run("type.info", json!({})).unwrap();
        app.run("tools.setColors", json!({"foreground": "#336699", "coalesce": "color-panel-1"})).unwrap();
        // The toolbar's Switch Colors and Default Colors icons run these with no coalesce key.
        app.run("tools.swapColors", json!({})).unwrap();
        app.run("tools.defaultColors", json!({})).unwrap();
        assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "{what}: the mask session is still open");
        assert_eq!(layers(&app), layers_now, "{what}: the working layer stays");
        assert_eq!(history(&app), states, "{what}: no state changed");
    }
}

/// `actions.play` isn't journaled but plays document edits as one "Action" state, so it ends the
/// empty mask first like any other command that changes the document.
#[test]
fn playing_an_action_after_an_empty_mask_leaves_no_layer_behind() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        app.run("actions.record", json!({"name": "Rec"})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("actions.stop", json!({})).unwrap();
        let (before, states) = (layers(&app), history(&app));
        empty_mask(&mut app, paragraph);
        app.run("actions.play", json!({"action": "Rec"})).unwrap();
        let after = layers(&app);
        assert_eq!(after.len(), before.len() + 1, "{what}: only the action's layer was added: {after:?}");
        assert!(after.iter().all(|(_, text)| !text), "{what}: no type layer stays behind: {after:?}");
        let now = history(&app);
        assert!(!now[states.len()..].iter().any(|s| s.contains("Type")), "{what}: no type state: {now:?}");
    }
}

/// A History step taken while the empty mask is open is the step itself: ending the mask first
/// would undo its state and then step once more, taking the real edit before it too (Step
/// Backward), or bring the working layer back after the session ended (Toggle Last State).
#[test]
fn a_history_step_after_an_empty_mask_keeps_the_edit_before_it() {
    for id in ["history.stepBackward", "history.undo", "edit.toggleLastState"] {
        for (tool, paragraph) in cases() {
            let what = format!("{id}, {tool:?}, paragraph={paragraph}");
            let mut app = new_app(tool);
            app.run("layer.new.layer", json!({})).unwrap();
            let before = layers(&app);
            empty_mask(&mut app, paragraph);
            app.run(id, json!({})).unwrap();
            testing::frame(&mut app);
            assert_eq!(layers(&app), before, "{what}: the new layer stays and no type layer is left");
        }
    }
}

/// Selecting a snapshot records a new History state rather than stepping to one, so the empty
/// mask ends first: undoing the snapshot's state goes back to before the mask, not to its
/// hidden working layer.
#[test]
fn undoing_a_snapshot_selected_during_an_empty_mask_leaves_no_layer_behind() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        app.run("history.newSnapshot", json!({})).unwrap();
        let before = layers(&app);
        empty_mask(&mut app, paragraph);
        app.run("history.selectSnapshot", json!({"snapshot": 1})).unwrap();
        testing::frame(&mut app);
        app.run("edit.undo", json!({})).unwrap();
        testing::frame(&mut app);
        assert_eq!(layers(&app), before, "{what}: no type layer comes back: {:?}", history(&app));
    }
}

/// A ⇧⌘ character toggle in the empty mask is a state of its own, under a key of its own that
/// still names the session. Ending the mask undoes that state and the "New Type Layer" one before
/// it, and keeps the real layer made before the mask.
#[test]
fn a_style_toggle_in_an_empty_mask_still_leaves_no_layer_behind() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        app.run("layer.new.layer", json!({})).unwrap();
        let (before, states) = (layers(&app), history(&app));
        empty_mask(&mut app, paragraph);
        super::toggle_char_style(&mut app, super::CharToggle::FauxBold);
        assert!(history(&app).len() > states.len() + 1, "{what}: the toggle made a state of its own: {:?}", history(&app));
        app.run("layer.new.layer", json!({})).unwrap();
        let after = layers(&app);
        assert_eq!(after.len(), before.len() + 1, "{what}: only the new layer was added: {after:?}");
        assert!(after.iter().all(|(_, text)| !text), "{what}: no type layer stays behind");
        let now = history(&app);
        assert_eq!(now[..states.len()], states[..], "{what}: the earlier states are kept: {now:?}");
        assert_eq!(now.len(), states.len() + 1, "{what}: one state added: {now:?}");
    }
}

/// #28285: a Load that replaces a style of the document records a step, so the empty mask ends before it and leaves no
/// working layer behind.
#[test]
fn a_load_that_replaces_styles_ends_an_empty_mask() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        app.run("type.characterStyle.new", json!({"name": "Big", "attrs": {"size": 48}, "fromSelection": false})).unwrap();
        app.run("type.saveDefaultTypeStyles", json!({})).unwrap();
        app.run("type.create", json!({"x": 500, "y": 300, "text": "Own"})).unwrap();
        app.ui.tool = tool;
        let (before, states) = (layers(&app), history(&app));
        empty_mask(&mut app, paragraph);
        app.run("type.loadDefaultTypeStyles", json!({"character": "replace"})).unwrap();
        assert!(app.ui.text_edit.is_none(), "{what}: the mask ends");
        assert_eq!(layers(&app), before, "{what}: no working layer stays behind");
        let now = history(&app);
        assert_eq!((&now[..states.len()], now.len()), (&states[..], states.len() + 1), "{what}: only the load's step is added: {now:?}");
    }
}

/// #27923: Save and Load Default Type Styles record no step, so they leave the empty mask open,
/// and ending it, by Cancel or by another command, keeps the loaded styles.
#[test]
fn default_type_styles_leave_an_empty_mask_open() {
    for ((tool, paragraph), cancel) in cases().flat_map(|case| [(case, true), (case, false)]) {
        let what = format!("{tool:?}, paragraph={paragraph}, cancel={cancel}");
        let mut app = new_app(tool);
        app.run("type.characterStyle.new", json!({"name": "Big", "attrs": {"size": 48}, "fromSelection": false})).unwrap();
        app.run("type.saveDefaultTypeStyles", json!({})).unwrap();
        app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
        app.sync_views();
        let ctx = app.ctx().clone();
        let load = |app: &mut PhotocraftApp| crate::menus::invoke(app, &ctx, "type.loadDefaultTypeStyles", json!({})).unwrap();
        empty_mask(&mut app, paragraph);
        let r = load(&mut app);
        assert_eq!(r["reason"], "noTypeLayer", "{what}: the working layer is not the document's: {r}");
        super::cancel(&mut app);
        app.run("type.create", json!({"x": 500, "y": 300, "text": "Own"})).unwrap();
        let before = layers(&app);
        app.ui.tool = tool;
        empty_mask(&mut app, paragraph);
        let r = load(&mut app);
        assert_eq!(r["loaded"], true, "{what}: {r}");
        app.run("type.saveDefaultTypeStyles", json!({})).unwrap();
        // "Big" exists now. A Replace that is refused or meets no existing name records no step either (#28285).
        app.automation_input = true;
        assert!(app.run("type.loadDefaultTypeStyles", json!({"paragraph": "replace"})).is_err(), "{what}");
        app.run("type.loadDefaultTypeStyles", json!({"paragraph": "replace", "character": "skip"})).unwrap();
        app.automation_input = false;
        assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "{what}: the mask stays open");
        if cancel {
            super::cancel(&mut app);
            assert_eq!(layers(&app), before, "{what}: cancelling still takes the working layer away");
        } else {
            app.run("layer.new.layer", json!({})).unwrap();
            assert!(app.ui.text_edit.is_none() && layers(&app).iter().filter(|(_, text)| *text).count() == 1, "{what}: the working layer goes");
        }
        let styles = &app.session.active().unwrap().doc.text_styles.character;
        assert_eq!(styles.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Big"], "{what}: the loaded style stays");
    }
}

/// Loading contours (an `.shc` dropped on the tab strip) only changes the contour list: an empty mask stays open, with a
/// good file and with a damaged one (#30931).
#[test]
fn loading_contours_keeps_an_empty_mask_open() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
        app.run("layer.layerStyle.contours.new", json!({"name": "Wave", "contour": {"points": [[0.0, 0.0], [0.5, 0.8], [1.0, 1.0]]}})).unwrap();
        let saved = app.run("layer.layerStyle.contours.save", json!({})).unwrap();
        app.session.set_active(0);
        app.sync_views();
        empty_mask(&mut app, paragraph);
        let states = history(&app);
        app.run("layer.layerStyle.contours.load", json!({"data": saved["data"]})).unwrap();
        let damaged = photocraft_engine::paint::tile::b64_encode(b"not a contour file");
        assert!(app.run("layer.layerStyle.contours.load", json!({"data": damaged})).is_err(), "{what}");
        assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "{what}: the mask session stays open");
        assert_eq!(mask_text(&app).as_deref(), Some(""), "{what}: with no text in it");
        assert_eq!(history(&app), states, "{what}: no History step");
    }
}

/// Moving a document tab, as docking a floating window does, only reorders the open documents: an empty mask stays open.
#[test]
fn moving_a_document_tab_keeps_an_empty_mask_open() {
    for (tool, paragraph) in cases() {
        let what = format!("{tool:?}, paragraph={paragraph}");
        let mut app = new_app(tool);
        app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
        app.session.set_active(0);
        app.sync_views();
        empty_mask(&mut app, paragraph);
        let states = history(&app);
        app.run("document.move", json!({"document": 0, "to": 1})).unwrap();
        assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "{what}: the mask session stays open");
        assert_eq!(mask_text(&app).as_deref(), Some(""), "{what}: with no text in it");
        assert_eq!(history(&app), states, "{what}: no History step");
    }
}
