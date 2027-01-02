//! #29960 — the first export of an unsaved document, with a temporary Desktop.
use std::path::Path;

use serde_json::{Value, json};

use super::{desktop_asset_target, image_assets_with, image_assets_with_lookup};
use crate::Session;

/// How many open documents have Image Assets on.
fn enabled(s: &Session) -> usize {
    s.documents().iter().filter(|d| d.doc.image_assets).count()
}

fn unsaved(name: &str) -> Session {
    let mut s = crate::session();
    s.execute("prefs.set", json!({"path": "plugIns.generatorEnabled", "value": true})).unwrap();
    open_named(&mut s, name);
    s
}

/// Opens one more document and makes it the active one.
fn open_named(s: &mut Session, name: &str) {
    s.execute("file.new", json!({"width": 4, "height": 4, "background": "white", "name": name})).unwrap();
    s.edit("Name asset", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().name = "logo.png".into();
        Ok(())
    })
    .unwrap();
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
    assert_eq!(enabled(&s), 0);
    assert!(elsewhere.path().read_dir().unwrap().next().is_none());
}

#[cfg(unix)]
fn non_utf8_name() -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt;
    std::ffi::OsString::from_vec(vec![0xff])
}

#[cfg(windows)]
fn non_utf8_name() -> std::ffi::OsString {
    use std::os::windows::ffi::OsStringExt;
    std::ffi::OsString::from_wide(&[0xD800])
}

#[cfg(not(any(unix, windows)))]
fn non_utf8_name() -> &'static str {
    "unrepresentable-desktop"
}

fn desktop_path_text(path: &Path) -> Option<&str> {
    // Targets without a native path constructor simulate a failed conversion on the fixture.
    #[cfg(not(any(unix, windows)))]
    if path.components().any(|component| component.as_os_str() == non_utf8_name()) {
        return None;
    }
    path.to_str()
}

#[cfg(any(unix, windows))]
fn with_desktop_fixture(on_desktop: impl FnOnce(&Path), _without_desktop: impl FnOnce()) {
    let temp = tempfile::tempdir().unwrap();
    on_desktop(temp.path());
}

#[cfg(not(any(unix, windows)))]
fn with_desktop_fixture(_on_desktop: impl FnOnce(&Path), without_desktop: impl FnOnce()) {
    without_desktop();
}

fn assert_rejects_non_utf8_desktop(s: &mut Session, root: &Path) {
    let non_utf8 = root.join(non_utf8_name());
    // Supply the lookup results because some filesystems cannot store the invalid component.
    let error = image_assets_with_lookup(s, &json!({}), |name| {
        desktop_asset_target(&non_utf8, name, |_| panic!("resolved a non-UTF-8 Desktop path"), desktop_path_text).map(Some)
    })
    .unwrap_err();
    assert!(error.to_string().contains("not valid UTF-8"), "{error}");
    assert_eq!(enabled(s), 0);
    let error = image_assets_with_lookup(s, &json!({}), |name| desktop_asset_target(root, name, |_| Ok(non_utf8), desktop_path_text).map(Some)).unwrap_err();
    assert!(error.to_string().contains("not valid UTF-8"), "{error}");
    assert_eq!(enabled(s), 0);
}

fn assert_desktop_is_deferred(s: &mut Session) {
    let reply = image_assets_with(s, &json!({}), || panic!("looked up an unsupported Desktop")).unwrap();
    assert_eq!(reply["enabled"], true);
    assert!(reply["dir"].is_null() && reply["note"].as_str().unwrap().contains("saved"));
}

#[test]
fn a_non_utf8_desktop_path_fails_before_enabling_and_can_be_retried() {
    with_desktop_fixture(
        |root| {
            let mut s = unsaved("Design");
            assert_rejects_non_utf8_desktop(&mut s, root);
            assert!(root.read_dir().unwrap().next().is_none());
            let reply = image_assets_with(&mut s, &json!({}), || Some(root.into())).unwrap();
            check_export(&reply, &root.join("Design-assets"));
        },
        || {
            let mut s = unsaved("Design");
            assert_rejects_non_utf8_desktop(&mut s, Path::new("Desktop"));
            assert_desktop_is_deferred(&mut s);
        },
    );
}

#[test]
fn long_desktop_folder_names_make_room_for_the_suffix_at_a_character_boundary() {
    let exact = "x".repeat(248);
    let long_ascii = "y".repeat(248);
    let long_unicode = "z".repeat(247);
    for (name, stem) in [(exact.clone(), exact), (format!("{long_ascii}y"), long_ascii), (format!("{long_unicode}界"), long_unicode)] {
        let expected = format!("{stem}-assets");
        let root = Path::new("Desktop");
        let (_, target) = desktop_asset_target(root, &name, |path| Ok(path.to_owned()), Path::to_str).unwrap();
        assert_eq!(target, root.join(&expected));
        with_desktop_fixture(
            |desktop| {
                let mut s = unsaved(&name);
                assert_eq!(s.active().unwrap().doc.name, name);
                let reply = image_assets_with(&mut s, &json!({}), || Some(desktop.into())).unwrap();
                check_export(&reply, &desktop.join(&expected));
            },
            || assert_desktop_is_deferred(&mut unsaved(&name)),
        );
    }
}

#[test]
fn a_second_document_cannot_overwrite_a_colliding_desktop_export() {
    with_desktop_fixture(
        |desktop| {
            let mut s = unsaved("Design?");
            let dir = desktop.join("Design_-assets");
            let logo = dir.join("logo.png");
            let reply = image_assets_with(&mut s, &json!({}), || Some(desktop.into())).unwrap();
            check_export(&reply, &dir);
            std::fs::write(&logo, b"first document's output").unwrap();

            open_named(&mut s, "Design*");
            let error = image_assets_with(&mut s, &json!({}), || Some(desktop.into())).unwrap_err();
            assert!(error.to_string().contains("another open document"), "{error}");
            assert_eq!(enabled(&s), 1);
            assert_eq!(std::fs::read(&logo).unwrap(), b"first document's output");

            let explicit = desktop.join("Second");
            let reply = image_assets_with(&mut s, &json!({"dir": explicit}), || panic!("explicit folder looked up the Desktop")).unwrap();
            check_export(&reply, &explicit);
            assert!(s.set_active(0));
            image_assets_with(&mut s, &json!({"on": false}), || panic!("turning off looked up the Desktop")).unwrap();
            std::fs::remove_file(&logo).unwrap();
            let reply = image_assets_with(&mut s, &json!({}), || Some(desktop.into())).unwrap();
            check_export(&reply, &dir);
        },
        || {
            assert_desktop_is_deferred(&mut unsaved("Design?"));
        },
    );
}

#[test]
fn a_directory_recreated_by_another_writer_is_never_reused() {
    with_desktop_fixture(
        |desktop| {
            let mut s = unsaved("Design");
            let reply = image_assets_with(&mut s, &json!({}), || Some(desktop.into())).unwrap();
            let dir = desktop.join("Design-assets");
            check_export(&reply, &dir);
            let moved = desktop.join("Moved");
            std::fs::rename(&dir, &moved).unwrap();
            std::fs::create_dir(&dir).unwrap();

            let error = image_assets_with(&mut s, &json!({"on": true}), || Some(desktop.into())).unwrap_err();
            assert!(error.to_string().contains("not the folder this document claimed"), "{error}");
            assert!(dir.read_dir().unwrap().next().is_none());
            assert!(moved.join("logo.png").is_file());

            std::fs::remove_dir(&dir).unwrap();
            let reply = image_assets_with(&mut s, &json!({"on": true}), || Some(desktop.into())).unwrap();
            check_export(&reply, &dir);
        },
        || {
            assert_desktop_is_deferred(&mut unsaved("Design"));
        },
    );
}

#[test]
fn a_saved_document_cannot_write_into_another_documents_desktop_folder() {
    with_desktop_fixture(
        |desktop| {
            let mut s = unsaved("Design");
            let dir = desktop.join("Design-assets");
            check_export(&image_assets_with(&mut s, &json!({}), || Some(desktop.into())).unwrap(), &dir);
            std::fs::write(dir.join("logo.png"), b"first document's output").unwrap();

            open_named(&mut s, "Other");
            s.active_mut().unwrap().path = Some(desktop.join("Design.psd").to_str().unwrap().into());
            let error = image_assets_with(&mut s, &json!({}), || panic!("saved document looked up the Desktop")).unwrap_err();
            assert!(error.to_string().contains("another open document"), "{error}");
            let error = image_assets_with(&mut s, &json!({"dir": &dir}), || panic!("explicit folder looked up the Desktop")).unwrap_err();
            assert!(error.to_string().contains("another open document"), "{error}");
            assert_eq!(enabled(&s), 1);

            // Enabled beside another file, then saved as the name the first document reserved.
            let id = s.active().unwrap().doc.id;
            s.active_mut().unwrap().path = Some(desktop.join("elsewhere.psd").to_str().unwrap().into());
            image_assets_with(&mut s, &json!({}), || panic!("saved document looked up the Desktop")).unwrap();
            s.active_mut().unwrap().path = Some(desktop.join("Design.psd").to_str().unwrap().into());
            let reply = crate::automate_cmds::document_saved(&mut s, id).unwrap();
            assert!(reply["files"].as_array().unwrap().is_empty(), "{reply}");
            assert!(reply["errors"][0]["error"].as_str().unwrap().contains("another open document"), "{reply}");
            assert_eq!(std::fs::read(dir.join("logo.png")).unwrap(), b"first document's output");
        },
        || {
            assert_desktop_is_deferred(&mut unsaved("Design"));
        },
    );
}

#[test]
fn an_existing_desktop_folder_is_reused_once_its_document_is_closed() {
    with_desktop_fixture(
        |desktop| {
            let dir = desktop.join("Design-assets");
            std::fs::create_dir(&dir).unwrap();
            let mut s = unsaved("Design");
            check_export(&image_assets_with(&mut s, &json!({}), || Some(desktop.into())).unwrap(), &dir);
            s.execute("file.close", json!({"save": "discard"})).unwrap();
            assert!(dir.join("logo.png").is_file());
            // The folder outlives its document and belongs to nobody.
            open_named(&mut s, "Design");
            check_export(&image_assets_with(&mut s, &json!({}), || Some(desktop.into())).unwrap(), &dir);
        },
        || {
            assert_desktop_is_deferred(&mut unsaved("Design"));
        },
    );
}

#[test]
fn a_desktop_where_no_folder_can_be_made_waits_until_save() {
    let desktop = tempfile::tempdir().unwrap();
    let mut permissions = std::fs::metadata(desktop.path()).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(desktop.path(), permissions).unwrap();
    // Where a folder can be made anyway (root, or a system that ignores the flag), the refusal cannot be shown.
    if std::fs::create_dir(desktop.path().join("probe")).is_ok() {
        return;
    }
    let mut s = unsaved("Design");
    let reply = image_assets_with(&mut s, &json!({}), || Some(desktop.path().into())).unwrap();
    assert_eq!(reply["enabled"], true);
    assert!(reply["dir"].is_null() && reply["note"].as_str().unwrap().contains("saved"), "{reply}");
    assert_eq!(enabled(&s), 1);
    assert!(desktop.path().read_dir().unwrap().next().is_none());
}
