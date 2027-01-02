//! #31850: Select > Subject with a selection asks before it discards it. Cancel changes nothing, OK selects the
//! subject once, "Don't show again" is brought back by Reset All Warning Dialogs, and nothing is asked without a
//! selection or when the command is run directly (a script, an action, the options bar).

use craft::ui::dialog::{StackDialog as _, StandardPrompt};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use photocraft_engine::Session;
use photocraft_engine::prefs::{RESET_WARNING_DIALOGS, WARNING_DIALOG_KEYS};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::alerts;
use crate::menus::invoke::SUBJECT_PREF;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 96 x 80 document with a bright square on a dark ground, and a small selection in a corner when `selected`.
fn harness(selected: bool) -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 96, "height": 80})).unwrap();
    s.execute("edit.fill", json!({"color": "#202020"})).unwrap();
    s.edit("Paint subject", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let bright = photocraft_raster::from_rgba(&surface.format(), [0.95, 0.85, 0.2, 1.0]);
        surface.fill_rect(Rect::new(30, 20, 36, 40), &bright);
        Ok(())
    })
    .unwrap();
    if selected {
        s.execute("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 10})).unwrap();
    }
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    h.run_steps(4);
    h
}

fn selection(h: &H) -> Option<photocraft_raster::Surface> {
    h.state().session.active().unwrap().doc.selection.clone()
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn menu(h: &mut H) -> Result<Value, String> {
    let ctx = h.ctx.clone();
    let r = crate::menus::invoke(h.state_mut(), &ctx, "select.subject", json!({}));
    h.run_steps(3);
    r
}

fn asking(h: &H) -> bool {
    h.state().framework.dialogs.get::<StandardPrompt>().is_some()
}

fn answer(h: &mut H, skip: bool, ok: bool) {
    let ctx = h.ctx.clone();
    let id = h.state().framework.dialogs.get::<StandardPrompt>().expect("the prompt").id();
    if skip {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, "skip", json!(true)).unwrap();
    }
    if ok {
        crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    } else {
        crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    }
    h.run_steps(3);
}

#[test]
fn with_a_selection_the_menu_asks_first_and_cancel_changes_nothing() {
    let mut h = harness(true);
    let (old, before) = (selection(&h), steps(&h));
    menu(&mut h).unwrap();
    assert!(asking(&h), "the question opens");
    assert_eq!((selection(&h), steps(&h)), (old.clone(), before), "nothing changes before the answer");
    answer(&mut h, true, false);
    assert_eq!((selection(&h), steps(&h)), (old, before), "Cancel keeps the selection and adds no history state");
    assert!(!alerts::dismissed(h.state(), SUBJECT_PREF), "a ticked box is not remembered on Cancel");
}

#[test]
fn ok_selects_the_subject_in_one_history_state() {
    let mut h = harness(true);
    let (old, before) = (selection(&h), steps(&h));
    menu(&mut h).unwrap();
    answer(&mut h, false, true);
    // What the command itself selects on the same picture.
    let mut direct = harness(true);
    direct.state_mut().run("select.subject", json!({})).unwrap();
    assert_eq!(selection(&h), selection(&direct), "OK selects what the command selects");
    assert_ne!(selection(&h), old, "the subject replaced the corner selection");
    assert_eq!(steps(&h), before + 1, "one history state");
    assert!(!alerts::dismissed(h.state(), SUBJECT_PREF), "unticked, so asked again next time");
}

#[test]
fn without_a_selection_nothing_is_asked() {
    let mut h = harness(false);
    let before = steps(&h);
    menu(&mut h).unwrap();
    assert!(!asking(&h));
    assert!(selection(&h).is_some());
    assert_eq!(steps(&h), before + 1);
}

/// A script, an action and the options bar's button run the command itself: nothing is asked.
#[test]
fn the_command_run_directly_asks_nothing() {
    let mut h = harness(true);
    let before = steps(&h);
    h.state_mut().run("select.subject", json!({})).unwrap();
    h.run_steps(3);
    assert!(!asking(&h));
    assert_eq!(steps(&h), before + 1);
    // Params (a mode, say) are a script's call, not the menu's.
    h.state_mut().run("edit.undo", json!({})).unwrap();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "select.subject", json!({"mode": "add"})).unwrap();
    h.run_steps(3);
    assert!(!asking(&h));
}

/// A playing action's step runs the command at once: nobody is there to answer.
#[test]
fn a_playing_actions_step_asks_nothing() {
    let mut h = harness(true);
    let before = steps(&h);
    h.state_mut().programmatic_playback = true;
    menu(&mut h).unwrap();
    assert!(!asking(&h));
    assert_eq!(steps(&h), before + 1);
}

#[test]
fn ticked_then_reset_all_warning_dialogs_brings_the_question_back() {
    assert!(WARNING_DIALOG_KEYS.contains(&SUBJECT_PREF), "the reset finds the key");
    let mut h = harness(true);
    menu(&mut h).unwrap();
    answer(&mut h, true, true);
    assert!(alerts::dismissed(h.state(), SUBJECT_PREF), "ticked and confirmed is remembered");

    h.state_mut().run("edit.undo", json!({})).unwrap();
    menu(&mut h).unwrap();
    assert!(!asking(&h), "silenced while ticked");

    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(h.state_mut().run(RESET_WARNING_DIALOGS, json!({})).unwrap()["reset"], 1);
    assert!(!alerts::dismissed(h.state(), SUBJECT_PREF));
    menu(&mut h).unwrap();
    assert!(asking(&h), "reset brings the question back");
}

/// OK after the document changed while the question was open selects nothing and says so; the same OK on a document
/// that did not change selects.
#[test]
fn ok_after_the_document_changed_selects_nothing() {
    let mut h = harness(true);
    menu(&mut h).unwrap();
    h.state_mut().run("layer.setProps", json!({"name": "Renamed"})).unwrap();
    let before = (selection(&h), steps(&h));
    answer(&mut h, false, true);
    assert_eq!((selection(&h), steps(&h)), before);
    assert!(h.state().ui.status_error, "the refusal is an error");
    assert!(!h.state().ui.status.is_empty(), "and it says why");

    let mut same = harness(true);
    let old = selection(&same);
    menu(&mut same).unwrap();
    answer(&mut same, false, true);
    assert_ne!(selection(&same), old, "without a change OK selects");
}

/// A control client that confirms a question gone stale gets the refusal and the question stays open.
#[test]
fn a_control_confirm_after_the_document_changed_is_refused_and_keeps_the_question() {
    let mut h = harness(true);
    let old = selection(&h);
    menu(&mut h).unwrap();
    h.state_mut().run("layer.setProps", json!({"name": "Renamed"})).unwrap();
    let id = h.state().framework.dialogs.get::<StandardPrompt>().expect("the prompt").id();
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.dialog.confirm", json!({"dialog": id.value().to_string()}));
    let reply = match crate::control::handle(h.state_mut(), &ctx, &request) {
        crate::control::Reply::Done(value) => value,
        _ => panic!("expected an immediate reply"),
    };
    assert_ne!(reply["ok"], true, "the reply is a refusal: {reply}");
    assert!(asking(&h), "the question stays open");
    assert_eq!(selection(&h), old);
}

/// Synthetic input that answers OK is judged by the automation policy as the command it runs: a denied command selects
/// nothing, through a drawn OK as through the control channel (where the question stays open).
#[test]
fn a_denied_command_is_not_run_by_ok() {
    let deny = |h: &mut H| {
        h.state_mut().automation_input = true;
        h.state_mut().services.automation_command = Some(Box::new(|_, _| Err(photocraft_engine::EngineError::Other("denied".into()))));
    };
    let mut h = harness(true);
    let (old, before) = (selection(&h), steps(&h));
    menu(&mut h).unwrap();
    deny(&mut h);
    answer(&mut h, false, true);
    assert_eq!((selection(&h), steps(&h)), (old.clone(), before), "a denied command selects nothing");
    assert!(h.state().ui.status_error);

    let mut h = harness(true);
    menu(&mut h).unwrap();
    let id = h.state().framework.dialogs.get::<StandardPrompt>().expect("the prompt").id();
    h.state_mut().services.automation_command = Some(Box::new(|_, _| Err(photocraft_engine::EngineError::Other("denied".into()))));
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.dialog.confirm", json!({"dialog": id.value().to_string()}));
    let reply = match crate::control::handle(h.state_mut(), &ctx, &request) {
        crate::control::Reply::Done(value) => value,
        _ => panic!("expected an immediate reply"),
    };
    assert_ne!(reply["ok"], true, "{reply}");
    assert!(asking(&h), "the question stays open");
    assert_eq!((selection(&h), steps(&h)), (old, before));
}

/// The palette notes Select Subject only when OK has run it, not when the question opens or Cancel answers it.
#[test]
fn only_an_ok_that_ran_the_command_is_a_recent_command() {
    let recent = |h: &H| h.state().ui.palette.recents.iter().any(|c| c.id == "select.subject");
    let mut h = harness(true);
    menu(&mut h).unwrap();
    assert!(!recent(&h), "opening the question is not a run");
    answer(&mut h, false, false);
    assert!(!recent(&h), "Cancel ran nothing");
    menu(&mut h).unwrap();
    answer(&mut h, false, true);
    assert!(recent(&h), "OK ran it");
}

/// A playing timeline sets its frame on every frame, which moves the document's revision: the question stops the
/// playback, so OK still finds the document as it was asked about; the timeline plays again after the answer.
#[test]
fn ok_selects_although_a_timeline_was_playing() {
    for ok in [true, false] {
        let mut h = harness(true);
        h.state_mut().run("timeline.create", json!({"duration": 600, "fps": 30.0})).unwrap();
        crate::panel_docking::show_panel(h.state_mut(), "timeline", Some(true)).unwrap();
        h.run_steps(4);
        h.get_by_label(craft::timeline::ui::TransportWords::default().play_stop.as_str()).click();
        h.run_steps(2);
        assert!(h.state().ui.timeline.playing());
        // the clock waits for the first frames after Play; here they are ready
        let now = h.ctx.input(|i| i.time);
        crate::panels::timeline_ui::end_preroll(h.state_mut(), now);
        let revision = |h: &H| h.state().session.active().unwrap().revision;
        let before = revision(&h);
        h.run_steps(4);
        assert_ne!(revision(&h), before, "playback moves the revision");

        let old = selection(&h);
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "select.subject", json!({})).unwrap();
        h.run_steps(1);
        assert!(asking(&h));
        assert!(!h.state().ui.timeline.playing(), "the question stops the playback");
        let asked = revision(&h);
        h.run_steps(6);
        assert_eq!(revision(&h), asked, "nothing moves the document while the question is open");
        answer(&mut h, false, ok);
        assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
        assert_eq!(selection(&h) != old, ok, "ok: {ok}");
        assert!(h.state().ui.timeline.playing(), "the timeline plays again after the answer (ok: {ok})");
    }
}

/// The Properties panel's Quick Actions button keeps running the command at once (#31850 leaves the buttons alone).
#[test]
fn the_properties_quick_action_asks_nothing() {
    use craft::ui::runtime::commands::{FirePhase, FireSource, Fired};
    let mut h = harness(true);
    let (old, before) = (selection(&h), steps(&h));
    let ctx = h.ctx.clone();
    let fired = Fired::new(crate::panels::layer_props_ui::quick_action_command("select.subject"), FireSource::Pointer, FirePhase::Press, 0.0);
    crate::shortcut_dispatch::run_fired(h.state_mut(), &ctx, &[fired]);
    h.run_steps(3);
    assert!(!asking(&h), "no question");
    assert_ne!(selection(&h), old, "the subject replaced the corner selection");
    assert_eq!(steps(&h), before + 1, "one history state");
}

/// OK on the question scrolls the History panel to the new state, as the menu run without the question does.
#[test]
fn ok_reveals_the_new_history_state() {
    let mut h = harness(true);
    menu(&mut h).unwrap();
    h.state_mut().ui.history_reveal = None;
    let ctx = h.ctx.clone();
    let id = h.state().framework.dialogs.get::<StandardPrompt>().expect("the prompt").id();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    assert!(h.state().ui.history_reveal.is_some(), "History scrolls to the Select Subject state");
}

/// Params other than none or an empty object run the command, which judges them, instead of opening the question and
/// then running it with `{}` on OK.
#[test]
fn params_that_are_not_an_object_open_no_question() {
    let mut h = harness(true);
    let before = steps(&h);
    let ctx = h.ctx.clone();
    for params in [json!(5), json!("replace"), json!([])] {
        let r = crate::menus::invoke(h.state_mut(), &ctx, "select.subject", params.clone());
        h.run_steps(3);
        assert!(!asking(&h), "{params}: no question");
        assert!(r.is_err(), "{params}: the command refuses them: {r:?}");
        assert_eq!(steps(&h), before, "{params}");
    }
}

/// A document with a selection and a Type box whose bottom-edge handle is being dragged in the background, held: the
/// box it reached is not in the document yet.
fn held_type_box_drag() -> (Box<PhotocraftApp>, photocraft_doc::LayerId) {
    use crate::canvas::{ToolEvent, tool_event};
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1600, "height": 900})).unwrap();
    app.sync_views();
    app.run("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 10})).unwrap();
    app.ui.tool = crate::state::Tool::Type;
    let layer =
        app.run("type.create", json!({"text": "Hello", "size": 32, "x": 300, "y": 420, "box": [300, 300, 240, 180]})).unwrap()["layer"].as_u64().unwrap();
    app.run("type.edit", json!({"layer": layer, "transform": [1.0, 0.0, 0.0, 1.0, 300.0, 300.0]})).unwrap();
    let ctx = app.ctx().clone();
    crate::type_tool::edit_active(&mut app, &ctx).unwrap();
    app.background_jobs = true;
    tool_event(&mut app, ToolEvent::Down { x: 420.0, y: 480.0, pressure: 1.0 }, egui::Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 420.0, y: 560.0, pressure: 1.0 }, egui::Modifiers::NONE);
    assert!(crate::type_box_preview::holds_drag(&app), "the drag is held");
    assert!(app.session.active().unwrap().doc.selection.is_some(), "premise: a selection to discard");
    (app, photocraft_doc::LayerId(layer))
}

fn box_height(app: &PhotocraftApp, id: photocraft_doc::LayerId) -> f64 {
    use photocraft_doc::{LayerContent, text::TextShape};
    match &app.session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(text) => match text.shape {
            TextShape::Box { height, .. } => f64::from(height),
            ref shape => panic!("not a box: {shape:?}"),
        },
        _ => panic!("not a text layer"),
    }
}

/// A held Type box handle drag is not applied before the question: Cancel leaves the box, the drag and History as
/// they were.
#[test]
fn cancel_leaves_a_held_type_box_drag_unapplied() {
    let (mut app, id) = held_type_box_drag();
    let ctx = app.ctx().clone();
    let (height, before) = (box_height(&app, id), app.session.active().unwrap().history.past_len());
    crate::menus::invoke(&mut app, &ctx, "select.subject", json!({})).unwrap();
    let prompt = app.framework.dialogs.get::<StandardPrompt>().expect("the question opens").id();
    crate::dialogs::cancel(&mut app, &ctx, prompt).unwrap();
    crate::dialogs::prompts_take(&mut app, &ctx);
    assert_eq!(box_height(&app, id), height, "the drag's box was not applied");
    assert_eq!(app.session.active().unwrap().history.past_len(), before, "no history step was added");
    assert!(crate::type_box_preview::holds_drag(&app), "the drag is still held");
}

/// OK applies the held drag's box first, as the menu does without the question, so Select Subject does not make it
/// stale and lose it.
#[test]
fn ok_applies_a_held_type_box_drag_first() {
    let (mut app, id) = held_type_box_drag();
    let ctx = app.ctx().clone();
    let height = box_height(&app, id);
    let old = app.session.active().unwrap().doc.selection.clone();
    let subject_states = |app: &PhotocraftApp| app.session.active().unwrap().history.entries().iter().filter(|label| *label == "Select Subject").count();
    let before = subject_states(&app);
    crate::menus::invoke(&mut app, &ctx, "select.subject", json!({})).unwrap();
    let prompt = app.framework.dialogs.get::<StandardPrompt>().expect("the question opens").id();
    crate::dialogs::confirm(&mut app, &ctx, prompt).unwrap();
    crate::dialogs::prompts_take(&mut app, &ctx);
    assert!(!crate::type_box_preview::holds_drag(&app), "the drag ended");
    assert!(box_height(&app, id) > height + 40.0, "the resized box was kept: {} from {height}", box_height(&app, id));
    // Select Subject itself ran after the resize: the document did not change under OK's own edit.
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_ne!(app.session.active().unwrap().doc.selection, old, "the subject replaced the corner selection");
    assert_eq!(subject_states(&app), before + 1, "one Select Subject history state");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Select Subject"));
}
