//! #14265: Convert to Profile asks whether to rasterize smart objects instead of offering a "Rasterize Placed" box.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_doc::LayerContent;
use serde_json::{Value, json};

use super::alerts;
use super::convert_profile_smart_alert::ConvertSmartAsk;
use crate::PhotocraftApp;

const COMMAND: &str = "edit.convertToProfile";

/// An RGB document with a pixel layer "Plain" and a smart object "Placed" above it.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "#ffffff"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Plain"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Placed"})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app
}

fn dialog(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, COMMAND, json!({})).unwrap();
    let want = reply["dialog"].as_str().expect("the reply names a dialog").to_owned();
    let id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == want).expect("the dialog is open");
    crate::dialogs::testing::show(app);
    id
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
}

fn ok(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    crate::dialogs::testing::show(app);
}

fn question(app: &PhotocraftApp) -> Option<DialogId> {
    alerts::prompt_tagged::<ConvertSmartAsk>(app)
}

fn answer(app: &mut PhotocraftApp, id: DialogId, choice: &str) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    crate::dialogs::testing::show(app);
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn placed_is_smart(app: &PhotocraftApp) -> bool {
    let st = app.session.active().unwrap();
    st.doc.layers.iter().find(|l| l.name == "Placed").is_some_and(|l| matches!(l.content, LayerContent::Smart(_)))
}

#[test]
fn the_dialog_has_no_rasterize_placed_box() {
    let mut app = app();
    let id = dialog(&mut app);
    let open = app.framework.dialogs.open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).unwrap();
    assert!(open.get("rasterizePlaced").is_none(), "no row, so no value: {open}");
    assert!(app.framework.dialogs.get::<HostedParamDialog>().is_some());
}

/// A recorded `rasterizePlaced: true` has no row to sit in, but the editor keeps it: OK runs the step with it, without
/// the question, and the smart object is rasterized.
#[test]
fn a_recorded_rasterize_placed_reaches_ok_and_never_asks() {
    let mut app = app();
    let before = steps(&app);
    let id = crate::panels::actions::open_recorded_editor(&mut app, COMMAND, &json!({"profile": "adobe-rgb-compat", "rasterizePlaced": true})).unwrap();
    let kept = crate::dialogs::params::captured(&app, COMMAND);
    assert_eq!(kept.get("rasterizePlaced"), Some(&json!(true)), "the editor keeps the recorded value: {kept}");
    ok(&mut app, id);
    assert!(question(&app).is_none());
    assert!(!placed_is_smart(&app));
    assert_eq!(steps(&app), before + 1);
}

/// A recorded `false` is kept too: OK converts without the question and the smart object stays.
#[test]
fn a_recorded_false_reaches_ok_and_never_asks() {
    let mut app = app();
    let before = steps(&app);
    let id = crate::panels::actions::open_recorded_editor(&mut app, COMMAND, &json!({"profile": "adobe-rgb-compat", "rasterizePlaced": false})).unwrap();
    ok(&mut app, id);
    assert!(question(&app).is_none());
    assert!(placed_is_smart(&app));
    assert_eq!(steps(&app), before + 1);
}

/// What a recorded step kept is gone with its editor: the next ordinary open captures nothing and asks.
#[test]
fn a_recorded_rasterize_placed_does_not_outlive_its_editor() {
    let mut app = app();
    let id = crate::panels::actions::open_recorded_editor(&mut app, COMMAND, &json!({"profile": "adobe-rgb-compat", "rasterizePlaced": true})).unwrap();
    ok(&mut app, id);
    assert!(crate::dialogs::params::captured(&app, COMMAND).get("rasterizePlaced").is_none());
    let mut fresh = self::app();
    let _ = dialog(&mut fresh);
    assert!(crate::dialogs::params::captured(&fresh, COMMAND).get("rasterizePlaced").is_none(), "an ordinary open keeps nothing");
    let id = dialog(&mut fresh);
    set(&mut fresh, id, "profile", json!("adobe-rgb-compat"));
    ok(&mut fresh, id);
    assert!(question(&fresh).is_some(), "an ordinary open asks");
}

#[test]
fn ok_with_a_smart_object_asks_before_converting() {
    let mut app = app();
    let before = steps(&app);
    let id = dialog(&mut app);
    set(&mut app, id, "profile", json!("adobe-rgb-compat"));
    ok(&mut app, id);
    assert!(question(&app).is_some(), "the question is open");
    assert_eq!(steps(&app), before, "nothing converted yet");
    assert!(placed_is_smart(&app));
}

#[test]
fn the_question_names_the_mode_change_only_when_the_mode_changes() {
    let app = app();
    let ask = |profile: &str| super::convert_profile_smart_alert::question(&app, &json!({"profile": profile}));
    assert_ne!(ask("adobe-rgb-compat"), ask("sgray"), "a gray profile changes the mode, another RGB profile does not");
    assert_eq!(ask("adobe-rgb-compat"), ask("display-p3"), "two RGB profiles are asked the same way");
}

#[test]
fn rasterize_turns_the_smart_object_into_a_pixel_layer_of_the_same_name() {
    let mut app = app();
    let before = steps(&app);
    let id = dialog(&mut app);
    set(&mut app, id, "profile", json!("adobe-rgb-compat"));
    ok(&mut app, id);
    let q = question(&app).unwrap();
    answer(&mut app, q, "proceed");
    assert!(!placed_is_smart(&app));
    let st = app.session.active().unwrap();
    assert!(st.doc.layers.iter().any(|l| l.name == "Placed"), "the layer keeps its name");
    assert_eq!(st.history.past_len(), before + 1);
}

#[test]
fn dont_rasterize_keeps_the_smart_object() {
    let mut app = app();
    let before = steps(&app);
    let id = dialog(&mut app);
    set(&mut app, id, "profile", json!("adobe-rgb-compat"));
    ok(&mut app, id);
    let q = question(&app).unwrap();
    answer(&mut app, q, "alternate");
    assert!(placed_is_smart(&app));
    assert_eq!(steps(&app), before + 1, "the conversion ran");
}

#[test]
fn cancel_converts_nothing() {
    let mut app = app();
    let before = steps(&app);
    let id = dialog(&mut app);
    set(&mut app, id, "profile", json!("adobe-rgb-compat"));
    ok(&mut app, id);
    let q = question(&app).unwrap();
    answer(&mut app, q, "cancel");
    assert!(placed_is_smart(&app));
    assert_eq!(steps(&app), before);
    assert!(question(&app).is_none());
}

#[test]
fn flatten_or_no_smart_object_never_asks() {
    let mut flat = app();
    let id = dialog(&mut flat);
    set(&mut flat, id, "profile", json!("adobe-rgb-compat"));
    set(&mut flat, id, "flatten", json!(true));
    ok(&mut flat, id);
    assert!(question(&flat).is_none(), "Flatten on");

    let mut plain = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    plain.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    plain.run("layer.new.layer", json!({})).unwrap();
    let id = dialog(&mut plain);
    set(&mut plain, id, "profile", json!("adobe-rgb-compat"));
    ok(&mut plain, id);
    assert!(question(&plain).is_none(), "no smart object");
}

#[test]
fn the_command_with_params_keeps_rasterize_placed_and_never_asks() {
    let mut app = app();
    app.run(COMMAND, json!({"profile": "adobe-rgb-compat", "rasterizePlaced": true})).unwrap();
    assert!(question(&app).is_none());
    assert!(!placed_is_smart(&app));
}

/// A second confirmation while a question is open is an error, not a success that drops its parameters; the first
/// question keeps its own and runs unchanged.
#[test]
fn a_second_confirmation_while_a_question_is_open_is_refused_and_the_first_runs_unchanged() {
    let mut app = app();
    let first = dialog(&mut app);
    set(&mut app, first, "profile", json!("adobe-rgb-compat"));
    ok(&mut app, first);
    let q = question(&app).expect("the first question is open");
    let second = dialog(&mut app);
    set(&mut app, second, "profile", json!("display-p3"));
    ok(&mut app, second);
    assert!(app.ui.status_error, "the refusal is reported: {}", app.ui.status);
    assert_eq!(question(&app), Some(q), "the first question is still the one open");
    answer(&mut app, q, "alternate");
    let mut reference = self::app();
    reference.run(COMMAND, json!({"profile": "adobe-rgb-compat", "rasterizePlaced": false})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.icc_profile, reference.session.active().unwrap().doc.icc_profile);
}

fn control(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (req, _rx) = crate::ControlRequest::new(method, params);
    match crate::control::handle(app, &ctx, &req) {
        craft::automation::Reply::Done(reply) => reply,
        _ => panic!("expected an immediate reply"),
    }
}

/// The id a client sees for the topmost dialog.
fn inspected_dialog(app: &mut PhotocraftApp) -> Value {
    let inspect = control(app, "ui.inspect", json!({}));
    let open = inspect["result"]["dialogs"].as_array().and_then(|dialogs| dialogs.last()).expect("an inspected dialog");
    open["id"].clone()
}

/// OK of the dialog over the control channel does not look like a finished conversion: the reply says the question is
/// open, names it and lists its answers, and the document is untouched.
#[test]
fn a_control_confirm_that_opens_the_question_says_so() {
    let mut app = app();
    let before = steps(&app);
    let id = dialog(&mut app);
    set(&mut app, id, "profile", json!("adobe-rgb-compat"));
    let reply = control(&mut app, "ui.dialog.confirm", json!({"dialog": "top"}));
    assert!(question(&app).is_some(), "the question is open");
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["result"]["asked"], "rasterizeSmartObjects", "{reply}");
    assert_eq!(reply["result"]["dialog"], inspected_dialog(&mut app), "{reply}");
    assert_eq!(reply["result"]["choices"], json!(["rasterize", "dontRasterize", "cancel"]), "{reply}");
    assert_eq!(steps(&app), before);
}

/// Answering the question over the control channel replies with the conversion's own result, as OK of a dialog that asks
/// nothing does.
#[test]
fn a_control_answer_replies_with_the_conversion() {
    let mut app = app();
    let before = steps(&app);
    let id = dialog(&mut app);
    set(&mut app, id, "profile", json!("adobe-rgb-compat"));
    let asked = control(&mut app, "ui.dialog.confirm", json!({"dialog": "top"}));
    assert_eq!(asked["ok"], true, "{asked}");
    let reply = control(&mut app, "ui.dialog.confirm", json!({"dialog": asked["result"]["dialog"], "choice": "rasterize"}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(!reply["result"].is_null(), "the conversion's result: {reply}");
    assert!(!placed_is_smart(&app));
    assert_eq!(steps(&app), before + 1);
}

/// Cancel runs nothing and replies without a result; a document that changed while the question was open is an error in
/// the reply, not only in the status bar.
#[test]
fn a_control_answer_reports_cancel_and_a_changed_document() {
    let mut app = app();
    let form = dialog(&mut app);
    set(&mut app, form, "profile", json!("adobe-rgb-compat"));
    let current_form = inspected_dialog(&mut app);
    let asked = control(&mut app, "ui.dialog.confirm", json!({"dialog": current_form}));
    assert_eq!(asked["ok"], true, "{asked}");
    let raw_question = question(&app).unwrap();
    let old = asked["result"]["dialog"].clone();
    assert_eq!(old, inspected_dialog(&mut app), "{asked}");
    let reply = control(&mut app, "ui.dialog.confirm", json!({"dialog": old, "choice": "cancel"}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(reply["result"].is_null(), "{reply}");

    let reopened = dialog(&mut app);
    assert_eq!(reopened, form, "the host reuses the form id");
    set(&mut app, reopened, "profile", json!("adobe-rgb-compat"));
    let current_form = inspected_dialog(&mut app);
    let asked = control(&mut app, "ui.dialog.confirm", json!({"dialog": current_form}));
    assert_eq!(asked["ok"], true, "{asked}");
    assert_eq!(question(&app), Some(raw_question), "the host reuses the prompt id");
    let fresh = asked["result"]["dialog"].clone();
    assert_eq!(fresh, inspected_dialog(&mut app), "{asked}");
    assert_ne!(fresh, old, "the reopened prompt has its own control id");
    let stale = control(&mut app, "ui.dialog.confirm", json!({"dialog": old, "choice": "cancel"}));
    assert_eq!(stale["ok"], false, "{stale}");
    assert_eq!(question(&app), Some(raw_question), "the stale id leaves the current prompt open");

    let before = steps(&app);
    app.run("layer.new.layer", json!({})).unwrap();
    let reply = control(&mut app, "ui.dialog.confirm", json!({"dialog": fresh, "choice": "rasterize"}));
    assert_eq!(reply["ok"], false, "{reply}");
    assert!(reply["error"].as_str().unwrap().contains("document changed"), "{reply}");
    assert_eq!(steps(&app), before + 1, "only the layer was added");
}

/// A confirm refused because another question is open is an error in the reply, and the first question stays.
#[test]
fn a_control_confirm_refused_by_an_open_question_is_an_error() {
    let mut app = app();
    let first = dialog(&mut app);
    set(&mut app, first, "profile", json!("adobe-rgb-compat"));
    control(&mut app, "ui.dialog.confirm", json!({"dialog": "top"}));
    let q = question(&app).unwrap();
    let second = dialog(&mut app);
    set(&mut app, second, "profile", json!("display-p3"));
    let reply = control(&mut app, "ui.dialog.confirm", json!({"dialog": "top"}));
    assert_eq!(reply["ok"], false, "{reply}");
    assert!(reply["error"].as_str().unwrap().contains("Another question is open"), "{reply}");
    assert_eq!(question(&app), Some(q));
}

/// A confirm that asks nothing keeps the plain reply.
#[test]
fn a_control_confirm_without_a_question_replies_as_before() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let id = dialog(&mut app);
    set(&mut app, id, "profile", json!("adobe-rgb-compat"));
    let reply = control(&mut app, "ui.dialog.confirm", json!({"dialog": "top"}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(reply["result"].get("asked").is_none(), "{reply}");
}
