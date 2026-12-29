//! #26603: Ctrl (Command on macOS) borrows Slice Select without switching the active tool.

use super::*;
use crate::canvas::testing;
use egui::Modifiers;
use photocraft_geom::Rect;

/// Original synthetic document at 100%, with no snapping to alter the measured drag.
pub(super) fn canvas(tool: Tool, rects: &[[i32; 4]]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 600, "height": 400})).unwrap();
    for rect in rects {
        app.run("slice.new", json!({"rect": rect})).unwrap();
    }
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [300.0, 200.0];
    app.ui.views[0].clear_pending();
    app.ui.extras.snap = false;
    app.ui.tool = tool;
    app
}

pub(super) fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    let tool = app.ui.tool;
    testing::move_to(app, from, mods);
    testing::press(app, from, mods);
    testing::move_to(app, to, mods);
    assert_eq!(app.ui.tool, tool);
    testing::release(app, to, mods);
    assert_eq!(app.ui.tool, tool);
}

#[test]
fn command_click_selects_instead_of_making_a_fixed_size_slice() {
    let mut app = canvas(Tool::Slice, &[[100, 100, 60, 20]]);
    app.ui.tool_options.slice_style = "fixedSize".into();
    app.ui.tool_options.slice_width = 30.0;
    app.ui.tool_options.slice_height = 25.0;
    let st = app.session.active().unwrap();
    let id = st.doc.slices.list[0].id;
    let before = st.history.past_len();
    testing::move_to(&mut app, [130.0, 110.0], Modifiers::COMMAND);
    testing::click(&mut app, [130.0, 110.0], Modifiers::COMMAND);
    assert_eq!(selected_target(&app), Some(SliceTarget::Stored(id)));
    assert_eq!(app.session.active().unwrap().history.past_len(), before);
    assert_eq!(app.ui.tool, Tool::Slice);
    testing::move_to(&mut app, [300.0, 200.0], Modifiers::NONE);
    testing::click(&mut app, [300.0, 200.0], Modifiers::NONE);
    assert_eq!(app.session.active().unwrap().doc.slices.list[1].rect, Rect::new(300, 200, 330, 225));
}

#[test]
fn command_drag_moves_the_user_slice_once_and_a_plain_drag_draws_again() {
    let rects = [[100, 100, 60, 20]];
    let (from, to) = ([130.0, 110.0], [180.0, 151.0]);
    let mut ordinary = canvas(Tool::SliceSelect, &rects);
    drag(&mut ordinary, from, to, Modifiers::NONE);
    let selected = ordinary.session.active().unwrap();
    let moved = selected.doc.slices.list[0].rect;
    let label = selected.history.undo_label().expect("ordinary Slice Select move");
    assert_eq!(moved, Rect::new(150, 141, 210, 161));

    let mut app = canvas(Tool::Slice, &rects);
    let before = app.session.active().unwrap().history.past_len();
    testing::move_to(&mut app, from, Modifiers::COMMAND);
    testing::press(&mut app, from, Modifiers::COMMAND);
    testing::move_to(&mut app, to, Modifiers::NONE);
    testing::release(&mut app, to, Modifiers::NONE);
    assert_eq!(app.ui.tool, Tool::Slice);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.slices.list.len(), 1);
    assert_eq!(st.doc.slices.list[0].rect, moved);
    assert_eq!(st.history.past_len(), before + 1);
    assert_eq!(st.history.undo_label(), Some(label));
    drag(&mut app, [300.0, 200.0], [340.0, 250.0], Modifiers::NONE);
    assert_eq!(app.session.active().unwrap().doc.slices.list[1].rect, Rect::new(300, 200, 340, 250));
}

pub(super) fn locked_press(tool: Tool, expect_alert: bool) {
    let mut app = canvas(tool, &[]);
    let made = app.run("slice.new", json!({"rect": [200, 200, 60, 20]})).unwrap();
    let number = made["number"].as_u64().unwrap() as usize;
    app.ui.slices.selected = Some(number);
    app.run("view.lockSlices", json!({"on": true})).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    let before = app.session.active().unwrap().history.past_len();
    let at = [450.0, 300.0];
    let count_alerts = |app: &PhotocraftApp| {
        app.framework.dialogs.open_dialogs().iter().filter(|d| {
            d.fields.as_ref().and_then(|fields| fields.get("message")).and_then(serde_json::Value::as_str)
                .is_some_and(|message| message.contains("locked"))
        }).count()
    };
    assert!(!app.ui.status_error && count_alerts(&app) == 0);
    testing::move_to(&mut app, at, Modifiers::COMMAND);
    testing::press(&mut app, at, Modifiers::COMMAND);
    assert_eq!(app.ui.slices.press_command, Some(true));
    assert_eq!(count_alerts(&app), usize::from(expect_alert));
    assert_eq!(app.ui.status_error, !expect_alert, "locked Draw reports the refusal");
    testing::release(&mut app, at, Modifiers::NONE);
    assert_eq!(count_alerts(&app), usize::from(expect_alert));
    assert_eq!(app.ui.slices.selected, expect_alert.then_some(number));
    assert_eq!(app.session.active().unwrap().history.past_len(), before);
    assert!(std::sync::Arc::ptr_eq(&doc, &app.session.active().unwrap().doc));
    assert_eq!(app.ui.tool, tool);
}

#[test]
fn a_locked_press_in_borrowed_slice_select_alerts_and_keeps_the_selection() {
    locked_press(Tool::Slice, true);
}
