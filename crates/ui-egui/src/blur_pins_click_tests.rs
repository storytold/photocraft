//! #21263: with a Blur Gallery dialog open, a click on the canvas outside the pins adds a pin there.

use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing::{clear_of_dialogs, click, shown};
use crate::state::Tool;

/// The pins the open dialog holds.
fn pins(app: &PhotocraftApp) -> Vec<Value> {
    match app.framework.dialogs.get::<HostedParamDialog>().and_then(|d| d.fields().get("pins").cloned()) {
        Some(FieldValue::Json(Value::Array(list))) => list,
        other => panic!("the dialog holds no pins: {other:?}"),
    }
}

/// #34520: even outside the quad, the Perspective Crop shield used to take the click meant for Field Blur.
#[test]
fn a_pending_perspective_crop_leaves_canvas_clicks_to_blur_gallery() {
    use crate::canvas::testing::{move_to, press, release};
    use egui::Modifiers;

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = crate::state::Tool::PerspectiveCrop;
    press(&mut app, [100.0, 80.0], Modifiers::NONE);
    move_to(&mut app, [300.0, 220.0], Modifiers::NONE);
    release(&mut app, [300.0, 220.0], Modifiers::NONE);
    let quad = crate::perspective_crop_ui::quad(&app).expect("the drag drew a quad");

    let dialog = crate::filter_dialog::open(&mut app, crate::blur_pins::COMMAND).unwrap();
    let at = [20.0, 40.0];
    clear_of_dialogs(&mut app, at);
    let before = pins(&app).len();
    click(&mut app, at, Modifiers::NONE);
    let after = pins(&app);
    assert_eq!(after.len(), before + 1, "the click outside the quad adds a pin");
    let added = &after[before];
    let x = added["x"].as_f64().unwrap() * 400.0;
    let y = added["y"].as_f64().unwrap() * 300.0;
    assert!((x - at[0]).abs() < 1.0 && (y - at[1]).abs() < 1.0, "the pin landed at ({x}, {y})");

    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.cancel_by_id(&ctx, dialog));
    shown(&mut app);
    assert_eq!(crate::perspective_crop_ui::quad(&app), Some(quad));
}

/// Driven through the app's own frame, so the press passes the dialog and the canvas body as a mouse press does.
#[test]
fn a_click_on_the_canvas_adds_a_pin_where_it_lands() {
    for command in [crate::blur_pins::COMMAND, crate::blur_pins::IRIS] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        crate::filter_dialog::open(&mut app, command).unwrap();
        shown(&mut app);
        let before = pins(&app);
        clear_of_dialogs(&mut app, [20.0, 20.0]);
        click(&mut app, [20.0, 20.0], egui::Modifiers::NONE);
        let after = pins(&app);
        assert_eq!(after.len(), before.len() + 1, "{command}: the click added no pin");
        let added = &after[after.len() - 1];
        let (x, y) = (added["x"].as_f64().unwrap(), added["y"].as_f64().unwrap());
        assert!(x < 0.25 && y < 0.25, "{command}: the pin lands at the click, near the top left corner, not at ({x}, {y})");
    }
}

/// The Crop tool's frame covers the whole canvas above the pins, so it gives way while the dialog is open (#26778).
#[test]
fn with_the_crop_tool_a_click_on_the_canvas_adds_a_pin_and_leaves_the_frame() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = Tool::Crop;
    shown(&mut app);
    let frame = app.canvas_tools.crop.tool.frame();
    assert!(frame.is_some(), "the Crop tool has its frame");
    crate::filter_dialog::open(&mut app, crate::blur_pins::COMMAND).unwrap();
    shown(&mut app);
    let before = pins(&app).len();
    clear_of_dialogs(&mut app, [20.0, 20.0]);
    click(&mut app, [20.0, 20.0], egui::Modifiers::NONE);
    assert_eq!(pins(&app).len(), before + 1, "the click added no pin");
    assert_eq!(app.canvas_tools.crop.tool.frame(), frame, "the click left the crop frame");
}
