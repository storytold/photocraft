//! #30529: Layer › Layer Mask's toggles name the History state after the way they went, from the menu too.

use serde_json::json;

#[test]
fn the_menu_toggles_name_what_they_did() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    for (cmd, names) in [("layer.layerMask.enabled", ["Disable Layer Mask", "Enable Layer Mask"]), ("layer.layerMask.linked", ["Unlink Mask", "Link Mask"])] {
        for name in names {
            let before = s.active().unwrap().history.past_len();
            s.execute(cmd, json!({})).unwrap();
            let d = s.active().unwrap();
            assert_eq!(d.history.past_len(), before + 1, "{cmd}: one state");
            assert_eq!(d.history.undo_label(), Some(name), "{cmd}");
        }
    }
}
