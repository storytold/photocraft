//! #27554: with the default shortcuts Ctrl+Alt+3 to Ctrl+Alt+9 load the channel that Ctrl with the
//! same digit targets as a selection, as the reference application does. The key dispatch is the
//! shell's; these tests run the command the key tables give a key.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use super::normalize_shortcut;
use crate::Session;
use crate::cmd::channel_cmds::{ChannelTarget, ChannelView};

/// The commands whose main or further key in effect is `key` (our notation: `Cmd` is Ctrl off the Mac).
fn bound(s: &Session, key: &str) -> Vec<&'static str> {
    let want = normalize_shortcut(key);
    super::shortcuts::bindable()
        .filter(|(id, default)| {
            let main = s.prefs().shortcut(id, *default);
            main.and_then(normalize_shortcut) == want || s.prefs().alternates(id, main).into_iter().map(Some).any(|k| k == want)
        })
        .map(|(id, _)| id)
        .collect()
}

/// Runs the one command `key` is bound to.
fn press(s: &mut Session, key: &str) -> Result<Value, String> {
    let ids = bound(s, key);
    let [id] = ids[..] else { return Err(format!("{key} runs {ids:?}")) };
    s.execute(id, json!({})).map_err(|e| e.to_string())
}

/// The measured document: 600 x 400 RGB, white, with Alpha 1 white from 100,100 to 300,300.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 400, "background": "white"})).unwrap();
    s.execute("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 200})).unwrap();
    s.execute("channel.new", json!({"fill": "selection"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s
}

fn selection_bounds(s: &Session) -> Option<Rect> {
    let doc = &s.active().unwrap().doc;
    doc.selection.as_ref().map(|mask| mask.content_bounds().intersect(&doc.bounds()))
}

fn view(s: &Session) -> ChannelView {
    s.active().unwrap().channel_view.clone()
}

fn history(s: &Session) -> Vec<String> {
    s.active().unwrap().history.entries()
}

#[test]
fn the_measured_keys_load_red_and_alpha_1_in_one_load_selection_step() {
    for (key, want) in [("Cmd+Alt+3", Rect::new(0, 0, 600, 400)), ("Cmd+Alt+6", Rect::new(100, 100, 300, 300))] {
        let mut s = session();
        let (seen, mut steps) = (view(&s), history(&s));
        press(&mut s, key).unwrap();
        assert_eq!(selection_bounds(&s), Some(want), "{key}");
        steps.push("Load Selection".into());
        assert_eq!(history(&s), steps, "{key}");
        assert!(view(&s) == seen, "{key}: the active and the visible channels stay");
    }
}

#[test]
fn each_digit_loads_the_channel_it_targets_without_alt() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 4, "background": "white"})).unwrap();
    // Every channel is white in one column of its own: Red, Green, Blue, then Alpha 1 to Alpha 4.
    for _ in 0..4 {
        s.execute("channel.new", json!({})).unwrap();
    }
    s.edit("Fixture", |doc, _| {
        let background = doc.background_mut().and_then(|l| l.surface_mut()).unwrap();
        background.fill_rect(Rect::new(0, 0, 20, 4), &[0.0, 0.0, 0.0, 1.0]);
        for c in 0..3 {
            let mut ink = [0.0, 0.0, 0.0, 1.0];
            ink[c] = 1.0;
            background.fill_rect(Rect::new(c as i32, 0, c as i32 + 1, 4), &ink);
        }
        for (i, channel) in doc.channels.iter_mut().enumerate() {
            channel.surface.fill_rect(Rect::new(3 + i as i32, 0, 4 + i as i32, 4), &[1.0]);
        }
        Ok(())
    })
    .unwrap();
    for digit in 3..=9 {
        press(&mut s, &format!("Cmd+{digit}")).unwrap();
        let column = match view(&s).target {
            ChannelTarget::Color(c) => c,
            ChannelTarget::Alpha(a) => 3 + a,
            other => panic!("Cmd+{digit} targets {other:?}"),
        } as i32;
        press(&mut s, &format!("Cmd+Alt+{digit}")).unwrap();
        assert_eq!(selection_bounds(&s), Some(Rect::new(column, 0, column + 1, 4)), "digit {digit}");
    }
}

#[test]
fn the_digit_of_the_quick_mask_row_of_a_multichannel_document_loads_the_quick_mask() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 4, "background": "white"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 0, "width": 3, "height": 4})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    // The inks have the digits 3 to 5, the Quick Mask below them has 6 and nothing has 7.
    press(&mut s, "Cmd+6").unwrap();
    assert_eq!(view(&s).target, ChannelTarget::Composite, "the Quick Mask while it is on");
    press(&mut s, "Cmd+Alt+6").unwrap();
    assert_eq!(selection_bounds(&s), Some(Rect::new(2, 0, 5, 4)));
    assert!(press(&mut s, "Cmd+Alt+7").is_err());
}

#[test]
fn a_digit_past_the_last_channel_changes_nothing_and_names_its_own_key() {
    let mut s = session();
    let before = (selection_bounds(&s), history(&s));
    let (target, load) = if cfg!(target_os = "macos") { ("⌘7", "⌥⌘7") } else { ("Ctrl+7", "Ctrl+Alt+7") };
    let err = press(&mut s, "Cmd+Alt+7").unwrap_err();
    assert!(err.contains(&format!("no channel for {load}")), "{err}");
    assert_eq!((selection_bounds(&s), history(&s)), before);
    let err = press(&mut s, "Cmd+7").unwrap_err();
    assert!(err.contains(&format!("no channel for {target}")), "{err}");
}

#[test]
fn with_the_legacy_keys_a_missing_load_names_the_legacy_key() {
    let mut s = session();
    s.execute("prefs.set", json!({"path": "useLegacyChannelShortcuts", "value": true})).unwrap();
    // The legacy keys reach slot 7 one digit pair lower.
    let err = s.execute("channel.load.slot7", json!({})).unwrap_err().to_string();
    let key = if cfg!(target_os = "macos") { "⌥⌘5" } else { "Ctrl+Alt+5" };
    assert!(err.contains(&format!("no channel for {key}")), "{err}");
}

#[test]
fn keyboard_shortcuts_lists_the_seven_keys_without_a_conflict() {
    let mut s = crate::session();
    let reply = s.execute("edit.keyboardShortcuts", json!({"filter": "channel.load.slot"})).unwrap();
    let rows = reply["commands"].as_array().unwrap();
    for slot in 3..=11 {
        let row = rows.iter().find(|r| r["id"] == format!("channel.load.slot{slot}")).unwrap();
        assert_eq!(row["label"], format!("Load Channel {slot} as Selection"));
        assert_eq!(row["shortcut"], if slot <= 9 { json!(format!("Cmd+Alt+{slot}")) } else { Value::Null }, "slot {slot}");
    }
    let clash = |key: &&Value| key["shortcut"].as_str().is_some_and(|k| k.starts_with("Cmd+Alt+"));
    assert_eq!(reply["conflicts"].as_array().unwrap().iter().find(clash), None);
}

#[test]
fn ctrl_alt_2_and_ctrl_alt_0_keep_their_commands() {
    let s = crate::session();
    assert_eq!(bound(&s, "Cmd+Alt+2"), ["select.loadLuminosity"]);
    assert_eq!(bound(&s, "Cmd+Alt+0"), ["view.actualPixels"]);
}

#[test]
fn a_key_the_user_removed_or_replaced_stays_that_way() {
    let mut s = crate::session();
    s.execute("edit.keyboardShortcuts", json!({"set": {"channel.load.slot3": "", "channel.load.slot4": "Cmd+Shift+F9"}})).unwrap();
    assert!(bound(&s, "Cmd+Alt+3").is_empty() && bound(&s, "Cmd+Alt+4").is_empty());
    assert_eq!(bound(&s, "Cmd+Shift+F9"), ["channel.load.slot4"]);
    assert_eq!(bound(&s, "Cmd+Alt+5"), ["channel.load.slot5"], "the others keep their default");
}

/// The key pressed is then not the default one, so the refusal names none.
#[test]
fn a_command_whose_keys_the_user_changed_is_refused_without_a_key_name() {
    let mut s = session();
    let keys = json!({"set": {"channel.load.slot7": "Cmd+Shift+F9"}, "alternates": {"channel.target.slot8": ["Cmd+Shift+F10"]}});
    s.execute("edit.keyboardShortcuts", keys).unwrap();
    for (key, changed) in [("Cmd+Shift+F9", true), ("Cmd+Shift+F10", true), ("Cmd+Alt+8", false), ("Cmd+7", false)] {
        let err = press(&mut s, key).unwrap_err();
        assert_eq!(err.contains("no channel for that key"), changed, "{key}: {err}");
    }
}
