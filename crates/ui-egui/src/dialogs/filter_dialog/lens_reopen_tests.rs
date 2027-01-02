use craft::ui::patterns::form_dialogs::FieldValue;
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use photocraft_engine::lens_cmds::LENS;

use super::*;

fn new_photo(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 16, "height": 12, "background": "white"})).unwrap();
}

fn check_opening(app: &mut PhotocraftApp) {
    let id = open(app, LENS).unwrap();
    passes(app, 2);
    let values = command_params(LENS, &fields_of(app, id));
    for (key, expected) in [("distortion", 0.0), ("angle", 0.0), ("scale", 100.0)] {
        assert_eq!(values[key].as_f64(), Some(expected), "{key}");
    }
    assert_eq!(values["profile"], json!("none"));
    cancel(app, id);
}

#[test]
fn a_correction_applies_once_and_the_next_photo_starts_at_the_defaults() {
    let mut app = new_app();
    new_photo(&mut app);
    let before = history(&app);
    let id = open(&mut app, LENS).unwrap();
    passes(&mut app, 2);
    set(&mut app, id, "distortion", json!(12));
    set(&mut app, id, "angle", json!(15));
    set(&mut app, id, "scale", json!(95));
    assert!(ok(&mut app, id));
    assert_eq!(history(&app), before + 1);
    check_opening(&mut app);
    new_photo(&mut app);
    check_opening(&mut app);
}

#[test]
fn an_old_saved_correction_does_not_override_defaults_or_a_smart_filter() {
    let mut app = new_app();
    new_photo(&mut app);
    let old = DialogFields::from_pairs([("distortion", FieldValue::Number(25.0)), ("scale", FieldValue::Number(120.0))]);
    set_saved_value::<Option<DialogFields>>(app.ctx(), &SaveKey::named(crate::dialogs::params::memory_scope(LENS)), Some(old));
    check_opening(&mut app);
    let recorded = json!({"distortion": -12.0, "angle": 3.0, "scale": 90.0});
    let id = open_smart_edit(&mut app, LENS, recorded.as_object().unwrap(), Value::Null).unwrap();
    passes(&mut app, 2);
    let values = command_params(LENS, &fields_of(&app, id));
    for key in ["distortion", "angle", "scale"] {
        assert_eq!(values[key].as_f64(), recorded[key].as_f64(), "{key}");
    }
}
