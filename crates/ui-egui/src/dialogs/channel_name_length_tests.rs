//! #31188: the Name of New Channel and Channel Options takes at most 255 characters. A longer paste keeps the
//! first 255 and a character typed at the limit is ignored. New Spot Channel is not limited, and neither are
//! `channel.new` / `channel.options` from automation.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::{open, open_new_channel, open_new_spot};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;
const LIMIT: usize = 255;

fn harness(open_dialog: impl FnOnce(&mut PhotocraftApp)) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("channel.new", json!({"name": "Mine"})).unwrap();
    open_dialog(&mut app);
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(900.0, 750.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::dialogs::run(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

fn name(h: &H) -> String {
    h.get_by_role_and_label(Role::TextInput, "Name").value().unwrap_or_default()
}

fn replace_name(h: &mut H, event: egui::Event) {
    h.get_by_role_and_label(Role::TextInput, "Name").click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(event);
    h.run_steps(3);
}

fn check(mut h: H) {
    replace_name(&mut h, egui::Event::Paste("a".repeat(1000)));
    assert_eq!(name(&h), "a".repeat(LIMIT), "a paste is cut to 255 characters");
    h.event(egui::Event::Text("b".into()));
    h.run_steps(3);
    assert_eq!(name(&h), "a".repeat(LIMIT), "a character typed at the limit is ignored");
    replace_name(&mut h, egui::Event::Paste("c".repeat(LIMIT - 1)));
    h.event(egui::Event::Text("d".into()));
    h.run_steps(3);
    let text = name(&h);
    assert!(text.chars().count() == LIMIT && text.ends_with('d'), "the 255th character is taken");
}

#[test]
fn new_channel_name_stops_at_255_characters() {
    check(harness(|app| {
        open_new_channel(app).unwrap();
    }));
}

#[test]
fn channel_options_name_stops_at_255_characters() {
    check(harness(|app| {
        open(app, &json!(0)).unwrap();
    }));
}

#[test]
fn new_spot_channel_name_keeps_taking_any_length() {
    let mut h = harness(|app| {
        open_new_spot(app).unwrap();
    });
    replace_name(&mut h, egui::Event::Paste("a".repeat(1000)));
    assert_eq!(name(&h), "a".repeat(1000), "New Spot Channel's length was not measured, so it is not limited");
}

#[test]
fn ok_in_channel_options_keeps_a_name_longer_than_the_limit() {
    let long = "n".repeat(LIMIT + 40);
    let mut h = harness(|app| {
        app.run("channel.options", json!({"channel": 0, "name": long.clone()})).unwrap();
        open(app, &json!(0)).unwrap();
    });
    assert_eq!(name(&h), long, "the dialog shows the whole name");
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(h.state().framework.dialogs.is_empty(), "OK closes the dialog");
    let channels = &h.state().session.active().unwrap().doc.channels;
    assert_eq!(channels.first().map(|c| c.name.clone()), Some(long), "OK without touching the name keeps it");
    assert_eq!(channels.len(), 1);
}

#[test]
fn automation_names_are_not_cut_by_the_dialog_limit() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let long = "n".repeat(LIMIT + 1);
    app.run("channel.new", json!({"name": long})).unwrap();
    let channels = &app.session.active().unwrap().doc.channels;
    assert_eq!(channels.last().map(|c| c.name.chars().count()), Some(LIMIT + 1));
}
