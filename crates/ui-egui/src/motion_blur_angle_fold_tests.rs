//! #31150: OK in Motion Blur runs and keeps its angle between -90 and 90, because half a turn gives the same line.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use photocraft_doc::{LayerContent, SmartObject};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::testing::confirm;

const COMMAND: &str = "filter.blur.motionBlur";
/// Typed and kept, from the table in the issue.
const ANGLES: [(f64, f64); 14] = [
    (91.0, -89.0),
    (135.0, -45.0),
    (180.0, 0.0),
    (200.0, 20.0),
    (270.0, 90.0),
    (360.0, 0.0),
    (-91.0, 89.0),
    (-135.0, 45.0),
    (-180.0, 0.0),
    (-270.0, -90.0),
    (-360.0, 0.0),
    (90.0, 90.0),
    (-90.0, -90.0),
    (30.0, 30.0),
];

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app
}

fn fields(app: &PhotocraftApp, id: DialogId) -> &DialogFields {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").fields()
}

fn set_angle(app: &mut PhotocraftApp, id: DialogId, angle: f64) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "angle", json!(angle)).unwrap();
    assert_eq!(fields(app, id).number("angle"), Some(angle), "the field keeps what was typed");
}

/// The active layer, a smart object.
fn smart(app: &PhotocraftApp) -> (u64, SmartObject) {
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let LayerContent::Smart(smart) = &layer.content else { panic!("a smart object") };
    (layer.id.0, smart.clone())
}

#[test]
fn the_dialog_sends_the_angles_that_were_measured() {
    for command in [COMMAND.to_owned(), format!("{}blur.motionBlur", photocraft_engine::filter_layer::NEW_PREFIX)] {
        for (typed, kept) in ANGLES {
            let mut fields = DialogFields::new();
            fields.set("angle", typed);
            fields.set("distance", 12.0);
            let sent = crate::filter_dialog::command_params(&command, &fields);
            assert_eq!((sent["angle"].as_f64(), sent["distance"].as_f64()), (Some(kept), Some(12.0)), "{command}: {typed}");
        }
    }
}

#[test]
fn the_next_opening_and_last_filter_have_the_kept_angle() {
    let mut app = app();
    for (typed, kept) in ANGLES.into_iter().filter(|(typed, _)| typed.abs() <= 180.0) {
        let id = crate::filter_dialog::open(&mut app, COMMAND).unwrap();
        set_angle(&mut app, id, typed);
        confirm(&mut app, id).unwrap();
        let (last, params) = photocraft_engine::filters::last_filter(&app.session).unwrap();
        assert_eq!((last.as_str(), params["angle"].as_f64()), (COMMAND, Some(kept)), "Last Filter after {typed}");
        let id = crate::filter_dialog::open(&mut app, COMMAND).unwrap();
        assert_eq!(fields(&app, id).number("angle"), Some(kept), "the next opening after {typed}");
        crate::dialogs::testing::cancel(&mut app, id).unwrap();
    }
    app.run(COMMAND, json!({"angle": 135, "distance": 4})).unwrap();
    let (_, params) = photocraft_engine::filters::last_filter(&app.session).unwrap();
    assert_eq!(params["angle"].as_f64(), Some(90.0), "a script's angle takes the nearest limit, not the dialog's fold");
}

#[test]
fn a_smart_filter_keeps_the_same_angle() {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#305080"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run(COMMAND, json!({"angle": 10, "distance": 4})).unwrap();
    let (layer, before) = smart(&app);
    // As a double click on its row does.
    let ctx = app.ctx().clone();
    crate::smart_ui::open_editor(&mut app, &ctx, layer, &before, 0);
    let id = app.framework.dialogs.stack().top().expect("the smart filter's dialog opens");
    set_angle(&mut app, id, 135.0);
    confirm(&mut app, id).unwrap();
    assert_eq!(smart(&app).1.smart_filters[0].params.get("angle").and_then(Value::as_f64), Some(-45.0));
}
