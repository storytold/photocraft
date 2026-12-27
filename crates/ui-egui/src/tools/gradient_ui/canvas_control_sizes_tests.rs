//! #18675: the live gradient's colour stops are small discs, about 11 px across in their colour, and the selected one
//! grows to about 23 px with the selection ring outside; sizes are screen pixels at any zoom. A click on a midpoint
//! leaves no stop selected, draws the midpoint as it was and records nothing. Read from what the canvas paints.

use craft::color_ui::ui::gradient::StopRef;
use egui::{Color32, Pos2, Rect};
use serde_json::json;

use super::canvas_testing::{click, document, get, states};
use super::selected_stop;
use crate::PhotocraftApp;
use crate::canvas::testing::{frame, shown, to_screen};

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

#[test]
fn stops_are_small_discs_the_selected_one_larger_and_a_clicked_midpoint_changes_nothing() {
    let (mut app, layer) = document("linear", [100.0, 300.0], [700.0, 300.0], json!([[0, "#000000"], [1, "#ffffff"]]));
    let (small, large) = (9.0..=13.0, 21.0..=25.0);
    let (start, start_black) = control_at(&mut app, [100.0, 300.0], Color32::BLACK);
    let (end, end_white) = control_at(&mut app, [700.0, 300.0], Color32::WHITE);
    assert!(small.contains(&start) && small.contains(&end), "an unselected stop draws about 11 px across, got {start} and {end}");
    assert!(start_black && end_white, "each stop is filled with its own colour");
    // The midpoint between the two stops: its diamond sits 18 px above the line, half-way (#17496).
    let mid = [400.0, 282.0];
    let mid_screen = to_screen(&app, mid);
    let near_mid = |shapes: Vec<(Rect, Vec<Color32>)>| -> Vec<(Rect, Vec<Color32>)> {
        shapes.into_iter().filter(|(r, _)| r.center().distance(mid_screen) < 20.0).collect()
    };
    let drawn_before = near_mid(small_shapes(&mut app));
    assert!(!drawn_before.is_empty(), "the midpoint diamond is drawn");

    // A click on the end selects its colour stop (#17499).
    click(&mut app, [700.0, 300.0]);
    assert_eq!(selected_stop(&app, layer), Some(StopRef::Color(1)), "the click selected the end's stop");
    let (selected, _) = control_at(&mut app, [700.0, 300.0], Color32::WHITE);
    let (other, _) = control_at(&mut app, [100.0, 300.0], Color32::BLACK);
    assert!(large.contains(&selected), "the selected stop draws about 23 px across, got {selected}");
    assert!(small.contains(&other), "the stop not selected stays small, got {other}");

    let (gradient, count) = (get(&mut app), states(&app));
    click(&mut app, mid);
    assert!(!matches!(selected_stop(&app, layer), Some(StopRef::Color(_))), "no colour stop stays selected: {:?}", selected_stop(&app, layer));
    let (end, _) = control_at(&mut app, [700.0, 300.0], Color32::WHITE);
    assert!(small.contains(&end), "the end's stop is drawn unselected again, got {end}");
    assert_eq!(near_mid(small_shapes(&mut app)), drawn_before, "the clicked midpoint is drawn as it was");
    assert_eq!(get(&mut app), gradient, "the click changes nothing");
    assert_eq!(states(&app), count, "the click records no History state");

    let view = &mut app.ui.views[0];
    view.zoom = 2.0;
    view.center = [100.0, 300.0];
    view.clear_pending();
    shown(&mut app);
    let (zoomed, _) = control_at(&mut app, [100.0, 300.0], Color32::BLACK);
    assert!(small.contains(&zoomed), "at 200 % an unselected stop is as large on the screen, got {zoomed}");
}
