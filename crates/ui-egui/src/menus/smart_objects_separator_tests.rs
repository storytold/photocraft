//! Layer › Smart Objects: Rasterize follows Stack Mode directly; the separator after Convert to
//! Layers stays (#18472).

use super::*;

/// The Layer › Smart Objects entries as the menu bar shows them, in order: the submenu's own
/// rows by command id, `---` for a separator, and each submenu (Stack Mode) once, at its first
/// row, as `from_items` lays them out.
fn smart_objects_entries() -> Vec<String> {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut entries = Vec::new();
    let mut submenus = std::collections::BTreeSet::new();
    for r in menu_rows(&app)
        .into_iter()
        .filter(|r| r.path.first().map(String::as_str) == Some("Layer") && r.path.get(1).map(String::as_str) == Some("Smart Objects"))
    {
        if r.path.len() == 2 {
            entries.push(if r.label == "---" { "---".to_string() } else { r.command.id.clone() });
        } else if let Some(name) = r.path.get(2)
            && submenus.insert(name.clone())
        {
            entries.push(name.clone());
        }
    }
    entries
}

#[test]
fn rasterize_follows_stack_mode_without_a_separator() {
    let e = smart_objects_entries();
    let at = e.iter().position(|x| x == "layer.smartObjects.convertToLayers").expect("Convert to Layers is in Layer › Smart Objects");
    assert_eq!(e.get(at + 1).map(String::as_str), Some("---"), "the separator after Convert to Layers stays: {e:?}");
    assert_eq!(e.get(at + 2).map(String::as_str), Some("Stack Mode"), "Stack Mode follows the separator: {e:?}");
    assert_eq!(e.get(at + 3).map(String::as_str), Some("layer.smartObjects.rasterize"), "Rasterize directly follows Stack Mode: {e:?}");
}
