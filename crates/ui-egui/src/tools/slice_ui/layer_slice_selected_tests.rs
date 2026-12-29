//! #30829: the slice New Layer Based Slice makes is the selected slice, and shows as selected with every tool.
use super::*;
use egui::epaint::ColorMode;
use egui::{Color32, Pos2, RawInput, Rect, Shape, vec2};

const COMMAND: &str = "layer.newLayerBasedSlice";

/// A 400 x 300 document with a filled layer that covers a part of it, and the Move tool.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    filled_layer(&mut app, [100, 80, 200, 120]);
    app.ui.tool = Tool::Move;
    app.ui.extras.rulers = false;
    app.ui.view.extras = true;
    app.ui.view.show.slices = true;
    app.sync_views();
    let view = &mut app.ui.views[0];
    view.zoom = 1.0;
    view.center = [200.0, 150.0];
    view.clear_pending();
    app
}

fn filled_layer(app: &mut PhotocraftApp, rect: [i32; 4]) -> u64 {
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3]})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    active_layer(app)
}

fn active_layer(app: &PhotocraftApp) -> u64 {
    app.session.active().unwrap().active_layer.unwrap().0
}

/// The origin of the selected slice.
fn selected(app: &PhotocraftApp) -> Option<SliceOrigin> {
    resolved(app, app.ui.slices.selected?).map(|slice| slice.origin)
}

fn enabled(app: &PhotocraftApp, command: SliceCommand) -> bool {
    let command = CommandRef::from(command);
    command_states(app).iter().any(|(listed, state)| *listed == command && state.is_enabled())
}

/// The colours of the closed frames the canvas draws, in order.
fn frames(app: &mut PhotocraftApp) -> Vec<Color32> {
    frames_of(app, 0)
}

fn frames_of(app: &mut PhotocraftApp, document: usize) -> Vec<Color32> {
    let ctx = app.ctx().clone();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
    let view = app.ui.views[document].clone();
    let mut output = ctx.run_ui(RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
        crate::canvas::canvas_view(app, ui, CanvasHost::main(document), rect, view.clone(), true);
    });
    output.textures_delta.clear();
    let mut found = Vec::new();
    let mut shapes: Vec<_> = output.shapes.iter().map(|item| &item.shape).collect();
    while let Some(shape) = shapes.pop() {
        match shape {
            Shape::Vec(children) => shapes.extend(children),
            Shape::PaintChunk(children) => shapes.extend(children.iter().map(|item| &item.shape)),
            Shape::Path(path) if path.closed => {
                if let ColorMode::Solid(color) = path.stroke.color {
                    found.push(color);
                }
            }
            _ => {}
        }
    }
    found
}

#[test]
fn the_new_slice_is_selected_and_the_tool_stays() {
    let mut app = app();
    app.run("slice.new", json!({"rect": [0, 0, 60, 60]})).unwrap();
    app.ui.slices.selected = Some(1);
    app.run(COMMAND, json!({})).unwrap();
    assert_eq!(selected(&app), Some(SliceOrigin::Layer));
    assert!(app.ui.tool == Tool::Move, "the active tool does not change");
    app.ui.tool = Tool::SliceSelect;
    assert!(enabled(&app, SliceCommand::Promote), "Promote is enabled at once");
}

#[test]
fn it_shows_as_selected_with_the_move_tool() {
    let mut app = app();
    app.run(COMMAND, json!({})).unwrap();
    let shown = frames(&mut app);
    let number = app.ui.slices.selected.take();
    let unselected = frames(&mut app);
    assert!(shown.len() > unselected.len(), "the selected frame is drawn: {shown:?} {unselected:?}");
    app.ui.slices.selected = number;
    app.ui.view.show.slices = false;
    assert!(frames(&mut app).len() < unselected.len(), "View > Show > Slices hides it");
}

#[test]
fn another_active_layer_keeps_it_selected() {
    let mut app = app();
    let other = active_layer(&app);
    filled_layer(&mut app, [20, 20, 60, 40]);
    app.run(COMMAND, json!({})).unwrap();
    let number = app.ui.slices.selected;
    app.run("layer.select", json!({"layer": other})).unwrap();
    assert_eq!(active_layer(&app), other);
    assert_eq!((app.ui.slices.selected, selected(&app)), (number, Some(SliceOrigin::Layer)));
}

#[test]
fn a_refused_command_keeps_the_old_selection() {
    let mut app = app();
    app.run("slice.new", json!({"rect": [0, 0, 60, 60]})).unwrap();
    app.run("view.lockSlices", json!({"on": true})).unwrap();
    app.ui.slices.selected = Some(1);
    assert!(app.run(COMMAND, json!({})).is_err());
    assert_eq!(app.ui.slices.selected, Some(1));
}

/// Not measured in the reference application (#30563): the selection stays as it was.
#[test]
fn several_new_slices_leave_the_selection_alone() {
    let mut app = app();
    let first = active_layer(&app);
    filled_layer(&mut app, [20, 20, 60, 40]);
    app.run("layer.select", json!({"layer": first, "mode": "add"})).unwrap();
    app.run(COMMAND, json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.slices.list.len(), 2);
    assert_eq!(app.ui.slices.selected, None);
}

/// The selection is a slice number, which another document can have too.
#[test]
fn another_document_shows_no_selected_frame() {
    let mut app = app();
    app.run(COMMAND, json!({})).unwrap();
    let selected = app.ui.slices.selected;
    app.run("image.duplicate", json!({})).unwrap();
    app.sync_views();
    let view = app.ui.views[0].clone();
    app.ui.views[1] = view;
    app.ui.view.extras = true;
    app.ui.view.show.slices = true;
    assert_eq!((app.session.active_index(), app.ui.slices.selected), (Some(1), selected));
    let shown = frames_of(&mut app, 1);
    app.ui.slices.selected = None;
    assert_eq!(shown.len(), frames_of(&mut app, 1).len());
}
