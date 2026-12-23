//! #18675: the live gradient's colour stops are small discs, about 11 px across in their colour, and the selected one
//! grows to about 23 px with the selection ring outside; sizes are screen pixels at any zoom. A click on a midpoint
//! leaves no stop selected, draws the midpoint as it was and records nothing. Read from what the canvas paints.

use craft::color_ui::ui::gradient::StopRef;
use egui::{Color32, Modifiers, Pos2, Rect};
use serde_json::{Value, json};

use super::selected_stop;
use crate::PhotocraftApp;
use crate::canvas::testing::{frame, press, release, to_screen, window};
use crate::state::Tool;
use photocraft_doc::LayerId;
use photocraft_engine::gradient_fill_cmds as cmds;

/// An 800 × 600 document at `zoom` (1 = 100 %) with a black → white Linear Gradient Fill layer from (100, 300) to
/// (700, 300), the Gradient tool selected.
fn document(zoom: f32) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    window(&mut app, egui::vec2(1600.0, 1100.0));
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("tools.setColors", json!({"foreground": [0.0, 0.0, 0.0, 1.0], "background": [1.0, 1.0, 1.0, 1.0]})).unwrap();
    app.run(cmds::CREATE, json!({"from": [100.0, 300.0], "to": [700.0, 300.0], "dither": false})).unwrap();
    app.run("view.actualPixels", json!({})).unwrap();
    app.ui.tool = Tool::Gradient;
    settle(&mut app);
    if zoom != 1.0 {
        let view = &mut app.ui.views[0];
        view.zoom = zoom;
        view.center = [400.0, 300.0];
        view.clear_pending();
    }
    settle(&mut app);
    let layer = app.session.active().unwrap().active_layer.expect("the fill layer is active");
    (app, layer)
}

fn settle(app: &mut PhotocraftApp) {
    for _ in 0..60 {
        frame(app);
    }
}

fn get(app: &mut PhotocraftApp) -> Value {
    app.run(cmds::GET, json!({})).unwrap()
}

fn states(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// The small untextured shapes (under 60 px across) the next frame paints, with their screen bounds and the opaque
/// colours they fill with.
fn small_shapes(app: &mut PhotocraftApp) -> Vec<(Rect, Vec<Color32>)> {
    fn flatten<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::Shape>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| flatten(s, out)),
            egui::Shape::PaintChunk(chunk) => chunk.iter().for_each(|clipped| flatten(&clipped.shape, out)),
            _ => out.push(shape),
        }
    }
    app.canvas_tools.frames.as_mut().expect("the app ran frames").record_paint();
    frame(app);
    let mut paint = app.canvas_tools.frames.as_mut().and_then(|f| f.take_paint()).expect("the frame was recorded");
    paint.textures_delta.clear();
    let mut out = Vec::new();
    for clipped in &paint.shapes {
        let mut all = Vec::new();
        flatten(&clipped.shape, &mut all);
        for shape in all {
            let fills = match shape {
                egui::Shape::Circle(c) => vec![c.fill],
                egui::Shape::Path(p) => vec![p.fill],
                egui::Shape::Mesh(m) if m.texture_id == egui::TextureId::default() => m.vertices.iter().map(|v| v.color).collect(),
                egui::Shape::Ellipse(e) => vec![e.fill],
                egui::Shape::Rect(r) => vec![r.fill],
                _ => continue,
            };
            let bounds = shape.visual_bounding_rect();
            if bounds.is_finite() && bounds.width() < 60.0 && bounds.height() < 60.0 {
                out.push((bounds, fills.into_iter().filter(|c| c.a() == 255).collect()));
            }
        }
    }
    out
}

/// How wide the control drawn at the document point `at` is on screen: the widest small shape centred there, and
/// whether one of the shapes there fills with `color`.
fn control_at(app: &mut PhotocraftApp, at: [f64; 2], color: Color32) -> (f32, bool) {
    let centre: Pos2 = to_screen(app, at);
    let there: Vec<_> = small_shapes(app).into_iter().filter(|(r, _)| r.center().distance(centre) < 1.5).collect();
    assert!(!there.is_empty(), "nothing is drawn at {at:?} ({centre:?})");
    let width = there.iter().map(|(r, _)| r.width().max(r.height())).fold(0.0, f32::max);
    (width, there.iter().any(|(_, fills)| fills.contains(&color)))
}

/// A click at the document point `at`, then the frames that settle it.
fn click(app: &mut PhotocraftApp, at: [f64; 2]) {
    press(app, at, Modifiers::NONE);
    release(app, at, Modifiers::NONE);
    settle(app);
}

#[test]
fn stops_are_small_discs_in_their_colour_and_the_selected_one_is_about_23_px() {
    let (mut app, layer) = document(1.0);
    let (start, start_black) = control_at(&mut app, [100.0, 300.0], Color32::BLACK);
    let (end, end_white) = control_at(&mut app, [700.0, 300.0], Color32::WHITE);
    for (what, size) in [("start", start), ("end", end)] {
        assert!((9.0..=13.0).contains(&size), "an unselected {what} stop draws about 11 px across, got {size}");
    }
    assert!(start_black && end_white, "each stop is filled with its own colour");
    // A click on the end selects its colour stop (#17499).
    click(&mut app, [700.0, 300.0]);
    assert_eq!(selected_stop(&app, layer), Some(StopRef::Color(1)), "the click selected the end's stop");
    let (selected, _) = control_at(&mut app, [700.0, 300.0], Color32::WHITE);
    assert!((21.0..=25.0).contains(&selected), "the selected stop draws about 23 px across, got {selected}");
    let (other, _) = control_at(&mut app, [100.0, 300.0], Color32::BLACK);
    assert!((9.0..=13.0).contains(&other), "the stop not selected stays small, got {other}");
}

#[test]
fn stop_sizes_are_screen_pixels_at_other_zooms() {
    for zoom in [0.5, 2.0] {
        let (mut app, _) = document(zoom);
        let (size, _) = control_at(&mut app, [100.0, 300.0], Color32::BLACK);
        assert!((9.0..=13.0).contains(&size), "at {} % an unselected stop draws about 11 px across, got {size}", zoom * 100.0);
    }
}

#[test]
fn a_click_on_a_midpoint_selects_no_stop_draws_it_unchanged_and_records_nothing() {
    let (mut app, layer) = document(1.0);
    // The midpoint between the two stops: its diamond sits 18 px above the line, half-way (#17496).
    let mid = [400.0, 282.0];
    let mid_screen = to_screen(&app, mid);
    let near_mid = |shapes: Vec<(Rect, Vec<Color32>)>| -> Vec<(Rect, Vec<Color32>)> {
        shapes.into_iter().filter(|(r, _)| r.center().distance(mid_screen) < 20.0).collect()
    };
    let drawn_before = near_mid(small_shapes(&mut app));
    assert!(!drawn_before.is_empty(), "the midpoint diamond is drawn");
    click(&mut app, [700.0, 300.0]);
    assert_eq!(selected_stop(&app, layer), Some(StopRef::Color(1)), "the end's stop is selected first");
    let (gradient, count) = (get(&mut app), states(&app));
    click(&mut app, mid);
    assert!(!matches!(selected_stop(&app, layer), Some(StopRef::Color(_))), "no colour stop stays selected: {:?}", selected_stop(&app, layer));
    let (end, _) = control_at(&mut app, [700.0, 300.0], Color32::WHITE);
    assert!((9.0..=13.0).contains(&end), "the end's stop is drawn unselected again, got {end}");
    assert_eq!(near_mid(small_shapes(&mut app)), drawn_before, "the clicked midpoint is drawn as it was");
    assert_eq!(get(&mut app), gradient, "the click changes nothing");
    assert_eq!(states(&app), count, "the click records no History state");
}
