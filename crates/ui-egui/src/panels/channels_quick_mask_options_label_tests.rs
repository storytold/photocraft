//! #28366: with the Quick Mask row active, the Channels panel menu says Quick Mask Options… in the place of Channel
//! Options… and opens that dialog. With another channel active, also in Quick Mask, it says Channel Options….

use craft::imaging::ui::channels::ChannelsCommands;
use craft::ui::runtime::commands::CommandRef;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::QUICK_MASK;

type H = Harness<'static, Box<PhotocraftApp>>;

const CHANNEL_OPTIONS: &str = "Channel Options…";
const QUICK_MASK_OPTIONS: &str = "Quick Mask Options…";

/// A 200 x 100 px document with one alpha channel in the whole app, the composite active and the Channels panel in front.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    // Keyboard Shortcuts reads the preference, so the system's language can't change what it lists.
    app.session.prefs.edit(|prefs| prefs.interface.language = "en".into());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.run("channel.new", json!({})).unwrap();
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    app.run("window.panel.channels", json!({"show": true})).unwrap();
    app_harness(app)
}

fn run(h: &mut H, command: &str, params: Value) {
    h.state_mut().run(command, params).unwrap();
    h.run_steps(4);
}

fn click(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(4);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    // The dock's popup shows a few passes after the request.
    h.run_steps(12);
}

/// Clicks the panel menu's button: opens the menu, or closes the open one.
fn press_menu_button(h: &mut H) {
    let button = h.get_by_role_and_label(Role::TabPanel, "Channels").get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    click(h, button);
}

/// Where the open menu lists `label`.
fn entry(h: &H, label: &str) -> Option<Pos2> {
    h.query_by_role_and_label(Role::MenuItem, label).map(|row| row.rect().center())
}

/// Opens the menu, checks that it says `shown` and not `other`, and closes it.
fn assert_says(h: &mut H, shown: &str, other: &str, case: &str) {
    press_menu_button(h);
    assert!(entry(h, shown).is_some(), "{case}: the menu says {shown}");
    assert!(entry(h, other).is_none(), "{case}: the menu does not say {other}");
    h.key_press(egui::Key::Escape);
    h.run_steps(12);
    assert!(entry(h, shown).is_none(), "{case}: the menu closed");
}

#[test]
fn the_quick_mask_row_names_the_entry_quick_mask_options_and_opens_that_dialog() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    run(&mut h, QUICK_MASK, json!({}));
    press_menu_button(&mut h);
    assert!(entry(&h, CHANNEL_OPTIONS).is_none(), "in the place of Channel Options…");
    let at = entry(&h, QUICK_MASK_OPTIONS).expect("the menu says Quick Mask Options…");
    let below = |label: &str| entry(&h, label).unwrap().y;
    assert!(below("Merge Spot Channel") < at.y && at.y < below("Split Channels"), "between Merge Spot Channel and Split Channels");
    // The shortcut editor names the command, not what the open menu says.
    let shortcuts = crate::panels::panel_docking::shortcut_panel_rows(h.state());
    let options = CommandRef::from(ChannelsCommands::ChannelOptions);
    let (_, label, _) = shortcuts.iter().find(|(_, _, command)| *command == options).expect("Keyboard Shortcuts lists Channel Options");
    assert!(label.contains("Channel Options"), "Keyboard Shortcuts keeps Channel Options, not {label}");
    assert!(!shortcuts.iter().any(|(_, label, _)| label.contains("Quick Mask Options")), "Keyboard Shortcuts does not say Quick Mask Options");
    click(&mut h, at);
    assert!(h.query_by_role_and_label(Role::Dialog, "Quick Mask Options").is_some(), "the click opens Quick Mask Options");
}

#[test]
fn the_label_follows_the_active_channel_in_and_out_of_quick_mask() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    assert_says(&mut h, CHANNEL_OPTIONS, QUICK_MASK_OPTIONS, "composite");
    run(&mut h, "channel.target", json!({"channel": 0}));
    assert_says(&mut h, CHANNEL_OPTIONS, QUICK_MASK_OPTIONS, "alpha");
    run(&mut h, "channel.target", json!({"channel": "composite"}));
    run(&mut h, QUICK_MASK, json!({}));
    assert_says(&mut h, QUICK_MASK_OPTIONS, CHANNEL_OPTIONS, "Quick Mask row");
    for (case, channel) in [("alpha in Quick Mask", json!(0)), ("Red in Quick Mask", json!({"color": 0}))] {
        run(&mut h, "channel.target", json!({"channel": channel}));
        assert_says(&mut h, CHANNEL_OPTIONS, QUICK_MASK_OPTIONS, case);
    }
    run(&mut h, "channel.target", json!({"channel": "composite"}));
    run(&mut h, QUICK_MASK, json!({"on": false}));
    assert_says(&mut h, CHANNEL_OPTIONS, QUICK_MASK_OPTIONS, "after leaving Quick Mask");
}
