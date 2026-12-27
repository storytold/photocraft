//! OK with an empty name or another style's name shows a message and keeps the options open (#28056).

use super::*;

const EMPTY: &str = "The style needs a name. Type one and try again.";
const USED: &str = "Another character style already has this name. Type a different one.";

/// [`opened`] on "Strong", in a document that also has the style "Other".
fn opened_beside_other() -> (Window, u64, u32) {
    let (mut h, layer, style) = window(false);
    h.state_mut().run("type.characterStyle.new", json!({"name": "Other", "fromSelection": false})).unwrap();
    options_dialog::open(h.state_mut(), style).unwrap();
    h.run_steps(4);
    (h, layer, style)
}

/// The dialogs `ui.inspect` lists, the top one last.
fn listed(h: &mut Window) -> Vec<Value> {
    call(h, "ui.inspect", json!({}))["result"]["dialogs"].as_array().unwrap().clone()
}

#[test]
fn ok_with_an_empty_or_used_name_shows_a_message_and_keeps_the_options_open() {
    for (typed, message) in [("", EMPTY), ("   ", EMPTY), ("Other", USED)] {
        let (mut h, layer, _) = opened_beside_other();
        let before = state(&h, layer);
        set(&mut h, "attrs", json!({"size_pt": 44.0})).unwrap();
        type_over(&mut h, Role::TextInput, "Style name", typed);
        if typed.is_empty() {
            key(&mut h, Key::Delete);
        }
        let titled = |h: &Window| h.query_all_by_label("Character Style Options").count();
        let titles = titled(&h);
        // OK right from the field takes what was typed.
        click(&mut h, "OK");
        assert!(has(&h, message), "{typed:?}: the message says why");
        assert!(titled(&h) > titles, "{typed:?}: the message has the title of the options");
        let dialogs = listed(&mut h);
        assert_eq!(dialogs[1]["key"], "characterStyleName", "{typed:?}");
        assert!(dialogs.len() == 2 && dialogs[1]["fields"] == json!({"title": "Character Style Options", "message": message}), "{typed:?}: {dialogs:?}");
        key(&mut h, Key::Enter);
        assert!(is_open(&h) && !has(&h, message), "{typed:?}: its OK closes the message alone");
        assert_eq!(fields(&h)["name"], typed.trim(), "{typed:?}: the typed name stays");
        assert_eq!(state(&h, layer), before, "{typed:?}: nothing reaches the document");
        set(&mut h, "name", json!("Loud")).unwrap();
        click(&mut h, "OK");
        assert!(!is_open(&h), "{typed:?}: a free name is taken");
        let after = state(&h, layer);
        assert_eq!((&after.0["character"][0]["name"], &after.0["character"][0]["attrs"]["size_pt"]), (&json!("Loud"), &json!(44.0)));
        assert_eq!(after.2, before.2 + 1);
    }
}

#[test]
fn automation_gets_the_reason_and_cancel_leaves_the_style() {
    let (mut h, layer, _) = opened_beside_other();
    let before = state(&h, layer);
    let options = listed(&mut h)[0]["id"].clone();
    set(&mut h, "name", json!("Other")).unwrap();
    let reply = call(&mut h, "ui.dialog.confirm", json!({"dialog": options}));
    assert!(reply["error"].to_string().contains(USED), "{reply}");
    assert!(is_open(&h));
    call(&mut h, "ui.dialog.confirm", json!({"dialog": "top"}));
    assert!(is_open(&h) && listed(&mut h).len() == 1, "the message is answered, the options stay");
    call(&mut h, "ui.dialog.cancel", json!({"dialog": options}));
    assert!(!is_open(&h));
    assert_eq!(state(&h, layer), before);
}

#[test]
fn a_style_that_shares_its_name_from_a_file_keeps_it_without_a_message() {
    let (mut h, layer, style) = window(false);
    h.state_mut().run("type.characterStyle.new", json!({"name": "Strong", "fromSelection": false})).unwrap();
    options_dialog::open(h.state_mut(), style).unwrap();
    h.run_steps(4);
    set(&mut h, "attrs", json!({"size_pt": 44.0})).unwrap();
    click(&mut h, "OK");
    assert!(!is_open(&h) && h.state().framework.dialogs.stack().is_empty());
    let styles = state(&h, layer).0;
    assert_eq!((&styles["character"][0]["name"], &styles["character"][0]["attrs"]["size_pt"]), (&json!("Strong"), &json!(44.0)));
}
