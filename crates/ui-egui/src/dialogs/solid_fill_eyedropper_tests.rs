//! #27184: while the picker of a Solid Color fill layer (changing one or creating one) or of a shape's solid fill opened
//! through Layer Content Options… is open, the Eyedropper is the active tool, a click on the image samples with its Sample
//! setting into the picker, and the foreground stays. Closing the picker brings the previous tool back.

use craft::color_ui::ui::{ColorPickerDialog, SampleSize, SampleSource};
use serde_json::json;

use crate::PhotocraftApp;
use crate::color_picker_ui::{rgb_hex, testing};
use crate::state::Tool;

/// 40 x 20 transparent document: a red shape layer, then a green one over it, the red one selected; Brush active,
/// Point Sample, Sample: Current Layer.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 20, "background": "transparent"})).unwrap();
    let below = app.run("shape.create", json!({"kind": "rect", "rect": [0, 0, 40, 20], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [0, 0, 40, 20], "fill": "#00ff00"})).unwrap();
    app.run("layer.select", json!({"layer": below})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Brush);
    app.ui.tool_options.eyedropper.size = SampleSize::Point;
    app.ui.tool_options.eyedropper.source = SampleSource::Current;
    app
}

fn click(app: &mut PhotocraftApp) {
    crate::canvas::testing::clear_of_dialogs(app, [10.0, 10.0]);
    crate::canvas::testing::click(app, [10.0, 10.0], egui::Modifiers::NONE);
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn cancel(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.cancel::<ColorPickerDialog>(&ctx));
    // The picker's close, which hands the tool back, runs in the next dialog pass.
    crate::canvas::testing::frame(app);
}

/// The picker of a new Solid Color fill layer.
#[test]
fn the_picker_of_a_new_solid_color_fill_uses_the_eyedropper_and_its_sample_setting() {
    let mut app = app();
    let (foreground, history) = (app.session.tools.foreground, steps(&app));
    let id = crate::solid_fill_ui::open_new(&mut app).expect("the picker opens");
    click(&mut app);
    assert_eq!(app.ui.tool, Tool::Eyedropper);
    assert_eq!(rgb_hex(testing::current(&app, id).expect("the picker is open").color), "#ff0000", "Sample: Current Layer takes the selected layer");
    assert_eq!(app.session.tools.foreground, foreground, "the foreground stays");
    cancel(&mut app);
    assert_eq!(app.ui.tool, Tool::Brush, "the previous tool comes back");
    assert_eq!(steps(&app), history, "no history step");
}

/// The picker of an existing Solid Color fill layer.
#[test]
fn the_picker_of_a_solid_color_fill_layer_uses_the_eyedropper() {
    let mut app = app();
    app.run("layer.newFillLayer.solidColor", json!({"color": "#0000ff"})).unwrap();
    app.ui.tool_options.eyedropper.source = SampleSource::All;
    let id = crate::solid_fill_ui::open(&mut app).expect("the picker opens");
    click(&mut app);
    assert_eq!(app.ui.tool, Tool::Eyedropper);
    assert_eq!(
        rgb_hex(testing::current(&app, id).expect("the picker is open").color),
        "#00ff00",
        "Sample: All Layers takes the composite, not the fill's own blue"
    );
    cancel(&mut app);
    assert_eq!(app.ui.tool, Tool::Brush);
}

/// A shape's solid fill opened through Layer Content Options….
#[test]
fn the_picker_of_a_shapes_solid_fill_from_layer_content_options_uses_the_eyedropper() {
    let mut app = app();
    let id = crate::shape_fill_ui::open(&mut app).expect("the picker opens");
    click(&mut app);
    assert_eq!(app.ui.tool, Tool::Eyedropper);
    assert_eq!(rgb_hex(testing::current(&app, id).expect("the picker is open").color), "#ff0000", "Sample: Current Layer");
    cancel(&mut app);
    assert_eq!(app.ui.tool, Tool::Brush);
}

/// Pins unchanged behaviour: a shape fill picker opened from the options bar keeps the tool and samples every layer.
#[test]
fn a_shape_fill_picker_from_the_options_bar_keeps_the_tool_and_samples_every_layer() {
    let mut app = app();
    let layer = app.session.active().unwrap().active_layer;
    let id = crate::shape_fill_ui::open_paint(&mut app, crate::shape_fill_ui::Paint::Fill, layer, true, [0.0, 0.0, 0.0, 1.0]).expect("the picker opens");
    click(&mut app);
    assert_eq!(app.ui.tool, Tool::Brush);
    assert_eq!(rgb_hex(testing::current(&app, id).expect("the picker is open").color), "#00ff00", "the composite");
    cancel(&mut app);
}
