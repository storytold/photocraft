//! #18241: Save, Save As and Save a Copy offer only the file types left enabled in Edit › Customize
//! Save Dialog File Formats, in the user's order, after the filtering by document state. The type
//! the dialog starts on (the first one: the picker preselects it) stays the suggested one.

use std::sync::Arc;

use craft::host::{PickRequest, ScriptedFiles};
use photocraft_engine::prefs::save_formats::SaveFormats;
use serde_json::{Value, json};

use super::filters::{SAVE_FILTERS, save_request};
use crate::{PhotocraftApp, Services, menus};

/// An app whose file dialogs stay open until the test answers them, with an untitled flat RGB
/// 8-bit document.
fn app() -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let services = Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 4, "height": 4, "name": "Sample"})).unwrap();
    (app, files)
}

/// Customize Save Dialog File Formats with `enabled` in that order and every other type disabled.
fn customize(app: &mut PhotocraftApp, enabled: &[&str]) {
    let disabled: Vec<&str> = SAVE_FILTERS.iter().map(|(_, exts)| exts[0]).filter(|id| !enabled.contains(id)).collect();
    app.run("edit.customizeSaveFormats", json!({"enabled": enabled, "disabled": disabled})).unwrap();
}

fn last_request(files: &ScriptedFiles) -> PickRequest {
    files.requests().pop().expect("a dialog is open")
}

/// The open dialog's types by their first extension, which is how the format list names them.
fn types(files: &ScriptedFiles) -> Vec<String> {
    last_request(files).filters.into_iter().map(|f| f.extensions[0].clone()).collect()
}

/// The open dialog's suggested name.
fn name(files: &ScriptedFiles) -> String {
    last_request(files).file_name.unwrap_or_default()
}

/// Runs `command` from the menu, reads its dialog's types and suggested name, and cancels it.
fn ask(app: &mut PhotocraftApp, files: &ScriptedFiles, command: &str) -> (Vec<String>, String) {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, command, json!({})).unwrap();
    let asked = (types(files), name(files));
    files.answer(craft::host::Picked::Cancelled).expect("a dialog is open");
    app.poll_file_dialog();
    asked
}

#[test]
fn save_as_and_save_a_copy_offer_only_the_enabled_types_in_the_custom_order() {
    let (mut app, files) = app();
    customize(&mut app, &["tif", "psd", "psb"]);
    for command in ["file.saveAs", "file.saveACopy"] {
        let (offered, suggested) = ask(&mut app, &files, command);
        // PSD stays the preselected (first) type of an untitled document; the rest keep the
        // custom order.
        assert_eq!(offered, ["psd", "tif", "psb"], "{command}");
        assert_eq!(suggested, "Sample.psd", "{command}");
    }
}

#[test]
fn the_custom_order_decides_the_order_after_the_preselected_type() {
    let (mut app, files) = app();
    customize(&mut app, &["webp", "png", "psb", "jpg", "psd"]);
    for command in ["file.saveAs", "file.saveACopy"] {
        assert_eq!(ask(&mut app, &files, command).0, ["psd", "webp", "png", "psb", "jpg"], "{command}");
    }
}

#[test]
fn with_only_psd_and_psb_enabled_the_dialogs_offer_only_those_two() {
    let (mut app, files) = app();
    customize(&mut app, &["psd", "psb"]);
    for command in ["file.saveAs", "file.saveACopy"] {
        assert_eq!(ask(&mut app, &files, command).0, ["psd", "psb"], "{command}");
    }
}

#[test]
fn a_document_whose_own_format_is_disabled_is_offered_psd_under_its_own_name() {
    let (mut app, files) = app();
    app.session.active_mut().unwrap().path = Some("/scans/scan.tif".into());
    // With TIFF enabled the document's own format is preselected.
    customize(&mut app, &["psd", "png", "tif", "psb"]);
    assert_eq!(ask(&mut app, &files, "file.saveAs"), (vec!["tif".into(), "psd".into(), "png".into(), "psb".into()], "scan.tif".into()));
    // Disabled: PSD, and the name is kept.
    customize(&mut app, &["psd", "png", "psb"]);
    assert_eq!(ask(&mut app, &files, "file.saveAs"), (vec!["psd".into(), "png".into(), "psb".into()], "scan.psd".into()));
    // An alias of a disabled type (.tiff, .jpeg) counts as that type.
    app.session.active_mut().unwrap().path = Some("/scans/photo.jpeg".into());
    customize(&mut app, &["psd", "psb", "png"]);
    assert_eq!(ask(&mut app, &files, "file.saveAs"), (vec!["psd".into(), "psb".into(), "png".into()], "photo.psd".into()));
}

/// `.fts` is FITS too, though the FITS save type lists only `.fits` and `.fit`: disabled, the document is offered PSD
/// under its own name; enabled, the FITS type leads with `.fts` and no separate FTS type is added.
#[test]
fn an_alias_only_the_codec_knows_counts_as_its_type() {
    let (mut app, files) = app();
    app.session.active_mut().unwrap().path = Some("/scans/scan.fts".into());
    customize(&mut app, &["psd", "png", "psb"]);
    assert_eq!(ask(&mut app, &files, "file.saveAs"), (vec!["psd".into(), "png".into(), "psb".into()], "scan.psd".into()));
    customize(&mut app, &["psd", "fits", "png", "psb"]);
    let (offered, suggested) = ask(&mut app, &files, "file.saveAs");
    assert_eq!((offered, suggested), (vec!["fts".into(), "psd".into(), "png".into(), "psb".into()], "scan.fts".into()));
    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    let first = last_request(&files).filters.into_iter().next().expect("a type");
    assert_eq!((first.name.as_str(), first.extensions), ("FITS", vec!["fts".to_string(), "fits".into(), "fit".into()]));
    files.answer(craft::host::Picked::Cancelled).expect("a dialog is open");
    app.poll_file_dialog();
}

/// #29163: a disabled suggestion becomes the first listed type when the list holds no PSD.
#[test]
fn a_disabled_suggestion_becomes_the_first_listed_type_when_psd_is_not_listed() {
    let formats = SaveFormats { enabled: vec!["tif".into(), "png".into()], disabled: vec!["pcraft".into()] };
    let request = save_request("document", "Sample.pcraft", None, Some(&formats));
    assert_eq!(request.file_name.as_deref(), Some("Sample.tif"));
    let offered: Vec<&str> = request.filters.iter().map(|f| f.extensions[0].as_str()).collect();
    assert_eq!(offered, ["tif", "png"]);
}

/// #29163: a Clarity and Dehaze layer takes PSD off the Save As list. With .pcraft disabled and nothing else listed, the
/// .pcraft suggestion stays, since it keeps the whole document.
#[test]
fn save_as_does_not_bring_back_a_psd_the_list_left_out() {
    let (mut app, files) = layered_app();
    app.run("layer.newAdjustmentLayer.clarityDehaze", json!({"clarity": 40})).unwrap();
    customize(&mut app, &["psd", "psb", "png"]);
    assert_eq!(ask(&mut app, &files, "file.saveAs"), (vec!["pcraft".into()], "Sample.pcraft".into()));
}

#[test]
fn save_a_copy_still_hides_the_types_the_document_cannot_hold() {
    let (mut app, files) = app();
    app.run("file.new", json!({"width": 4, "height": 4, "name": "Float", "mode": "rgb", "depth": 32})).unwrap();
    // JPEG and PNG can't hold 32-bit samples in a copy; OpenEXR and TIFF can.
    customize(&mut app, &["jpg", "exr", "png", "tif", "psd", "psb"]);
    assert_eq!(ask(&mut app, &files, "file.saveACopy").0, ["psd", "exr", "tif", "psb"]);
}

#[test]
fn the_default_list_leaves_the_type_lists_unchanged() {
    let (mut app, files) = app();
    let before: Vec<_> = ["file.saveAs", "file.saveACopy"].map(|command| ask(&mut app, &files, command)).into();
    let default: Vec<&str> = SAVE_FILTERS.iter().map(|(_, exts)| exts[0]).collect();
    // Save As offers the types that keep the flat document (#26060), in the catalogue order.
    let mut rest = default.iter();
    assert!(before[0].0.iter().all(|id| rest.any(|listed| listed == id)), "Save As keeps the catalogue order: {:?}", before[0].0);
    assert!(["jpg", "png"].iter().all(|id| before[0].0.iter().any(|t| t == id)), "a flat document is offered JPEG and PNG");
    customize(&mut app, &["tif", "psd", "psb"]);
    customize(&mut app, &default);
    let after: Vec<_> = ["file.saveAs", "file.saveACopy"].map(|command| ask(&mut app, &files, command)).into();
    assert_eq!(after, before);
}

#[test]
fn other_save_dialogs_keep_every_type() {
    let (mut app, files) = app();
    let default: Vec<String> = {
        app.pick_save("Measurements.csv", |_, _| Ok(Value::Null)).unwrap();
        let t = types(&files);
        files.answer(craft::host::Picked::Cancelled).unwrap();
        app.poll_file_dialog();
        t
    };
    customize(&mut app, &["psd", "psb"]);
    app.pick_save("Measurements.csv", |_, _| Ok(Value::Null)).unwrap();
    assert_eq!(types(&files), default, "only document Save, Save As and Save a Copy follow the list");
    files.answer(craft::host::Picked::Cancelled).unwrap();
    app.poll_file_dialog();
    // File › Save of an untitled document uses the same list as Save As (#35575).
    assert_eq!(ask(&mut app, &files, "file.save").0, ["psd", "psb"]);
}

/// File › Save on the document's own OpenRaster file that can't hold what the document has now
/// (an adjustment layer) reaches the dialog through Save As, and offers the same types.
#[test]
fn file_save_of_an_openraster_file_that_cannot_hold_the_document_follows_save_as() {
    let (mut app, files) = layered_app();
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    app.session.active_mut().unwrap().path = Some("/a/pic.ora".into());
    let save = ask(&mut app, &files, "file.save");
    let save_as = ask(&mut app, &files, "file.saveAs");
    assert_eq!(save, save_as, "File › Save offers the same types as Save As");
    assert_eq!(save.1, "pic.psd");
    assert!(save.0.len() < SAVE_FILTERS.len(), "the layered list is shorter than the catalogue: {:?}", save.0);
    customize(&mut app, &["psd", "psb"]);
    assert_eq!(ask(&mut app, &files, "file.save").0, ["psd", "psb"], "the custom list applies to File › Save");
}

/// #35575: File › Save of an untitled document offers the same types as File › Save As, for a
/// flat document and for a layered one, including after Customize Save Dialog File Formats.
#[test]
fn untitled_save_and_save_as_offer_the_same_types() {
    let (mut app, files) = app();
    let save = ask(&mut app, &files, "file.save").0;
    let save_as = ask(&mut app, &files, "file.saveAs").0;
    assert_eq!(save, save_as, "a flat document: {save:?} vs {save_as:?}");
    assert!(save.iter().any(|id| id == "jpg"), "a flat RGB/8 document is offered JPEG: {save:?}");
    assert!(save.len() < SAVE_FILTERS.len(), "Save no longer lists every catalogue type: {save:?}");

    app.run("layer.new.layer", json!({})).unwrap();
    let save = ask(&mut app, &files, "file.save").0;
    let save_as = ask(&mut app, &files, "file.saveAs").0;
    assert_eq!(save, save_as, "a layered document: {save:?} vs {save_as:?}");
    assert!(!save.iter().any(|id| id == "jpg"), "a layered document is not offered JPEG: {save:?}");
    for keeps in ["psd", "psb", "pcraft", "pdf", "tif"] {
        assert!(save.iter().any(|id| id == keeps), "a layered document is offered {keeps}: {save:?}");
    }

    customize(&mut app, &["jpg", "psd", "tif", "psb"]);
    assert_eq!(ask(&mut app, &files, "file.save").0, ask(&mut app, &files, "file.saveAs").0);
    assert_eq!(ask(&mut app, &files, "file.save").0, ["psd", "tif", "psb"]);
}

/// [`app`] with the measured layered document: 64x48 RGB 8-bit, a Background and one pixel layer.
fn layered_app() -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let services = Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 64, "height": 48, "name": "Sample", "mode": "rgb", "depth": 8})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.layers.len(), 2);
    (app, files)
}

#[test]
fn layered_documents_follow_the_custom_list_and_save_as_hides_the_types_that_drop_layers() {
    // Measured on #18241 (2026-12-10): the list JPEG, PSD, TIFF, PSB. Save As lists PSD, TIFF, PSB
    // (JPEG can't keep the layers); Save a Copy keeps JPEG. Both preselect PSD, which comes first
    // here because the picker preselects its first type.
    let (mut app, files) = layered_app();
    customize(&mut app, &["jpg", "psd", "tif", "psb"]);
    assert_eq!(ask(&mut app, &files, "file.saveAs"), (vec!["psd".into(), "tif".into(), "psb".into()], "Sample.psd".into()));
    assert_eq!(ask(&mut app, &files, "file.saveACopy"), (vec!["psd".into(), "jpg".into(), "tif".into(), "psb".into()], "Sample.psd".into()));
}

/// #26060 replaces #18241's rule that the default list keeps every type: a layered document is
/// offered only the types that keep its layers, the default list as well.
#[test]
fn a_layered_document_is_offered_only_the_layered_types_with_the_default_list() {
    let (mut app, files) = layered_app();
    let offered = ask(&mut app, &files, "file.saveAs").0;
    assert_eq!(offered, ["psd", "psb", "pcraft", "pdf", "tif"], "measured on #26060: PSD, PSB, PDF, TIFF, and the native type");
}
