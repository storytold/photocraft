//! The Layers panel menu's shortcut hints (#18479): Lock Layers… shows the Layer menu's key
//! (`Ctrl+/`), and the visibility entry shows `Ctrl+,` both when it reads Hide Layers and when
//! it reads Show Layers. The rows run the engine commands whose keys they show, so a rebound key
//! shows the new one.
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::CommandState;
use serde_json::json;

use super::{command_states, panel_rows};
use crate::input::shortcuts::chord;
use crate::PhotocraftApp;

fn doc_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    app.run("layer.new.layer", json!({"name": "Ink"})).unwrap();
    app
}

/// The panel menu's rows, by command id; a separator is `None`.
fn row_ids(app: &PhotocraftApp) -> Vec<Option<String>> {
    panel_rows(app)
        .into_iter()
        .filter_map(|row| match row {
            PanelRow::Command(c) => Some(Some(c.id.clone())),
            PanelRow::Separator => Some(None),
            _ => None,
        })
        .collect()
}

/// The state the panel publishes for `id`, if any.
fn state_for(app: &PhotocraftApp, id: &str) -> Option<CommandState> {
    command_states(app).into_iter().find(|(c, _)| c.id.as_str() == id).map(|(_, s)| s)
}

/// The Lock Layers… row runs `layer.lockLayers`, whose key it shows; the Layer menu's row does the
/// same, so a rebound key shows the new one.
#[test]
fn lock_layers_row_shows_the_layer_menu_key() {
    let ids = row_ids(&doc_app());
    let at = |id: &str| ids.iter().position(|r| r.as_deref() == Some(id)).unwrap_or_else(|| panic!("no row {id}"));
    let (flatten, lock, rename) = (at("layer.flattenImage"), at("layer.lockLayers"), at("layer.renameLayer"));
    assert!(flatten < lock, "Lock Layers… after Flatten Image");
    assert_eq!(rename, lock + 1, "nothing sits between Lock Layers… and Rename Layer");
    // The row's key is the engine command's: a binding exists (the hint is shown).
    assert!(chord(&doc_app(), "layer.lockLayers").is_some(), "layer.lockLayers has a default key");
    // The old panel-only id had no key: the fix moves the row off it.
    assert!(chord(&doc_app(), "layers.lockLayersDialog").is_none(), "layers.lockLayersDialog has no key");
}

/// The visibility entry runs `layer.hideLayers`, whose key it shows, both when it reads Hide Layers
/// and when it reads Show Layers.
#[test]
fn visibility_row_shows_the_visibility_key() {
    let ids = row_ids(&doc_app());
    assert!(ids.iter().any(|r| r.as_deref() == Some("layer.hideLayers")), "the visibility row runs layer.hideLayers");
    assert!(!ids.iter().any(|r| r.as_deref() == Some("layer.showLayers")), "layer.showLayers has no key: the row does not run it");
    // The row's key is the engine command's: a binding exists (the hint is shown).
    assert!(chord(&doc_app(), "layer.hideLayers").is_some(), "layer.hideLayers has a default key");
    // The old "show" id had no key: the fix moves the row off it.
    assert!(chord(&doc_app(), "layer.showLayers").is_none(), "layer.showLayers has no key");
}

/// The visibility entry reads Show Layers with a hidden selected layer, and its title is the
/// override; showing it again reads Hide Layers.
#[test]
fn visibility_row_reads_show_layers_with_a_hidden_layer() {
    let mut app = doc_app();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.select", json!({"layer": layer})).unwrap();
    app.run("layer.setProps", json!({"layer": layer, "visible": false})).unwrap();
    assert_eq!(state_for(&app, "layer.hideLayers").unwrap(), CommandState::new().title("Show Layers"), "a hidden selected layer: the entry reads Show Layers");
    app.run("layer.setProps", json!({"layer": layer, "visible": true})).unwrap();
    assert_eq!(state_for(&app, "layer.hideLayers").unwrap(), CommandState::new().title("Hide Layers"), "a visible selected layer: the entry reads Hide Layers");
}

/// Without a document the Lock Layers… row is greyed, like the Layer menu's; with one it is live.
#[test]
fn lock_layers_row_is_greyed_without_a_document() {
    let no_doc = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    assert!(!state_for(&no_doc, "layer.lockLayers").unwrap().is_enabled(), "greyed without a document");
    assert!(state_for(&doc_app(), "layer.lockLayers").unwrap().is_enabled(), "enabled with a document");
}
