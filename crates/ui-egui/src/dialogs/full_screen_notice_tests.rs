//! #19189: actual toolbar commands (click and Shift+click), native prompt controls and automation answers share one modal transition.
use super::*;
use crate::input::shortcut_dispatch::tests::{app_harness, tap};
use craft::ui::dialog::StackDialog;
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};
use std::sync::Arc;

type H = Harness<'static, Box<PhotocraftApp>>;

fn app(initial: ScreenMode) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":200,"height":100})).unwrap();
    app.ui.view.screen_mode = initial;
    app
}

fn click(h: &mut H, modifiers: Modifiers) {
    let at = h.get_by_label("Cycle Screen Mode").rect().center();
    h.event(Event::ModifiersChanged(modifiers));
    h.event(Event::PointerMoved(at));
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers });
    h.run_steps(2);
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers });
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(4);
}

fn pending(h: &H) -> craft::ui::dialog::DialogId {
    asked(h.state())
}

/// The notice open in `app`.
fn asked(app: &PhotocraftApp) -> craft::ui::dialog::DialogId {
    alerts::prompt_tagged::<PendingFullScreen>(app).expect("the real Full Screen notice")
}

fn control(h: &mut H, method: &str, params: Value) -> Value {
    request(h.state_mut(), method, params)
}

/// The reply to the control request `method`, without a frame.
fn request(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _) = crate::control::ControlRequest::new(method, params);
    let crate::control::Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("synchronous dialog reply") };
    reply
}

#[test]
fn shift_click_from_standard_asks_and_cancel_keeps_standard() {
    let mut h = app_harness(app(ScreenMode::Standard));
    let document = h.state().session.active().unwrap().doc.clone();
    let steps = h.state().session.active().unwrap().history.past_len();
    click(&mut h, Modifiers::SHIFT);
    pending(&h);
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::Standard, "no transient Full Screen mode before confirmation");
    h.get_by_label("Cancel").click();
    h.run_steps(5);
    assert!(h.state().framework.dialogs.is_empty());
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::Standard);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "Cancel leaves the history alone");
    assert!(Arc::ptr_eq(&document, &h.state().session.active().unwrap().doc), "Cancel leaves the document alone");

    click(&mut h, Modifiers::SHIFT);
    pending(&h);
    h.get_by_label("Full Screen").click();
    h.run_steps(6);
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::FullScreen);
    assert!(h.state().framework.dialogs.is_empty());
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps);
}

#[test]
fn accessibility_activation_and_control_answers_use_the_same_pending_mode() {
    let mut h = app_harness(app(ScreenMode::FullScreenWithMenuBar));
    let document = h.state().session.active().unwrap().doc.clone();
    let steps = h.state().session.active().unwrap().history.past_len();
    h.get_by_label("Cycle Screen Mode").click();
    h.run_steps(4);
    let id = pending(&h);
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::FullScreenWithMenuBar);
    assert_eq!(control(&mut h, "ui.dialog.cancel", json!({"dialog":id}))["ok"], true);
    h.run_steps(4);
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::FullScreenWithMenuBar);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "cancelling the forward entry leaves the history alone");
    assert!(Arc::ptr_eq(&document, &h.state().session.active().unwrap().doc), "cancelling the forward entry leaves the document alone");
    h.get_by_label("Cycle Screen Mode").click();
    h.run_steps(4);
    let id = pending(&h);
    assert_eq!(control(&mut h, "ui.dialog.confirm", json!({"dialog":id}))["ok"], true);
    h.run_steps(6);
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::FullScreen);
    h.run_steps(6);
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::FullScreen, "the original cycle command was consumed, not replayed");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "entering Full Screen adds no history step");
}

#[test]
fn only_a_confirmed_dont_show_again_suppresses_the_notice_until_a_reset() {
    let mut h = app_harness(app(ScreenMode::FullScreenWithMenuBar));
    let skip = |h: &H, id| h.state().framework.dialogs.get_by_id::<StandardPrompt>(id).unwrap().json_fields().unwrap()["skip"].clone();
    let back = |h: &mut H| {
        h.state_mut().ui.view.screen_mode = ScreenMode::FullScreenWithMenuBar;
        h.run_steps(4);
    };
    click(&mut h, Modifiers::NONE);
    let id = pending(&h);
    assert_eq!(skip(&h, id), false);
    assert_eq!(control(&mut h, "ui.dialog.set", json!({"dialog":id,"field":"skip","value":true}))["ok"], true);
    assert_eq!(control(&mut h, "ui.dialog.cancel", json!({"dialog":id}))["ok"], true);
    h.run_steps(4);
    assert!(!alerts::dismissed(h.state(), PREF));
    click(&mut h, Modifiers::NONE);
    let id = pending(&h);
    assert_eq!(control(&mut h, "ui.dialog.set", json!({"dialog":id,"field":"skip","value":true}))["ok"], true);
    assert_eq!(control(&mut h, "ui.dialog.confirm", json!({"dialog":id}))["ok"], true);
    h.run_steps(6);
    assert!(alerts::dismissed(h.state(), PREF));
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::FullScreen);

    // Dismissed: the click goes to Full Screen without the notice.
    back(&mut h);
    click(&mut h, Modifiers::NONE);
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::FullScreen);
    assert!(h.state().framework.dialogs.is_empty());

    back(&mut h);
    h.state_mut().run(photocraft_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    click(&mut h, Modifiers::NONE);
    let id = pending(&h);
    assert_eq!(skip(&h, id), true, "the reset brings the notice back with its box ticked (#32420)");

    // Unticked and confirmed: the notice stays on and starts unticked from then on.
    assert_eq!(control(&mut h, "ui.dialog.set", json!({"dialog":id,"field":"skip","value":false}))["ok"], true);
    assert_eq!(control(&mut h, "ui.dialog.confirm", json!({"dialog":id}))["ok"], true);
    h.run_steps(6);
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::FullScreen);
    back(&mut h);
    click(&mut h, Modifiers::NONE);
    let id = pending(&h);
    assert_eq!(skip(&h, id), false, "the tick from the reset is used once");
}

#[test]
fn cancelling_before_the_first_dialog_pass_still_uses_up_the_reset_tick() {
    let mut app = app(ScreenMode::FullScreenWithMenuBar);
    app.session.edit_prefs(|p| {
        p.dialogs.insert(PREF.into(), json!({"skip":true}));
    });
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.state_mut().run(photocraft_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    assert!(alerts::restored(h.state(), PREF));
    let id = ask(h.state_mut()).expect("the notice opens");
    assert_eq!(control(&mut h, "ui.dialog.cancel", json!({"dialog":id}))["ok"], true);
    assert!(!alerts::restored(h.state(), PREF), "Cancel uses up the remembered tick");
    assert!(!alerts::dismissed(h.state(), PREF), "and the notice stays on");
    h.run_steps(4);
    let id = ask(h.state_mut()).expect("the notice opens again");
    h.run_steps(4);
    assert_eq!(h.state().framework.dialogs.get_by_id::<StandardPrompt>(id).unwrap().json_fields().unwrap()["skip"], false);
}

#[test]
fn other_toolbar_edges_and_the_f_key_keep_their_existing_routes() {
    let mut h = app_harness(app(ScreenMode::Standard));
    click(&mut h, Modifiers::NONE);
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::FullScreenWithMenuBar);
    assert!(h.state().framework.dialogs.is_empty());

    click(&mut h, Modifiers::SHIFT);
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::Standard);
    assert!(h.state().framework.dialogs.is_empty(), "Shift+click goes back to Standard without the notice");

    tap(&mut h, Key::F, Modifiers::SHIFT);
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::FullScreen);
    assert!(h.state().framework.dialogs.is_empty(), "keyboard Shift+F enters Full Screen from Standard without the notice");

    h.state_mut().ui.view.screen_mode = ScreenMode::FullScreenWithMenuBar;
    h.run_steps(4);
    tap(&mut h, Key::F, Modifiers::NONE);
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::FullScreen);
    assert!(h.state().framework.dialogs.is_empty(), "F enters Full Screen without the notice");
}

#[test]
fn toolbar_activation_checks_the_mode_applied_earlier_in_the_same_pass() {
    let mut h = app_harness(app(ScreenMode::Standard));
    assert!(commands::fire(&h.ctx, ScreenModeCommands::Cycle, FireSource::Menu));
    h.get_by_label("Cycle Screen Mode").click();
    h.run_steps(4);
    pending(&h);
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::FullScreenWithMenuBar);
}

#[test]
fn explicit_menu_automation_returns_an_answerable_prompt_without_waiting() {
    let mut app = self::app(ScreenMode::Standard);
    let document = app.session.active().unwrap().doc.clone();
    let steps = app.session.active().unwrap().history.past_len();
    let reply = request(&mut app, "ui.menu.invoke", json!({"id":"view.screenMode.fullScreen","wait":true}));
    assert_eq!(reply["ok"], true);
    let dialog = reply["result"]["dialog"].as_str().expect("the command names its open prompt").to_owned();
    assert_eq!(asked(&app).value().to_string(), dialog);
    assert_eq!(app.ui.view.screen_mode, ScreenMode::Standard);
    assert_eq!(request(&mut app, "ui.dialog.cancel", json!({"dialog":dialog}))["ok"], true);
    assert_eq!(app.ui.view.screen_mode, ScreenMode::Standard);
    let reply = request(&mut app, "engine.execute", json!({"command":"view.screenMode.fullScreen","wait":false}));
    assert_eq!(reply["ok"], true);
    let dialog = reply["result"]["dialog"].as_str().expect("the command names its open prompt").to_owned();
    assert_eq!(request(&mut app, "ui.dialog.confirm", json!({"dialog":dialog}))["ok"], true);
    assert_eq!(app.ui.view.screen_mode, ScreenMode::FullScreen);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
    assert!(Arc::ptr_eq(&document, &app.session.active().unwrap().doc));
}

#[test]
fn waited_menu_command_replies_once_after_the_separate_dialog_answer() {
    for (command_method, answer_method, expected_mode, expected_ok) in
        [("engine.execute", "ui.dialog.confirm", ScreenMode::FullScreen, true), ("ui.menu.invoke", "ui.dialog.cancel", ScreenMode::Standard, false)]
    {
        let (requests, rx) = std::sync::mpsc::channel();
        let mut app = self::app(ScreenMode::Standard).with_control(rx);
        let params = if command_method == "engine.execute" {
            json!({"command":"view.screenMode.fullScreen","wait":true})
        } else {
            json!({"id":"view.screenMode.fullScreen","wait":true})
        };
        let (request, reply) = crate::ControlRequest::new(command_method, params);
        requests.send(request).unwrap();
        let ctx = app.ctx().clone();
        app.drain_control(&ctx);
        assert!(reply.try_recv().is_err(), "the command stays pending while its prompt is open");
        let dialog = asked(&app).value().to_string();

        let (answer, answer_reply) = crate::ControlRequest::new(answer_method, json!({"dialog":dialog}));
        requests.send(answer).unwrap();
        let ctx = app.ctx().clone();
        app.drain_control(&ctx);
        assert_eq!(answer_reply.try_recv().unwrap()["ok"], true, "the independent dialog answer is handled");
        let completed = reply.try_recv().expect("the original waited request resolves exactly once");
        assert_eq!(completed["ok"], expected_ok);
        assert_eq!(app.ui.view.screen_mode, expected_mode);
        app.drain_control(&ctx);
        assert!(reply.try_recv().is_err(), "the original request is not answered twice");
    }
    let (requests, rx) = std::sync::mpsc::channel();
    let mut app = self::app(ScreenMode::Standard).with_control(rx);
    let (request, reply) = crate::ControlRequest::new("engine.execute", json!({"command":"view.screenMode.fullScreen"}));
    requests.send(request).unwrap();
    let ctx = app.ctx().clone();
    app.drain_control(&ctx);
    assert!(reply.try_recv().is_err(), "omitting wait retains its true default");
    let dialog = asked(&app).value().to_string();
    let (answer, answer_reply) = crate::ControlRequest::new("ui.dialog.cancel", json!({"dialog":dialog}));
    requests.send(answer).unwrap();
    let ctx = app.ctx().clone();
    app.drain_control(&ctx);
    assert_eq!(answer_reply.try_recv().unwrap()["ok"], true);
    assert_eq!(reply.try_recv().unwrap()["errorCode"], "cancelled");
    app.drain_control(&ctx);
    assert!(reply.try_recv().is_err(), "nor is this request answered twice");
    assert_eq!(app.ui.view.screen_mode, ScreenMode::Standard);

    // A queued `wait: false` is answered at once with the prompt's id, and not a second time later.
    let (requests, rx) = std::sync::mpsc::channel();
    let mut app = self::app(ScreenMode::Standard).with_control(rx);
    let (request, reply) = crate::ControlRequest::new("engine.execute", json!({"command":"view.screenMode.fullScreen","wait":false}));
    requests.send(request).unwrap();
    let ctx = app.ctx().clone();
    app.drain_control(&ctx);
    let started = reply.try_recv().expect("wait:false returns immediately");
    assert_eq!(started["ok"], true);
    let dialog = started["result"]["dialog"].as_str().expect("the immediate result names the prompt").to_owned();
    assert_eq!(asked(&app).value().to_string(), dialog, "the reply names the open prompt");
    let (answer, answer_reply) = crate::ControlRequest::new("ui.dialog.cancel", json!({"dialog":dialog}));
    requests.send(answer).unwrap();
    let ctx = app.ctx().clone();
    app.drain_control(&ctx);
    assert_eq!(answer_reply.try_recv().unwrap()["ok"], true);
    app.drain_control(&ctx);
    assert!(reply.try_recv().is_err(), "the answered wait:false request is not answered again");
    assert_eq!(app.ui.view.screen_mode, ScreenMode::Standard);
}

#[test]
fn view_menu_selection_waits_for_confirmation() {
    use craft::window::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};
    use egui::accesskit::Role;

    let app = app(ScreenMode::Standard);
    let ctx = app.ctx().clone();
    crate::canvas::testing::not_a_mac(&ctx);
    let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft::window::Layout::default() });
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    PhotocraftApp::setup_window(&ctx, Default::default(), Decision { frame, overridden: None, desktop }, None);
    let mut h = app_harness(app);
    h.get_by_role_and_label(Role::MenuItem, "View").click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::MenuItem, "Screen Mode").click();
    h.run_steps(4);
    h.get_by_label("Full Screen Mode").click();
    h.run_steps(4);
    pending(&h);
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::Standard);
    h.get_by_label("Cancel").click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.is_empty());
    assert_eq!(h.state().ui.view.screen_mode, ScreenMode::Standard);
}
