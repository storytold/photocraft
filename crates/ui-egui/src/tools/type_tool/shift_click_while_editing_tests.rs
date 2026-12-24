//! #17917: with a type layer in edit mode, a ⇧-click outside its text commits the edit and starts new point text at
//! the click, in the same click, as in the reference: the placeholder selected, the new layer directly above the
//! edited one. A plain click outside still only commits. The vertical and mask tools are not measured and keep
//! committing only.

use egui::Modifiers;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use super::mask_replace_selection_tests::click;
use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::state::Tool;

/// A 400 x 200 document with type layers Alpha (left) and Bravo (right), Alpha in edit mode with `tool`. Editing a
/// layer selects the tool of its orientation, so the layers are vertical for the Vertical Type tool.
fn editing_alpha(tool: Tool) -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    let orientation = if tool == Tool::VerticalType { "vertical" } else { "horizontal" };
    let new = |app: &mut PhotocraftApp, text: &str, x: f64| {
        LayerId(app.run("type.create", json!({"text": text, "size": 24, "x": x, "y": 100, "orientation": orientation})).unwrap()["layer"].as_u64().unwrap())
    };
    let alpha = new(&mut app, "Alpha", 30.0);
    let bravo = new(&mut app, "Bravo", 250.0);
    app.run("layer.select", json!({"layer": alpha.0})).unwrap();
    app.ui.tool = tool;
    let ctx = crate::canvas::testing::ctx(&app);
    crate::type_tool::edit_active(&mut app, &ctx).unwrap();
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| ed.layer), Some(alpha.0), "Alpha is being edited");
    assert_eq!(app.ui.tool, tool);
    (app, alpha, bravo)
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

fn order(app: &PhotocraftApp) -> Vec<LayerId> {
    app.session.active().unwrap().doc.layers.iter().map(|l| l.id).collect()
}

fn text_of(app: &PhotocraftApp, id: LayerId) -> String {
    let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(id).unwrap().content else { panic!("not a type layer") };
    t.text.clone()
}

#[test]
fn a_shift_click_on_another_text_layer_commits_and_starts_new_text_above_the_edited_one() {
    let (mut app, alpha, bravo) = editing_alpha(Tool::Type);
    let before = history(&app);
    click(&mut app, 270.0, 92.0, Modifiers::SHIFT);
    let after_click = history(&app);
    // The new layer is recorded when it is made, as a plain click with no session open does.
    assert_eq!(
        after_click.get(before.len()..),
        Some(&["Edit Type Layer".to_string(), "New Type Layer".to_string()][..]),
        "Alpha's edit, then the new layer: {after_click:?}"
    );
    assert_eq!(text_of(&app, alpha), "Alpha", "Alpha is unchanged");
    let ed = app.ui.text_edit.as_ref().expect("new text started at the click");
    assert!(ed.created, "a new type layer, not an edit of Bravo");
    let new = LayerId(ed.layer);
    assert!(new != alpha && new != bravo);
    let placeholder = text_of(&app, new);
    assert!(!placeholder.is_empty(), "the placeholder");
    assert_eq!((ed.anchor.min(ed.caret), ed.anchor.max(ed.caret)), (0, placeholder.chars().count()), "the placeholder is selected");
    let layers = order(&app);
    let at = |id| layers.iter().position(|l| *l == id).unwrap();
    assert_eq!(at(new), at(alpha) + 1, "directly above Alpha: {layers:?}");
    crate::type_tool::commit(&mut app);
    assert!(app.ui.text_edit.is_none());
    let after = history(&app);
    assert_eq!(after, after_click, "committing the placeholder adds no third state: {after:?}");
}

#[test]
fn a_shift_click_on_empty_canvas_starts_new_text_too() {
    let (mut app, alpha, _) = editing_alpha(Tool::Type);
    click(&mut app, 200.0, 170.0, Modifiers::SHIFT);
    let ed = app.ui.text_edit.as_ref().expect("new text started at the click");
    assert!(ed.created && ed.layer != alpha.0);
}

#[test]
fn a_plain_click_outside_only_commits() {
    let (mut app, _, _) = editing_alpha(Tool::Type);
    let (before, layers) = (history(&app), order(&app));
    click(&mut app, 200.0, 170.0, Modifiers::NONE);
    assert!(app.ui.text_edit.is_none(), "the edit ended and nothing started");
    assert_eq!(history(&app).len(), before.len() + 1);
    assert_eq!(order(&app), layers, "no new layer");
}

#[test]
fn the_vertical_type_tool_keeps_committing_only() {
    let (mut app, _, _) = editing_alpha(Tool::VerticalType);
    let layers = order(&app);
    click(&mut app, 200.0, 170.0, Modifiers::SHIFT);
    assert!(app.ui.text_edit.is_none(), "not measured: commit only");
    assert_eq!(order(&app), layers);
}

/// A ⇧-drag from the press that commits is not measured: it only commits, whatever its shape. A flat or thin drag
/// makes no box, and still makes no point text either.
#[test]
fn a_shift_drag_outside_only_commits_flat_thin_or_boxed() {
    for (from, to, name) in [([200.0, 170.0], [240.0, 170.0], "flat"), ([200.0, 130.0], [200.0, 190.0], "thin"), ([150.0, 130.0], [240.0, 190.0], "box")] {
        let (mut app, _, _) = editing_alpha(Tool::Type);
        // The Contextual Task Bar under the edited text would take the presses at y 130 for itself.
        app.ui.panels.context_task_bar = false;
        let (before, layers) = (history(&app), order(&app));
        tool_event(&mut app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, Modifiers::SHIFT);
        tool_event(&mut app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, Modifiers::SHIFT);
        tool_event(&mut app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::SHIFT);
        assert!(app.ui.text_edit.is_none(), "{name}: the edit ended and nothing started");
        assert_eq!(history(&app).len(), before.len() + 1, "{name}: only the commit");
        assert_eq!(order(&app), layers, "{name}: no new layer");
    }
}

/// A ⇧-drag from the press that commits which comes back near its start before release is still a drag, not a
/// ⇧-click: it only commits, as on main, where that press makes nothing.
#[test]
fn a_shift_drag_outside_that_returns_to_its_start_only_commits() {
    let (mut app, _, _) = editing_alpha(Tool::Type);
    let (before, layers) = (history(&app), order(&app));
    tool_event(&mut app, ToolEvent::Down { x: 200.0, y: 170.0, pressure: 1.0 }, Modifiers::SHIFT);
    tool_event(&mut app, ToolEvent::Move { x: 240.0, y: 170.0, pressure: 1.0 }, Modifiers::SHIFT);
    tool_event(&mut app, ToolEvent::Move { x: 201.0, y: 170.0, pressure: 1.0 }, Modifiers::SHIFT);
    tool_event(&mut app, ToolEvent::Up { x: 201.0, y: 170.0 }, Modifiers::SHIFT);
    assert!(app.ui.text_edit.is_none(), "the edit ended and nothing started");
    assert_eq!(history(&app).len(), before.len() + 1, "only the commit");
    assert_eq!(order(&app), layers, "no new layer");
}

/// The same drag with the move out and the move back in one pass: the tool still sees the move out, so it is a drag.
#[test]
fn a_shift_drag_out_and_back_within_one_pass_only_commits() {
    let (mut app, _, _) = editing_alpha(Tool::Type);
    let (before, layers) = (history(&app), order(&app));
    tool_event(&mut app, ToolEvent::Down { x: 200.0, y: 170.0, pressure: 1.0 }, Modifiers::SHIFT);
    crate::canvas::testing::moves_in_one_pass(&mut app, &[[240.0, 170.0], [201.0, 170.0]]);
    tool_event(&mut app, ToolEvent::Up { x: 201.0, y: 170.0 }, Modifiers::SHIFT);
    assert!(app.ui.text_edit.is_none(), "the edit ended and nothing started");
    assert_eq!(history(&app).len(), before.len() + 1, "only the commit");
    assert_eq!(order(&app), layers, "no new layer");
}
