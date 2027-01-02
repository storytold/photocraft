use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use serde_json::json;

use crate::PhotocraftApp;
use crate::blur_pins::TILT;

#[test]
fn tilt_shift_ignores_a_band_saved_by_an_older_version() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    let ctx = app.ctx().clone();
    let mut old = DialogFields::new();
    old.set("blur", 40.0);
    old.set("centerX", 0.3);
    old.set("angle", 30.0);
    let key = SaveKey::named(crate::dialogs::params::memory_scope(TILT));
    set_saved_value(&ctx, &key, Some(old));

    let id = crate::dialogs::filter_dialog::open(&mut app, TILT).unwrap();
    for _ in 0..2 {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(&mut app, ui));
    }
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields();
    assert_eq!(fields.number("blur"), Some(15.0));
    assert_eq!(fields.number("centerX"), Some(0.5));
    assert_eq!(fields.number("angle"), Some(0.0));
}
