//! What the live overlay's canvas tests share: an 800 × 600 document at 100 % zoom, as the reference application was
//! measured in, with a live Gradient Fill layer, and the gestures on it.

use egui::Modifiers;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing::{frame, move_to, press, release, window};
use crate::state::Tool;
use photocraft_doc::LayerId;
use photocraft_engine::gradient_fill_cmds as cmds;

/// The document with a `style` gradient from `from` to `to` and its colour `stops`, the Gradient tool selected and the
/// fill layer active.
pub(super) fn document(style: &str, from: [f64; 2], to: [f64; 2], stops: Value) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    window(&mut app, egui::vec2(1600.0, 1100.0));
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("view.actualPixels", json!({})).unwrap();
    app.run(cmds::CREATE, json!({"from": from, "to": to, "style": style, "dither": false, "stops": stops})).unwrap();
    app.ui.tool = Tool::Gradient;
    frame(&mut app);
    let layer = app.session.active().unwrap().active_layer.expect("the fill layer is active");
    (app, layer)
}

/// Moves the clock past the double-click time, so the next press is a fresh click.
pub(super) fn settle(app: &mut PhotocraftApp) {
    app.canvas_tools.frames.as_mut().expect("the frames ran").advance(1.0);
    frame(app);
}

pub(super) fn click(app: &mut PhotocraftApp, at: [f64; 2]) {
    press(app, at, Modifiers::NONE);
    release(app, at, Modifiers::NONE);
    settle(app);
}

/// A drag from `from` through `via` to `to`, in document pixels, with `mods` held throughout.
pub(super) fn drag_via(app: &mut PhotocraftApp, from: [f64; 2], via: [f64; 2], to: [f64; 2], mods: Modifiers) {
    press(app, from, mods);
    move_to(app, via, mods);
    move_to(app, to, mods);
    release(app, to, mods);
    settle(app);
}

/// A drag from `from` to `to` through the point between.
pub(super) fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    drag_via(app, from, [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0], to, mods);
}

pub(super) fn get(app: &mut PhotocraftApp) -> Value {
    app.run(cmds::GET, json!({})).unwrap()
}

pub(super) fn number(g: &Value, key: &str) -> f64 {
    g[key].as_f64().unwrap_or_else(|| panic!("`{key}` in {g}"))
}

/// The colour stops' locations.
pub(super) fn locations(app: &mut PhotocraftApp) -> Vec<f64> {
    get(app)["stops"].as_array().unwrap().iter().map(|s| s[0].as_f64().unwrap()).collect()
}

pub(super) fn layers(app: &PhotocraftApp) -> Vec<LayerId> {
    app.session.active().unwrap().doc.layers.iter().map(|l| l.id).collect()
}

pub(super) fn states(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

pub(super) fn label(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_string)
}

/// The line of `g` runs from `from` to `to`, to within the pixel the pointer is in.
pub(super) fn assert_line(g: &Value, from: [f64; 2], to: [f64; 2], what: &str) {
    for (key, want) in [("from", from), ("to", to)] {
        let at = [g[key][0].as_f64().unwrap(), g[key][1].as_f64().unwrap()];
        assert!((at[0] - want[0]).abs() < 0.6 && (at[1] - want[1]).abs() < 0.6, "{what}: `{key}` {at:?}, want {want:?}");
    }
}
