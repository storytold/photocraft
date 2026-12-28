//! #28324: at 100% zoom the Move tool's transform controls leave the inside of the box and its edge lines to Move,
//! except around the handles.

use super::*;
use crate::canvas::testing;
use craft::behavior::{Cursor, CursorIcon};
use egui::Modifiers;
use serde_json::json;

const SIZE: [f64; 2] = [200.0, 150.0];

/// A 200x150 layer at 200,200 on a white Background, as measured, with the controls and Auto-Select on.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    for (command, params) in [
        ("file.new", json!({"width": 600, "height": 550, "background": "white"})),
        ("layer.new.layer", json!({"name": "A"})),
        ("select.rect", json!({"x": 200, "y": 200, "width": 200, "height": 150})),
        ("edit.fill", json!({"contents": "color", "color": "#ff0000"})),
        ("select.deselect", json!({})),
    ] {
        app.run(command, params).unwrap();
    }
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_show_transform = true;
    app.ui.tool_options.move_auto_select = true;
    app.ui.tool_options.move_target = "layer".into();
    app.ui.panels.context_task_bar = false;
    app.ui.extras.snap = false;
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [300.0, 275.0];
    app.ui.views[0].clear_pending();
    testing::shown(&mut app);
    app
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], by: [f64; 2]) {
    drag_with(app, from, by, Modifiers::NONE);
}

fn drag_with(app: &mut PhotocraftApp, from: [f64; 2], by: [f64; 2], mods: Modifiers) {
    let to = [from[0] + by[0], from[1] + by[1]];
    testing::press(app, from, mods);
    testing::move_to(app, [from[0] + by[0] / 2.0, from[1] + by[1] / 2.0], mods);
    testing::move_to(app, to, mods);
    testing::release(app, to, mods);
}

fn pointer(app: &mut PhotocraftApp, at: [f64; 2]) -> Cursor {
    testing::move_to(app, at, Modifiers::NONE);
    craft::ui::runtime::cursor::current(app.ctx()).expect("the canvas supplies a pointer")
}

fn resizes(cursor: &Cursor) -> bool {
    matches!(cursor, Cursor::System(CursorIcon::ResizeHorizontal | CursorIcon::ResizeVertical | CursorIcon::ResizeNwSe | CursorIcon::ResizeNeSw))
}

#[test]
fn a_drag_from_an_edge_line_or_just_inside_it_moves_the_layer() {
    // On the line and 4 px inside, on every side, between a corner and the middle handle.
    for at in [[400.0, 312.0], [396.0, 312.0], [200.0, 312.0], [204.0, 312.0], [250.0, 200.0], [250.0, 204.0], [250.0, 350.0], [250.0, 346.0]] {
        let mut app = app();
        let steps = app.session.active().unwrap().history.past_len();
        assert!(!resizes(&pointer(&mut app, at)), "{at:?}: the pointer promises no resize");
        drag(&mut app, at, [40.0, 0.0]);
        assert!(app.ui.transform.is_none(), "{at:?}: no session opens");
        let moved = frame(&app).expect("the layer stays selected");
        assert_eq!([moved.x0, moved.y0, moved.width(), moved.height()], [240.0, 200.0, SIZE[0], SIZE[1]], "{at:?}");
        let history = &app.session.active().unwrap().history;
        assert_eq!(history.past_len(), steps + 1, "{at:?}: one step");
        assert_eq!(history.undo_label(), Some("Move"), "{at:?}");
    }
}

#[test]
fn a_drag_inside_at_a_handle_or_just_outside_an_edge_still_scales() {
    // 6 px inside the right middle handle, 4 px in and 7 px along from a corner, and 5 px outside the right edge.
    for at in [[394.0, 275.0], [396.0, 343.0], [405.0, 312.0]] {
        let mut app = app();
        assert!(resizes(&pointer(&mut app, at)), "{at:?}: the pointer shows a resize");
        drag(&mut app, at, [40.0, 0.0]);
        let [a, b, ..] = app.ui.transform.as_ref().unwrap_or_else(|| panic!("{at:?} opens a session")).quad_array();
        assert!(b[0] - a[0] > SIZE[0], "{at:?}: the box grows");
    }
}

#[test]
fn a_modified_drag_from_the_right_or_bottom_line_moves_the_layer_instead_of_starting_a_marquee() {
    // Cmd with Auto-Select off, and Shift with it on, flip or skip the pick; the line is the box's either way.
    for (auto_select, mods) in [(false, Modifiers::COMMAND), (true, Modifiers::SHIFT)] {
        for (at, by) in [([400.0, 312.0], [40.0, 0.0]), ([250.0, 350.0], [0.0, 30.0])] {
            let mut app = app();
            app.ui.tool_options.move_auto_select = auto_select;
            let selected = app.session.active().unwrap().selected_layers().to_vec();
            testing::press(&mut app, at, mods);
            testing::move_to(&mut app, [at[0] + by[0] / 2.0, at[1] + by[1] / 2.0], mods);
            testing::move_to(&mut app, [at[0] + by[0], at[1] + by[1]], mods);
            assert!(app.layer_box.is_none(), "{at:?} {mods:?}: no marquee starts");
            testing::release(&mut app, [at[0] + by[0], at[1] + by[1]], mods);
            assert_eq!(app.session.active().unwrap().selected_layers(), selected, "{at:?} {mods:?}: the layer stays selected");
            let moved = frame(&app).expect("the layer stays framed");
            assert_eq!([moved.x0, moved.y0], [200.0 + by[0], 200.0 + by[1]], "{at:?} {mods:?}: the layer moves");
        }
    }
}

#[test]
fn a_click_on_the_line_past_the_layers_pixels_keeps_it_selected() {
    let mut app = app();
    let selected = app.session.active().unwrap().selected_layers().to_vec();
    testing::click(&mut app, [400.0, 312.0], Modifiers::NONE);
    assert_eq!(app.session.active().unwrap().selected_layers(), selected);
    assert!(app.ui.transform.is_none());
}

#[test]
fn a_shift_drag_from_the_right_or_bottom_line_moves_the_layer() {
    for (at, by) in [([400.0, 312.0], [40.0, 0.0]), ([250.0, 350.0], [0.0, 40.0])] {
        let mut app = app();
        drag_with(&mut app, at, by, Modifiers::SHIFT);
        assert!(app.ui.transform.is_none(), "{at:?}: no session opens");
        let moved = frame(&app).expect("the layer stays selected");
        assert_eq!([moved.x0, moved.y0, moved.width(), moved.height()], [200.0 + by[0], 200.0 + by[1], SIZE[0], SIZE[1]], "{at:?}");
    }
}

#[test]
fn an_alt_drag_from_the_right_or_bottom_line_duplicates_and_moves_the_layer() {
    for (at, by) in [([400.0, 312.0], [40.0, 0.0]), ([250.0, 350.0], [0.0, 40.0])] {
        let mut app = app();
        let layers = app.session.active().unwrap().doc.layers.len();
        drag_with(&mut app, at, by, Modifiers::ALT);
        assert!(app.ui.transform.is_none(), "{at:?}: no session opens");
        assert_eq!(app.session.active().unwrap().doc.layers.len(), layers + 1, "{at:?}: the copy is added");
        let moved = frame(&app).expect("the copy is selected");
        assert_eq!([moved.x0, moved.y0, moved.width(), moved.height()], [200.0 + by[0], 200.0 + by[1], SIZE[0], SIZE[1]], "{at:?}");
    }
}

#[test]
fn a_command_drag_from_the_right_or_bottom_line_with_auto_select_off_moves_the_layer() {
    for (at, by) in [([400.0, 312.0], [40.0, 0.0]), ([250.0, 350.0], [0.0, 40.0])] {
        let mut app = app();
        app.ui.tool_options.move_auto_select = false;
        drag_with(&mut app, at, by, Modifiers::COMMAND);
        assert!(app.ui.transform.is_none(), "{at:?}: no session opens");
        let moved = frame(&app).expect("the layer stays selected");
        assert_eq!([moved.x0, moved.y0, moved.width(), moved.height()], [200.0 + by[0], 200.0 + by[1], SIZE[0], SIZE[1]], "{at:?}");
    }
}
