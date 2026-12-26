//! Layer › Duplicate Layer… into another open document leaves the source document active, as in
//! Photoshop (#14605); dragging layers onto another document's tab still shows the destination.
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt as _};

/// "Source" (Background, "Ink", "Paper"; "Paper" active, a pixel selection) and "Target" (just a
/// Background); "Source" is active.
fn two_docs() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "name": "Source"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Ink"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Paper"})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 3, "width": 5, "height": 4})).unwrap();
    s.execute("file.new", json!({"width": 20, "height": 10, "name": "Target"})).unwrap();
    s.set_active(0);
    s
}

/// What Duplicate Layer… must leave alone in a document: its history, active and selected layers
/// and pixel selection.
type State = (Vec<String>, Option<LayerId>, Vec<LayerId>, Option<Vec<u32>>, Option<LayerId>);

fn state(s: &Session, i: usize) -> State {
    let st = &s.documents()[i];
    let selection = st.doc.selection.as_ref().map(|mask| mask.read_region(st.doc.bounds()).into_iter().map(f32::to_bits).collect());
    (st.history.entries(), st.active_layer, st.selected_layers().to_vec(), selection, st.layer_anchor)
}

fn history(s: &Session, i: usize) -> Vec<String> {
    s.documents()[i].history.entries()
}

#[test]
fn duplicate_layer_into_another_document_keeps_the_source_active_and_unchanged() {
    let mut s = two_docs();
    let source = state(&s, 0);
    let revision = s.documents()[0].revision;
    let target = history(&s, 1);
    let r = s.execute("layer.copyToDocument", json!({"document": 1, "name": "Paper copy", "activate": false})).unwrap();
    assert_eq!(s.active_index(), Some(0), "the source stays the active document");
    assert_eq!(state(&s, 0), source, "the source's history, active layer, selected layers and selection are unchanged");
    assert_eq!(s.documents()[0].revision, revision, "without Find the selection needs no restoration or revision bump");
    let after = history(&s, 1);
    assert_eq!(after.len(), target.len() + 1, "{after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Duplicate Layer"));
    let copy = LayerId(r["layers"][0].as_u64().unwrap());
    let dest = &s.documents()[1];
    assert_eq!(dest.active_layer, Some(copy), "the copy is the destination's active layer");
    assert_eq!(dest.selected_layers(), vec![copy]);
    assert_eq!(dest.doc.layer(copy).map(|l| l.name.as_str()), Some("Paper copy"));
}

#[test]
fn several_selected_layers_keep_the_source_selection_and_land_in_one_step() {
    let mut s = two_docs();
    let ink = s.documents()[0].doc.layers[1].id;
    s.execute("layer.select", json!({"layer": ink.0, "mode": "add"})).unwrap();
    let source = state(&s, 0);
    assert_eq!(source.2.len(), 2, "Ink and Paper are selected");
    let target = history(&s, 1).len();
    let r = s.execute("layer.copyToDocument", json!({"document": 1, "activate": false})).unwrap();
    assert_eq!(s.active_index(), Some(0));
    assert_eq!(state(&s, 0), source);
    assert_eq!(history(&s, 1).len(), target + 1);
    assert_eq!(r["layers"].as_array().map(Vec::len), Some(2));
}

#[test]
fn a_drag_without_the_param_or_with_it_on_still_shows_the_destination() {
    for extra in [json!({}), json!({"activate": true})] {
        let mut s = two_docs();
        let mut p = json!({"document": 1});
        if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(extra.clone());
        }
        let r = s.execute("layer.copyToDocument", p).unwrap();
        assert_eq!(s.active_index(), Some(1), "{extra}: the destination becomes the active document");
        assert_eq!(s.active().unwrap().active_layer, r["layers"][0].as_u64().map(LayerId));
    }
}

#[test]
fn a_non_boolean_activate_is_refused_without_changing_anything() {
    for bad in [json!("no"), json!(0), Value::Null] {
        let mut s = two_docs();
        let (source, target) = (state(&s, 0), state(&s, 1));
        assert!(s.execute("layer.copyToDocument", json!({"document": 1, "activate": bad})).is_err(), "{bad}");
        assert_eq!(s.active_index(), Some(0));
        assert_eq!((state(&s, 0), state(&s, 1)), (source, target));
    }
}

#[test]
fn a_recorded_duplicate_into_another_document_replays_keeping_the_source_active() {
    let mut s = two_docs();
    s.execute("actions.record", json!({"name": "Send"})).unwrap();
    s.execute("layer.copyToDocument", json!({"document": 1, "activate": false})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Send"})).unwrap()["steps"].clone();
    assert_eq!(steps, json!([["layer.copyToDocument", {"document": "Target", "activate": false}]]));
    let target = history(&s, 1).len();
    let played = s.execute("actions.play", json!({"action": "Send"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(s.active_index(), Some(0), "playback keeps the source active too");
    assert_eq!(history(&s, 1).len(), target + 1);
}

/// #32900: the step finds its document by name wherever its tab is, and copies in the active one when it is gone.
#[test]
fn a_recorded_duplicate_finds_its_document_by_name() {
    let mut s = two_docs();
    s.execute("actions.record", json!({"name": "Send"})).unwrap();
    s.execute("layer.copyToDocument", json!({"document": 1, "name": "Paper", "activate": false})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    s.execute("file.new", json!({"width": 20, "height": 10, "name": "Other"})).unwrap();
    s.set_active(0);
    assert_eq!(s.move_document(2, 1), Some(1), "Other takes Target's place");
    let counts = |s: &Session| s.documents().iter().map(|d| (d.doc.name.clone(), d.doc.layer_count())).collect::<Vec<_>>();
    let grown = |mut before: Vec<(String, usize)>, name: &str| {
        before.iter_mut().filter(|(n, _)| n == name).for_each(|(_, count)| *count += 1);
        before
    };
    let play = |s: &mut Session| {
        let played = s.execute("actions.play", json!({"action": "Send"})).unwrap();
        assert!(played.get("failed").is_none(), "{played}");
    };
    let before = counts(&s);
    play(&mut s);
    assert_eq!(counts(&s), grown(before, "Target"));
    // Target gone, then no other document at all: the copy goes into the active document.
    for left in [2, 1] {
        s.close(left);
        let before = counts(&s);
        play(&mut s);
        assert_eq!(counts(&s), grown(before, "Source"));
    }
    let active = s.active().unwrap();
    assert_eq!(active.active_layer.and_then(|id| active.doc.layer(id)).map(|l| l.name.as_str()), Some("Paper"), "the recorded name");
}

/// #32900: which steps copy within the active document and which need their destination.
#[test]
fn a_played_duplicate_says_when_it_needs_its_document() {
    let play = |s: &mut Session, step: Value| {
        let name = step.to_string();
        s.actions_mut().list.push(Action::new(name.as_str(), vec![ActionStep::new("layer.copyToDocument", step)])).unwrap();
        s.execute("actions.play", json!({"action": name})).map_or_else(|e| e.to_string(), |v| v.to_string())
    };
    let counts = |s: &Session| s.documents().iter().map(|d| d.doc.layer_count()).collect::<Vec<_>>();
    // A step from before names were recorded.
    let mut s = two_docs();
    let before = counts(&s);
    play(&mut s, json!({"document": 1, "activate": false}));
    assert_eq!(counts(&s), [before[0], before[1] + 1]);
    // The active document is the one named, so its artboard counts too.
    s.set_active(1);
    let copy = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.artboard", json!({"name": "Board", "rect": [0, 0, 8, 8]})).unwrap();
    s.execute("layer.select", json!({"layer": copy.0})).unwrap();
    let before = counts(&s);
    play(&mut s, json!({"document": "Target", "artboard": "Board", "activate": false}));
    assert_eq!(counts(&s), [before[0], before[1] + 1]);
    let target = s.active().unwrap();
    let board = target.active_layer.and_then(|id| target.doc.artboard_of(id)).and_then(|id| target.doc.layer(id));
    assert_eq!(board.map(|l| l.name.as_str()), Some("Board"));
    // An artboard of a document that isn't open doesn't.
    s.execute("layer.select", json!({"layer": copy.0})).unwrap();
    play(&mut s, json!({"document": "Gone", "artboard": "Board", "activate": false}));
    assert_eq!(counts(&s), [before[0], before[1] + 2]);
    let target = s.active().unwrap();
    assert_eq!(target.active_layer.and_then(|id| target.doc.artboard_of(id)), None);
    // A drag without its destination, and a wrong name outside playback, copy nothing.
    let before = counts(&s);
    let missing = "no other open document is named `Gone`";
    let dragged = play(&mut s, json!({"document": "Gone", "offset": [5, 5]}));
    assert!(dragged.contains(missing), "{dragged}");
    let direct = s.execute("layer.copyToDocument", json!({"document": "Gone"})).unwrap_err().to_string();
    assert!(direct.contains(missing), "{direct}");
    assert_eq!(counts(&s), before);
}

/// #32900: with two documents of one name, the recorded artboard is the one of the document the copy goes to, not
/// the same-id artboard of the source.
#[test]
fn a_recorded_artboard_is_the_one_of_the_destination_among_documents_of_one_name() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "name": "Twin"})).unwrap();
    s.execute("layer.new.artboard", json!({"name": "Old", "rect": [0, 0, 8, 8]})).unwrap();
    // A second document of the name that has the same layer ids (a document comes to hold them when another one's id
    // is taken), its artboard under another name.
    let id = s.active().unwrap().doc.artboards()[0].0;
    let mut twin = (*s.documents()[0].doc).clone();
    twin.layer_mut(id).unwrap().name = "Board".into();
    s.add_document(twin, None);
    assert!(s.documents().iter().all(|d| d.doc.name == "Twin" && d.doc.layer(id).is_some()));
    // With `activate` left at its default the destination is active once the copy has landed.
    for (action, activate) in [("Send", Some(false)), ("Show", None)] {
        s.set_active(0);
        let background = s.documents()[0].doc.layers[0].id;
        s.execute("layer.select", json!({"layer": background.0})).unwrap();
        s.execute("actions.record", json!({"name": action})).unwrap();
        let mut call = json!({"document": "Twin", "artboardId": id.0});
        let mut step = json!({"document": "Twin", "artboard": "Board"});
        if let Some(activate) = activate {
            call["activate"] = json!(activate);
            step["activate"] = json!(activate);
        }
        s.execute("layer.copyToDocument", call).unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        let steps = s.execute("actions.get", json!({"action": action})).unwrap()["steps"].clone();
        assert_eq!(steps, json!([["layer.copyToDocument", step]]), "{action}");
    }
}

#[test]
fn copying_from_another_source_keeps_the_document_that_was_active() {
    let mut s = two_docs();
    s.execute("file.new", json!({"width": 8, "height": 8, "name": "Third"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Dot"})).unwrap();
    s.set_active(0);
    let (active, third) = (state(&s, 0), history(&s, 2));
    let target = history(&s, 1).len();
    s.execute("layer.copyToDocument", json!({"source": 2, "document": 1, "activate": false})).unwrap();
    assert_eq!(s.active_index(), Some(0), "the document active before the copy stays active, not the source");
    assert_eq!((state(&s, 0), history(&s, 2)), (active, third));
    assert_eq!(history(&s, 1).len(), target + 1);
}

/// Find narrows a genuine two-layer selection to B. Ending that round would restore A and both
/// layers; Duplicate Layer must keep the narrowed state the caller saw when it requested the copy.
fn finding_in_source() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":40,"height":30,"name":"Find source"})).unwrap();
    let a = LayerId(s.execute("type.create", json!({"text":"haystack","x":1,"y":12,"size":8})).unwrap()["layer"].as_u64().unwrap());
    let b = LayerId(s.execute("type.create", json!({"text":"needle","x":1,"y":24,"size":8})).unwrap()["layer"].as_u64().unwrap());
    s.execute("file.new", json!({"width":40,"height":30,"name":"Find target"})).unwrap();
    s.set_active(0);
    s.restore_layer_selection(Some(a), &[a, b], Some(a)).unwrap();
    let found = s.execute("edit.findAndReplaceText", json!({"find":"needle","action":"find","allLayers":false})).unwrap();
    assert_eq!(found["found"]["layer"].as_u64(), Some(b.0));
    assert_eq!(s.active().unwrap().active_layer, Some(b));
    assert_eq!(s.active().unwrap().selected_layers(), &[b]);
    (s, a, b)
}

#[test]
fn copying_after_find_keeps_the_narrowed_source_selection_and_anchor() {
    for activate in [false, true] {
        let (mut s, a, b) = finding_in_source();
        let source = state(&s, 0);
        let target = history(&s, 1).len();
        let r = s.execute("layer.copyToDocument", json!({"document":1,"activate":activate})).unwrap();
        let copy = LayerId(r["layers"][0].as_u64().unwrap());
        assert_eq!(r["layers"].as_array().map(Vec::len), Some(1), "only the found layer is copied");
        assert_eq!(history(&s, 1).len(), target + 1);
        assert_eq!(s.documents()[1].active_layer, Some(copy));
        assert_eq!(s.documents()[1].selected_layers(), &[copy]);
        assert_eq!(s.documents()[1].doc.layer(copy).unwrap().name, s.documents()[0].doc.layer(b).unwrap().name);
        if activate {
            assert_eq!(s.active_index(), Some(1));
            assert_eq!(s.documents()[0].active_layer, Some(a), "normal activation still ends Find and restores its original selection");
            assert_eq!(s.documents()[0].selected_layers(), &[a, b]);
        } else {
            assert_eq!(s.active_index(), Some(0));
            assert_eq!(state(&s, 0), source, "no source history or selection change, including the range anchor");
        }
    }
}

#[test]
fn a_failed_destination_edit_after_find_restores_the_visible_source_selection() {
    let (mut s, _, _) = finding_in_source();
    // Normal placement already avoids exceeding the depth limit. An overdeep imported document
    // exercises the actual edit rejection after the temporary switch, without a test-only failpoint.
    // Empty groups do not occupy another depth level; a real leaf makes this one over the cap.
    let leaf = photocraft_doc::Layer::raster("Leaf", s.documents()[1].doc.pixel_format());
    let mut group = photocraft_doc::Layer::group("Inner", vec![leaf]);
    for _ in 0..photocraft_doc::MAX_GROUP_DEPTH {
        group = photocraft_doc::Layer::group("Outer", vec![group]);
    }
    let destination = s.documents()[1].doc.id;
    std::sync::Arc::make_mut(s.document_mut(destination).unwrap().doc_mut()).layers.push(group);
    assert_eq!(s.documents()[1].doc.max_group_depth(), photocraft_doc::MAX_GROUP_DEPTH + 1, "the destination must actually exceed the occupied-depth limit");
    let source = state(&s, 0);
    let target = state(&s, 1);
    let target_doc = s.documents()[1].doc.clone();
    let error = s.execute("layer.copyToDocument", json!({"document":1,"activate":false})).unwrap_err();
    assert!(error.to_string().contains("Copy Layers would nest layers deeper"), "the failure occurs inside the destination edit: {error}");
    assert_eq!(s.active_index(), Some(0));
    assert_eq!(state(&s, 0), source);
    assert_eq!(state(&s, 1), target);
    assert_eq!(s.documents()[1].doc, target_doc, "the rejected insertion is atomic");
}

#[test]
fn an_early_copy_error_leaves_the_find_round_and_source_selection_intact() {
    let (mut s, a, b) = finding_in_source();
    let before = (state(&s, 0), state(&s, 1));
    let r = s.execute("layer.copyToDocument", json!({"document":1,"layers":[u64::MAX],"activate":false}));
    assert!(r.is_err());
    assert_eq!(s.active_index(), Some(0));
    assert_eq!((state(&s, 0), state(&s, 1)), before);
    // A rejected call before the temporary switch must not prematurely finish Find.
    let next = s.execute("edit.findAndReplaceText", json!({"find":"needle","action":"find","allLayers":false})).unwrap();
    assert!(next["found"].is_null(), "the existing round advances past its only match: {next}");
    assert_eq!(s.active().unwrap().active_layer, Some(a));
    assert_eq!(s.active().unwrap().selected_layers(), &[a, b]);
}

#[test]
fn keeping_an_already_active_destination_still_selects_its_copies() {
    let mut s = two_docs();
    let source = state(&s, 0);
    s.set_active(1);
    let r = s.execute("layer.copyToDocument", json!({"source":0,"document":1,"activate":false})).unwrap();
    let copy = LayerId(r["layers"][0].as_u64().unwrap());
    assert_eq!(s.active_index(), Some(1));
    assert_eq!(s.active().unwrap().active_layer, Some(copy));
    assert_eq!(s.active().unwrap().selected_layers(), &[copy]);
    assert_eq!(state(&s, 0), source);
}
