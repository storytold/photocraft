//! #30497: Next and Previous Layer Comp follow the comps selected in the panel and have history names of their own.

use serde_json::{Value, json};

use crate::Session;

/// A document with the comps A, B and C, each hiding another layer, and their ids. `applied` is the one applied last.
fn session(applied: &str) -> (Session, [u32; 3]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let ids = ["A", "B", "C"].map(|name| {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        s.execute("layerComp.new", json!({"name": name})).unwrap()["comp"].as_u64().unwrap() as u32
    });
    s.execute("layerComp.apply", json!({"comp": applied})).unwrap();
    (s, ids)
}

/// Runs `layerComp.{command}` and returns the name of the comp it applied.
fn step(s: &mut Session, command: &str, params: Value) -> String {
    s.execute(&format!("layerComp.{command}"), params).unwrap();
    let doc = &s.active().unwrap().doc;
    doc.last_applied_comp.and_then(|id| doc.comp(id)).unwrap().name.clone()
}

#[test]
fn both_apply_the_one_selected_comp() {
    for (applied, selected, command) in [("C", 1, "next"), ("A", 1, "previous"), ("C", 0, "next")] {
        let (mut s, ids) = session(applied);
        assert_eq!(step(&mut s, command, json!({"selected": [ids[selected]]})), ["A", "B", "C"][selected], "{applied} applied, {command}");
    }
}

#[test]
fn several_selected_comps_are_cycled() {
    let (mut s, [a, _, c]) = session("C");
    let selected = json!({"selected": [c, a]});
    assert_eq!([(); 3].map(|()| step(&mut s, "next", selected.clone())), ["A", "C", "A"]);
    assert_eq!([(); 2].map(|()| step(&mut s, "previous", selected.clone())), ["C", "A"]);
}

/// Several selected without the applied one were not measured.
#[test]
fn all_comps_are_stepped_through_otherwise() {
    for params in [json!({}), json!({"selected": []}), json!({"selected": ["A"]}), json!({"selected": ["B", "C"]})] {
        let (mut s, _) = session("A");
        assert_eq!(step(&mut s, "next", params.clone()), "B", "{params}");
        let (mut s, _) = session("A");
        assert_eq!(step(&mut s, "previous", params.clone()), "C", "{params}: wraps");
    }
}

#[test]
fn the_history_names_the_step_and_the_layout_before_the_comps_comes_back() {
    let (mut s, _) = session("C");
    let visible = |s: &Session| -> Vec<bool> { s.active().unwrap().doc.layers.iter().map(|layer| layer.visible).collect() };
    s.execute("layer.new.layer", json!({"name": "Later"})).unwrap();
    let before = visible(&s);
    for (command, name) in [("next", "Next Layer Comp"), ("previous", "Previous Layer Comp"), ("next", "Next Layer Comp")] {
        step(&mut s, command, json!({}));
        assert_eq!(s.active().unwrap().history.undo_label(), Some(name));
    }
    assert_ne!(visible(&s), before);
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    assert_eq!(visible(&s), before, "the steps kept the layout from before the first one");
}

/// Comp ids belong to one document, so an action names the selected comps.
#[test]
fn an_action_records_the_selected_comps_by_name() {
    let (mut s, [_, b, _]) = session("C");
    s.execute("actions.record", json!({"name": "Step"})).unwrap();
    step(&mut s, "next", json!({"selected": [b]}));
    s.execute("actions.stop", json!({})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Step"})).unwrap()["steps"].clone();
    assert_eq!(steps, json!([["layerComp.next", {"selected": ["B"]}]]));
}

#[test]
fn a_wrong_selection_is_refused() {
    let (mut s, _) = session("C");
    for selected in [json!("A"), json!(["Nope"]), json!([999])] {
        assert!(s.execute("layerComp.next", json!({"selected": selected})).is_err());
    }
    // An entry that names no comp is told by the key the caller sent, whatever is wrong with it.
    let wrong = [
        json!([null]),
        json!([["A"]]),
        json!([-1]),
        json!([4_294_967_296_u64]),
        json!([999]),
        json!(["Nope"]),
        json!([{"name": "A", "occurrence": 0}]),
        json!([{"name": "A", "occurrence": 2}]),
        json!([{"name": "A"}]),
    ];
    for selected in wrong {
        let error = s.execute("layerComp.next", json!({"selected": selected})).unwrap_err().to_string();
        assert!(error.contains("\"selected\""), "{selected}: {error}");
        assert!(!error.contains("\"comp\""), "{selected}: {error}");
    }
}

/// The parameter check refuses a wrong selection, so that a floating selection is not dropped for it.
#[test]
fn a_wrong_selection_is_refused_by_the_parameter_check() {
    let (s, _) = session("C");
    let error = crate::comps_cmds::check_params(&s, "layerComp.previous", &json!({"selected": [4_294_967_296_u64]}));
    assert!(error.is_err());
    assert!(crate::comps_cmds::check_params(&s, "layerComp.previous", &json!({"selected": ["A"]})).is_ok());
    assert!(crate::comps_cmds::check_params(&s, "layerComp.apply", &json!({"selected": [999]})).is_ok());
}

/// Comps that share a name are told apart by their place among them, in the action and on playback.
#[test]
fn an_action_tells_comps_of_one_name_apart() {
    let (mut s, [a, _, c]) = session("C");
    s.execute("layerComp.rename", json!({"comp": a, "name": "Same"})).unwrap();
    s.execute("layerComp.rename", json!({"comp": c, "name": "Same"})).unwrap();
    let first = s.execute("layerComp.apply", json!({"comp": a})).unwrap()["comp"].clone();
    assert_eq!(first, json!(a));
    s.execute("actions.record", json!({"name": "Dup"})).unwrap();
    s.execute("layerComp.apply", json!({"comp": "B"})).unwrap();
    s.execute("layerComp.next", json!({"selected": [c]})).unwrap();
    s.execute("layerComp.next", json!({"selected": [a, c]})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Dup"})).unwrap()["steps"].clone();
    let second = json!({"name": "Same", "occurrence": 2});
    let both = json!({"selected": [{"name": "Same", "occurrence": 1}, second.clone()]});
    assert_eq!(steps[1], json!(["layerComp.next", {"selected": [second]}]));
    assert_eq!(steps[2], json!(["layerComp.next", both]));
    // The recorded selection applies the second of the name, not the first, and keeps both when both are listed.
    s.execute("layerComp.apply", json!({"comp": "B"})).unwrap();
    assert_eq!(step(&mut s, "next", steps[1][1].clone()), "Same");
    assert_eq!(s.active().unwrap().doc.last_applied_comp, Some(c));
    assert_eq!(step(&mut s, "next", steps[2][1].clone()), "Same");
    assert_eq!(s.active().unwrap().doc.last_applied_comp, Some(a));
}
