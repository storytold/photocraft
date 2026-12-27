//! #14737: after OK, the next HDR Toning dialog opens at its factory defaults, as in the reference
//! application, and values an earlier version remembered for it are ignored.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const HDR: &str = "image.adjustments.hdrToning";
const KEYS: [&str; 3] = ["radius", "strength", "saturation"];

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app
}

fn fields_of(app: &PhotocraftApp, id: DialogId) -> DialogFields {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone()
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
}

fn passes(app: &mut PhotocraftApp, n: usize) {
    let ctx = app.ctx().clone();
    for _ in 0..n {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

/// OK, then the passes in which the command runs; asserts that it applied.
fn ok(app: &mut PhotocraftApp, id: DialogId) {
    let before = app.session.active().unwrap().history.past_len();
    let ctx = app.ctx().clone();
    let _ = crate::dialogs::confirm(app, &ctx, id);
    passes(app, 3);
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none(), "OK closed the dialog");
    assert_eq!(app.session.active().unwrap().history.past_len(), before + 1, "OK applied");
}

fn open(app: &mut PhotocraftApp, command: &str) -> DialogId {
    let id = super::open(app, command).unwrap();
    passes(app, 2);
    id
}

fn values(app: &PhotocraftApp, id: DialogId) -> Vec<Option<f64>> {
    let f = fields_of(app, id);
    KEYS.iter().map(|k| f.number(k).or_else(|| f.int(k).map(|i| i as f64))).collect()
}

#[test]
fn hdr_toning_reopens_at_its_defaults_after_ok_and_over_old_saved_values() {
    let mut app = new_app();
    let id = open(&mut app, HDR);
    let defaults = values(&app, id);
    for (key, value) in KEYS.into_iter().zip([json!(50), json!(2.0), json!(-30)]) {
        set(&mut app, id, key, value);
    }
    assert_eq!(values(&app, id), vec![Some(50.0), Some(2.0), Some(-30.0)], "the dialog holds the new values before OK");
    ok(&mut app, id);
    let again = open(&mut app, HDR);
    assert_eq!(values(&app, again), defaults);

    let ctx = app.ctx().clone();
    app.framework.dialogs.cancel_by_id(&ctx, again);
    passes(&mut app, 2);
    let old =
        DialogFields::from_pairs([("radius", FieldValue::Number(50.0)), ("strength", FieldValue::Number(2.0)), ("saturation", FieldValue::Number(-30.0))]);
    set_saved_value::<Option<DialogFields>>(&ctx, &SaveKey::named(crate::dialogs::params::memory_scope(HDR)), Some(old));
    let again = open(&mut app, HDR);
    assert_eq!(values(&app, again), defaults, "values an earlier version remembered");
}
