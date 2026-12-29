//! The Layer Comps panel's trash button asks before it deletes a comp (#30484).

use craft::automation::actions::{Action, ActionStep};
use craft::ui::dialog::{StackDialog as _, StandardPrompt};
use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::actions_cmds::ActionsExt as _;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::alerts;
use crate::dialogs::delete_layer_comp_prompt::{DeleteComp, PREF};
use crate::panels::comps_ui;

const PANEL: &str = "layerComps";
const TRASH: &str = "Delete layer comp";

type H = Harness<'static, Box<PhotocraftApp>>;

/// The panel with three comps; "Warm" is the applied one and "Cool" is selected.
fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1600.0, 1140.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
        for name in ["Cool", "Plain", "Warm"] {
            app.run("layerComp.new", json!({"name": name})).unwrap();
        }
        app.run("layerComp.apply", json!({"comp": "Warm"})).unwrap();
        crate::panel_docking::show_panel(&mut app, PANEL, Some(true)).unwrap();
        app
    });
    h.run_steps(6);
    let cool = comp(h.state(), "Cool");
    comps_ui::select(h.state_mut(), Some(cool));
    h.run_steps(2);
    h
}

fn comp(app: &PhotocraftApp, name: &str) -> u32 {
    app.session.active().unwrap().doc.layer_comps.iter().find(|comp| comp.name == name).unwrap().id
}

fn names(app: &PhotocraftApp) -> Vec<&str> {
    app.session.active().unwrap().doc.layer_comps.iter().map(|comp| comp.name.as_str()).collect()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn trash(h: &mut H, modifiers: Modifiers) {
    // by its role: the button's tooltip has the same text
    let at = h.get_by_role_and_label(egui::accesskit::Role::Button, TRASH).rect().center();
    h.event(egui::Event::PointerMoved(at));
    h.event_modifiers(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers }, modifiers);
    h.event_modifiers(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers }, modifiers);
    h.run_steps(4);
}

fn asking(h: &H) -> bool {
    alerts::prompt_tagged::<DeleteComp>(h.state()).is_some()
}

fn answer(h: &mut H, choice: &str, skip: bool) {
    let app = h.state_mut();
    let id = alerts::prompt_tagged::<DeleteComp>(app).unwrap();
    let ctx = app.ctx().clone();
    for (field, value) in [("choice", json!(choice)), ("skip", json!(skip))] {
        app.framework.dialogs.set_json_field(&ctx, id, field, value).unwrap();
    }
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    h.run_steps(3);
}

/// The reply to `method` with `params` on the open question, over the control channel.
fn control(h: &mut H, method: &str, mut params: Value) -> Value {
    params["dialog"] = json!(alerts::prompt_tagged::<DeleteComp>(h.state()).unwrap().value().to_string());
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new(method, params);
    match crate::control::handle(h.state_mut(), &ctx, &request) {
        crate::control::Reply::Done(value) => value,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

#[test]
fn yes_deletes_the_comp_in_one_step_and_selects_none() {
    let mut h = harness();
    let before = steps(h.state());
    trash(&mut h, Modifiers::NONE);
    assert!(asking(&h));
    h.get_by_label("Delete the comp \"Cool\"?");
    assert_eq!((names(h.state()).len(), steps(h.state())), (3, before), "it waits for the answer");
    answer(&mut h, "proceed", false);
    assert_eq!((names(h.state()), steps(h.state())), (vec!["Plain", "Warm"], before + 1));
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Delete Layer Comp"));
    assert_eq!(comps_ui::highlighted(h.state()), None, "the applied comp is not selected instead");

    assert_eq!(comps_ui::target(h.state()), Some(comp(h.state(), "Warm")), "Layer Comps to Files still takes the applied comp");

    h.state_mut().run("layerComp.apply", json!({"comp": "Plain"})).unwrap();
    assert_eq!(comps_ui::highlighted(h.state()), Some(comp(h.state(), "Plain")), "a comp applied later shows");
}

#[test]
fn no_and_escape_keep_the_comp_selected() {
    let mut h = harness();
    let (before, cool) = (steps(h.state()), comp(h.state(), "Cool"));
    trash(&mut h, Modifiers::NONE);
    answer(&mut h, "cancel", true);
    assert!(!alerts::dismissed(h.state(), PREF), "a No keeps nothing");
    trash(&mut h, Modifiers::NONE);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(!asking(&h));
    assert_eq!((names(h.state()).len(), steps(h.state())), (3, before));
    assert_eq!(comps_ui::highlighted(h.state()), Some(cool));
}

#[test]
fn alt_click_asks_too_and_return_answers_yes() {
    let mut h = harness();
    trash(&mut h, Modifiers::ALT);
    assert!(asking(&h));
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(names(h.state()), ["Plain", "Warm"]);
}

#[test]
fn dont_show_again_lasts_until_the_warnings_are_reset() {
    let mut h = harness();
    trash(&mut h, Modifiers::NONE);
    let fields = h.state().framework.dialogs.get::<StandardPrompt>().and_then(|prompt| prompt.json_fields()).unwrap();
    assert_eq!(fields["skip"], json!(false));
    answer(&mut h, "proceed", true);
    let plain = comp(h.state(), "Plain");
    comps_ui::select(h.state_mut(), Some(plain));
    h.run_steps(2);
    trash(&mut h, Modifiers::NONE);
    assert!(!asking(&h));
    assert_eq!(names(h.state()), ["Warm"]);
    assert_eq!(comps_ui::highlighted(h.state()), None);

    h.state_mut().run(photocraft_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    let warm = comp(h.state(), "Warm");
    comps_ui::select(h.state_mut(), Some(warm));
    h.run_steps(2);
    trash(&mut h, Modifiers::NONE);
    assert!(asking(&h));
}

/// The question names one comp: an answer never deletes another one that took its id, or the comp once it was changed.
#[test]
fn a_late_yes_deletes_no_other_comp() {
    let mut h = harness();
    let warm = comp(h.state(), "Warm");
    comps_ui::select(h.state_mut(), Some(warm));
    h.run_steps(2);
    trash(&mut h, Modifiers::NONE);
    h.state_mut().run("layerComp.delete", json!({"comp": "Warm"})).unwrap();
    h.state_mut().run("layerComp.new", json!({"name": "New"})).unwrap();
    assert_eq!(comp(h.state(), "New"), warm, "the id is used again");
    answer(&mut h, "proceed", true);
    assert_eq!(names(h.state()), ["Cool", "Plain", "New"]);
    assert!(h.state().ui.status_error && !alerts::dismissed(h.state(), PREF), "a refused delete keeps nothing");

    trash(&mut h, Modifiers::NONE);
    h.state_mut().run("layerComp.rename", json!({"comp": "New", "name": "Renamed"})).unwrap();
    answer(&mut h, "proceed", false);
    assert_eq!(names(h.state()), ["Cool", "Plain", "Renamed"]);

    trash(&mut h, Modifiers::NONE);
    h.state_mut().run("layerComp.delete", json!({"comp": "Renamed"})).unwrap();
    h.state_mut().run("layerComp.new", json!({"name": "Renamed"})).unwrap();
    answer(&mut h, "proceed", true);
    assert_eq!(names(h.state()), ["Cool", "Plain", "Renamed"], "not even a new comp that looks the same");
    assert!(!alerts::dismissed(h.state(), PREF));
}

#[test]
fn applying_the_applied_comp_again_highlights_it() {
    let mut h = harness();
    trash(&mut h, Modifiers::NONE);
    answer(&mut h, "proceed", false);
    let warm = comp(h.state(), "Warm");
    h.state_mut().run("layerComp.apply", json!({"comp": "Missing"})).unwrap_err();
    assert_eq!(comps_ui::highlighted(h.state()), None, "a refused apply selects nothing");
    h.state_mut().run("layerComp.apply", json!({"comp": {"index": 0}})).unwrap();
    assert_eq!(comps_ui::highlighted(h.state()), None, "nor does an index that names no comp");
    h.state_mut().run("layerComp.apply", json!({"comp": "Warm"})).unwrap();
    assert_eq!(comps_ui::highlighted(h.state()), Some(warm));

    comps_ui::clear_selection(h.state_mut());
    let step = ActionStep::new("layerComp.apply", json!({"comp": "Warm"}));
    h.state_mut().session.actions_mut().list.push(Action::new("Apply", vec![step])).unwrap();
    let played = h.state_mut().run("actions.play", json!({"action": "Apply"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(comps_ui::highlighted(h.state()), Some(warm), "as a step of an action too");

    comps_ui::clear_selection(h.state_mut());
    let steps = json!([["layerComp.apply", {"comp": "Warm"}], ["layerComp.apply", {"comp": "Missing"}]]);
    let ran = h.state_mut().run("file.scripts.browse", json!({"steps": steps})).unwrap();
    assert_eq!(ran["ok"], false, "{ran}");
    assert_eq!(comps_ui::highlighted(h.state()), Some(warm), "and in a script that fails later");
}

#[test]
fn a_new_comp_is_highlighted_after_a_deletion() {
    let mut h = harness();
    trash(&mut h, Modifiers::NONE);
    answer(&mut h, "proceed", false);
    h.state_mut().run("layerComp.new", json!({"name": "New"})).unwrap();
    assert_eq!(comps_ui::highlighted(h.state()), Some(comp(h.state(), "New")));
}

#[test]
fn another_document_leaves_the_highlight_alone() {
    let mut h = harness();
    trash(&mut h, Modifiers::NONE);
    answer(&mut h, "proceed", false);
    let app = h.state_mut();
    let first = app.session.active_index().unwrap();
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("layerComp.new", json!({"name": "Other"})).unwrap();
    app.run("layerComp.apply", json!({"comp": "Other"})).unwrap();
    let other = comp(app, "Other");
    comps_ui::select(app, Some(other));
    comps_ui::clear_selection(app);
    app.session.set_active(first);
    assert_eq!(comps_ui::highlighted(app), None);
}

#[test]
fn the_command_never_asks() {
    let mut h = harness();
    let deleted: Value = h.state_mut().run("layerComp.delete", json!({"comp": "Cool"})).unwrap();
    assert!(deleted["deleted"].is_u64() && !asking(&h));
    assert_eq!(names(h.state()), ["Plain", "Warm"]);
}

/// A document closed and opened again has the same id and revision, but it is not the one the question was about.
#[test]
fn a_late_yes_deletes_nothing_in_a_reopened_document() {
    let mut h = harness();
    let file = h.state().session.active().unwrap().doc.clone();
    let reopen = |h: &mut H| {
        let session = &mut h.state_mut().session;
        let open = session.active_index().unwrap();
        session.close(open);
        session.add_document((*file).clone(), None);
        let st = session.active().unwrap();
        (st.doc.id, st.revision)
    };
    let first = reopen(&mut h);
    let cool = comp(h.state(), "Cool");
    comps_ui::select(h.state_mut(), Some(cool));
    h.run_steps(2);
    trash(&mut h, Modifiers::NONE);
    assert!(asking(&h));
    assert_eq!(reopen(&mut h), first, "the same id and revision");
    answer(&mut h, "proceed", true);
    assert_eq!(names(h.state()), ["Cool", "Plain", "Warm"]);
    assert!(h.state().ui.status_error && !alerts::dismissed(h.state(), PREF));
}

/// The control channel hears that nothing was deleted, and the question stays open for a No.
#[test]
fn a_control_yes_that_cannot_delete_is_refused() {
    let mut h = harness();
    trash(&mut h, Modifiers::NONE);
    h.state_mut().run("layerComp.rename", json!({"comp": "Cool", "name": "Renamed"})).unwrap();
    let reply = control(&mut h, "ui.dialog.confirm", json!({"choice": "yes"}));
    assert_eq!((&reply["ok"], &reply["error"]), (&json!(false), &json!("The document changed before the comp could be deleted.")));
    assert!(asking(&h));
    assert_eq!(control(&mut h, "ui.dialog.confirm", json!({"choice": "no"}))["ok"], true);
    assert!(!asking(&h));

    trash(&mut h, Modifiers::NONE);
    h.state_mut().session.start("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    let running = h.state().session.job_conflict_reason("layerComp.delete").expect("a job runs on the document");
    let reply = control(&mut h, "ui.dialog.confirm", json!({"choice": "yes"}));
    assert_eq!((&reply["ok"], &reply["error"]), (&json!(false), &json!(running)));
    assert!(asking(&h));
    assert_eq!(names(h.state()), ["Renamed", "Plain", "Warm"]);
}

/// Yes over the control channel is judged as `layerComp.delete` is when sent directly; a No is not judged.
#[test]
fn a_control_yes_follows_the_automation_command_policy() {
    let mut h = harness();
    let cool = comp(h.state(), "Cool");
    trash(&mut h, Modifiers::NONE);
    h.state_mut().services.automation_command = Some(Box::new(move |id, params| {
        assert_eq!((id, params), ("layerComp.delete", &json!({"comp": cool})));
        Err(photocraft_engine::EngineError::Other("deletions denied".into()))
    }));
    let reply = control(&mut h, "ui.dialog.confirm", json!({"choice": "yes"}));
    assert_eq!((&reply["ok"], &reply["error"]), (&json!(false), &json!("deletions denied")));
    assert!(asking(&h));
    assert_eq!(control(&mut h, "ui.dialog.set", json!({"field": "choice", "value": "no"}))["ok"], true);
    assert_eq!(control(&mut h, "ui.dialog.confirm", json!({}))["ok"], true, "the No held by the question");
    assert_eq!((names(h.state()).len(), asking(&h)), (3, false));

    trash(&mut h, Modifiers::NONE);
    h.state_mut().services.automation_command = Some(Box::new(|_, _| Ok(())));
    assert_eq!(control(&mut h, "ui.dialog.confirm", json!({"choice": "yes"}))["ok"], true);
    assert_eq!((names(h.state()), asking(&h)), (vec!["Plain", "Warm"], false));
}

/// A playing timeline sets its frame on every frame, which moves the document's revision: the question stops the
/// playback, so its Yes still finds the document as it was asked about.
#[test]
fn yes_deletes_the_comp_although_a_timeline_was_playing() {
    let mut h = harness();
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

    trash(&mut h, Modifiers::NONE);
    assert!(asking(&h));
    assert!(!h.state().ui.timeline.playing(), "the question stops the playback");
    let asked = revision(&h);
    h.run_steps(6);
    assert_eq!(revision(&h), asked, "nothing moves the document while the question is open");
    answer(&mut h, "proceed", false);
    assert_eq!(names(h.state()), ["Plain", "Warm"]);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
}

/// The question stops a playing timeline; No and Escape play it again from the frame it stopped at, Yes leaves it
/// stopped, and a timeline that was stopped stays stopped.
#[test]
fn no_and_escape_play_the_timeline_again_that_the_question_stopped() {
    let frame = |h: &H| h.state().session.active().unwrap().doc.timeline.as_ref().unwrap().current;
    let playing = |h: &H| h.state().ui.timeline.playing();
    for choice in ["no", "escape", "yes", "idle"] {
        let mut h = harness();
        h.state_mut().run("timeline.create", json!({"duration": 600, "fps": 30.0})).unwrap();
        crate::panel_docking::show_panel(h.state_mut(), "timeline", Some(true)).unwrap();
        h.run_steps(4);
        if choice != "idle" {
            h.get_by_label(craft::timeline::ui::TransportWords::default().play_stop.as_str()).click();
            h.run_steps(2);
            let now = h.ctx.input(|i| i.time);
            crate::panels::timeline_ui::end_preroll(h.state_mut(), now);
            h.run_steps(4);
        }
        assert_eq!(playing(&h), choice != "idle", "{choice}");
        trash(&mut h, Modifiers::NONE);
        assert!(asking(&h) && !playing(&h), "{choice}: the question stops the playback");
        let stopped_at = frame(&h);
        match choice {
            "escape" => {
                h.key_press(egui::Key::Escape);
                h.run_steps(3);
            }
            "yes" => answer(&mut h, "proceed", false),
            _ => answer(&mut h, "cancel", false),
        }
        assert!(!asking(&h), "{choice}");
        assert_eq!(playing(&h), matches!(choice, "no" | "escape"), "{choice}");
        assert_eq!(frame(&h), stopped_at, "{choice}: the playhead stays where it stopped");
    }
}
