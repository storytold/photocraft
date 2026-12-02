//! #17608: Escape during a Brush stroke keeps the stroke and adds one Brush Tool history state.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{key, move_to, press, release};
use crate::state::Tool;

const NONE: Modifiers = Modifiers::NONE;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 200, "height": 150, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 30.0, "hardness": 1.0, "opacity": 1.0, "smoothing": {"amount": 0.0}}})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    app
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn alpha(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().map_or(0.0, |s| s.rgba(x, y)[3])
}

fn last_name(app: &PhotocraftApp) -> String {
    app.session.active().unwrap().history.undo_label().unwrap_or_default().to_string()
}

#[test]
fn escape_mid_stroke_keeps_the_brush_stroke() {
    let mut app = app();
    let before = steps(&app);
    press(&mut app, [50.0, 70.0], NONE);
    move_to(&mut app, [150.0, 70.0], NONE);
    assert_eq!(steps(&app), before, "nothing committed while dragging");
    key(&mut app, egui::Key::Escape, NONE);
    assert_eq!(steps(&app), before + 1, "Escape commits one Brush Tool state");
    assert_eq!(last_name(&app), "Brush Tool");
    assert!(alpha(&app, 100, 70) > 0.5, "paint stays on the layer");
    move_to(&mut app, [180.0, 70.0], NONE);
    release(&mut app, [180.0, 70.0], NONE);
    assert_eq!(steps(&app), before + 1, "release after Escape adds no state");
}

#[test]
fn escape_right_after_press_keeps_the_dab() {
    let mut app = app();
    let before = steps(&app);
    press(&mut app, [80.0, 60.0], NONE);
    key(&mut app, egui::Key::Escape, NONE);
    assert_eq!(steps(&app), before + 1);
    assert_eq!(last_name(&app), "Brush Tool");
    assert!(alpha(&app, 80, 60) > 0.5, "the press dab stays");
}

#[test]
fn mixer_escape_still_discards() {
    let mut app = app();
    app.ui.tool = Tool::MixerBrush;
    app.sync_views();
    let before = steps(&app);
    press(&mut app, [50.0, 70.0], NONE);
    move_to(&mut app, [120.0, 70.0], NONE);
    key(&mut app, egui::Key::Escape, NONE);
    release(&mut app, [120.0, 70.0], NONE);
    assert_eq!(steps(&app), before, "Mixer Escape keeps today's discard");
}
