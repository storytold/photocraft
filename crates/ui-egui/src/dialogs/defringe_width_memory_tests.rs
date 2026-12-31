//! #30573: Layer > Matting > Defringe opens at Width 1 every time, as in the reference application,
//! and a width an earlier version saved is ignored. Color Decontaminate and other dialogs keep remembering.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const DEFRINGE: &str = "layer.matting.defringe";
const DECONTAMINATE: &str = "layer.matting.colorDecontaminate";

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app
}

/// The Matting commands are refused on the Background (#30578), so the tests that apply them
/// turn it into a normal layer first.
fn new_app_on_a_normal_layer() -> Box<PhotocraftApp> {
    let mut app = new_app();
    app.run("layer.new.layerFromBackground", json!({})).unwrap();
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

fn number(app: &PhotocraftApp, id: DialogId, key: &str) -> Option<f64> {
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields();
    fields.number(key).or_else(|| fields.int(key).map(|i| i as f64))
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
}

fn ok(app: &mut PhotocraftApp, id: DialogId, command: &str) -> Value {
    let ctx = app.ctx().clone();
    let before = app.session.journal.len();
    let _ = crate::dialogs::confirm(app, &ctx, id);
    passes(app, 3);
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none(), "OK closed the dialog");
    assert_eq!(app.session.journal.len(), before + 1, "OK added exactly one journal entry");
    let (name, applied) = app.session.journal.last().expect("a journal entry");
    assert_eq!(name, command, "OK ran the command");
    applied.clone()
}

fn cancel(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.cancel_by_id(&ctx, id);
    passes(app, 2);
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none(), "Cancel closed the dialog");
}

#[test]
fn defringe_reopens_at_width_1_after_ok() {
    let mut app = new_app_on_a_normal_layer();
    let id = open(&mut app, DEFRINGE);
    assert_eq!(number(&app, id, "width"), Some(1.0));
    set(&mut app, id, "width", json!(7));
    assert_eq!(number(&app, id, "width"), Some(7.0), "the dialog holds 7 before OK");
    let applied = ok(&mut app, id, DEFRINGE);
    assert_eq!(applied["width"].as_f64(), Some(7.0), "OK applied the width typed");
    let mut previous = 7;
    for width in [4, 10, 50] {
        let again = open(&mut app, DEFRINGE);
        assert_eq!(number(&app, again, "width"), Some(1.0), "the next open after OK at {previous}");
        set(&mut app, again, "width", json!(width));
        let applied = ok(&mut app, again, DEFRINGE);
        assert_eq!(applied["width"].as_f64(), Some(width as f64), "OK applied the width typed");
        previous = width;
    }
    let last = open(&mut app, DEFRINGE);
    assert_eq!(number(&app, last, "width"), Some(1.0), "the next open after OK at {previous}");
}

#[test]
fn defringe_reopens_at_width_1_after_cancel() {
    let mut app = new_app();
    let id = open(&mut app, DEFRINGE);
    set(&mut app, id, "width", json!(7));
    cancel(&mut app, id);
    let again = open(&mut app, DEFRINGE);
    assert_eq!(number(&app, again, "width"), Some(1.0));
}

#[test]
fn a_width_saved_by_an_earlier_version_is_ignored() {
    let mut app = new_app();
    let ctx = app.ctx().clone();
    let mut old = DialogFields::new();
    old.set("width", 9.0);
    let key = SaveKey::named(crate::dialogs::params::memory_scope(DEFRINGE));
    set_saved_value(&ctx, &key, Some(old));
    let id = open(&mut app, DEFRINGE);
    assert_eq!(number(&app, id, "width"), Some(1.0));
}

#[test]
fn color_decontaminate_and_other_dialogs_keep_remembering() {
    const BLUR: &str = "filter.blur.gaussianBlur";
    let mut app = new_app_on_a_normal_layer();
    // Color Decontaminate needs an enabled layer mask (#27198). Adding one targets it, so target the colours again.
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target.composite", json!({})).unwrap();
    let id = open(&mut app, DECONTAMINATE);
    set(&mut app, id, "amount", json!(60));
    ok(&mut app, id, DECONTAMINATE);
    let again = open(&mut app, DECONTAMINATE);
    assert_eq!(number(&app, again, "amount"), Some(60.0), "Color Decontaminate opens at the last applied Amount");
    cancel(&mut app, again);

    let blur = open(&mut app, BLUR);
    set(&mut app, blur, "radius", json!(3.0));
    ok(&mut app, blur, BLUR);
    let blur = open(&mut app, BLUR);
    assert_eq!(number(&app, blur, "radius"), Some(3.0), "Gaussian Blur keeps its last Radius");
}
