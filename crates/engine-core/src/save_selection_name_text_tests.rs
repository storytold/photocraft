//! #31820: Save Selection keeps the name of a channel as it was typed, up to 255 characters.

use serde_json::{Value, json};

/// The channel's name after Save Selection with `name`, in the reply and in the document.
fn saved_as(name: &Value) -> String {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    let reply = s.execute("select.saveSelection", json!({"channel": "new", "name": name})).unwrap();
    let stored = &s.active().unwrap().doc.channels[0].name;
    assert_eq!(reply["name"], json!(stored));
    stored.clone()
}

#[test]
fn a_name_is_kept_as_typed_up_to_the_limit() {
    for name in [" Keep ", "Keep", "\tKeep", "Größe  1"] {
        assert_eq!(saved_as(&json!(name)), name);
    }
    // The limit counts characters, so one that takes several bytes is not split.
    let long: String = "aß€".chars().cycle().take(300).collect();
    assert_eq!(saved_as(&json!(long)), long.chars().take(255).collect::<String>());
}

#[test]
fn no_name_and_spaces_only_give_the_automatic_one() {
    for name in [json!(""), json!("   "), Value::Null] {
        assert_eq!(saved_as(&name), "Alpha 1", "{name}");
    }
}
