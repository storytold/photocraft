//! #26565: Shadows/Highlights starts from its defaults on each ordinary opening.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use serde_json::json;

use super::{SHADOWS_HIGHLIGHTS, fields_map};
use crate::PhotocraftApp;

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app
}

fn passes(app: &mut PhotocraftApp, n: usize) {
    let ctx = app.ctx().clone();
    for _ in 0..n {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

fn open(app: &mut PhotocraftApp, command: &str) -> DialogId {
    let id = super::open(app, command).unwrap();
    passes(app, 2);
    id
}

fn dialog(app: &PhotocraftApp, id: DialogId) -> &HostedParamDialog {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog")
}

fn ok(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    let _ = crate::dialogs::confirm(app, &ctx, id);
    passes(app, 3);
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none());
}

fn cancel(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.cancel_by_id(&ctx, id);
    passes(app, 2);
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none());
}

#[test]
fn shadows_highlights_reopens_at_defaults_after_ok_and_cancel() {
    let mut app = new_app();
    let ctx = app.ctx().clone();
    let id = open(&mut app, SHADOWS_HIGHLIGHTS);
    let defaults = fields_map(dialog(&app, id).fields());
    assert_eq!(defaults["shadowAmount"].as_f64(), Some(35.0));
    app.framework.dialogs.set_json_field(&ctx, id, "shadowAmount", json!(60)).unwrap();
    ok(&mut app, id);
    let (command, applied) = app.session.journal.last().unwrap();
    assert_eq!(command, SHADOWS_HIGHLIGHTS);
    assert_eq!(applied["shadowAmount"].as_f64(), Some(60.0));

    let again = open(&mut app, SHADOWS_HIGHLIGHTS);
    assert_eq!(fields_map(dialog(&app, again).fields()), defaults);
    let before_cancel = app.session.journal.len();
    app.framework.dialogs.set_json_field(&ctx, again, "highlightAmount", json!(40)).unwrap();
    cancel(&mut app, again);
    assert_eq!(app.session.journal.len(), before_cancel);
    let reopened = open(&mut app, SHADOWS_HIGHLIGHTS);
    assert_eq!(fields_map(dialog(&app, reopened).fields()), defaults);
}

#[test]
fn ignores_old_shadows_highlights_values_without_clearing_gaussian_blur() {
    const BLUR: &str = "filter.blur.gaussianBlur";
    let mut app = new_app();
    let ctx = app.ctx().clone();
    let blur = open(&mut app, BLUR);
    app.framework.dialogs.set_json_field(&ctx, blur, "radius", json!(3.0)).unwrap();
    ok(&mut app, blur);

    let id = open(&mut app, SHADOWS_HIGHLIGHTS);
    let defaults = fields_map(dialog(&app, id).fields());
    app.framework.dialogs.set_json_field(&ctx, id, "shadowAmount", json!(80)).unwrap();
    let old = dialog(&app, id).fields().clone();
    cancel(&mut app, id);
    let key = SaveKey::named(crate::dialogs::params::memory_scope(SHADOWS_HIGHLIGHTS));
    set_saved_value(&ctx, &key, Some(old));
    let again = open(&mut app, SHADOWS_HIGHLIGHTS);
    assert_eq!(fields_map(dialog(&app, again).fields()), defaults);
    cancel(&mut app, again);

    let blur = open(&mut app, BLUR);
    assert_eq!(dialog(&app, blur).fields().number("radius"), Some(3.0));
}
