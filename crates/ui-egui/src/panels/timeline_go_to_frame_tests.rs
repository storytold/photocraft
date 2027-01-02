//! A double-click on the Timeline's frame readout, or Go to Frame… in the panel menu, moves the playhead to a typed frame.

use craft::settings::testing::MemoryFiles;
use egui::accesskit::Role;
use egui_kittest::{
    Harness,
    kittest::{NodeT as _, Queryable as _},
};
use serde_json::json;

use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;

/// The whole window with the Timeline shown, on a document whose 150-frame timeline is at the 11th frame. It steps in
/// 60ths of a second: at the harness's quarter seconds two clicks are too far apart for a double click.
fn app() -> App {
    let files = std::sync::Arc::new(MemoryFiles::default());
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::testing::services_over(&files));
        crate::panel_docking::show_panel(&mut app, "timeline", Some(true)).unwrap();
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.run("timeline.create", json!({"duration": 150, "fps": 30.0})).unwrap();
        app.run("timeline.setFrame", json!({"frame": 10})).unwrap();
        app
    });
    h.run_steps(6);
    h
}

fn click_readout(h: &mut App, times: usize) {
    let at = h.get_by_label("Frame 11 / 150").rect().center();
    h.event(egui::Event::PointerMoved(at));
    for _ in 0..times {
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
            h.run_steps(1);
        }
    }
    h.run_steps(4);
}

fn answer(h: &mut App, typed: &str, key: egui::Key) {
    h.event(egui::Event::Text(typed.into()));
    h.run_steps(2);
    h.key_press(key);
    h.run_steps(4);
}

fn current(h: &App) -> usize {
    h.state().session.active().unwrap().doc.timeline.as_ref().unwrap().current
}

#[test]
fn a_double_click_on_the_readout_goes_to_the_typed_frame() {
    let mut h = app();
    let steps = h.state().session.active().unwrap().history.past_len();
    click_readout(&mut h, 2);
    assert!(h.query_by_role_and_label(Role::Dialog, "Go to Frame").is_some());
    // The number opens selected: typing replaces it.
    answer(&mut h, "61", egui::Key::Enter);
    assert!(!h.state().dialog_open());
    assert!(h.query_by_label("Frame 61 / 150").is_some(), "the readout shows the typed number");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps);
}

#[test]
fn a_single_click_opens_nothing_and_escape_moves_nothing() {
    let mut h = app();
    click_readout(&mut h, 1);
    assert!(!h.state().dialog_open());
    h.run_steps(60);
    click_readout(&mut h, 2);
    assert!(h.state().dialog_open());
    answer(&mut h, "61", egui::Key::Escape);
    assert!(!h.state().dialog_open());
    assert_eq!(current(&h), 10);
}

#[test]
fn a_number_outside_the_timeline_goes_to_its_nearest_end() {
    for (typed, frame) in [("9999", 149), ("0", 0)] {
        let mut h = app();
        click_readout(&mut h, 2);
        answer(&mut h, typed, egui::Key::Enter);
        assert!(!h.state().dialog_open(), "{typed}: no alert");
        assert_eq!(current(&h), frame, "{typed}");
    }
}

/// Playback waits while the dialog is open; its clock must not pull the playhead back afterwards.
#[test]
fn going_to_a_frame_stops_playback() {
    let mut h = app();
    h.get_by_label(craft::timeline::ui::TransportWords::default().play_stop.as_str()).click();
    h.run_steps(2);
    assert!(h.state().ui.timeline.playing());
    super::timeline_go_to_frame::open(h.state_mut()).unwrap();
    h.run_steps(4);
    answer(&mut h, "100", egui::Key::Enter);
    h.run_steps(20);
    assert!(!h.state().ui.timeline.playing());
    assert_eq!(current(&h), 99);
}

#[test]
fn the_panel_menu_opens_it_and_is_greyed_without_a_timeline() {
    let open_menu = |h: &mut App| {
        h.get_by_role_and_label(Role::TabPanel, "Timeline").get_by_role_and_label(Role::Button, "Panel Menu").click();
        h.run_steps(4);
    };
    let mut h = app();
    open_menu(&mut h);
    h.get_by_label("Go to Frame…").click();
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Dialog, "Go to Frame").is_some());
    answer(&mut h, "5", egui::Key::Enter);
    assert_eq!(current(&h), 4);

    h.state_mut().run("timeline.delete", json!({})).unwrap();
    h.run_steps(4);
    open_menu(&mut h);
    assert!(h.get_by_label("Go to Frame…").accesskit_node().is_disabled());
}
