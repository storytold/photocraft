//! #29960 — the first export of an unsaved document, with a temporary Desktop.
use std::path::Path;

use serde_json::{Value, json};

use super::image_assets_with;
use crate::Session;

fn unsaved(name: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4, "background": "white", "name": name})).unwrap();
    s.execute("prefs.set", json!({"path": "plugIns.generatorEnabled", "value": true})).unwrap();
    s.edit("Name asset", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().name = "logo.png".into();
        Ok(())
    })
    .unwrap();
    s
}

fn check_export(reply: &Value, expected: &Path) {
    assert_eq!(Path::new(reply["dir"].as_str().unwrap()), expected, "{reply}");
    assert!(expected.join("logo.png").is_file(), "{reply}");
}

#[test]
fn first_save_writes_beside_the_document_and_leaves_the_desktop_copy() {
    let desktop = tempfile::tempdir().unwrap();
    let saved = tempfile::tempdir().unwrap();
    let mut s = unsaved("Design.v2");
    let reply = image_assets_with(&mut s, &json!({}), || Some(desktop.path().into())).unwrap();
    let original = desktop.path().join("Design.v2-assets");
    check_export(&reply, &original);
    let doc = s.active_mut().unwrap();
    doc.path = Some(saved.path().join("final.psd").to_str().unwrap().into());
    let id = doc.doc.id;
    let reply = crate::automate_cmds::document_saved(&mut s, id).unwrap();
    check_export(&reply, &saved.path().join("final-assets"));
    let reply = image_assets_with(&mut s, &json!({"on": true}), || panic!("saved document looked up the Desktop")).unwrap();
    check_export(&reply, &saved.path().join("final-assets"));
    assert!(original.join("logo.png").is_file());
}

#[test]
fn a_document_name_stays_one_component_below_the_desktop() {
    let desktop = tempfile::tempdir().unwrap();
    let mut s = unsaved(r"folder/..\..\a:b*?");
    let reply = image_assets_with(&mut s, &json!({}), || Some(desktop.path().into())).unwrap();
    let dir = Path::new(reply["dir"].as_str().unwrap());
    assert_eq!(dir.parent(), Some(desktop.path()));
    assert!(!dir.file_name().unwrap().to_str().unwrap().contains(['\\', ':', '*', '?']));
    check_export(&reply, dir);
}

#[test]
fn an_explicit_folder_wins_before_and_after_saving() {
    let root = tempfile::tempdir().unwrap();
    let mut s = unsaved("Design");
    for folder in ["before", "after"] {
        let target = root.path().join(folder);
        let reply = image_assets_with(&mut s, &json!({"on": true, "dir": target}), || panic!("unexpected Desktop lookup")).unwrap();
        check_export(&reply, &target);
        s.active_mut().unwrap().path = Some(root.path().join("final.psd").to_str().unwrap().into());
    }
}

#[test]
fn without_a_desktop_generation_waits_until_save() {
    let root = tempfile::tempdir().unwrap();
    let mut s = unsaved("Design");
    for desktop in [None, Some(root.path().join("missing"))] {
        let reply = image_assets_with(&mut s, &json!({"on": true}), || desktop).unwrap();
        assert_eq!(reply["enabled"], true);
        assert!(reply["dir"].is_null() && reply["note"].as_str().unwrap().contains("saved"));
    }
    assert!(root.path().read_dir().unwrap().next().is_none());
}

#[cfg(unix)]
#[test]
fn a_link_in_place_of_the_generated_folder_cannot_redirect_the_write() {
    let desktop = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), desktop.path().join("Design-assets")).unwrap();
    let mut s = unsaved("Design");
    assert!(image_assets_with(&mut s, &json!({}), || Some(desktop.path().into())).is_err());
    assert!(s.file_menu.image_assets.is_empty());
    assert!(elsewhere.path().read_dir().unwrap().next().is_none());
}
