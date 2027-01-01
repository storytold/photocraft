//! #14234: Assign Profile keeps model-specific picks and one Preview preference at either close. A document of a
//! measured model opens on its own profile (#14233), so the picks are read from the memory; 32-bit Gray opens on its.
use craft::automation::actions::{Action, ActionStep};
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog};
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use egui_kittest::{Harness, kittest::Queryable};
use photocraft_engine::actions_cmds::ActionsExt as _;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const COMMAND: &str = "edit.assignProfile";

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Default::default())
}

fn new_document(app: &mut PhotocraftApp, mode: &str) {
    app.run("file.new", json!({"width": 4, "height": 4, "mode": mode, "background": "#804020"})).unwrap();
    app.sync_views();
}

fn passes(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    for _ in 0..3 {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let id = super::open(app, COMMAND).unwrap();
    passes(app);
    id
}

fn profile(app: &PhotocraftApp, id: DialogId) -> String {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().text("profile").unwrap().to_owned()
}

fn preview(app: &PhotocraftApp, id: DialogId) -> bool {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().is_previewing()
}

fn set(app: &mut PhotocraftApp, id: DialogId, name: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, name, value).unwrap();
}

fn close(app: &mut PhotocraftApp, id: DialogId, confirm: bool) {
    let ctx = app.ctx().clone();
    if confirm {
        crate::dialogs::confirm(app, &ctx, id).unwrap();
    } else {
        crate::dialogs::cancel(app, &ctx, id).unwrap();
    }
    passes(app);
    assert!(app.framework.dialogs.get_dyn(id).is_none());
}

#[test]
fn ok_and_cancel_keep_independent_rgb_cmyk_and_gray_picks() {
    let mut app = app();
    // The pick, and what the reopened document opens on: its own profile, untagged (`none`), or the CMYK working space the OK tagged it with.
    let cases = [("rgb", "srgb", "none"), ("cmyk", "coated-cmyk", "working"), ("grayscale", "working", "none")];
    for (mode, choice, _) in cases {
        new_document(&mut app, mode);
        let id = open(&mut app);
        set(&mut app, id, "profile", json!(choice));
        close(&mut app, id, mode == "cmyk");
    }
    for (index, (_, pick, opens_on)) in cases.into_iter().enumerate() {
        app.run("document.activate", json!({"document": index})).unwrap();
        let key = super::assign_profile_memory_key(&app).unwrap();
        assert_eq!(saved_value::<Option<String>>(app.ctx(), &key).as_deref(), Some(pick), "model {index}");
        let id = open(&mut app);
        assert_eq!(profile(&app, id), opens_on, "model {index}");
        close(&mut app, id, false);
        assert_eq!(saved_value::<Option<String>>(app.ctx(), &key).as_deref(), Some(pick), "model {index} after leaving the opening entry");
    }
}

#[test]
fn preview_is_one_preference_across_models_after_ok_and_cancel() {
    let mut app = app();
    new_document(&mut app, "rgb");
    let id = open(&mut app);
    let first_use = preview(&app, id);
    set(&mut app, id, "preview", json!(!first_use));
    close(&mut app, id, true);
    new_document(&mut app, "cmyk");
    // The stored state is available before the first pass or any preview worker starts.
    let id = super::open(&mut app, COMMAND).unwrap();
    assert_eq!(preview(&app, id), !first_use);
    passes(&mut app);
    set(&mut app, id, "preview", json!(first_use));
    close(&mut app, id, false);
    app.run("document.activate", json!({"document": 0})).unwrap();
    let id = open(&mut app);
    assert_eq!(preview(&app, id), first_use);
    close(&mut app, id, false);
}

#[test]
fn indexed_shares_preview_in_both_directions_without_a_profile_memory_key() {
    let mut app = app();
    new_document(&mut app, "rgb");
    let id = open(&mut app);
    set(&mut app, id, "preview", json!(false));
    close(&mut app, id, false);

    new_document(&mut app, "rgb");
    app.run("image.mode.indexedColor", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.mode, photocraft_doc::ColorMode::Indexed);
    assert!(super::assign_profile_memory_key(&app).is_none());
    let id = super::open(&mut app, COMMAND).unwrap();
    assert!(!preview(&app, id), "Indexed starts with the shared Preview state before its first pass");
    passes(&mut app);
    set(&mut app, id, "preview", json!(true));
    close(&mut app, id, false);

    app.run("document.activate", json!({"document": 0})).unwrap();
    let id = open(&mut app);
    assert!(preview(&app, id), "Indexed's change survives Cancel and reaches RGB");
    close(&mut app, id, false);
}

#[test]
fn cancel_keeps_the_pick_but_restores_document_profile_and_appearance() {
    let mut app = app();
    new_document(&mut app, "rgb");
    app.background_jobs = false;
    let before = app.session.active().unwrap().doc.clone();
    let pixels = photocraft_compose::flatten(&before).px.clone();
    let history = app.session.active().unwrap().history.past_len();
    let id = open(&mut app);
    set(&mut app, id, "profile", json!("adobe-rgb-compat"));
    set(&mut app, id, "preview", json!(true));
    let ctx = app.ctx().clone();
    crate::canvas::filter_preview::ensure_filter_preview(&mut app, 0, &ctx).unwrap();
    let shown = app.filter_preview.as_ref().unwrap().result.as_ref().unwrap();
    assert_ne!(shown.icc_profile, before.icc_profile, "the live preview really changed the assigned profile");
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(egui::vec2(1200.0, 800.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(3);
    h.get_by_label("Cancel").click();
    h.run_steps(4);
    assert!(h.state().filter_preview.is_none());
    let current = h.state().session.active().unwrap();
    assert_eq!(current.doc.icc_profile, before.icc_profile);
    assert_eq!(photocraft_compose::flatten(&current.doc).px, pixels);
    assert_eq!(current.history.past_len(), history);
    let key = super::assign_profile_memory_key(h.state()).unwrap();
    assert_eq!(saved_value::<Option<String>>(h.state().ctx(), &key).as_deref(), Some("adobe-rgb-compat"));
    let id = open(h.state_mut());
    assert_eq!(profile(h.state(), id), "none", "the document's own profile is the opening choice");
    close(h.state_mut(), id, false);
    assert_eq!(saved_value::<Option<String>>(h.state().ctx(), &key).as_deref(), Some("adobe-rgb-compat"), "the opening entry is not saved as a pick");
}

#[test]
fn incompatible_model_memory_and_old_command_wide_memory_do_not_override_the_open_defaults() {
    let mut app = app();
    new_document(&mut app, "rgb");
    let id = open(&mut app);
    let baseline = profile(&app, id);
    close(&mut app, id, false);
    let key = super::assign_profile_memory_key(&app).unwrap();
    set_saved_value(app.ctx(), &key, Some("coated-cmyk".to_owned()));
    let mut old = DialogFields::new();
    old.set("profile", FieldValue::Text(if baseline == "none" { "working" } else { "none" }.into()));
    set_saved_value(app.ctx(), &SaveKey::named(crate::dialogs::params::memory_scope(COMMAND)), Some(old));
    let id = open(&mut app);
    assert_eq!(profile(&app, id), baseline, "first-use defaults and the current compatible list still decide");
    close(&mut app, id, false);
}

#[test]
fn remembering_a_cancelled_action_dialog_still_stops_the_action() {
    let mut app = app();
    new_document(&mut app, "rgb");
    let mut action = Action::new(
        "Assign then rename",
        vec![
            ActionStep::new("layer.renameLayer", json!({"name": "Before"})),
            ActionStep::new(COMMAND, json!({"profile": "working"})),
            ActionStep::new("layer.renameLayer", json!({"name": "After"})),
        ],
    );
    action.dialogs.insert(1);
    app.session.actions_mut().list.push(action).unwrap();
    crate::actions::play(&mut app, &json!({"action": "Assign then rename"})).unwrap();
    let id = app.framework.dialogs.stack().top().unwrap();
    passes(&mut app);
    assert!(crate::actions::token_of(&app, id).is_some());
    set(&mut app, id, "profile", json!("none"));
    set(&mut app, id, "preview", json!(false));
    close(&mut app, id, false);
    assert_eq!(app.session.recording.playing, 0);
    assert!(crate::actions::token_of(&app, id).is_none());
    let state = app.session.active().unwrap();
    assert_eq!(state.doc.layer(state.active_layer.unwrap()).unwrap().name, "Before", "the following action step did not run");
    let id = open(&mut app);
    assert_eq!(profile(&app, id), "none");
    assert!(!preview(&app, id));
    close(&mut app, id, false);
}
