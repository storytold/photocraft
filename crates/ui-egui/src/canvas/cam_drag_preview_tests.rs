//! Content-Aware Move drag (#12195): the source stays, a copy of the selected pixels follows the
//! outline, and a readout beside the pointer shows the offset. The filled result stays on the
//! Transform On Drop box. Release still runs `paint.contentAwareMove`.

use photocraft_doc::Document;
use serde_json::json;

use super::{drag_doc, step};
use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use crate::state::Tool;

fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("paint.pencil", json!({"points": [[55, 55]], "size": 6, "hardness": 100, "color": "#0000ff"})).unwrap();
    app.run("select.rect", json!({"x": 40, "y": 40, "width": 40, "height": 40})).unwrap();
    app.ui.tool = tool;
    // Off, the release commits the move at once.
    app.ui.tool_options.cam_transform_on_drop = false;
    app
}

fn blue(doc: &Document, x: i32, y: i32) -> bool {
    doc.layers[0].surface().unwrap().rgba(x, y)[0] < 0.5
}

fn doc(app: &PhotocraftApp) -> std::sync::Arc<Document> {
    app.session.active().unwrap().doc.clone()
}

fn press(app: &mut PhotocraftApp) {
    tool_event(app, ToolEvent::Down { x: 50.0, y: 50.0, pressure: 1.0 }, egui::Modifiers::NONE);
}

/// The readout rows a drag to (`x`, `y`) shows, `None` without one.
fn readout(app: &mut PhotocraftApp, x: f64, y: f64) -> Option<Vec<(String, String)>> {
    let response = tool_event_response(app, ToolEvent::Move { x, y, pressure: 1.0 }, egui::Modifiers::NONE);
    Some(response.readout?.rows.into_iter().map(|(label, value)| (label.as_str().to_owned(), value)).collect())
}

fn row(label: &str, value: &str) -> (String, String) {
    (label.to_owned(), value.to_owned())
}

#[test]
fn the_readout_shows_each_direction_and_its_distance() {
    let mut app = app(Tool::ContentAwareMove);
    press(&mut app);
    assert_eq!(readout(&mut app, 150.0, 100.0), Some(vec![row("→", "100 px"), row("↓", "50 px")]));
    assert_eq!(readout(&mut app, 38.0, 20.0), Some(vec![row("←", "12 px"), row("↑", "30 px")]), "left and up turn the arrows");
}

#[test]
fn a_patch_drag_shows_no_offset_readout() {
    let mut app = app(Tool::Patch);
    press(&mut app);
    assert_eq!(readout(&mut app, 150.0, 100.0), None);
}

#[test]
fn a_drag_keeps_the_source_and_shows_a_copy_at_the_offset_until_release() {
    let mut app = app(Tool::ContentAwareMove);
    press(&mut app);
    tool_event(&mut app, ToolEvent::Move { x: 150.0, y: 100.0, pressure: 1.0 }, egui::Modifiers::NONE);
    assert!(step(&mut app, 0.0).is_none() && app.cam_preview.is_none(), "a drag does not fill the source");
    assert!(blue(&doc(&app), 55, 55) && !blue(&doc(&app), 155, 105), "the document stays as it is");

    let (shown, _) = drag_doc(&mut app).expect("the canvas shows the copy");
    assert!(blue(&shown, 155, 105), "the copy is at the offset");
    assert!(blue(&shown, 55, 55), "the source stays");
    assert_eq!(crate::canvas::tools::selection::shown_offset(&app), Some((100, 50)), "the outline follows the copy");

    // A further move moves the copy along.
    tool_event(&mut app, ToolEvent::Move { x: 190.0, y: 80.0, pressure: 1.0 }, egui::Modifiers::NONE);
    let (shown, _) = drag_doc(&mut app).expect("the copy follows");
    assert!(blue(&shown, 195, 85) && !blue(&shown, 155, 105), "the copy left its last place");

    tool_event(&mut app, ToolEvent::Up { x: 190.0, y: 80.0 }, egui::Modifiers::NONE);
    assert!(drag_doc(&mut app).is_none() && app.cam_drag.is_none(), "the copy is gone on release");
    assert_eq!(crate::canvas::tools::selection::shown_offset(&app), None);
    assert!(blue(&doc(&app), 195, 85) && !blue(&doc(&app), 55, 55), "release still moves the pixels");
    let (id, p) = app.session.journal.last().unwrap();
    assert_eq!(id, "paint.contentAwareMove");
    assert_eq!(p["offset"], json!([140, 30]));
}

#[test]
fn the_copy_is_only_the_selected_pixels() {
    let mut app = app(Tool::ContentAwareMove);
    // A blue dot just outside the selection stays where it is.
    app.run("paint.pencil", json!({"points": [[90, 55]], "size": 6, "hardness": 100, "color": "#0000ff"})).unwrap();
    app.run("select.rect", json!({"x": 40, "y": 40, "width": 40, "height": 40})).unwrap();
    press(&mut app);
    tool_event(&mut app, ToolEvent::Move { x: 150.0, y: 50.0, pressure: 1.0 }, egui::Modifiers::NONE);
    let (shown, _) = drag_doc(&mut app).expect("the canvas shows the copy");
    assert!(blue(&shown, 155, 55), "the selected dot is copied");
    assert!(!blue(&shown, 190, 55), "the dot outside the selection is not");
}

/// The copy follows the target release edits: one the user changes mid-drag (here to the red channel alone) is shown
/// at the same offset, and only the targeted colour channels change, as the move itself keeps to them.
#[test]
fn a_target_changed_mid_drag_reshapes_the_copy_to_the_targeted_channels() {
    let mut app = app(Tool::ContentAwareMove);
    press(&mut app);
    tool_event(&mut app, ToolEvent::Move { x: 150.0, y: 100.0, pressure: 1.0 }, egui::Modifiers::NONE);
    let (shown, _) = drag_doc(&mut app).expect("the canvas shows the copy");
    assert!(blue(&shown, 155, 105), "all channels: the blue copy");

    app.run("channel.target", json!({"colors": [0]})).unwrap();
    let (shown, _) = drag_doc(&mut app).expect("the copy for the new target");
    let px = shown.layers[0].surface().unwrap().rgba(155, 105);
    assert!(px[0] < 0.5, "red takes the copy's red: {px:?}");
    assert!(px[1] > 0.5 && px[2] > 0.5, "green and blue keep the white below: {px:?}");
}

/// Whether the composite shows a blue pixel at (`x`, `y`).
fn blue_shown(doc: &Document, x: i32, y: i32) -> bool {
    let px = photocraft_compose::render(doc, photocraft_geom::Rect::new(x, y, x + 1, y + 1)).into_px()[0];
    px[3] > 0.5 && px[0] < 0.5
}

/// Drags the selection from (50, 50) to (150, 100) on a layer whose mask reveals only `revealed`, and whether the
/// landing place shows blue while dragging and after release (#13066): the drag shows what release leaves.
fn drag_under_mask(revealed: [i32; 4], sample_all: bool) -> (bool, bool) {
    let mut app = app(Tool::ContentAwareMove);
    app.ui.tool_options.sample_all.content_aware_move = sample_all;
    let [x, y, width, height] = revealed;
    app.run("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
    app.run("layer.layerMask.revealSelection", json!({})).unwrap();
    app.session.active_mut().unwrap().channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::Composite;
    app.run("select.rect", json!({"x": 40, "y": 40, "width": 40, "height": 40})).unwrap();
    press(&mut app);
    tool_event(&mut app, ToolEvent::Move { x: 150.0, y: 100.0, pressure: 1.0 }, egui::Modifiers::NONE);
    let (shown, _) = drag_doc(&mut app).expect("the canvas shows the copy");
    let dragging = blue_shown(&shown, 155, 105);
    tool_event(&mut app, ToolEvent::Up { x: 150.0, y: 100.0 }, egui::Modifiers::NONE);
    (dragging, blue_shown(&doc(&app), 155, 105))
}

/// A layer mask that hides the landing place hides the copy there, as it hides the moved pixels once released.
#[test]
fn the_copy_is_hidden_where_the_layer_mask_hides_the_landing_place() {
    for sample_all in [false, true] {
        let (dragging, released) = drag_under_mask([40, 40, 40, 40], sample_all);
        assert_eq!(dragging, released, "the drag shows what release leaves (sample all layers: {sample_all})");
        assert!(!released, "the mask hides the landing place (sample all layers: {sample_all})");
    }
}

/// A mask that hides the source and reveals the landing place: the moved pixels show there, in the drag and after.
#[test]
fn the_copy_of_pixels_the_layer_mask_hides_shows_where_the_mask_reveals() {
    for sample_all in [false, true] {
        let (dragging, released) = drag_under_mask([140, 90, 40, 40], sample_all);
        assert_eq!(dragging, released, "the drag shows what release leaves (sample all layers: {sample_all})");
    }
}
