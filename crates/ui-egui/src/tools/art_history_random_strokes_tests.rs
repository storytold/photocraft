//! #31194: every Art History Brush press paints its own random strokes, and the recorded command
//! paints the same ones again.

use std::collections::HashSet;

use egui::Modifiers;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// The Art History Brush over a black fill; its source, the opening state, is evenly white.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 500, "height": 250, "background": "white"})).unwrap();
    app.run("tools.setColors", json!({"foreground": [0.0, 0.0, 0.0, 1.0]})).unwrap();
    app.run("edit.fill", json!({"contents": "foreground"})).unwrap();
    app.ui.tool = Tool::ArtHistoryBrush;
    app
}

fn click(app: &mut PhotocraftApp, x: f64, y: f64) {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x, y }, Modifiers::NONE);
    assert!(!app.ui.status_error, "{}", app.ui.status);
}

/// The pixels painted so far, relative to (`cx`, `cy`).
fn figure(app: &PhotocraftApp, cx: i32, cy: i32) -> HashSet<(i32, i32)> {
    let s = app.session.documents()[0].doc.layers[0].surface().unwrap();
    (0..250).flat_map(|y| (0..500).map(move |x| (x, y))).filter(|&(x, y)| s.rgba(x, y)[0] > 0.0).map(|(x, y)| (x - cx, y - cy)).collect()
}

/// Every RGBA value of the layer, row by row: what the position set of [`figure`] leaves out.
fn pixels(app: &PhotocraftApp) -> Vec<[f32; 4]> {
    let s = app.session.documents()[0].doc.layers[0].surface().unwrap();
    (0..250).flat_map(|y| (0..500).map(move |x| (x, y))).map(|(x, y)| s.rgba(x, y)).collect()
}

fn last_stroke(app: &PhotocraftApp) -> Value {
    app.session.journal.iter().rev().find(|(id, _)| id == "paint.artHistoryBrush").unwrap().1.clone()
}

#[test]
fn clicks_at_two_places_paint_different_figures() {
    let mut app = app();
    click(&mut app, 125.0, 125.0);
    let left = figure(&app, 125, 125);
    app.run("edit.undo", json!({})).unwrap();
    click(&mut app, 375.0, 125.0);
    let right = figure(&app, 375, 125);
    assert!(!left.is_empty() && !right.is_empty());
    assert!(left != right, "the second figure is the first one moved");
}

#[test]
fn a_second_click_in_the_same_place_paints_new_pixels() {
    let mut app = app();
    click(&mut app, 250.0, 125.0);
    let first = figure(&app, 250, 125);
    click(&mut app, 250.0, 125.0);
    assert!(figure(&app, 250, 125).difference(&first).count() > 0, "the second click stays inside the first one's outline");
}

#[test]
fn the_recorded_stroke_paints_the_same_again() {
    let mut app = app();
    click(&mut app, 250.0, 125.0);
    let painted = figure(&app, 250, 125);
    let values = pixels(&app);
    let params = last_stroke(&app);
    app.run("edit.undo", json!({})).unwrap();
    app.run("paint.artHistoryBrush", params).unwrap();
    assert!(figure(&app, 250, 125) == painted, "the same params give other strokes");
    assert!(pixels(&app) == values, "the same params paint the same positions with other values");
}

#[test]
fn a_seed_that_is_not_a_32_bit_whole_number_is_refused() {
    let mut app = app();
    let mut paint = |seed: &Value| app.run("paint.artHistoryBrush", json!({"points": [[250, 125]], "size": 20, "seed": seed}));
    for seed in [json!(-1), json!(1.5), json!(u64::from(u32::MAX) + 1), json!("7")] {
        let refusal = paint(&seed).unwrap_err().to_string();
        assert!(refusal.contains("`seed`"), "{seed}: {refusal}");
    }
    for seed in [json!(u32::MAX), json!(7.0)] {
        paint(&seed).unwrap_or_else(|e| panic!("{seed}: {e}"));
    }
}
