//! #24475: the Layers panel footer's New Layer button follows the command's enabled state, so it is greyed in the
//! Layer menu's entry: greyed in Indexed Color instead of only failing on a click. Bitmap and Multichannel documents
//! keep the entry enabled (the command answers with its own message), so the button does too.

use craft::layers::ui::tree::LayerTree;
use serde_json::json;

use crate::PhotocraftApp;

/// Whether the footer's New Layer button and the command are enabled over a document that starts as Grayscale and converts to `mode`
/// through its own command (`file.new` has no Indexed, Bitmap or Multichannel mode).
fn button_enabled(mode: &str) -> (bool, bool) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "mode": "grayscale", "depth": 8})).unwrap();
    match mode {
        "indexed" => drop(app.run("image.mode.indexedColor", json!({})).unwrap()),
        "bitmap" => drop(app.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap()),
        "multichannel" => drop(app.run("image.mode.multichannel", json!({})).unwrap()),
        _ => {}
    }
    let tree = super::layers_tree::PhotoLayers::new(&app, app.session.active().unwrap(), &Default::default(), false, None);
    (tree.footer().new_layer_enabled, app.session.is_enabled("layer.new.layer"))
}

#[test]
fn the_new_layer_button_is_greyed_where_the_command_is_greyed() {
    assert_eq!(button_enabled("grayscale"), (true, true), "a mode that takes new layers keeps the button enabled");
    assert_eq!(button_enabled("indexed"), (false, false), "Indexed Color greys the button with the command");
    for mode in ["bitmap", "multichannel"] {
        let (button, command) = button_enabled(mode);
        assert_eq!(button, command, "{mode}: the button follows the command");
    }
}

/// #25886: the footer's Posterize adjustment entry is greyed where the command is refused.
#[test]
fn the_posterize_entry_is_greyed_in_a_32_bit_document() {
    for (depth, enabled) in [(8, true), (32, false)] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 48, "mode": "rgb", "depth": depth})).unwrap();
        let tree = super::layers_tree::PhotoLayers::new(&app, app.session.active().unwrap(), &Default::default(), false, None);
        let menu = tree.footer().adjustment_menu;
        let entry = menu.iter().find(|e| e.value().is_some_and(|id| id == "layer.newAdjustmentLayer.posterize")).unwrap();
        assert_eq!(entry.is_enabled(), enabled, "{depth}-bit");
    }
}
