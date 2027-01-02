//! Keyboard paragraph stops in the focused Type canvas editor (#17907).

use egui::{Key, Modifiers};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::tools::type_tool::commit_tests::edit_active;

const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };

fn editing(params: Value) -> Result<Box<PhotocraftApp>, String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 640, "height": 360}))?;
    app.sync_views();
    app.run("type.create", params)?;
    edit_active(&mut app);
    Ok(app)
}

fn navigate(app: &mut PhotocraftApp, start: usize, key: Key, mods: Modifiers) -> Result<(usize, usize), String> {
    let edit = app.ui.text_edit.as_mut().ok_or("the Type editor is active")?;
    (edit.anchor, edit.caret) = (start, start);
    testing::key(app, key, mods);
    let edit = app.ui.text_edit.as_ref().ok_or("navigation keeps the Type editor active")?;
    let editor = app.canvas_tools.type_tool.editor.ok_or("the editor is shown")?;
    assert!(craft::ui::runtime::focus::is_focused(app.ctx(), editor), "the editor keeps keyboard focus");
    Ok((edit.anchor, edit.caret))
}

#[test]
fn ctrl_up_and_down_go_to_the_current_and_next_paragraph_start() -> Result<(), String> {
    let mut app = editing(json!({"text": "ONE TWO THREE\nFOUR FIVE SIX", "x": 50, "y": 100, "size": 48}))?;
    assert_eq!(navigate(&mut app, 5, Key::ArrowUp, CTRL)?, (0, 0));
    assert_eq!(navigate(&mut app, 5, Key::ArrowDown, CTRL)?, (14, 14));
    assert_eq!(navigate(&mut app, 22, Key::ArrowUp, CTRL)?, (14, 14));
    Ok(())
}

#[test]
fn shift_wraps_and_unmeasured_endpoints_keep_line_navigation() -> Result<(), String> {
    let mut plain = editing(json!({"text": "ONE TWO THREE\nFOUR FIVE SIX", "x": 50, "y": 100, "size": 48}))?;
    for (start, key, modifiers) in [
        (22, Key::ArrowUp, Modifiers::SHIFT),
        (5, Key::ArrowDown, Modifiers::SHIFT),
        (14, Key::ArrowUp, Modifiers::NONE),
        (22, Key::ArrowDown, Modifiers::NONE),
    ] {
        let baseline = navigate(&mut plain, start, key, modifiers)?;
        assert_eq!(navigate(&mut plain, start, key, modifiers | CTRL)?, baseline, "{key:?} at {start}");
    }

    let mut wrapped = editing(json!({"text": "ONE TWO THREE FOUR FIVE SIX\nNEXT", "box": [50, 60, 145, 270], "size": 36}))?;
    let baseline = navigate(&mut wrapped, 1, Key::ArrowDown, Modifiers::NONE)?;
    assert!(baseline.1 > 1 && baseline.1 < 28, "the next visual line is still in the first paragraph");
    assert_eq!(navigate(&mut wrapped, 1, Key::ArrowDown, CTRL)?, baseline);
    Ok(())
}
