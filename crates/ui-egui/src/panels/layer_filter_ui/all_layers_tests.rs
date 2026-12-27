//! #27747: Select › All Layers takes only the layers the Layers panel lists while its filter is on, so a Delete after
//! it leaves the hidden ones in the document.

use egui::{Event, Key, Modifiers};
use photocraft_engine::Session;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::{Value, json};

use crate::layers_panel_nodes::{H, harness};

/// Bottom to top: Background, "Bottom", the smart object "SO", "Top", a Lock All group with "InLock" and a hidden
/// group with "InHid"; "Top" active.
fn fixture() -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    let add = |s: &mut Session, name: &str| {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    };
    let group = |s: &mut Session, name: &str, props: Value| {
        s.execute("layer.groupLayers", json!({"name": name})).unwrap();
        s.execute("layer.setProps", props).unwrap();
    };
    add(&mut s, "Bottom");
    add(&mut s, "SO");
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("layer.setProps", json!({"name": "SO"})).unwrap();
    add(&mut s, "Top");
    add(&mut s, "InLock");
    group(&mut s, "LockGroup", json!({"locks": {"all": true}}));
    s.execute("layer.select", json!({"name": "Top"})).unwrap();
    add(&mut s, "InHid");
    group(&mut s, "HidGroup", json!({"visible": false}));
    s.execute("layer.select", json!({"name": "Top"})).unwrap();
    harness(s)
}

fn filter(h: &mut H, patch: Value) {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.set", json!({"layerFilter": patch}));
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("ui.set replies at once") };
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(4);
}

/// The selected layers' names, sorted.
fn selected(h: &H) -> Vec<String> {
    let st = h.state().session.active().unwrap();
    let mut names: Vec<String> = st.selected_layers().iter().map(|id| st.doc.layer(*id).unwrap().name.clone()).collect();
    names.sort();
    names
}

fn deselect(h: &mut H) {
    h.state_mut().run("select.deselectLayers", json!({})).unwrap();
}

const PIXEL: [&str; 4] = ["Bottom", "InHid", "InLock", "Top"];
const EVERY: [&str; 7] = ["Bottom", "HidGroup", "InHid", "InLock", "LockGroup", "SO", "Top"];

#[test]
fn the_shortcut_takes_the_listed_layers_and_delete_leaves_the_hidden_ones() {
    let mut h = fixture();
    filter(&mut h, json!({"by": "kind", "kinds": ["pixel"]}));
    let modifiers = Modifiers { alt: true, ..Modifiers::COMMAND };
    h.event(Event::Key { key: Key::A, physical_key: Some(Key::A), pressed: true, repeat: false, modifiers });
    h.event(Event::Key { key: Key::A, physical_key: Some(Key::A), pressed: false, repeat: false, modifiers });
    h.run_steps(4);
    assert_eq!(selected(&h), PIXEL);

    // #30489: "InLock" sits in a Lock All group, so one such layer keeps the whole selection.
    let names = |doc: &photocraft_doc::Document| -> Vec<String> {
        let mut names: Vec<String> = doc.walk().iter().map(|(_, _, l)| l.name.clone()).collect();
        names.sort();
        names
    };
    let before = names(&h.state().session.active().unwrap().doc);
    assert!(h.state_mut().run("layer.delete", json!({})).is_err(), "a Lock All group's layer refuses the delete");
    assert_eq!(names(&h.state().session.active().unwrap().doc), before, "a refused delete removes nothing");

    h.state_mut().run("layer.select", json!({"name": "InLock", "mode": "toggle"})).unwrap();
    let st = h.state().session.active().unwrap();
    let mut kept: Vec<&str> = st.selected_layers().iter().map(|id| st.doc.layer(*id).unwrap().name.as_str()).collect();
    kept.sort();
    assert_eq!(kept, ["Bottom", "InHid", "Top"]);
    h.state_mut().run("layer.delete", json!({})).unwrap();
    let doc = &h.state().session.active().unwrap().doc;
    assert!(doc.walk().iter().any(|(_, _, l)| l.name == "SO"), "the hidden smart object stays");
    assert!(!doc.walk().iter().any(|(_, _, l)| l.name == "Top"), "the listed layers are deleted");
}

/// The filter limits All Layers only while it filters: not with its switch off, no Kind button on, or in the engine
/// alone. A refused run (nothing listed) leaves no limit behind.
#[test]
fn without_a_filter_all_layers_takes_every_layer() {
    let mut h = fixture();
    filter(&mut h, json!({"by": "name", "name": "zzzz"}));
    assert!(h.state_mut().run("select.allLayers", json!({})).is_err(), "nothing is listed");
    h.state_mut().session.execute("select.allLayers", json!({})).unwrap();
    assert_eq!(selected(&h), EVERY, "the engine has no panel");

    deselect(&mut h);
    filter(&mut h, json!({"by": "kind", "kinds": ["pixel"], "on": false}));
    h.state_mut().run("select.allLayers", json!({})).unwrap();
    assert_eq!(selected(&h), EVERY, "switched off");

    deselect(&mut h);
    filter(&mut h, json!({"kinds": [], "on": true}));
    h.state_mut().run("select.allLayers", json!({})).unwrap();
    assert_eq!(selected(&h), EVERY, "no Kind button on");
}

/// Recorded under a filter, the step names no layers, so it plays in another document; played in the app it follows the
/// filter there, as the menu command does.
#[test]
fn an_action_step_follows_the_filter_it_is_played_under() {
    let mut h = fixture();
    filter(&mut h, json!({"by": "kind", "kinds": ["pixel"]}));
    let from = h.state().session.journal.len();
    h.state_mut().run("select.allLayers", json!({})).unwrap();
    assert_eq!(h.state().session.journal[from..], [("select.allLayers".to_string(), json!({}))]);

    deselect(&mut h);
    h.state_mut().session.actions_mut().list.push(Action::new("All", vec![ActionStep::new("select.allLayers", json!({}))])).unwrap();
    let played = h.state_mut().run("actions.play", json!({"action": "All"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(selected(&h), PIXEL);
}

/// Each document has its own filter, so a step after one that activates another document follows that document's.
#[test]
fn a_step_after_a_document_switch_follows_the_new_documents_filter() {
    let mut h = fixture();
    h.state_mut().run("file.new", json!({"width": 32, "height": 32})).unwrap();
    h.run_steps(4);
    filter(&mut h, json!({"by": "name", "name": "zzzz"}));
    let steps = vec![ActionStep::new("document.activate", json!({"document": 0})), ActionStep::new("select.allLayers", json!({}))];
    h.state_mut().session.actions_mut().list.push(Action::new("Switch", steps)).unwrap();
    let played = h.state_mut().run("actions.play", json!({"action": "Switch"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(selected(&h), EVERY, "the first document has no filter");
}

/// What a frame holds has no row in the panel, so the Smart Object filter doesn't list the smart object a
/// frame makes of it.
#[test]
fn a_frames_content_is_not_listed() {
    let mut h = fixture();
    let top = h.state().session.active().unwrap().active_layer.unwrap();
    let frame = h.state_mut().run("layer.new.frame", json!({"x": 4, "y": 4, "width": 16, "height": 16, "layer": top.0})).unwrap();
    let doc = &h.state().session.active().unwrap().doc;
    let held = doc.layer(photocraft_doc::LayerId(frame["layer"].as_u64().unwrap())).unwrap().children().unwrap_or_default();
    assert!(held.iter().any(|l| l.name == "Top"), "the frame holds the layer: {frame}");
    filter(&mut h, json!({"by": "smartObject", "smart": ["embedded"]}));
    h.state_mut().run("select.allLayers", json!({})).unwrap();
    assert_eq!(selected(&h), ["SO"], "the smart object with a row, not the frame's");
}

/// The Group filter keeps each group open or closed as it is, so what a closed group holds has no row and All Layers
/// leaves it out; open, the group's layers have rows.
#[test]
fn a_closed_groups_content_is_not_listed_under_the_group_filter() {
    let mut h = fixture();
    filter(&mut h, json!({"by": "group"}));
    h.state_mut().run("layer.setExpanded", json!({"all": true, "expanded": false})).unwrap();
    h.run_steps(4);
    deselect(&mut h);
    h.state_mut().run("select.allLayers", json!({})).unwrap();
    assert_eq!(selected(&h), ["HidGroup", "LockGroup"], "the closed groups, not their layers");

    h.state_mut().run("layer.setExpanded", json!({"all": true, "expanded": true})).unwrap();
    h.run_steps(4);
    deselect(&mut h);
    h.state_mut().run("select.allLayers", json!({})).unwrap();
    assert_eq!(selected(&h), ["HidGroup", "InHid", "InLock", "LockGroup"], "open, their layers have rows");
}
