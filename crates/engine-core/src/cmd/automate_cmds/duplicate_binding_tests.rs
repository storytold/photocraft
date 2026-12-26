//! Script Events Manager refuses a binding that is already there (#26526).

use serde_json::{Value, json};

const MANAGER: &str = "file.scripts.scriptEventsManager";

fn refused_unchanged(s: &mut crate::Session, params: Value) {
    let before = s.prefs().script_events.clone();
    let error = s.execute(MANAGER, params.clone()).unwrap_err().to_string();
    assert!(error.contains("Notifier already installed"), "{params}: {error}");
    assert_eq!(s.prefs().script_events, before, "{params}");
}

#[test]
fn the_same_event_and_script_is_refused_and_changes_nothing() {
    let mut s = crate::session();
    s.execute(MANAGER, json!({"add": {"event": "newDocument", "script": "/a.json"}})).unwrap();
    // Off, so a refused add that still enabled the events would show.
    s.execute(MANAGER, json!({"enabled": false})).unwrap();
    refused_unchanged(&mut s, json!({"add": {"event": "newDocument", "script": "/a.json", "name": "Another name"}}));
    refused_unchanged(&mut s, json!({"enabled": true, "add": {"event": "newDocument", "script": "/a.json"}}));
}

#[test]
fn the_same_event_and_action_is_refused() {
    let mut s = crate::session();
    let add = json!({"add": {"event": "newDocument", "steps": [["image.imageRotation.90cw", {}]], "name": "Rotate"}});
    s.execute(MANAGER, add.clone()).unwrap();
    refused_unchanged(&mut s, add);
    // The same action written another way, or with a script it runs in place of.
    for steps in [json!(["image.imageRotation.90cw"]), json!([{"command": "image.imageRotation.90cw"}])] {
        refused_unchanged(&mut s, json!({"add": {"event": "newDocument", "steps": steps}}));
        refused_unchanged(&mut s, json!({"add": {"event": "newDocument", "steps": steps, "script": "/a.json"}}));
    }
}

#[test]
fn another_script_action_or_event_is_added() {
    let mut s = crate::session();
    for (n, add) in [
        json!({"event": "newDocument", "script": "/a.json"}),
        json!({"event": "newDocument", "script": "/b.json"}),
        json!({"event": "closeDocument", "script": "/a.json"}),
        json!({"event": "newDocument", "steps": [["image.imageRotation.90cw", {}]]}),
        json!({"event": "newDocument", "steps": [["image.imageRotation.90ccw", {}]]}),
    ]
    .into_iter()
    .enumerate()
    {
        let r = s.execute(MANAGER, json!({"add": add})).unwrap();
        assert_eq!(r["bindings"].as_array().unwrap().len(), n + 1, "{add}");
    }
    // Removing a binding makes room for it again.
    s.execute(MANAGER, json!({"remove": 0})).unwrap();
    s.execute(MANAGER, json!({"add": {"event": "newDocument", "script": "/a.json"}})).unwrap();
}

#[test]
fn the_same_script_file_by_another_path_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.json"), "[]").unwrap();
    std::fs::write(dir.path().join("b.json"), "[]").unwrap();
    let add = |path: std::path::PathBuf| json!({"add": {"event": "newDocument", "script": path}});
    let mut s = crate::session();
    s.execute(MANAGER, add(dir.path().join("a.json"))).unwrap();
    refused_unchanged(&mut s, add(dir.path().join("../").join(dir.path().file_name().unwrap()).join("a.json")));
    s.execute(MANAGER, add(dir.path().join("b.json"))).unwrap();
}
