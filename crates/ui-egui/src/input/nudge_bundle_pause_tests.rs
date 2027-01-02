//! #18141: arrow-key nudges a few seconds apart are still one "Nudge" state with the default
//! preferences, and a click on the canvas between two nudges starts a new one.

use egui::{Key, Modifiers};
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// The Move tool over a layer with a red square.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 40, "y": 40, "width": 20, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    testing::shown(&mut app);
    app
}

fn bounds(app: &PhotocraftApp) -> Rect {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds()
}

fn nudges(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().iter().filter(|e| *e == "Nudge").count()
}

fn nudge(app: &mut PhotocraftApp) {
    testing::key(app, Key::ArrowRight, Modifiers::NONE);
}

#[test]
fn nudges_four_seconds_apart_are_one_state_by_default() {
    let mut a = app();
    let start = bounds(&a);
    for _ in 0..3 {
        nudge(&mut a);
        a.canvas_tools.frames.as_mut().expect("the frames ran").advance(4.0);
    }
    nudge(&mut a);
    assert_eq!(bounds(&a).x0, start.x0 + 4);
    assert_eq!(nudges(&a), 1, "four nudges with four seconds between them are one state");
    a.session.undo();
    assert_eq!(bounds(&a), start, "one Undo takes the whole run back");
}

#[test]
fn a_canvas_click_between_nudges_starts_a_new_state() {
    let mut a = app();
    // Auto-Select off: the click picks no layer, so it changes nothing in the document.
    a.ui.tool_options.move_auto_select = false;
    let start = bounds(&a);
    nudge(&mut a);
    nudge(&mut a);
    let seen = crate::nudge_bundle::Seen::of(a.session.active().unwrap());
    let steps = a.session.active().unwrap().history.past_len();
    testing::click(&mut a, [52.0, 50.0], Modifiers::NONE);
    assert_eq!(a.session.active().unwrap().history.past_len(), steps, "the click itself is no History state");
    assert_eq!(crate::nudge_bundle::Seen::of(a.session.active().unwrap()), seen, "nor any other change");
    nudge(&mut a);
    assert_eq!(bounds(&a).x0, start.x0 + 3);
    assert_eq!(nudges(&a), 2, "the nudge after the click is a state of its own");
    a.session.undo();
    assert_eq!(bounds(&a).x0, start.x0 + 2, "Undo takes back only the nudge after the click");
}
