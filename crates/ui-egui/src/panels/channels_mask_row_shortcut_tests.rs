//! #29107: the layer mask's row of the Channels panel shows the key of the mask overlay (`\` unless the user changed
//! it), and the rows around it keep the keys they show without a mask.

use serde_json::json;

use super::{Row, rows, shortcut_labels};
use crate::PhotocraftApp;
use photocraft_engine::mask_view_cmds::OVERLAY_ID;

/// A `mode` document with a pixel layer and one alpha channel.
fn app(mode: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 20, "height": 10, "mode": mode})).unwrap();
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
    app.run("channel.new", json!({})).unwrap();
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    app
}

fn add_mask(app: &mut PhotocraftApp) {
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
}

fn column(app: &PhotocraftApp) -> Vec<(Row, Option<String>)> {
    let rows = rows(app);
    let labels = shortcut_labels(app, &rows).unwrap();
    rows.into_iter().map(|row| row.key).zip(labels).collect()
}

/// The mask row's key, taken out of `column`.
fn take_mask(column: &mut Vec<(Row, Option<String>)>) -> Option<String> {
    let at = column.iter().position(|(key, _)| *key == Row::LayerMask).expect("a layer mask row");
    column.remove(at).1
}

#[test]
fn the_mask_row_shows_the_overlay_key_and_the_other_rows_keep_theirs() {
    for (mode, legacy) in [("rgb", false), ("cmyk", false), ("grayscale", false), ("rgb", true)] {
        let mut app = app(mode);
        app.session.prefs.edit(|p| p.use_legacy_channel_shortcuts = legacy);
        let before = column(&app);
        assert!(before.iter().all(|(_, key)| key.is_some()), "{mode}, legacy {legacy}: every channel row has a key");
        add_mask(&mut app);
        let mut after = column(&app);
        assert_eq!(take_mask(&mut after).as_deref(), Some("\\"), "{mode}, legacy {legacy}");
        assert_eq!(after, before, "{mode}, legacy {legacy}");
    }
}

#[test]
fn the_mask_row_follows_the_users_key() {
    let mut app = app("rgb");
    add_mask(&mut app);
    app.session.prefs.edit(|p| p.shortcuts.insert(OVERLAY_ID.into(), "F7".into()));
    assert_eq!(take_mask(&mut column(&app)).as_deref(), Some("F7"));
    // An empty override is a key the user removed.
    app.session.prefs.edit(|p| p.shortcuts.insert(OVERLAY_ID.into(), String::new()));
    assert_eq!(take_mask(&mut column(&app)), None);
}
