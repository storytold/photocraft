//! #34520: with a Perspective Crop quad pending and a Blur Gallery dialog open, a click on the
//! canvas adds a pin where it lands, and the pending quad stays unchanged after the dialog closes.

use craft::behavior::kurbo::Point;
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog};
use egui::Modifiers;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing::{clear_of_dialogs, click, shown};
use crate::state::Tool;

const QUAD: [[f64; 2]; 4] = [[100.0, 50.0], [300.0, 50.0], [300.0, 250.0], [100.0, 250.0]];

fn pins(app: &PhotocraftApp) -> Vec<Value> {
    match app.framework.dialogs.get::<HostedParamDialog>().and_then(|d| d.fields().get("pins").cloned()) {
        Some(FieldValue::Json(Value::Array(list))) => list,
        other => panic!("the dialog holds no pins: {other:?}"),
    }
}

#[test]
fn with_a_pending_quad_a_click_adds_a_pin_and_leaves_the_quad() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::PerspectiveCrop;
    app.ui.extras.snap = false;
    app.canvas_tools.perspective.tool.set(Some(QUAD.map(|[x, y]| Point::new(x, y))));
    shown(&mut app);
    assert_eq!(crate::perspective_crop_ui::quad(&app), Some(QUAD), "the quad is pending");
    crate::filter_dialog::open(&mut app, crate::blur_pins::COMMAND).unwrap();
    shown(&mut app);
    let before = pins(&app).len();
    clear_of_dialogs(&mut app, [20.0, 20.0]);
    click(&mut app, [20.0, 20.0], Modifiers::NONE);
    assert_eq!(pins(&app).len(), before + 1, "the click added no pin");
    let added = &pins(&app)[before];
    let (x, y) = (added["x"].as_f64().unwrap(), added["y"].as_f64().unwrap());
    assert!(x < 0.25 && y < 0.25, "the pin lands near the top left corner, not at ({x}, {y})");
    assert_eq!(crate::perspective_crop_ui::quad(&app), Some(QUAD), "the pending quad is unchanged while the dialog is open");
    let ctx = crate::canvas::testing::ctx(&app);
    assert!(app.framework.dialogs.cancel::<HostedParamDialog>(&ctx), "the dialog closes");
    shown(&mut app);
    assert_eq!(crate::perspective_crop_ui::quad(&app), Some(QUAD), "the pending quad is unchanged after the dialog closes");
    assert!(crate::perspective_crop_ui::pending(&app), "the quad is still pending");
}
