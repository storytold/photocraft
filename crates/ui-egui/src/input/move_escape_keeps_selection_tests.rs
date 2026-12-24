//! #28387: with the Move tool and nothing in progress, Escape leaves the selection alone and adds no History state,
//! also after a click on a Layers panel row. It still resets a rotated view and leaves a full screen mode first.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::layers_panel_nodes::{H, click, harness, name_point};
use crate::state::Tool;

/// The real window on a Background and the layer A, with a selection of 100,100 - 300,300 and the Move tool.
fn window() -> H {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 600, "height": 500, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "A"})).unwrap();
    s.execute("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 200})).unwrap();
    let mut h = harness(s);
    h.state_mut().ui.tool = Tool::Move;
    h.run_steps(4);
    h
}

fn selection_bounds(h: &H) -> Option<photocraft_geom::Rect> {
    h.state().session.active().unwrap().doc.selection.as_ref().map(|m| m.content_bounds())
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.entries().len()
}

fn escape(h: &mut H) {
    h.key_press(Key::Escape);
    h.run_steps(3);
}

const SELECTED: photocraft_geom::Rect = photocraft_geom::Rect { x0: 100, y0: 100, x1: 300, y1: 300 };

#[test]
fn move_escape_keeps_the_selection_and_adds_no_history_state() {
    let mut h = window();
    let steps = history(&h);
    for nth in ["first", "second"] {
        escape(&mut h);
        assert_eq!(selection_bounds(&h), Some(SELECTED), "the {nth} Escape keeps the selection");
        assert_eq!(history(&h), steps, "the {nth} Escape adds no Deselect state");
    }
}

/// Two Escapes, so one reaches the canvas whether or not the clicked row takes the first (#28386).
#[test]
fn move_escape_after_a_layer_row_click_keeps_the_selection() {
    let mut h = window();
    let at = name_point(&h, "Background");
    click(&mut h, at, Modifiers::NONE);
    let steps = history(&h);
    for nth in ["first", "second"] {
        escape(&mut h);
        assert_eq!(selection_bounds(&h), Some(SELECTED), "the {nth} Escape keeps the selection");
        assert_eq!(history(&h), steps, "the {nth} Escape adds no history state");
    }
}

#[test]
fn move_escape_still_resets_a_rotated_view_and_leaves_full_screen() {
    let mut h = window();
    h.state_mut().ui.views[0].rotation = 40.0;
    escape(&mut h);
    assert_eq!(h.state().ui.views[0].rotation, 0.0, "the rotated view is reset");
    h.state_mut().ui.view.screen_mode = craft::ui::shell::ScreenMode::FullScreen;
    h.run_steps(2);
    escape(&mut h);
    assert_eq!(h.state().ui.view.screen_mode, craft::ui::shell::ScreenMode::Standard, "full screen is left");
    assert_eq!(selection_bounds(&h), Some(SELECTED), "the selection stays");
}
