//! #14792: Image Size's Reduce Noise row, shown for Preserve Details only: its value reaches the command, and the next
//! opening from the menu starts on the last OK's.

use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::Resample;
use photocraft_engine::actions_cmds::ActionsExt as _;
use serde_json::{Value, json};

use super::{HostedImageSize, IMAGE_COMMAND, open, open_with};
use crate::PhotocraftApp;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    app
}

fn set(app: &mut PhotocraftApp, id: DialogId, field: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, field, value).unwrap_or_else(|e| panic!("{field}: {e}"));
}

/// The Reduce Noise value the dialog shows; `None` while the row is hidden.
fn noise(app: &PhotocraftApp, id: DialogId) -> Option<u64> {
    app.framework.dialogs.get_by_id::<HostedImageSize>(id).unwrap().json_fields().unwrap().get("noise").and_then(Value::as_u64)
}

#[test]
fn only_preserve_details_shows_the_row_and_ok_sends_its_value() {
    let mut app = app();
    app.run("actions.record", json!({"name": "Resize"})).unwrap();
    let id = open(&mut app, IMAGE_COMMAND).unwrap();
    for method in Resample::ALL {
        set(&mut app, id, "resample", json!(method));
        assert_eq!(noise(&app, id), (method == Resample::PreserveDetails).then_some(0), "{method:?}");
    }
    set(&mut app, id, "resample", Value::Null);
    assert_eq!(noise(&app, id), None, "Resample off");
    set(&mut app, id, "resample", json!(Resample::PreserveDetails));
    set(&mut app, id, "noise", json!(40));
    set(&mut app, id, "width", json!(80));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    app.run("actions.stop", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.size, photocraft_doc::Size::new(80, 40));
    let step = &app.session.actions().list.action(0).unwrap().steps[0];
    assert_eq!((&step.params["resample"], &step.params["noise"]), (&json!("preserveDetails"), &json!(40)));
}

#[test]
fn the_menu_opens_on_the_last_ok_and_a_recorded_step_on_its_own_value() {
    let mut app = app();
    let ctx = app.ctx().clone();
    let shown = |app: &mut PhotocraftApp| {
        let id = open(app, IMAGE_COMMAND).unwrap();
        set(app, id, "resample", json!(Resample::PreserveDetails));
        (id, noise(app, id))
    };
    let (id, _) = shown(&mut app);
    set(&mut app, id, "noise", json!(40));
    set(&mut app, id, "width", json!(80));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();

    let (id, kept) = shown(&mut app);
    assert_eq!(kept, Some(40), "OK keeps it");
    set(&mut app, id, "noise", json!(90));
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();

    let id = open(&mut app, IMAGE_COMMAND).unwrap();
    set(&mut app, id, "resample", json!(Resample::Bilinear));
    set(&mut app, id, "width", json!(100));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let (id, kept) = shown(&mut app);
    assert_eq!(kept, Some(40), "Cancel and an OK without the row change nothing");
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();

    for (step, own) in [(json!({"width": 120, "resample": "preserveDetails"}), 0), (json!({"width": 120, "resample": "preserveDetails", "noise": 70}), 70)] {
        let id = open_with(&mut app, IMAGE_COMMAND, &step).unwrap();
        assert_eq!(noise(&app, id), Some(own), "{step}");
        crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    }
}
