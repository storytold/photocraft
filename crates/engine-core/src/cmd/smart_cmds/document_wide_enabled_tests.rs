//! When Layer ▸ Smart Objects ▸ Update All Modified Content and Embed All Linked are enabled
//! (#18462). Measured in the reference application: both are enabled whenever the document
//! contains at least one smart object (embedded or linked), whatever layer is selected; both are
//! greyed in a document without smart objects; Embed All Linked with only embedded smart objects
//! adds one history state and changes no layer.

use super::*;

const UPDATE_ALL: &str = "layer.smartObjects.updateAllModifiedContent";
const EMBED_ALL: &str = "layer.smartObjects.embedAllLinked";

fn painted_layer(s: &mut Session) -> LayerId {
    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("setup", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(2, 2, 12, 10), &[0.8, 0.2, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
    id
}

fn convert_to_smart(s: &mut Session) -> LayerId {
    let id = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    LayerId(id)
}

fn state_count(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

#[test]
fn disabled_without_any_smart_object() {
    let mut s = crate::session();
    for id in [UPDATE_ALL, EMBED_ALL] {
        assert!(!s.is_enabled(id), "{id} disabled with no document");
        assert!(s.execute(id, json!({})).is_err(), "{id} refused with no document");
    }

    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    painted_layer(&mut s);
    s.execute("type.create", json!({"x": 2, "y": 14, "text": "A", "size": 10})).unwrap();
    s.execute("layer.new.group", json!({})).unwrap();

    for id in [UPDATE_ALL, EMBED_ALL] {
        assert!(!s.is_enabled(id), "{id} disabled without smart objects");
        let reason = s.disabled_reason(id).unwrap_or_default();
        assert!(reason.contains("smart object"), "{id} reason mentions smart object: {reason:?}");
        let states = state_count(&s);
        let doc = s.active().unwrap().doc.clone();
        assert!(s.execute(id, json!({})).is_err(), "{id} refused without smart objects");
        assert_eq!(state_count(&s), states, "{id} adds no history step when refused");
        assert!(s.active().unwrap().doc == doc, "{id} changes nothing when refused");
    }
}

#[test]
fn enabled_with_embedded_smart_object_whatever_layer_is_selected() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    let bg = s.active().unwrap().active_layer.unwrap();
    painted_layer(&mut s);
    let smart_id = convert_to_smart(&mut s);
    let pixel_id = painted_layer(&mut s);
    s.execute("layer.new.group", json!({})).unwrap();
    let group_id = s.active().unwrap().active_layer.unwrap();

    for (label, target) in [("smart object", smart_id), ("pixel layer", pixel_id), ("group", group_id), ("background", bg)] {
        crate::layer_multi_cmds::set_selection(&mut s, vec![target], Some(target), None).unwrap();
        assert!(s.is_enabled(UPDATE_ALL), "Update All Modified Content enabled with {label} active");
        assert!(s.is_enabled(EMBED_ALL), "Embed All Linked enabled with {label} active");
    }

    // No layer selected: still enabled because the document contains a smart object.
    crate::layer_multi_cmds::set_selection(&mut s, vec![], None, None).unwrap();
    assert!(s.is_enabled(UPDATE_ALL), "Update All Modified Content enabled with no layer selected");
    assert!(s.is_enabled(EMBED_ALL), "Embed All Linked enabled with no layer selected");

    // Smart object nested inside a group, pixel layer active: still enabled.
    crate::layer_multi_cmds::set_selection(&mut s, vec![smart_id], Some(smart_id), None).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    crate::layer_multi_cmds::set_selection(&mut s, vec![pixel_id], Some(pixel_id), None).unwrap();
    assert!(s.is_enabled(UPDATE_ALL), "Update All Modified Content enabled for grouped smart object");
    assert!(s.is_enabled(EMBED_ALL), "Embed All Linked enabled for grouped smart object");
}

#[test]
fn enabled_with_linked_smart_object_whatever_layer_is_selected() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    painted_layer(&mut s);
    let smart_id = convert_to_smart(&mut s);
    s.edit("link", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(smart_id).unwrap().content else {
            panic!("a smart object");
        };
        sm.source = SmartSource::Linked { path: "linked.pcraft".into() };
        Ok(())
    })
    .unwrap();
    let pixel_id = painted_layer(&mut s);

    for (label, target) in [("linked smart object", smart_id), ("pixel layer", pixel_id)] {
        crate::layer_multi_cmds::set_selection(&mut s, vec![target], Some(target), None).unwrap();
        assert!(s.is_enabled(UPDATE_ALL), "Update All Modified Content enabled with {label} active");
        assert!(s.is_enabled(EMBED_ALL), "Embed All Linked enabled with {label} active");
    }
}

#[test]
fn embed_all_linked_with_only_embedded_smart_objects_adds_one_history_step_and_changes_no_layer() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    for _ in 0..3 {
        painted_layer(&mut s);
        convert_to_smart(&mut s);
    }
    let pixel_id = painted_layer(&mut s);
    crate::layer_multi_cmds::set_selection(&mut s, vec![pixel_id], Some(pixel_id), None).unwrap();

    assert!(s.is_enabled(EMBED_ALL));
    let before_states = state_count(&s);
    let before_doc = s.active().unwrap().doc.clone();

    let result = s.execute(EMBED_ALL, json!({})).unwrap();
    assert_eq!(result["embedded"], json!([]));
    assert_eq!(state_count(&s), before_states + 1, "one history state added");
    assert_eq!(s.active().unwrap().history.entries().last().map(String::as_str), Some("Embed All Linked Smart Objects"));
    assert!(s.active().unwrap().doc == before_doc, "no layer changed");

    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(state_count(&s), before_states, "undo removes the step");
    assert!(s.active().unwrap().doc == before_doc, "document stays identical after undo");
}
