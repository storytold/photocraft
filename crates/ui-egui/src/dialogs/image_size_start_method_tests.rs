//! #31667: the Resample method Image Size opens on doesn't come from Preferences › General › Image Interpolation.
//! It starts on Automatic; a recorded step opens on the method it names.

use craft::ui::dialog::StackDialog as _;
use craft::ui::patterns::form_dialogs::HostedImageSize;
use serde_json::{Value, json};

use super::*;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 40, "height": 30, "mode": "grayscale"})).unwrap();
    app
}

fn prefer(app: &mut PhotocraftApp, interpolation: &str) {
    app.session.execute("prefs.set", json!({"path": "general.imageInterpolation", "value": interpolation})).unwrap();
}

/// Opens Image Size as the menu does, or as a step recorded with `params` does.
fn open_image_size(app: &mut PhotocraftApp, params: &Value) -> DialogId {
    open_with(app, IMAGE_COMMAND, params).expect("a document is open")
}

fn shown(app: &PhotocraftApp, id: DialogId) -> Value {
    app.framework.dialogs.get_by_id::<HostedImageSize>(id).expect("Image Size is open").json_fields().expect("it has fields")["resample"].clone()
}

/// The method Image Size opens on; the dialog is cancelled again.
fn start_method(app: &mut PhotocraftApp, params: &Value) -> Value {
    let id = open_image_size(app, params);
    let method = shown(app, id);
    crate::dialogs::testing::cancel(app, id).unwrap();
    method
}

#[test]
fn image_size_starts_on_automatic_whatever_the_preference() {
    for mode in ["image.mode.rgb", "image.mode.indexedColor", "image.mode.bitmap"] {
        let mut app = app();
        app.session.execute(mode, json!({})).unwrap();
        for preference in ["bilinear", "bicubicSharper", "nearestNeighbor"] {
            prefer(&mut app, preference);
            assert_eq!(start_method(&mut app, &Value::Null), json!(Resample::Automatic), "{mode}, {preference}");
        }
    }
}

/// Which method an OK leaves for the next opening is #14799; the preference has no say in it.
#[test]
fn a_changed_preference_does_not_alter_the_method_after_an_ok() {
    let mut app = app();
    let id = open_image_size(&mut app, &Value::Null);
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "resample", json!(Resample::NearestNeighbor)).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();

    let before = start_method(&mut app, &Value::Null);
    prefer(&mut app, "bicubicSharper");
    assert_eq!(start_method(&mut app, &Value::Null), before);
}

#[test]
fn a_recorded_step_opens_on_the_method_it_names() {
    let mut app = app();
    prefer(&mut app, "bicubicSharper");
    assert_eq!(start_method(&mut app, &json!({"width": 20, "resample": "bilinear"})), json!(Resample::Bilinear));
    assert_eq!(start_method(&mut app, &json!({"width": 20, "resample": "nearest"})), json!(Resample::NearestNeighbor));
}
