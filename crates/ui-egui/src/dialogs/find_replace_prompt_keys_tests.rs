//! The keyboard in Find and Replace Text's layer warning and end-of-search message: Tab visits the buttons and then
//! "Don't show again", Space ticks the focused box and leaves the message open, and Enter on it answers the message
//! as Enter does anywhere else in it.

use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_engine::Session;

use super::*;
use crate::Services;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The window with its layer warning open (`warning`: a locked type layer in a Change All) or its end message.
fn harness(warning: bool) -> H {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("type.create", json!({"text": "cat cat", "x": 10, "y": 30})).unwrap();
    if warning {
        let layer = app.run("type.create", json!({"text": "cat", "x": 10, "y": 60})).unwrap()["layer"].as_u64().unwrap();
        app.run("layer.setProps", json!({"layer": layer, "locked": true})).unwrap();
    } else {
        app.run("layer.new.layer", json!({})).unwrap();
    }
    let mut h = Harness::builder().with_size(vec2(960.0, 660.0)).build_ui_state(
        |ui, app| {
            super::show(app, ui.ctx());
            escape(app, ui.ctx());
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    open(h.state_mut()).unwrap();
    set_field(h.state_mut(), "find", json!(if warning { "cat" } else { "dog" })).unwrap();
    set_field(h.state_mut(), "replace", json!("dog")).unwrap();
    h.run_steps(4);
    command(h.state_mut(), if warning { "changeAll" } else { "find" }).unwrap();
    h.run_steps(4);
    h
}

fn focused(h: &H) -> String {
    h.query_by(|node| node.is_focused()).and_then(|node| node.accesskit_node().label()).unwrap_or_default()
}

fn tab(h: &mut H, times: usize) -> Vec<String> {
    (0..times)
        .map(|_| {
            h.key_press(Key::Tab);
            h.run_steps(2);
            focused(h)
        })
        .collect()
}

#[test]
fn the_layer_warning_tabs_through_its_buttons_then_the_box_and_space_ticks_it() {
    let mut h = harness(true);
    assert_eq!(tab(&mut h, 5), ["Skip", "Cancel", "Skip All", "Don't show again", "Skip"]);
    tab(&mut h, 3);
    h.key_press(Key::Space);
    h.run_steps(3);
    let warning = inspect(h.state()).unwrap()["warning"].clone();
    assert_eq!(warning["dontShowAgain"], true, "Space ticks the focused box and the warning stays: {warning}");
    assert_eq!(focused(&h), "Don't show again");
}

#[test]
fn enter_on_the_focused_box_answers_the_message() {
    let mut h = harness(true);
    tab(&mut h, 4);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(inspect(h.state()).unwrap()["warning"].is_null(), "Enter skips the layer");

    let mut h = harness(false);
    assert_eq!(tab(&mut h, 3), ["Don't show again", "OK", "Don't show again"]);
    h.key_press(Key::Space);
    h.run_steps(3);
    assert_eq!(inspect(h.state()).unwrap()["endMessage"]["dontShowAgain"], true);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(inspect(h.state()).is_none(), "Enter is OK, which closes the window");
}
