//! Keyboard paragraph stops in the focused Type canvas editor (#17907).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::{app_harness, tap};

const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };

fn editing(params: Value) -> Result<Harness<'static, Box<PhotocraftApp>>, String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 640, "height": 360}))?;
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = app_harness(app);
    h.state_mut().run("type.create", params)?;
    crate::type_tool::edit_active(h.state_mut(), &ctx)?;
    h.run_steps(2);
    Ok(h)
}

fn navigate(h: &mut Harness<'_, Box<PhotocraftApp>>, start: usize, key: Key, mods: Modifiers) -> Result<(usize, usize), String> {
    let edit = h.state_mut().ui.text_edit.as_mut().ok_or("the Type editor is active")?;
    (edit.anchor, edit.caret) = (start, start);
    tap(h, key, mods);
    let edit = h.state().ui.text_edit.as_ref().ok_or("navigation keeps the Type editor active")?;
    assert!(h.query_all_by_role(Role::MultilineTextInput).any(|node| node.is_focused()), "the editor keeps keyboard focus");
    Ok((edit.anchor, edit.caret))
}

#[test]
fn ctrl_up_and_down_go_to_the_current_and_next_paragraph_start() -> Result<(), String> {
    let mut h = editing(json!({"text": "ONE TWO THREE\nFOUR FIVE SIX", "x": 50, "y": 100, "size": 48}))?;
    assert_eq!(navigate(&mut h, 5, Key::ArrowUp, CTRL)?, (0, 0));
    assert_eq!(navigate(&mut h, 5, Key::ArrowDown, CTRL)?, (14, 14));
    assert_eq!(navigate(&mut h, 22, Key::ArrowUp, CTRL)?, (14, 14));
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
