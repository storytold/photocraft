//! Use Legacy Channel Shortcuts on a Mac. The system keeps ⌘` there (it switches windows), so the composite has no key
//! of the table left, and ⌘2 is the second channel's as on the other systems.

use egui::{Event, Key, Modifiers};
use serde_json::{Value, json};

use super::tests::app_harness;
use super::{set_dry_run, take_log};
use crate::{PhotocraftApp, Services};

/// ⌘ as a Mac reports it.
const CMD: Modifiers = Modifiers { alt: false, ctrl: false, shift: false, mac_cmd: true, command: true };

/// What ⌘ with each of `keys` runs on a Mac with the box on, in a new document of `mode` with an alpha channel and the
/// keys of `set` assigned.
fn fired(mode: &str, set: Value, keys: &[Key]) -> Vec<Vec<String>> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 48, "mode": mode})).unwrap();
    session.execute("channel.new", json!({})).unwrap();
    session.execute("edit.keyboardShortcuts", json!({"set": set, "allowUnknown": true, "removeConflicts": false})).unwrap();
    session.prefs.edit(|p| p.use_legacy_channel_shortcuts = true);
    let app = PhotocraftApp::new(session, Services::default());
    crate::canvas::testing::on_a_mac(&app);
    let mut h = app_harness(app);
    set_dry_run(&h.ctx, true);
    take_log(&h.ctx);
    let mut press = |key: &Key| {
        h.event(Event::ModifiersChanged(CMD));
        for pressed in [true, false] {
            h.event(Event::Key { key: *key, physical_key: None, pressed, repeat: false, modifiers: CMD });
        }
        h.event(Event::ModifiersChanged(Modifiers::NONE));
        h.run_steps(3);
        take_log(&h.ctx).into_iter().map(|(id, _)| id).collect()
    };
    keys.iter().map(&mut press).collect()
}

#[test]
fn cmd_1_and_cmd_2_are_the_first_two_channels() {
    for (mode, first, second) in [
        ("rgb", "channel.target.slot3", "channel.target.slot4"),
        ("cmyk", "channel.target.slot3", "channel.target.slot4"),
        ("lab", "channel.target.slot3", "channel.target.slot4"),
        ("grayscale", "channel.target.composite", "channel.target.slot3"),
    ] {
        assert_eq!(fired(mode, json!({}), &[Key::Num1, Key::Num2]), [[first], [second]], "{mode}");
    }
}

#[test]
fn cmd_2_stays_green_when_red_has_no_key() {
    assert_eq!(fired("rgb", json!({"channel.target.slot3": ""}), &[Key::Num1, Key::Num2]), [vec![], vec!["channel.target.slot4".to_string()]]);
}

/// The system's key runs nothing, and a key the user gave the composite is its key.
#[test]
fn the_composite_has_only_a_key_the_user_gave_it() {
    let none: [String; 0] = [];
    assert_eq!(fired("rgb", json!({}), &[Key::Backtick]), [none]);
    assert_eq!(fired("rgb", json!({"channel.target.composite": "Cmd+9"}), &[Key::Num9, Key::Num2]), [["channel.target.composite"], ["channel.target.slot4"]]);
}
