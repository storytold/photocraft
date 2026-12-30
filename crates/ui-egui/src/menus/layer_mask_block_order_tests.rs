//! #30546: the Layer menu's mask block reads Layer Mask, Vector Mask, Create Clipping Mask, Mask All Objects.

use craft::menu::Node;
use serde_json::json;

use super::*;

/// The Layer menu's entries from top to bottom; `None` is a separator.
fn layer_menu() -> Vec<Option<String>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let bar = fresh_bar(&app);
    let layer = bar.menus.iter().find(|menu| menu.title == "Layer").unwrap();
    let name = |node: &Node| match node {
        Node::Item(item) => Some(item.label.clone()),
        Node::Submenu { label, .. } => Some(label.clone()),
        _ => None,
    };
    layer.children.iter().map(name).collect()
}

#[test]
fn mask_all_objects_ends_the_mask_block() {
    let menu = layer_menu();
    let start = menu.iter().position(|entry| entry.as_deref() == Some("Layer Mask")).unwrap();
    let block: Vec<Option<&str>> = menu[start - 1..start + 5].iter().map(Option::as_deref).collect();
    assert_eq!(block, [None, Some("Layer Mask"), Some("Vector Mask"), Some("Create Clipping Mask"), Some("Mask All Objects"), None], "{menu:?}");
}
