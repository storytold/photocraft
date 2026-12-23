//! Remove Background on locked layers (#23448): it adds the mask whatever is locked, on the layer or on the group
//! around it, in one history step, and changes neither the locks nor the pixels.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const CMD: &str = "layer.removeBackground";

/// A layer made by `add` with a red rectangle on transparency, active.
fn object_on(add: &str) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 150})).unwrap();
    s.execute(add, json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.write_region(Rect::new(50, 40, 130, 110), &[1.0, 0.0, 0.0, 1.0].repeat(80 * 70));
        Ok(())
    })
    .unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    (s, id)
}

/// Runs the command on the active layer `id` and checks the mask, the locks, the pixels and the history.
fn masks_and_keeps_the_locks(s: &mut Session, id: LayerId, case: &str) {
    let before = s.active().unwrap().doc.layer(id).unwrap().clone();
    let steps = s.active().unwrap().history.past_len();
    assert!(s.is_enabled(CMD), "{case}: enabled");
    s.execute(CMD, json!({})).unwrap_or_else(|e| panic!("{case}: {e}"));
    let st = s.active().unwrap();
    let after = st.doc.layer(id).unwrap();
    let mask = after.mask.as_ref().unwrap_or_else(|| panic!("{case}: no mask"));
    assert!(mask.value(90, 75) > 0.5 && mask.value(10, 10) < 0.5, "{case}: the mask keeps the object");
    assert_eq!(after.locks, before.locks, "{case}: the locks stay");
    let area = Rect::new(0, 0, 200, 150);
    let pixels = |l: &photocraft_doc::Layer| l.surface().unwrap().read_region(area);
    assert_eq!(pixels(after), pixels(&before), "{case}: the pixels stay");
    assert_eq!(st.history.past_len(), steps + 1, "{case}: one history step");
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layer(id).unwrap().mask.is_none(), "{case}: undone");
}

#[test]
fn remove_background_masks_a_locked_layer_of_each_kind_and_keeps_its_locks() {
    for (kind, add) in [("pixel", "layer.new.layer"), ("video", "layer.videoLayers.newBlankVideoLayer"), ("smart object", "layer.new.layer")] {
        for lock in ["all", "pixels"] {
            let (mut s, _) = object_on(add);
            if kind == "smart object" {
                s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            }
            let id = s.active().unwrap().active_layer.unwrap();
            s.execute("layer.setProps", json!({"layer": id.0, "locks": {lock: true}})).unwrap();
            masks_and_keeps_the_locks(&mut s, id, &format!("{kind}, {lock} locked"));
        }
    }
}

#[test]
fn remove_background_masks_a_layer_in_a_locked_group() {
    for add in ["layer.new.layer", "layer.videoLayers.newBlankVideoLayer"] {
        let (mut s, id) = object_on(add);
        s.execute("layer.new.groupFromLayers", json!({})).unwrap();
        let group = s.active().unwrap().active_layer.unwrap();
        assert_ne!(group, id);
        s.execute("layer.setProps", json!({"layer": group.0, "locks": {"all": true}})).unwrap();
        s.execute("layer.select", json!({"layer": id.0})).unwrap();
        assert!(s.active().unwrap().doc.effective_locks(id).all, "locked by the group");
        masks_and_keeps_the_locks(&mut s, id, add);
    }
}
