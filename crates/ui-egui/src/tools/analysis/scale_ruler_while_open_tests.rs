//! #17415: the top Measurement Scale form keeps keyboard focus while a real Ruler drag edits its pixel length.
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use egui::{Key, Modifiers};
use serde_json::json;

use super::{CanvasHost, scale_ruler_on};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

const COMMAND: &str = "image.analysis.setMeasurementScale";
/// A 200 px drag, shown at the canvas's left edge, clear of the form that opens over its middle.
const FROM: [f64; 2] = [20.0, 100.0];
const TO: [f64; 2] = [20.0, 300.0];

/// The document area and the hosted dialogs over a 400 x 400 document with a custom scale, `tool` selected.
fn fixture(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 400})).unwrap();
    app.run(COMMAND, json!({"preset": "custom", "pixelLength": 42, "logicalLength": 3.5, "units": "cm"})).unwrap();
    app.sync_views();
    app.ui.tool = tool;
    let view = &mut app.ui.views[0];
    view.zoom = 1.0;
    view.clear_pending();
    testing::window(&mut app, egui::vec2(1600.0, 1000.0));
    testing::clear_of_dialogs(&mut app, [20.0, 200.0]);
    app
}

fn open(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, COMMAND, json!({})).unwrap();
    testing::shown(app);
}

fn fields(app: &PhotocraftApp) -> &DialogFields {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(craft::ui::dialog::dialog_id(COMMAND)).expect("Measurement Scale is open").fields()
}

/// Presses at `FROM` and drags to `TO`, the button still down.
fn drag(app: &mut PhotocraftApp) {
    testing::press(app, FROM, Modifiers::NONE);
    testing::move_to(app, TO, Modifiers::NONE);
}

#[test]
fn an_exposed_drag_updates_only_pixel_length_and_ok_restores_the_tool() {
    let mut app = fixture(Tool::Move);
    app.run("image.analysis.rulerTool", json!({"start": [20, 30], "end": [60, 30]})).unwrap();
    let original = app.session.active().unwrap().doc.measurement.ruler;
    open(&mut app);
    assert_eq!(app.ui.tool, Tool::Ruler);
    let focused = |app: &PhotocraftApp| app.ctx().memory(|m| m.focused());
    let field = focused(&app).expect("the form opens with the keyboard in a field");
    testing::raw_frame(&mut app, vec![egui::Event::Text("7".into())]);
    testing::shown(&mut app);
    assert_eq!(fields(&app).number("pixelLength"), Some(7.0), "that field is Pixel Length: typing goes there");
    let primary = CanvasHost::primary(&app, 0);
    assert!(scale_ruler_on(&app, primary));
    assert!(!scale_ruler_on(&app, CanvasHost { idx: 0, window: Some(99), view: 0 }));
    drag(&mut app);
    assert!(testing::in_gesture(&app), "the visible canvas claims the modal ruler drag");
    let f = fields(&app);
    assert_eq!((f.number("pixelLength"), f.number("logicalLength"), f.text("units")), (Some(200.0), Some(3.5), Some("cm")));
    assert_eq!(focused(&app), Some(field), "the admitted canvas press leaves the keyboard in Pixel Length");
    testing::release(&mut app, TO, Modifiers::NONE);
    assert!(app.canvas_tools.analysis.scale.line.is_some(), "the temporary line stays while the form is open");
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, craft::ui::dialog::dialog_id(COMMAND)).unwrap();
    assert!(!app.dialog_open());
    assert_eq!(app.ui.tool, Tool::Move);
    assert!(app.canvas_tools.analysis.scale.line.is_none());
    let measurement = &app.session.active().unwrap().doc.measurement;
    assert_eq!(measurement.ruler, original);
    assert_eq!((measurement.scale.pixel_length, measurement.scale.logical_length, measurement.scale.units.as_str()), (200.0, 3.5, "cm"));
}

#[test]
fn a_nested_prompt_blocks_measurement_and_escape_discards_the_scale_draft() {
    let mut app = fixture(Tool::Brush);
    open(&mut app);
    let alert = crate::dialogs::alerts::alert(&mut app, "Test prompt over Measurement Scale");
    testing::shown(&mut app);
    drag(&mut app);
    assert!(!testing::in_gesture(&app), "the nested prompt owns the pointer");
    testing::release(&mut app, TO, Modifiers::NONE);
    assert_eq!(fields(&app).number("pixelLength"), Some(42.0));
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.cancel_by_id(&ctx, alert));
    testing::shown(&mut app);
    drag(&mut app);
    assert_eq!(fields(&app).number("pixelLength"), Some(200.0));
    testing::key(&mut app, Key::Escape, Modifiers::NONE);
    assert_eq!(fields(&app).number("pixelLength"), Some(42.0), "Escape cancels the held canvas drag before dismissing the form");
    testing::release(&mut app, TO, Modifiers::NONE);

    drag(&mut app);
    testing::release(&mut app, TO, Modifiers::NONE);
    assert_eq!(fields(&app).number("pixelLength"), Some(200.0));
    testing::key(&mut app, Key::Escape, Modifiers::NONE);
    assert!(!app.dialog_open());
    assert_eq!(app.ui.tool, Tool::Brush);
    assert!(app.canvas_tools.analysis.scale.line.is_none());
    let measurement = &app.session.active().unwrap().doc.measurement;
    assert!(measurement.ruler.is_none());
    assert_eq!(measurement.scale.pixel_length, 42.0);
}
