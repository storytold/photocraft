//! #31189: in Channel Options on an alpha channel, choosing Spot Color offers the next automatic spot name, choosing
//! Masked or Selected Areas again puts the old name back, and a name the user typed is kept.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::open;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness(commands: &[(&str, Value)]) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    for (command, params) in commands {
        app.run(command, params.clone()).unwrap();
    }
    let harness = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(900.0, 750.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::dialogs::run(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&harness.ctx, Default::default());
    harness
}

/// `Alpha 1` and the spot channel `Ink`, with the dialog opened on the channel at `at`.
fn opened_on(at: usize) -> H {
    let mut h = harness(&[("channel.new", json!({})), ("channel.newSpot", json!({"name": "Ink"}))]);
    open(h.state_mut(), &json!(at)).unwrap();
    h.run_steps(4);
    h
}

fn names(h: &H) -> Vec<String> {
    h.state().session.active().unwrap().doc.channels.iter().map(|c| c.name.clone()).collect()
}

fn name_shown(h: &H) -> String {
    let field = h.query_all_by_role(Role::TextInput).find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Name"))).unwrap();
    field.accesskit_node().value().unwrap_or_default()
}

fn choose(h: &mut H, label: &str) {
    h.get_by_role_and_label(Role::RadioButton, label).click();
    h.run_steps(4);
}

fn press_ok(h: &mut H) {
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.is_empty());
}

#[test]
fn spot_color_offers_the_next_spot_name_and_the_other_choices_put_the_old_one_back() {
    let mut h = opened_on(0);
    assert_eq!(name_shown(&h), "Alpha 1");
    choose(&mut h, "Spot Color");
    // `Ink` is not an automatic name, so the first free number is 1.
    assert_eq!(name_shown(&h), "Spot Color 1");
    choose(&mut h, "Masked Areas");
    assert_eq!(name_shown(&h), "Alpha 1");
    choose(&mut h, "Spot Color");
    choose(&mut h, "Selected Areas");
    assert_eq!(name_shown(&h), "Alpha 1");
}

#[test]
fn the_offered_name_numbers_past_the_spot_channels_there_are() {
    let mut h = harness(&[("channel.new", json!({})), ("channel.newSpot", json!({}))]);
    open(h.state_mut(), &json!(0)).unwrap();
    h.run_steps(4);
    choose(&mut h, "Spot Color");
    assert_eq!(name_shown(&h), "Spot Color 2");
}

#[test]
fn ok_makes_a_spot_channel_with_the_offered_name_and_one_undo_takes_it_back() {
    let mut h = opened_on(0);
    let label = |h: &H| h.state().session.active().unwrap().history.undo_label().map(str::to_owned);
    let before = label(&h);
    choose(&mut h, "Spot Color");
    press_ok(&mut h);
    assert_eq!(names(&h), ["Spot Color 1", "Ink"]);
    assert!(h.state().session.active().unwrap().doc.channels[0].spot.is_some());
    assert_eq!(label(&h).as_deref(), Some("Channel Options"));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(label(&h), before, "one undo steps back over the whole change");
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!((doc.channels[0].name.as_str(), doc.channels[0].spot), ("Alpha 1", None));
}

#[test]
fn a_name_typed_before_the_switch_is_kept() {
    let mut h = opened_on(0);
    h.event(egui::Event::Text("mine".into()));
    h.run_steps(2);
    choose(&mut h, "Spot Color");
    assert_eq!(name_shown(&h), "mine");
    choose(&mut h, "Masked Areas");
    assert_eq!(name_shown(&h), "mine");
    choose(&mut h, "Spot Color");
    press_ok(&mut h);
    assert_eq!(names(&h), ["mine", "Ink"]);
}

#[test]
fn a_spot_channels_own_options_keep_its_name_when_the_choice_changes() {
    let mut h = opened_on(1);
    assert_eq!(name_shown(&h), "Ink");
    choose(&mut h, "Masked Areas");
    assert_eq!(name_shown(&h), "Ink");
}

/// Automation names a channel only when it gets a name.
#[test]
fn channel_options_from_automation_renames_only_with_a_name() {
    let mut h = harness(&[("channel.new", json!({}))]);
    h.state_mut().run("channel.options", json!({"channel": 0, "indicates": "spot"})).unwrap();
    assert_eq!(names(&h), ["Alpha 1"]);
    h.state_mut().run("channel.options", json!({"channel": 0, "name": "Ink"})).unwrap();
    assert_eq!(names(&h), ["Ink"]);
}

/// A typed name that happens to equal the offered spot name is still the user's: switching back keeps it.
#[test]
fn a_typed_name_equal_to_the_offered_one_is_kept() {
    let mut h = opened_on(0);
    h.event(egui::Event::Text("Spot Color 1".into()));
    h.run_steps(2);
    choose(&mut h, "Spot Color");
    assert_eq!(name_shown(&h), "Spot Color 1");
    choose(&mut h, "Masked Areas");
    assert_eq!(name_shown(&h), "Spot Color 1");
}

/// The offered spot name, edited and then typed back exactly, is the user's name: switching back keeps it.
#[test]
fn the_offered_name_edited_and_typed_back_is_kept() {
    let mut h = opened_on(0);
    choose(&mut h, "Spot Color");
    assert_eq!(name_shown(&h), "Spot Color 1");
    h.query_all_by_role(Role::TextInput).find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Name"))).unwrap().click();
    h.run_steps(1);
    for text in ["Spot Color 9", "Spot Color 1"] {
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text(text.into()));
        h.run_steps(3);
        assert_eq!(name_shown(&h), text);
    }
    choose(&mut h, "Masked Areas");
    assert_eq!(name_shown(&h), "Spot Color 1", "the typed name stays");
}
