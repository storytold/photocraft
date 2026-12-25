//! #27807: the Attribute filter counts a layer in a locked group as locked, as the dimmed lock on its row shows.

use craft::layers::ui::filter::{FilterBy, LayerAttribute};
use serde_json::json;

use super::tests::{filter, listed};

/// Locked lists the locked group with every layer in it, two groups deep too, and Not Locked lists the others; unlocking
/// the group turns that back.
#[test]
fn a_layer_in_a_locked_group_is_locked() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    for name in ["Top", "InLock"] {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
    }
    for name in ["Inner", "LockGroup"] {
        s.execute("layer.groupLayers", json!({"name": name})).unwrap();
    }
    let check = |s: &photocraft_engine::Session, locked: &[&str], not_locked: &[&str]| {
        let doc = &s.active().unwrap().doc;
        let rows = |attribute| listed(doc, &filter(FilterBy::Attribute, |f| f.attribute = attribute));
        assert_eq!(rows(LayerAttribute::Locked), locked, "Locked");
        assert_eq!(rows(LayerAttribute::NotLocked), not_locked, "Not Locked");
    };
    check(&s, &["Background"], &["LockGroup", "Inner", "InLock", "Top"]);
    s.execute("layer.setProps", json!({"locks": {"all": true}})).unwrap();
    check(&s, &["LockGroup", "Inner", "InLock", "Background"], &["Top"]);
    s.execute("layer.setProps", json!({"locks": {"all": false}})).unwrap();
    check(&s, &["Background"], &["LockGroup", "Inner", "InLock", "Top"]);
    // A group with only one lock on locks its contents too, as the dimmed lock on their rows shows.
    s.execute("layer.setProps", json!({"locks": {"position": true}})).unwrap();
    check(&s, &["LockGroup", "Inner", "InLock", "Background"], &["Top"]);
    s.execute("layer.setProps", json!({"locks": {"position": false}})).unwrap();
    check(&s, &["Background"], &["LockGroup", "Inner", "InLock", "Top"]);
}
