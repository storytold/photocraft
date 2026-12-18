//! #24829: `actions.delete` marks a Batch or Create Droplet step that called the deleted action
//! with `actionDeleted`. The marker is PhotoCraft's own playback guard, not a setting of the
//! step, so the `.atn` exporters write the step by name exactly as before the delete.

use super::*;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::json;

fn session_with_caller() -> crate::Session {
    let mut s = crate::session();
    let droplet = json!({"path": "/d/S.pcdroplet", "action": "Child", "set": "S", "output": "/d/out"});
    let caller = Action::new(
        "Caller",
        vec![ActionStep::new("file.automate.batch", super::tests::batch_case()), ActionStep::new("file.automate.createDroplet", droplet)],
    );
    s.actions_mut().list.push(Action::new("Child", vec![ActionStep::new("filter.sharpen.sharpen", json!({}))])).unwrap();
    s.actions_mut().list.push(caller).unwrap();
    s.actions_mut().list.assign_set(0, Some("S".into())).unwrap();
    s.actions_mut().list.assign_set(1, Some("S".into())).unwrap();
    s
}

fn strict_save(s: &mut crate::Session) -> Vec<u8> {
    let r = s.execute("actions.save", json!({"action": "Caller"})).unwrap();
    assert_eq!(r["skipped"], json!([]), "{r}");
    photocraft_paint::tile::b64_decode(r["data"].as_str().unwrap()).unwrap()
}

#[test]
fn batch_and_droplet_steps_calling_a_deleted_action_still_save() {
    let mut s = session_with_caller();
    let before = strict_save(&mut s);

    s.execute("actions.delete", json!({"action": "Child"})).unwrap();
    let caller = s.actions().list.actions().iter().find(|a| a.name == "Caller").unwrap().clone();
    assert_eq!(caller.steps[0].params["actionDeleted"], true, "the delete marks the Batch step");
    assert_eq!(caller.steps[1].params["actionDeleted"], true, "the delete marks the Droplet step");

    let after = strict_save(&mut s);
    assert_eq!(after, before, "the marker does not change what is written");

    let skipping = s.execute("actions.save", json!({"action": "Caller", "skipUnsupported": true})).unwrap();
    assert_eq!(skipping["skipped"], json!([]), "the Actions panel's save keeps both steps");

    let loaded = import(&after).unwrap();
    let steps = &loaded.actions[0].steps;
    assert_eq!((steps[0].command.as_str(), &steps[0].params["action"]), ("file.automate.batch", &json!("Child")));
    assert_eq!((steps[1].command.as_str(), &steps[1].params["action"]), ("file.automate.createDroplet", &json!("Child")));
}

#[test]
fn the_marker_is_the_only_extra_key_the_exporters_ignore() {
    let mut batch = super::tests::batch_case();
    batch["actionDeleted"] = json!(true);
    assert!(super::steps_batch::batch_to("file.automate.batch", &batch).is_some());
    batch["notASetting"] = json!(true);
    assert!(super::steps_batch::batch_to("file.automate.batch", &batch).is_none());

    let mut droplet = json!({"path": "/d/S.pcdroplet", "action": "Child", "output": "/d/out", "actionDeleted": true});
    assert!(export_item("file.automate.createDroplet", &droplet, "S").is_some());
    droplet["notASetting"] = json!(true);
    assert!(export_item("file.automate.createDroplet", &droplet, "S").is_none());
}
