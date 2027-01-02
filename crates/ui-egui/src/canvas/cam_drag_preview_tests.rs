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
    app.run("file.new", json!({"width": 100, "height": 70})).unwrap();
    app.run("paint.pencil", json!({"points": [[18, 18]], "size": 6, "hardness": 100, "color": "#0000ff"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 16, "height": 16})).unwrap();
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
    tool_event(app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, egui::Modifiers::NONE);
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
    assert_eq!(readout(&mut app, 76.0, 46.0), Some(vec![row("→", "60 px"), row("↓", "30 px")]));
    assert_eq!(readout(&mut app, 6.0, 2.0), Some(vec![row("←", "10 px"), row("↑", "14 px")]), "left and up turn the arrows");
}

#[test]
fn a_patch_drag_shows_no_offset_readout() {
    let mut app = app(Tool::Patch);
    press(&mut app);
    assert_eq!(readout(&mut app, 76.0, 46.0), None);
}

#[test]
fn a_drag_keeps_the_source_and_shows_a_copy_at_the_offset_until_release() {
    let mut app = app(Tool::ContentAwareMove);
    let steps = app.session.active().unwrap().history.past_len();
    press(&mut app);
    tool_event(&mut app, ToolEvent::Move { x: 76.0, y: 46.0, pressure: 1.0 }, egui::Modifiers::NONE);
    // Resting past the settle time does not swap in the filled result either.
    for now in [0.0, 1000.0, 1001.0 + super::SETTLE_S * 1000.0] {
        assert!(step(&mut app, now).is_none() && app.cam_preview.is_none(), "a drag does not fill the source");
    }
    assert!(blue(&doc(&app), 18, 18) && !blue(&doc(&app), 78, 48), "the document stays as it is");

    let (shown, _) = drag_doc(&mut app).expect("the canvas shows the copy");
    assert!(blue(&shown, 78, 48), "the copy is at the offset");
    assert!(blue(&shown, 18, 18), "the source stays");
    assert_eq!(crate::canvas::tools::selection::shown_offset(&app), Some((60, 30)), "the outline follows the copy");

    // A further move moves the copy along.
    tool_event(&mut app, ToolEvent::Move { x: 56.0, y: 26.0, pressure: 1.0 }, egui::Modifiers::NONE);
    let (shown, _) = drag_doc(&mut app).expect("the copy follows");
    assert!(blue(&shown, 58, 28) && !blue(&shown, 78, 48), "the copy left its last place");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps, "a drag records nothing");

    tool_event(&mut app, ToolEvent::Up { x: 56.0, y: 26.0 }, egui::Modifiers::NONE);
    assert!(drag_doc(&mut app).is_none() && app.cam_drag.is_none(), "the copy is gone on release");
    assert!(step(&mut app, 3000.0).is_none() && app.cam_preview.is_none(), "no box, so no preview after release");
    assert_eq!(crate::canvas::tools::selection::shown_offset(&app), None);
    assert!(blue(&doc(&app), 58, 28) && !blue(&doc(&app), 18, 18), "release still moves the pixels");
    let (id, p) = app.session.journal.last().unwrap();
    assert_eq!(id, "paint.contentAwareMove");
    assert_eq!(p["offset"], json!([40, 10]));
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
}

#[test]
fn the_copy_is_only_the_selected_pixels() {
    let mut app = app(Tool::ContentAwareMove);
    // One blue dot lies between two selected pieces, inside their bounds but not selected, and one in the narrow piece.
    app.run("select.deselect", json!({})).unwrap();
    app.run("paint.pencil", json!({"points": [[32, 18]], "size": 6, "hardness": 100, "color": "#0000ff"})).unwrap();
    app.run("paint.pencil", json!({"points": [[39, 18]], "size": 4, "hardness": 100, "color": "#0000ff"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 16, "height": 16})).unwrap();
    app.run("select.rect", json!({"x": 38, "y": 10, "width": 2, "height": 16, "mode": "add"})).unwrap();
    press(&mut app);
    tool_event(&mut app, ToolEvent::Move { x: 76.0, y: 16.0, pressure: 1.0 }, egui::Modifiers::NONE);
    let (shown, _) = drag_doc(&mut app).expect("the canvas shows the copy");
    assert!(blue(&shown, 78, 18) && blue(&shown, 99, 18), "the dots in both selected pieces are copied");
    assert!(blue(&shown, 32, 18) && !blue(&shown, 92, 18), "the unselected dot stays and is not copied");
}

/// The copy follows the target release edits: one the user changes mid-drag (here to the red channel alone) is shown
/// at the same offset, and only the targeted colour channels change, as the move itself keeps to them.
#[test]
fn a_target_changed_mid_drag_reshapes_the_copy_to_the_targeted_channels() {
    let mut app = app(Tool::ContentAwareMove);
    press(&mut app);
    tool_event(&mut app, ToolEvent::Move { x: 76.0, y: 46.0, pressure: 1.0 }, egui::Modifiers::NONE);
    let (shown, _) = drag_doc(&mut app).expect("the canvas shows the copy");
    assert!(blue(&shown, 78, 48), "all channels: the blue copy");

    app.run("channel.target", json!({"colors": [0]})).unwrap();
    let (shown, _) = drag_doc(&mut app).expect("the copy for the new target");
    let px = shown.layers[0].surface().unwrap().rgba(78, 48);
    assert!(px[0] < 0.5, "red takes the copy's red: {px:?}");
    assert!(px[1] > 0.5 && px[2] > 0.5, "green and blue keep the white below: {px:?}");
}

#[test]
fn rgba_drag_copy_matches_the_converted_backdrop_at_each_depth() {
    use photocraft_doc::{ColorMode, Layer, SampleType, Size};
    use photocraft_geom::Rect;

    // The offset lands partly outside the canvas and crosses x=256. Its last pixel is in
    // an untouched tile and the adjacent source pixel is transparent.
    let source = Rect::new(0, 0, 4, 1);
    let offset = [254, 1];
    let destination = Rect::new(254, 1, 257, 2);
    let pixels = [[0.8, 0.2, 0.4, 0.5], [0.6, 0.4, 0.1, 0.0], [0.9, 0.6, 0.2, 0.75], [0.2, 0.3, 0.4, 1.0]];

    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let mut doc = Document::new("copy", Size::new(257, 4), ColorMode::Rgb, depth);
        doc.layers.push(Layer::raster("Pixels", doc.pixel_format()));
        let layer = doc.layers[0].id;
        let surface = doc.layers[0].surface_mut().unwrap();
        let format = surface.format();
        assert!(format.alpha, "{depth:?}");
        let red = if depth == SampleType::F32 { 1.5 } else { 0.125 };
        surface.write_pixel(254, 1, &[red, 0.625, 0.25, 0.75]);
        surface.write_pixel(255, 1, &[0.125, 0.625, 0.25, 0.25]);

        let mut backdrop = [[0.0; 4]; 3];
        surface.read_rgba_into(destination, &mut backdrop);
        let mut expected = surface.clone();
        for (index, (s, d)) in pixels.into_iter().zip(backdrop).enumerate().filter(|(_, (s, _))| s[3] > 0.0) {
            let alpha = s[3] + d[3] * (1.0 - s[3]);
            let channel = |i: usize| (s[i] * s[3] + d[i] * d[3] * (1.0 - s[3])) / alpha;
            expected.write_pixel(destination.x0 + index as i32, 1, &[channel(0), channel(1), channel(2), alpha]);
        }

        let (shown, changed) = super::with_copy(&doc, layer, &json!({}), None, source, &pixels, offset).unwrap();
        assert_eq!(changed, destination);
        let samples = shown.layers[0].surface().unwrap().read_region(doc.bounds());
        assert_eq!(samples, expected.read_region(doc.bounds()), "{depth:?}");
    }
}

/// Whether the composite shows a blue pixel at (`x`, `y`).
fn blue_shown(doc: &Document, x: i32, y: i32) -> bool {
    let px = photocraft_compose::render(doc, photocraft_geom::Rect::new(x, y, x + 1, y + 1)).into_px()[0];
    px[3] > 0.5 && px[0] < 0.5
}

/// Under a layer mask the drag shows at the landing place what release leaves there (#13066), with Sample All Layers
/// off and on.
#[test]
fn a_drag_under_a_layer_mask_shows_what_release_leaves() {
    let mut app = app(Tool::ContentAwareMove);
    let steps = app.session.active().unwrap().history.past_len();
    // The rectangle the mask reveals, and whether the moved dot shows with Sample All Layers off and on. Sampling all
    // layers takes the source as it shows, so a hidden one moves nothing visible.
    for (case, [x, y, width, height], shows) in [
        ("only the source is revealed", [10, 10, 16, 16], [false, false]),
        ("the source and the landing place are revealed", [10, 10, 80, 50], [true, true]),
        ("only the landing place is revealed", [70, 40, 16, 16], [true, false]),
    ] {
        app.run("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
        app.run("layer.layerMask.revealSelection", json!({})).unwrap();
        app.session.active_mut().unwrap().channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::Composite;
        // Making the mask targets it; edit the layer's pixels instead, as a click on the layer thumbnail does.
        app.ui.mask_target = false;
        app.run("select.rect", json!({"x": 10, "y": 10, "width": 16, "height": 16})).unwrap();
        for (sample_all, shows) in [false, true].into_iter().zip(shows) {
            app.ui.tool_options.sample_all.content_aware_move = sample_all;
            press(&mut app);
            tool_event(&mut app, ToolEvent::Move { x: 76.0, y: 46.0, pressure: 1.0 }, egui::Modifiers::NONE);
            let (shown, _) = drag_doc(&mut app).expect("the canvas shows the copy");
            assert_eq!(blue_shown(&shown, 78, 48), shows, "dragging: {case}, sample all layers: {sample_all}");
            let before = app.session.active().unwrap().history.past_len();
            let journaled = app.session.journal.len();
            tool_event(&mut app, ToolEvent::Up { x: 76.0, y: 46.0 }, egui::Modifiers::NONE);
            assert_eq!(app.session.active().unwrap().history.past_len(), before + 1, "release records one step");
            assert_eq!(app.session.journal.len(), journaled + 1);
            assert_eq!(app.session.journal.last().unwrap().0, "paint.contentAwareMove");
            assert_eq!(blue_shown(&doc(&app), 78, 48), shows, "released: {case}, sample all layers: {sample_all}");
            app.run("edit.undo", json!({})).unwrap();
        }
        while app.session.active().unwrap().history.past_len() > steps {
            app.run("edit.undo", json!({})).unwrap();
        }
    }
}
