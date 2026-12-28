//! #30830: New Layer Based Slice turns hidden slices back on (View › Show › Slices, View › Extras).
use super::*;
use egui::{Pos2, RawInput, Rect, Shape, vec2};

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.extras.rulers = false;
    app.sync_views();
    let view = &mut app.ui.views[0];
    view.zoom = 1.0;
    view.center = [200.0, 150.0];
    view.clear_pending();
    app
}

fn set_flags(app: &mut PhotocraftApp, extras: bool, slices: bool) {
    app.ui.view.extras = extras;
    app.ui.view.show.slices = slices;
}

fn flags(app: &PhotocraftApp) -> (bool, bool) {
    (app.ui.view.extras, app.ui.view.show.slices)
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

/// The slice number badges (two digits, "01") the canvas draws.
fn badges(app: &mut PhotocraftApp) -> Vec<String> {
    let ctx = app.ctx().clone();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
    let view = app.ui.views[0].clone();
    let mut output = ctx.run_ui(RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
        crate::canvas::canvas_view(app, ui, CanvasHost::main(0), rect, view.clone(), true);
    });
    output.textures_delta.clear();
    let mut found = Vec::new();
    let mut shapes: Vec<_> = output.shapes.iter().map(|item| &item.shape).collect();
    while let Some(shape) = shapes.pop() {
        match shape {
            Shape::Vec(children) => shapes.extend(children),
            Shape::PaintChunk(children) => shapes.extend(children.iter().map(|item| &item.shape)),
            Shape::Text(text) if text.galley.text().len() == 2 && text.galley.text().bytes().all(|c| c.is_ascii_digit()) => {
                found.push(text.galley.text().to_owned());
            }
            _ => {}
        }
    }
    found
}

#[test]
fn hidden_show_slices_comes_on_and_the_slice_is_drawn() {
    let mut app = app();
    set_flags(&mut app, true, false);
    assert!(badges(&mut app).is_empty());
    let steps = history(&app);
    app.run("layer.newLayerBasedSlice", json!({})).unwrap();
    assert_eq!(flags(&app), (true, true));
    assert_eq!(history(&app), steps + 1, "only the slice is a history state");
    assert!(!badges(&mut app).is_empty(), "the new slice is drawn with the Move tool");
}

#[test]
fn hidden_extras_comes_on() {
    let mut app = app();
    set_flags(&mut app, false, true);
    let steps = history(&app);
    app.run("layer.newLayerBasedSlice", json!({})).unwrap();
    assert_eq!(flags(&app), (true, true));
    assert_eq!(history(&app), steps + 1);
    assert!(!badges(&mut app).is_empty());
}

/// Not measured in the reference application: both off keeps today's behaviour (nothing changes).
#[test]
fn both_off_stay_as_they_are() {
    let mut app = app();
    set_flags(&mut app, false, false);
    app.run("layer.newLayerBasedSlice", json!({})).unwrap();
    assert_eq!(flags(&app), (false, false));
}

#[test]
fn both_on_stay_on() {
    let mut app = app();
    set_flags(&mut app, true, true);
    app.run("layer.newLayerBasedSlice", json!({})).unwrap();
    assert_eq!(flags(&app), (true, true));
}

#[test]
fn locked_slices_refuse_the_command_and_change_neither_flag() {
    let mut app = app();
    set_flags(&mut app, true, false);
    app.run("view.lockSlices", json!({"on": true})).unwrap();
    let steps = history(&app);
    assert!(app.run("layer.newLayerBasedSlice", json!({})).is_err());
    assert_eq!(flags(&app), (true, false));
    assert_eq!(history(&app), steps);
}

#[test]
fn a_greyed_command_changes_neither_flag() {
    let mut app = app();
    // The Background layer can't have a layer-based slice.
    app.run("file.new", json!({"width": 100, "height": 80, "background": "white"})).unwrap();
    app.sync_views();
    set_flags(&mut app, false, true);
    assert!(app.run("layer.newLayerBasedSlice", json!({})).is_err());
    assert_eq!(flags(&app), (false, true));
    set_flags(&mut app, true, false);
    assert!(app.run("layer.newLayerBasedSlice", json!({})).is_err());
    assert_eq!(flags(&app), (true, false));
}

/// Show flags are kept per document (#18534): the flags turned on are the active document's.
#[test]
fn only_the_active_documents_flags_change() {
    let mut app = app();
    set_flags(&mut app, true, false);
    app.run("file.new", json!({"width": 100, "height": 80, "background": "white"})).unwrap();
    app.sync_views();
    set_flags(&mut app, true, false);
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#00ff00"})).unwrap();
    app.run("layer.newLayerBasedSlice", json!({})).unwrap();
    assert_eq!(flags(&app), (true, true));
    app.run("document.activate", json!({"document": 0})).unwrap();
    app.sync_views();
    assert_eq!(app.session.active_index(), Some(0));
    assert_eq!(flags(&app), (true, false), "the other document keeps Slices off");
}
