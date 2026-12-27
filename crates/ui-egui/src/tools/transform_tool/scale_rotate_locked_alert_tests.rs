//! #28316: with the Background among several selected layers, Edit > Transform > Scale and Rotate say
//! "Could not transform because the layer is locked.", and every locked-layer alert of a transform has the error icon.

use egui::accesskit::Role;
use egui::{Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::menus::invoke;
use crate::state::Tool;

const TRANSFORM_LOCKED: &str = "Could not transform because the layer is locked.";
const FREE_TRANSFORM_LOCKED: &str = "Could not complete the Free Transform command because the layer is locked.";

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The Background and a pixel layer A, both selected, with the Move tool's transform controls on.
fn background_and_a() -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_pixels_per_point(1.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for (command, params) in [
            ("file.new", json!({"width": 600, "height": 400, "background": "white"})),
            ("layer.new.layer", json!({"name": "A"})),
            ("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 150})),
            ("edit.fill", json!({"contents": "color", "color": "#ff0000"})),
            ("select.deselect", json!({})),
        ] {
            app.run(command, params).unwrap();
        }
        let background = app.session.active().unwrap().doc.layers[0].id;
        app.run("layer.select", json!({"layer": background.0, "mode": "add"})).unwrap();
        app.ui.tool = Tool::Move;
        app.ui.tool_options.move_show_transform = true;
        app.ui.tool_options.move_auto_select = false;
        app
    });
    h.run_steps(4);
    let view = &mut h.state_mut().ui.views[0];
    view.zoom = 1.0;
    view.center = [300.0, 200.0];
    view.clear_pending();
    h.run_steps(30);
    h
}

/// The drawn alert says `message` beside the error icon, no box opened, and Escape closes the alert.
fn assert_refused(h: &mut AppHarness, message: &str, what: &str) {
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Label, message).is_some(), "{what}: {message}");
    assert!(h.query_by_role_and_label(Role::Label, "Error").is_some(), "{what}: the error icon");
    assert!(h.state().ui.transform.is_none(), "{what}: no box opens");
    h.key_press_modifiers(Modifiers::NONE, Key::Escape);
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Label, message).is_none(), "{what}: Escape closes the alert");
}

#[test]
fn the_menu_commands_refuse_the_background_with_their_text_and_the_error_icon() {
    let mut h = background_and_a();
    let before = h.state().session.active().unwrap().doc.clone();
    for (id, message) in
        [("edit.transform.scale", TRANSFORM_LOCKED), ("edit.transform.rotate", TRANSFORM_LOCKED), ("edit.freeTransform", FREE_TRANSFORM_LOCKED)]
    {
        let ctx = h.ctx.clone();
        // An automation caller reads the text the alert shows.
        assert_eq!(invoke(h.state_mut(), &ctx, id, json!({})), Err(message.to_string()), "{id}");
        assert_refused(&mut h, message, id);
    }
    assert!(h.state().session.active().unwrap().doc == before, "nothing changed");
}

#[test]
fn dragging_a_transform_handle_shows_the_error_icon() {
    let mut h = background_and_a();
    let before = h.state().session.active().unwrap().doc.clone();
    // The controls frame the Background too: their bottom-right corner is the canvas's.
    let corner = testing::to_screen(h.state(), [600.0, 400.0]);
    h.hover_at(corner);
    h.run_steps(2);
    h.event(egui::Event::PointerButton { pos: corner, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(2);
    let inside = corner - egui::vec2(60.0, 40.0);
    h.hover_at(inside);
    h.run_steps(2);
    h.event(egui::Event::PointerButton { pos: inside, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    assert_refused(&mut h, TRANSFORM_LOCKED, "handle drag");
    assert!(h.state().session.active().unwrap().doc == before, "nothing changed");
}
