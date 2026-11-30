//! Layer ▸ Smart Objects ▸ Reset Transform names its History state "Reset Transforms", as the
//! reference application does, while the menu item keeps the singular "Reset Transform" (#18285).

use super::*;

const RESET: &str = "layer.smartObjects.resetTransform";

/// A document with one painted layer converted to a smart object; the smart object's id.
fn smart_session() -> (Session, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("setup", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(8, 6, 40, 30), &[0.8, 0.3, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    (s, id)
}

fn states(s: &Session) -> Vec<String> {
    s.active().unwrap().history.entries().into_iter().map(|e| e.to_string()).collect()
}

/// The reference's steps: a smart object scaled to 50 % × 30 % and rotated 30°, then Reset
/// Transform: one History state, "Reset Transforms".
#[test]
fn reset_transform_on_a_transformed_smart_object_adds_one_state_named_reset_transforms() {
    let (mut s, id) = smart_session();
    s.execute("edit.transform", json!({"layer": id, "scaleX": 50, "scaleY": 30, "rotate": 30})).unwrap();
    let before = states(&s);
    s.execute(RESET, json!({})).unwrap();
    let after = states(&s);
    assert_eq!(after.len(), before.len() + 1, "one history state: {after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Reset Transforms"));
    // The step undoes and redoes under the same name.
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(states(&s), before, "undo takes the one state back");
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(states(&s).last().map(String::as_str), Some("Reset Transforms"));
}

/// The Layers panel's right-click item and automation run the same command on a named layer: the
/// same name. (Unmeasured in the reference for the panel menu; the issue keeps one name.)
#[test]
fn a_named_layer_gets_the_same_history_name() {
    let (mut s, id) = smart_session();
    s.execute("edit.transform", json!({"layer": id, "scaleX": 200, "scaleY": 200})).unwrap();
    s.execute(RESET, json!({"layer": id})).unwrap();
    assert_eq!(states(&s).last().map(String::as_str), Some("Reset Transforms"));
}

/// Only the step is plural: the menu item stays "Reset Transform" under Layer ▸ Smart Objects,
/// without a shortcut.
#[test]
fn the_menu_item_keeps_the_singular_label() {
    let spec = specs().into_iter().find(|c| c.id == RESET).expect("the command is registered");
    assert_eq!(spec.label, "Reset Transform");
    assert_eq!(spec.menu, ["Layer", "Smart Objects"]);
    assert_eq!(spec.shortcut, None);
}
