//! #29043: the last successful conversion sets up the next Indexed Color dialog.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::json;

use super::filter_dialog::{command_params, open, rows::INDEXED_COLOR};
use super::testing::{cancel, confirm, show};
use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, set};

fn document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width":16,"height":16})).unwrap();
}

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    document(&mut app);
    app
}

fn opened(app: &mut PhotocraftApp, preview: bool) -> DialogId {
    let id = open(app, INDEXED_COLOR).unwrap();
    show(app);
    assert_eq!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().is_previewing(), preview);
    id
}

#[test]
fn only_ok_changes_the_preview_used_for_the_next_document() {
    let mut app = app();
    let id = opened(&mut app, true);
    set(&mut app, id, "preview", json!(false)).unwrap();
    confirm(&mut app, id).unwrap();
    document(&mut app);
    let id = opened(&mut app, false);
    let palette = fields(&app, id).text("palette").unwrap().to_owned();
    set(&mut app, id, "preview", json!(true)).unwrap();
    set(&mut app, id, "palette", json!("web")).unwrap();
    cancel(&mut app, id).unwrap();
    let id = opened(&mut app, false);
    assert_eq!(fields(&app, id).text("palette"), Some(palette.as_str()));
    set(&mut app, id, "preview", json!(true)).unwrap();
    confirm(&mut app, id).unwrap();
    document(&mut app);
    opened(&mut app, true);
}

#[test]
fn scripts_and_actions_merge_their_settings_and_round_trip_custom_and_named_mattes() {
    let mut app = app();
    let passed = json!({"palette":"web","colors":32,"forced":"none","matte":"#3388aa","dither":"none","transparency":false});
    app.run(INDEXED_COLOR, passed.clone()).unwrap();
    document(&mut app);
    assert!(app.run(INDEXED_COLOR, json!({"palette":"uniform","matte":"bad"})).is_err());
    let id = opened(&mut app, true);
    assert_eq!(fields(&app, id).text("matte"), Some("custom"));
    let shown = command_params(INDEXED_COLOR, fields(&app, id));
    for (key, value) in passed.as_object().unwrap() {
        assert_eq!(&shown[key], value, "{key}");
    }
    cancel(&mut app, id).unwrap();
    let step = ActionStep::new(INDEXED_COLOR, json!({"matte":"white","palette":"exact","forced":"none"}));
    app.session.actions_mut().list.push(Action::new("Convert", vec![step])).unwrap();
    app.run("actions.play", json!({"action":"Convert"})).unwrap();
    document(&mut app);
    let id = opened(&mut app, true);
    let shown = command_params(INDEXED_COLOR, fields(&app, id));
    assert_eq!(shown["palette"], "web");
    assert_eq!(shown["dither"], "none");
    assert_eq!(shown["matte"], "white");
}

/// Conversions of two documents that end in the other order than they were confirmed in: the choices of the last OK stay.
#[test]
fn the_choices_of_the_last_successful_ok_stay_whatever_order_the_jobs_end_in() {
    use photocraft_engine::jobs::{JobEvent, JobOutcome};
    let event = |id, outcome| JobEvent { id, command: INDEXED_COLOR.into(), label: String::new(), document: None, outcome, error: None };
    for second in [JobOutcome::Done(json!({})), JobOutcome::Cancelled] {
        let kept = matches!(second, JobOutcome::Done(_));
        let mut app = app();
        app.background_jobs = true;
        let id = opened(&mut app, true);
        set(&mut app, id, "palette", json!("web")).unwrap();
        confirm(&mut app, id).unwrap();
        document(&mut app);
        let id = opened(&mut app, true);
        set(&mut app, id, "preview", json!(false)).unwrap();
        set(&mut app, id, "palette", json!("uniform")).unwrap();
        confirm(&mut app, id).unwrap();
        assert_eq!(app.jobs.indexed_choices.len(), 2, "both conversions are background jobs");
        let (first_job, second_job) = (app.jobs.indexed_choices[0].0, app.jobs.indexed_choices[1].0);
        crate::filter_dialog::on_indexed_job_event(&mut app, &event(second_job, second));
        crate::filter_dialog::on_indexed_job_event(&mut app, &event(first_job, JobOutcome::Done(json!({}))));
        assert!(app.jobs.indexed_choices.is_empty());
        let id = opened(&mut app, !kept);
        let expected = if kept { "uniform" } else { "web" };
        assert_eq!(fields(&app, id).text("palette"), Some(expected), "the last successful OK decides");
        cancel(&mut app, id).unwrap();
        app.session.cancel_all_jobs();
    }
}

#[test]
fn scripted_aliases_and_a_conditional_conversion_are_remembered_as_menu_choices() {
    let mut app = app();
    let step = ActionStep::new(INDEXED_COLOR, json!({"palette": "localAdaptive", "forced": "blackAndWhite", "colors": 64}));
    app.session.actions_mut().list.push(Action::new("Convert", vec![step])).unwrap();
    app.run("actions.conditional", json!({"if": "always", "then": "Convert"})).unwrap();
    document(&mut app);
    let id = opened(&mut app, true);
    assert_eq!(fields(&app, id).text("palette"), Some("adaptive"));
    assert_eq!(fields(&app, id).text("forced"), Some("blackWhite"));
    cancel(&mut app, id).unwrap();
    for (alias, menu) in [("system", "systemMac"), ("systemMacOs", "systemMac"), ("localPerceptual", "perceptual"), ("localSelective", "selective")] {
        app.run(INDEXED_COLOR, json!({"palette": alias})).unwrap();
        document(&mut app);
        let id = opened(&mut app, true);
        assert_eq!(fields(&app, id).text("palette"), Some(menu), "{alias}");
        cancel(&mut app, id).unwrap();
    }
}

#[test]
fn a_background_conversion_stores_its_box_and_fields_only_when_applied() {
    let mut app = app();
    app.background_jobs = true;
    let id = opened(&mut app, true);
    set(&mut app, id, "preview", json!(false)).unwrap();
    set(&mut app, id, "palette", json!("web")).unwrap();
    confirm(&mut app, id).unwrap();
    assert!(app.session.has_jobs());
    let id = opened(&mut app, true);
    assert_ne!(fields(&app, id).text("palette"), Some("web"));
    cancel(&mut app, id).unwrap();
    let ctx = app.ctx().clone();
    while app.session.has_jobs() {
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    document(&mut app);
    let id = opened(&mut app, false);
    assert_eq!(fields(&app, id).text("palette"), Some("web"));
}

/// One script that converts with Web, leaves Indexed Color and converts with Exact: Exact changes nothing, so Web stays.
#[test]
fn a_scripted_exact_after_web_in_one_action_keeps_web() {
    let mut app = app();
    app.run(INDEXED_COLOR, json!({"palette": "uniform"})).unwrap();
    let steps = [
        ActionStep::new(INDEXED_COLOR, json!({"palette": "web"})),
        ActionStep::new("image.mode.rgb", json!({})),
        ActionStep::new(INDEXED_COLOR, json!({"palette": "exact"})),
    ];
    app.session.actions_mut().list.push(Action::new("Convert", steps.to_vec())).unwrap();
    app.run("actions.conditional", json!({"if": "always", "then": "Convert"})).unwrap();
    document(&mut app);
    let id = opened(&mut app, true);
    assert_eq!(fields(&app, id).text("palette"), Some("web"));
}

/// More conversions than the engine queues separately: the first one's colour count is still remembered.
#[test]
fn a_long_action_keeps_a_value_only_its_first_conversion_passed() {
    let mut app = app();
    let mut steps = vec![ActionStep::new(INDEXED_COLOR, json!({"palette": "web", "colors": 32}))];
    for _ in 0..70 {
        steps.push(ActionStep::new("image.mode.rgb", json!({})));
        steps.push(ActionStep::new(INDEXED_COLOR, json!({"palette": "uniform"})));
    }
    app.session.actions_mut().list.push(Action::new("Convert", steps)).unwrap();
    app.run("actions.conditional", json!({"if": "always", "then": "Convert"})).unwrap();
    document(&mut app);
    let id = opened(&mut app, true);
    assert_eq!(fields(&app, id).text("palette"), Some("uniform"));
    assert_eq!(command_params(INDEXED_COLOR, fields(&app, id))["colors"], json!(32));
}

/// Conversions that alternate between named mattes fold too, so the first one's colour count is not lost; a hex matte
/// followed by a named one keeps its picker colour.
#[test]
fn a_long_action_alternating_named_mattes_keeps_the_first_values_and_a_hex_matte_keeps_its_color() {
    let mut app = app();
    let mut steps = vec![ActionStep::new(INDEXED_COLOR, json!({"palette": "web", "colors": 32, "matte": "#3388aa"}))];
    for i in 0..70 {
        steps.push(ActionStep::new("image.mode.rgb", json!({})));
        steps.push(ActionStep::new(INDEXED_COLOR, json!({"palette": "uniform", "matte": if i % 2 == 0 { "black" } else { "white" }})));
    }
    app.session.actions_mut().list.push(Action::new("Convert", steps)).unwrap();
    app.run("actions.conditional", json!({"if": "always", "then": "Convert"})).unwrap();
    document(&mut app);
    let id = opened(&mut app, true);
    assert_eq!(fields(&app, id).text("palette"), Some("uniform"));
    assert_eq!(fields(&app, id).text("matte"), Some("white"));
    let shown = command_params(INDEXED_COLOR, fields(&app, id));
    assert_eq!(shown["colors"], json!(32));
    set(&mut app, id, "matte", json!("custom")).unwrap();
    assert_eq!(command_params(INDEXED_COLOR, fields(&app, id))["matte"], json!("#3388aa"), "the hex matte's colour was kept");
}

/// A stale conversion ends after a newer one: a later script that names only the matte must not bring its palette back,
/// and a scripted conversion that ends in the same poll is not taken for a dialog's.
#[test]
fn a_stale_job_and_a_scripted_conversion_ending_together_leave_the_last_ok_in_place() {
    let mut app = app();
    app.background_jobs = true;
    let id = opened(&mut app, true);
    set(&mut app, id, "palette", json!("web")).unwrap();
    confirm(&mut app, id).unwrap();
    document(&mut app);
    let id = opened(&mut app, true);
    set(&mut app, id, "palette", json!("uniform")).unwrap();
    confirm(&mut app, id).unwrap();
    document(&mut app);
    app.session.start(INDEXED_COLOR, json!({"matte": "white"})).unwrap();
    let ctx = app.ctx().clone();
    while app.session.has_jobs() {
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    app.background_jobs = false;
    app.run(INDEXED_COLOR, json!({"matte": "black"})).unwrap();
    document(&mut app);
    let id = opened(&mut app, true);
    assert_eq!(fields(&app, id).text("palette"), Some("uniform"));
    assert_eq!(fields(&app, id).text("matte"), Some("black"));
}

/// The scripted conversion is the oldest job, so a poll that ends all three visits it before the stale dialog job.
#[test]
fn a_scripted_conversion_started_before_two_dialog_jobs_leaves_the_last_ok_in_place() {
    let mut app = app();
    app.background_jobs = true;
    app.session.start(INDEXED_COLOR, json!({"matte": "white"})).unwrap();
    document(&mut app);
    let id = opened(&mut app, true);
    set(&mut app, id, "palette", json!("web")).unwrap();
    confirm(&mut app, id).unwrap();
    document(&mut app);
    let id = opened(&mut app, true);
    set(&mut app, id, "palette", json!("uniform")).unwrap();
    confirm(&mut app, id).unwrap();
    document(&mut app);
    let ctx = app.ctx().clone();
    while app.session.has_jobs() {
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    document(&mut app);
    let id = opened(&mut app, true);
    assert_eq!(fields(&app, id).text("palette"), Some("uniform"));
}

/// The newer dialog conversion succeeds first. A scripted conversion then ends before the stale older one, both in one
/// poll: the scripted run is merged, the stale one is not. The jobs are ended with `wait_job`, in that order, and not by
/// thread timing, so the order does not depend on the machine. (The stale job's thread may end before that and be polled
/// with the first tick: its run is skipped there the same way.)
#[test]
fn a_scripted_run_ending_before_a_stale_dialog_run_in_one_poll_is_merged_and_the_stale_one_is_not() {
    use photocraft_engine::jobs::Started;
    let mut app = app();
    app.background_jobs = true;
    let id = opened(&mut app, true);
    set(&mut app, id, "palette", json!("web")).unwrap();
    confirm(&mut app, id).unwrap();
    document(&mut app);
    let id = opened(&mut app, true);
    set(&mut app, id, "palette", json!("uniform")).unwrap();
    set(&mut app, id, "matte", json!("black")).unwrap();
    confirm(&mut app, id).unwrap();
    document(&mut app);
    assert_eq!(app.jobs.indexed_choices.len(), 2, "both conversions are background jobs");
    let (stale, newer) = (app.jobs.indexed_choices[0].0, app.jobs.indexed_choices[1].0);
    let ctx = app.ctx().clone();
    app.session.wait_job(newer).unwrap();
    crate::jobs_ui::tick(&mut app, &ctx);
    let id = opened(&mut app, true);
    assert_eq!(fields(&app, id).text("palette"), Some("uniform"), "the newer OK is stored first");
    assert_eq!(fields(&app, id).text("matte"), Some("black"));
    cancel(&mut app, id).unwrap();
    let Started::Job(scripted) = app.session.start(INDEXED_COLOR, json!({"matte": "white"})).unwrap() else {
        panic!("the scripted conversion runs as a background job");
    };
    app.session.wait_job(scripted).unwrap();
    app.session.wait_job(stale).unwrap();
    crate::jobs_ui::tick(&mut app, &ctx);
    assert!(!app.session.has_jobs());
    assert!(app.jobs.indexed_choices.is_empty());
    document(&mut app);
    let id = opened(&mut app, true);
    assert_eq!(fields(&app, id).text("palette"), Some("uniform"), "the stale dialog run does not bring Web back");
    assert_eq!(fields(&app, id).text("matte"), Some("white"), "the scripted run is merged");
}
