//! Layer › Layer Mask's last two entries say what a pick does to the active layer's mask (#30526).

use serde_json::json;

use crate::PhotocraftApp;

/// The two entries as the menu shows them: label and whether it is enabled.
fn entries(app: &PhotocraftApp) -> [(String, bool); 2] {
    let rows = crate::menus::menu_rows(app);
    ["layer.layerMask.enabled", "layer.layerMask.linked"].map(|id| {
        let row = rows.iter().find(|row| row.command.id == id && row.path == ["Layer", "Layer Mask"]).expect(id);
        (row.label.clone(), row.enabled)
    })
}

#[test]
fn the_entries_follow_the_masks_state() {
    let shows = |enable: &str, link: &str, live: bool| [(enable.to_string(), live), (link.to_string(), live)];
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    assert_eq!(entries(&app), shows("Enable", "Unlink", false), "no mask");
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    assert_eq!(entries(&app), shows("Disable", "Unlink", true), "a new mask");
    app.run("layer.layerMask.linked", json!({})).unwrap();
    assert_eq!(entries(&app), shows("Disable", "Link", true), "unlinked");
    app.run("layer.layerMask.enabled", json!({})).unwrap();
    assert_eq!(entries(&app), shows("Enable", "Link", true), "unlinked and disabled");
    app.run("layer.layerMask.linked", json!({})).unwrap();
    assert_eq!(entries(&app), shows("Enable", "Unlink", true), "linked and disabled");
}
