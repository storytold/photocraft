//! #29959: File › Automate › Generator Plug-Ins › Image Assets is remembered in PSD and `.pcraft`
//! documents, marks the document modified on change without adding a history state, and respects
//! Preferences › Plug-ins › Enable Generator when reopened.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::Session;

fn session_with_asset_layer(generator_enabled: bool) -> Session {
    let mut s = crate::session();
    s.prefs.edit(|p| p.plug_ins.generator_enabled = generator_enabled);
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "transparent"})).unwrap();
    let st = s.active_mut().unwrap();
    let mut doc = (*st.doc).clone();
    let mut layer = photocraft_doc::Layer::raster("icon.png", doc.pixel_format());
    layer.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 16, 16), &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(layer);
    *st.doc_mut() = Arc::new(doc);
    s
}

fn save(s: &mut Session, path: &str) -> Option<Value> {
    let doc = s.active().unwrap().doc.clone();
    let id = doc.id;
    crate::file_cmds::save_doc(&doc, path, None).unwrap();
    let st = s.active_mut().unwrap();
    st.path = Some(path.to_string());
    st.saved_revision = st.revision;
    st.file_in_question = false;
    crate::automate_cmds::document_saved(s, id)
}

fn open(s: &mut Session, path: &str) {
    let bytes = std::fs::read(path).unwrap();
    crate::file_cmds::open_bytes_as(s, path, &bytes, None, Some(path.to_string())).unwrap();
}

#[test]
fn toggling_marks_document_modified_without_adding_history_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("toggle.pcraft").to_string_lossy().into_owned();
    let mut s = session_with_asset_layer(true);
    save(&mut s, &path);
    assert!(!s.active().unwrap().is_dirty());
    let history_before = s.active().unwrap().history.past_len();

    s.execute("file.generate.imageAssets", json!({"on": true})).unwrap();
    let st = s.active().unwrap();
    assert!(st.doc.image_assets);
    assert!(st.is_dirty(), "turning Image Assets on marks the document modified");
    assert_eq!(st.history.past_len(), history_before, "turning Image Assets on adds no history state");

    save(&mut s, &path);
    assert!(!s.active().unwrap().is_dirty());

    s.execute("file.generate.imageAssets", json!({})).unwrap();
    let st = s.active().unwrap();
    assert!(!st.doc.image_assets);
    assert!(st.is_dirty(), "turning Image Assets off marks the document modified");
    assert_eq!(st.history.past_len(), history_before, "turning Image Assets off adds no history state");
}

#[test]
fn setting_same_state_does_not_mark_document_modified() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("same.pcraft").to_string_lossy().into_owned();
    let mut s = session_with_asset_layer(true);
    save(&mut s, &path);
    assert!(!s.active().unwrap().is_dirty());
    assert!(!s.active().unwrap().doc.image_assets);

    let tracked_before = s.active_tracked().unwrap().revision();
    s.execute("file.generate.imageAssets", json!({"on": false})).unwrap();
    assert!(!s.active().unwrap().is_dirty(), "setting off while already off leaves document clean");
    assert_eq!(s.active_tracked().unwrap().revision(), tracked_before, "no-op does not bump tracked revision");

    s.execute("file.generate.imageAssets", json!({"on": true})).unwrap();
    save(&mut s, &path);
    assert!(!s.active().unwrap().is_dirty());
    assert!(s.active().unwrap().doc.image_assets);

    let tracked_before = s.active_tracked().unwrap().revision();
    s.execute("file.generate.imageAssets", json!({"on": true})).unwrap();
    assert!(!s.active().unwrap().is_dirty(), "setting on while already on leaves document clean");
    assert_eq!(s.active_tracked().unwrap().revision(), tracked_before, "no-op does not bump tracked revision");
}

#[test]
fn same_state_after_revert_does_not_advance_the_revision() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("revert.pcraft").to_string_lossy().into_owned();
    let mut s = session_with_asset_layer(true);
    save(&mut s, &path);
    // Revert keeps the enabled state as an undoable one while the document itself is off again.
    s.execute("file.generate.imageAssets", json!({"on": true})).unwrap();
    s.execute("file.revert", json!({})).unwrap();
    assert!(!s.active().unwrap().doc.image_assets);
    assert!(!s.active().unwrap().is_dirty());

    let tracked_before = s.active_tracked().unwrap().revision();
    s.execute("file.generate.imageAssets", json!({"on": false})).unwrap();
    assert!(!s.active().unwrap().is_dirty(), "setting off while already off leaves the document clean");
    assert_eq!(s.active_tracked().unwrap().revision(), tracked_before, "no-op does not bump tracked revision");
}

#[test]
fn toggling_keeps_a_floating_selection_floating_and_adds_no_history_state() {
    let mut s = session_with_asset_layer(true);
    let layer = s.active().unwrap().doc.layers.last().unwrap().id;
    s.execute("layer.select", json!({"layer": layer.0})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 4, "height": 4})).unwrap();
    s.execute("select.float", json!({"dx": 5})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
    let history_before = s.active().unwrap().history.past_len();

    s.execute("file.generate.imageAssets", json!({"on": true})).unwrap();
    let st = s.active().unwrap();
    assert!(st.doc.image_assets);
    assert!(crate::float_cmds::floating(st).is_some(), "the piece still floats");
    assert_eq!(st.history.past_len(), history_before, "no Move step is added");
}

#[test]
fn assets_made_while_a_piece_floats_show_the_piece_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let assets = dir.path().join("assets").to_string_lossy().into_owned();
    let mut s = session_with_asset_layer(true);
    let layer = s.active().unwrap().doc.layers.last().unwrap().id;
    // The piece is blue on a red layer, so only the piece itself gives the destination its colour.
    let st = s.active_mut().unwrap();
    let mut doc = (*st.doc).clone();
    doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(2, 2, 6, 6), &[0.0, 0.0, 1.0, 1.0]);
    *st.doc_mut() = Arc::new(doc);
    s.execute("layer.select", json!({"layer": layer.0})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 4, "height": 4})).unwrap();
    s.execute("select.float", json!({"dx": 5})).unwrap();
    let history_before = s.active().unwrap().history.past_len();

    s.execute("file.generate.imageAssets", json!({"on": true, "dir": assets})).unwrap();
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some(), "the piece still floats");
    assert_eq!(st.history.past_len(), history_before);
    assert_eq!(st.doc.layers.last().unwrap().surface().unwrap().read_region(photocraft_geom::Rect::new(3, 3, 4, 4))[3], 1.0, "the open document is unchanged");

    let img = photocraft_codecs::decode(&std::fs::read(std::path::Path::new(&assets).join("icon.png")).unwrap())
        .unwrap()
        .convert(photocraft_codecs::ChannelLayout::Rgba, photocraft_codecs::SampleType::U8);
    assert_eq!(img.dimensions(), (16, 16));
    let alpha = |x: usize, y: usize| img.data()[(y * 16 + x) * 4 + 3];
    assert_eq!(alpha(3, 3), 0, "the hole the piece left is in the asset");
    let rgba = |x: usize, y: usize| img.data()[(y * 16 + x) * 4..(y * 16 + x) * 4 + 4].to_vec();
    assert_eq!(rgba(8, 3), [0, 0, 255, 255], "the piece is where the canvas shows it");
    assert_eq!(rgba(12, 3), [255, 0, 0, 255], "the rest of the layer is as it was");
}

#[test]
fn undo_and_redo_keep_image_assets_state() {
    let mut s = session_with_asset_layer(true);
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(!s.active().unwrap().doc.image_assets);

    s.execute("file.generate.imageAssets", json!({"on": true})).unwrap();
    assert!(s.active().unwrap().doc.image_assets);

    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.image_assets, "Undo keeps Image Assets on");

    s.execute("edit.redo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.image_assets, "Redo keeps Image Assets on");
}

#[test]
fn psd_and_pcraft_remember_image_assets_and_write_on_next_save() {
    for ext in ["psd", "pcraft"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("remember.{ext}"));
        let path_str = path.to_string_lossy().into_owned();
        let assets_dir = dir.path().join("remember-assets");

        let mut s = session_with_asset_layer(true);
        // Preserve an unknown PSD image resource to ensure round-tripping does not drop it.
        if ext == "psd" {
            let st = s.active_mut().unwrap();
            let mut doc = (*st.doc).clone();
            doc.metadata.psd_resources.push((4123, "custom".into(), Arc::new(vec![9, 8, 7, 6])));
            *st.doc_mut() = Arc::new(doc);
        }
        s.execute("file.generate.imageAssets", json!({"on": true})).unwrap();
        save(&mut s, &path_str);
        assert!(assets_dir.join("icon.png").is_file(), "{ext}: initial save writes asset");
        std::fs::remove_dir_all(&assets_dir).unwrap();

        // Reopen with Generator enabled: starts on, unmodified, and next save writes assets.
        let mut s2 = crate::session();
        s2.prefs.edit(|p| p.plug_ins.generator_enabled = true);
        open(&mut s2, &path_str);
        let st = s2.active().unwrap();
        assert!(st.doc.image_assets, "{ext}: reopened document has Image Assets on");
        assert!(!st.is_dirty(), "{ext}: reopened document is unmodified");
        if ext == "psd" {
            assert!(
                st.doc.metadata.psd_resources.iter().any(|(id, name, data)| *id == 4123 && name == "custom" && data.as_slice() == [9, 8, 7, 6]),
                "unknown PSD image resource is preserved"
            );
        }
        assert!(!assets_dir.exists(), "{ext}: opening alone does not write assets");
        save(&mut s2, &path_str);
        assert!(assets_dir.join("icon.png").is_file(), "{ext}: next save writes assets");

        // Turn off, save, reopen: starts off and next save writes no assets.
        std::fs::remove_dir_all(&assets_dir).unwrap();
        s2.execute("file.generate.imageAssets", json!({"on": false})).unwrap();
        save(&mut s2, &path_str);
        assert!(!assets_dir.exists(), "{ext}: save with Image Assets off writes no assets");

        let mut s3 = crate::session();
        s3.prefs.edit(|p| p.plug_ins.generator_enabled = true);
        open(&mut s3, &path_str);
        assert!(!s3.active().unwrap().doc.image_assets, "{ext}: reopened document has Image Assets off");
        assert!(!s3.active().unwrap().is_dirty());
        save(&mut s3, &path_str);
        assert!(!assets_dir.exists(), "{ext}: saving after reopening off writes no assets");
    }
}

#[test]
fn older_pcraft_without_image_assets_field_opens_with_it_off() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy.pcraft");
    let path_str = path.to_string_lossy().into_owned();

    // Saving with image_assets = false omits the field (same JSON shape as files written before this change).
    let mut s = session_with_asset_layer(true);
    save(&mut s, &path_str);

    let raw = std::fs::read(&path).unwrap();
    let manifest = photocraft_format::read_manifest(&raw).unwrap();
    let manifest_json = serde_json::to_string(&manifest).unwrap();
    assert!(!manifest_json.contains("image_assets"), "default-off manifest omits image_assets");

    let mut s2 = crate::session();
    open(&mut s2, &path_str);
    assert!(!s2.active().unwrap().doc.image_assets);
    assert!(!s2.active().unwrap().is_dirty());
}

#[test]
fn generator_pref_off_opens_without_error_and_writes_no_assets() {
    for ext in ["psd", "pcraft"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("pref-off.{ext}"));
        let path_str = path.to_string_lossy().into_owned();
        let assets_dir = dir.path().join("pref-off-assets");

        let mut s = session_with_asset_layer(true);
        s.execute("file.generate.imageAssets", json!({"on": true})).unwrap();
        save(&mut s, &path_str);
        if assets_dir.exists() {
            std::fs::remove_dir_all(&assets_dir).unwrap();
        }

        // With Preferences › Plug-ins › Enable Generator off, opening succeeds and saving writes no assets.
        let mut s2 = crate::session();
        assert!(!s2.prefs().plug_ins.generator_enabled);
        open(&mut s2, &path_str);
        assert!(s2.active().unwrap().doc.image_assets, "{ext}: setting is still remembered on the document");
        assert!(!s2.active().unwrap().is_dirty());

        assert!(save(&mut s2, &path_str).is_none(), "{ext}: on_saved returns None when Generator preference is off");
        assert!(!assets_dir.exists(), "{ext}: no assets written when Generator preference is off");
    }
}
