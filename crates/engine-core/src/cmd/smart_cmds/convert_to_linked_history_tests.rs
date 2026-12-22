//! #26923: Layer › Smart Objects › Convert to Linked… names its one History state "Convert Smart Object to Linked", as
//! the reference application does. The menu entry keeps its label, and a recorded step still replays.

use serde_json::json;

use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};

const COMMAND: &str = "layer.smartObjects.convertToLinked";

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("pc-convert-to-linked-history-{name}-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A document whose active layer is an embedded smart object.
fn embedded_smart_object() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(2, 2, 12, 10), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s
}

/// How many History states there are, and the name of the newest.
fn history(s: &Session) -> (usize, Option<String>) {
    let history = &s.active().unwrap().history;
    (history.past_len(), history.undo_label().map(String::from))
}

#[test]
fn convert_to_linked_is_one_state_named_convert_smart_object_to_linked() {
    let dir = temp_dir("one");
    let mut s = embedded_smart_object();
    let states = history(&s).0;
    s.execute(COMMAND, json!({"path": dir.join("linked.pcraft").to_str().unwrap()})).unwrap();
    assert_eq!(history(&s), (states + 1, Some("Convert Smart Object to Linked".to_owned())));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_menu_label_is_unchanged_and_a_recorded_step_replays() {
    assert_eq!(super::specs().into_iter().find(|c| c.id == COMMAND).unwrap().label, "Convert to Linked…");
    let dir = temp_dir("replay");
    let mut s = embedded_smart_object();
    let step = ActionStep::new(COMMAND, json!({"path": dir.join("replayed.pcraft").to_str().unwrap()}));
    s.actions_mut().list.push(Action::new("Link it", vec![step])).unwrap();
    let played = s.execute("actions.play", json!({"action": "Link it"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(dir.join("replayed.pcraft").exists(), "the step wrote the linked file");
    std::fs::remove_dir_all(&dir).ok();
}
