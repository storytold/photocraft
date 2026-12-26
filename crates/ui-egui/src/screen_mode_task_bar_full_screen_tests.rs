//! Full Screen Mode shows the canvas alone, without the contextual task bar, until Tab shows the bars: the real app
//! window, the real commands and keys, read from the accessibility tree and from `ui.inspect`.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Pos2, Vec2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const SIZE: Vec2 = vec2(1440.0, 900.0);
const STEP: f32 = 0.05;

/// The app window with a pixel layer, whose image bar is the one that shows when no other bar does.
fn app_window() -> AppHarness {
    let mut h = Harness::builder().with_size(SIZE).with_step_dt(STEP).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        crate::canvas::testing::not_a_mac(&cc.egui_ctx);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        // The notice on the way into the mode has its own tests.
        app.session.edit_prefs(|p| {
            p.dialogs.insert(crate::dialogs::full_screen_notice::PREF.into(), json!({"skip": true}));
        });
        app
    });
    h.run_steps(6);
    h
}

fn control(h: &mut AppHarness, method: &str, params: Value) -> Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = ControlRequest::new(method, params);
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("{method}: expected an immediate reply") };
    assert_eq!(reply["ok"], true, "{method}: {reply}");
    reply["result"].clone()
}

fn mode(h: &mut AppHarness, mode: &str) {
    control(h, "ui.menu.invoke", json!({"id": format!("view.screenMode.{mode}")}));
    h.run_steps(6);
}

fn press(h: &mut AppHarness, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(6);
}

/// Whether a task bar is drawn, which `ui.inspect` must agree with.
#[track_caller]
fn task_bar(h: &mut AppHarness) -> bool {
    let drawn = h.query_all_by_role_and_label(Role::Group, "Contextual Task Bar").next().is_some();
    assert_eq!(control(h, "ui.inspect", json!({}))["taskBar"]["visible"], json!(drawn), "ui.inspect reports what is drawn");
    drawn
}

fn dock(h: &AppHarness) -> bool {
    h.query_all_by_label_contains("Create a new layer").next().is_some()
}

fn rest(h: &mut AppHarness, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps((1.5 / STEP) as usize);
}

#[test]
fn full_screen_hides_the_task_bar_until_tab_shows_the_bars() {
    let mut h = app_window();
    assert!(task_bar(&mut h), "the fixture shows a task bar");

    mode(&mut h, "fullScreen");
    assert!(!task_bar(&mut h));
    for shown in [true, false, true] {
        press(&mut h, Modifiers::NONE, Key::Tab);
        assert_eq!((dock(&h), task_bar(&mut h)), (shown, shown), "Tab shows and hides the task bar with the panels");
    }

    mode(&mut h, "standard");
    assert!(task_bar(&mut h));
    mode(&mut h, "fullScreen");
    assert!(!task_bar(&mut h), "an earlier Tab does not carry over");
}

#[test]
fn the_f_key_hides_the_task_bar_only_in_full_screen() {
    let mut h = app_window();
    for (mode, shown) in [("fullScreenWithMenuBar", true), ("fullScreen", false), ("standard", true)] {
        press(&mut h, Modifiers::NONE, Key::F);
        assert_eq!(control(&mut h, "ui.inspect", json!({}))["view"]["screen_mode"], json!(mode));
        assert_eq!(task_bar(&mut h), shown, "{mode}");
    }
}

#[test]
fn panels_shown_alone_in_full_screen_do_not_bring_the_task_bar_back() {
    let mut h = app_window();
    mode(&mut h, "fullScreen");
    let canvas = pos2(SIZE.x / 2.0, SIZE.y / 2.0);
    let tools = |h: &AppHarness| h.query_all_by_label_contains("Move Tool").next().is_some();
    rest(&mut h, pos2(2.0, SIZE.y / 2.0));
    assert!(tools(&h), "the left edge reveals the toolbar");
    assert!(!task_bar(&mut h));
    rest(&mut h, canvas);
    rest(&mut h, pos2(SIZE.x - 2.0, SIZE.y / 2.0));
    assert!(dock(&h), "the right edge reveals the dock");
    assert!(!task_bar(&mut h));
    rest(&mut h, canvas);
    press(&mut h, Modifiers::SHIFT, Key::Tab);
    assert!(dock(&h), "Shift+Tab shows the dock alone");
    assert!(!task_bar(&mut h));
}

/// Free Transform keeps its box while its bar hides, and its bar is not swapped for the image bar.
#[test]
fn full_screen_hides_the_transform_task_bar_and_keeps_the_transform() {
    let mut h = app_window();
    for (command, params) in [("layer.new.layer", json!({})), ("edit.fill", json!({"color": "#ff0000"}))] {
        h.state_mut().run(command, params).unwrap();
    }
    control(&mut h, "ui.menu.invoke", json!({"id": "edit.freeTransform"}));
    h.run_steps(6);
    assert!(task_bar(&mut h) && crate::transform_task_bar::eligible(h.state()), "the transform bar shows");

    h.state_mut().ui.view.screen_mode = craft::ui::shell::ScreenMode::FullScreen;
    h.run_steps(6);
    assert!(!task_bar(&mut h));
    assert!(h.state().ui.transform.is_some());
    h.state_mut().ui.view.screen_mode = craft::ui::shell::ScreenMode::Standard;
    h.run_steps(6);
    assert!(task_bar(&mut h) && crate::transform_task_bar::eligible(h.state()));
}

#[test]
fn a_task_bar_switched_off_stays_off_through_the_screen_modes() {
    let mut h = app_window();
    control(&mut h, "ui.menu.invoke", json!({"id": "window.panel.contextualTaskBar"}));
    mode(&mut h, "fullScreen");
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert!(dock(&h) && !task_bar(&mut h));
    mode(&mut h, "standard");
    assert!(!task_bar(&mut h));
}
