//! #18183: Layer › Smart Objects › Embed Linked and Update All Modified Content name their History states "Embed Linked
//! Smart Object" and "Update All Modified Smart Objects", as the reference application does. The menu entries keep
//! their names, and so does Relink to File's History state.

use serde_json::json;

use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};

const EMBED: &str = "layer.smartObjects.convertToEmbedded";
const UPDATE_ALL: &str = "layer.smartObjects.updateAllModifiedContent";

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("pc-so-history-names-{name}-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A document whose active layer is a smart object linked to a file in `dir`.
fn linked_smart_object(dir: &std::path::Path) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(2, 2, 12, 10), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let path = dir.join("linked.pcraft");
    s.execute("layer.smartObjects.convertToLinked", json!({"path": path.to_str().unwrap()})).unwrap();
    s
}

/// How many History states there are, and the name of the newest.
fn history(s: &Session) -> (usize, Option<String>) {
    let history = &s.active().unwrap().history;
    (history.past_len(), history.undo_label().map(String::from))
}

/// Runs `id` and checks that it adds one History state named `name`.
fn assert_one_state(s: &mut Session, id: &str, params: serde_json::Value, name: &str) {
    let states = history(s).0;
    s.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
    assert_eq!(history(s), (states + 1, Some(name.to_string())), "{id}");
}

#[test]
fn embed_linked_is_named_embed_linked_smart_object() {
    let dir = temp_dir("embed");
    let mut s = linked_smart_object(&dir);
    assert_one_state(&mut s, EMBED, json!({}), "Embed Linked Smart Object");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn update_all_modified_content_is_named_update_all_modified_smart_objects() {
    let dir = temp_dir("update-all");
    let mut s = linked_smart_object(&dir);
    assert_one_state(&mut s, UPDATE_ALL, json!({}), "Update All Modified Smart Objects");
    std::fs::remove_dir_all(&dir).ok();
}

/// Only the History names change: the menus keep "Embed Linked" and "Update All Modified Content", and Relink to File
/// keeps its History name.
#[test]
fn the_entries_and_relink_to_file_keep_their_names() {
    let dir = temp_dir("keep");
    let mut s = linked_smart_object(&dir);
    assert_eq!(crate::commands::find(EMBED).unwrap().label, "Embed Linked");
    assert_eq!(crate::commands::find(UPDATE_ALL).unwrap().label, "Update All Modified Content");
    let path = dir.join("linked.pcraft");
    assert_one_state(&mut s, "layer.smartObjects.relinkToFile", json!({"path": path.to_str().unwrap()}), "Relink to File");
    std::fs::remove_dir_all(&dir).ok();
}

/// A recorded action replays both steps by command id, so it keeps working.
#[test]
fn recorded_steps_still_replay() {
    let dir = temp_dir("action");
    let mut s = linked_smart_object(&dir);
    let steps = vec![ActionStep::new(UPDATE_ALL, json!({})), ActionStep::new(EMBED, json!({}))];
    s.actions_mut().list.push(Action::new("Smart", steps)).unwrap();
    let played = s.execute("actions.play", json!({"action": "Smart"})).unwrap();
    assert_eq!(played["ran"], 2, "{played}");
    assert!(played.get("failed").is_none(), "{played}");
    let doc = &s.active().unwrap().doc;
    let embedded = doc
        .walk()
        .into_iter()
        .any(|(_, _, l)| matches!(&l.content, photocraft_doc::LayerContent::Smart(sm) if matches!(sm.source, photocraft_doc::SmartSource::Embedded { .. })));
    assert!(embedded, "the smart object is embedded");
    std::fs::remove_dir_all(&dir).ok();
}
