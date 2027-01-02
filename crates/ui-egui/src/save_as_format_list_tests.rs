//! #26060: Save As offers only the file types that keep the whole document (layers, alpha channels,
//! transparency, bit depth, colour mode), PSD and PSB first; Save a Copy keeps offering the lossy
//! ones, and `file.saveAs` with such a path is refused instead of writing a flattened copy.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft::host::{PickRequest, ScriptedFiles};
use photocraft_color::{ColorMode, SampleType};
use serde_json::json;

use super::filters::SAVE_FILTERS;
use super::{LoneLayer, flat_keeps, save_as_keeps};
use crate::{PhotocraftApp, Services, menus};

/// The flat types of the reference application's measured lists that PhotoCraft writes, by save
/// type id, for each measured document state (the bracketed entries, which PhotoCraft has no
/// writer for, are left out; "Cineon (also DPX)" is both of ours).
const MEASURED: &[(ColorMode, SampleType, LoneLayer, bool, &[&str])] = &[
    (ColorMode::Rgb, SampleType::U8, LoneLayer::Background, true, &["bmp", "iff", "pdf", "tga", "tif"]),
    (ColorMode::Rgb, SampleType::U8, LoneLayer::Background, false, &["bmp", "gif", "iff", "jpg", "jxl", "pdf", "png", "pnm", "tga", "tif", "webp"]),
    (ColorMode::Rgb, SampleType::U8, LoneLayer::Opaque, false, &["iff", "jpg", "jxl", "pdf", "png", "tif", "webp"]),
    (ColorMode::Rgb, SampleType::U8, LoneLayer::Transparent, false, &["iff", "jxl", "pdf", "png", "tif", "webp"]),
    (ColorMode::Rgb, SampleType::U16, LoneLayer::Background, false, &["cin", "dpx", "iff", "jxl", "pdf", "png", "pnm", "tif"]),
    (ColorMode::Rgb, SampleType::F32, LoneLayer::Background, false, &["exr", "hdr", "jxl", "pnm", "tif"]),
    (ColorMode::Cmyk, SampleType::U8, LoneLayer::Background, false, &["jpg", "pdf", "tif"]),
    (ColorMode::Lab, SampleType::U8, LoneLayer::Background, false, &["pdf", "tif"]),
    (ColorMode::Grayscale, SampleType::U8, LoneLayer::Background, false, &["bmp", "gif", "iff", "jpg", "jxl", "pdf", "png", "pnm", "tga", "tif"]),
    (ColorMode::Bitmap, SampleType::U8, LoneLayer::Background, false, &["bmp", "gif", "iff", "pdf", "png", "pnm", "tif"]),
    (ColorMode::Indexed, SampleType::U8, LoneLayer::Background, false, &["bmp", "gif", "iff", "pdf", "png", "tga", "tif"]),
];

/// PhotoCraft's own types the reference application lacks: their place in a list follows the rule,
/// not the measurements, so the table check skips them.
const OWN: &[&str] = &["pcraft", "ora", "dds", "fits", "ico"];

#[test]
fn each_measured_flat_state_keeps_exactly_the_measured_types() {
    for &(mode, depth, lone, alpha, measured) in MEASURED {
        for (_, exts) in SAVE_FILTERS {
            let id = exts[0];
            if matches!(id, "psd" | "psb") || OWN.contains(&id) {
                continue;
            }
            let kept = flat_keeps(mode, depth, lone, alpha, id);
            assert_eq!(kept, Some(measured.contains(&id)), "{id} for {mode:?}/{depth:?}, {lone:?}, alpha channel: {alpha}");
        }
    }
}

#[test]
fn unmeasured_modes_keep_every_type() {
    for mode in [ColorMode::Multichannel, ColorMode::Duotone] {
        assert_eq!(flat_keeps(mode, SampleType::U8, LoneLayer::Background, false, "jpg"), None, "{mode:?} is not measured");
    }
}

/// FITS is PhotoCraft's own type, so it follows the rule: an opaque layer has the pixels a FITS
/// file keeps for a Background, a transparent one has alpha it drops.
#[test]
fn an_opaque_lone_layer_keeps_fits_and_a_transparent_one_drops_it() {
    let fits = |lone| flat_keeps(ColorMode::Rgb, SampleType::U8, lone, false, "fits");
    assert_eq!(fits(LoneLayer::Background), Some(true));
    assert_eq!(fits(LoneLayer::Opaque), fits(LoneLayer::Background), "an opaque layer keeps what the Background keeps");
    assert_eq!(fits(LoneLayer::Transparent), Some(false));
}

/// An app whose file dialogs stay open until the test answers them, with an untitled flat RGB
/// 8-bit document on a white Background.
fn app() -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let services = Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 4, "height": 4, "name": "Sample", "background": "white"})).unwrap();
    (app, files)
}

fn last_request(files: &ScriptedFiles) -> PickRequest {
    files.requests().pop().expect("a dialog is open")
}

/// Runs `command` from the menu, reads its dialog's types by their first extension, and cancels it.
fn types(app: &mut PhotocraftApp, files: &ScriptedFiles, command: &str) -> Vec<String> {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, command, json!({})).unwrap();
    let offered = last_request(files).filters.into_iter().map(|f| f.extensions[0].clone()).collect();
    files.answer(craft::host::Picked::Cancelled).expect("a dialog is open");
    app.poll_file_dialog();
    offered
}

fn offers(types: &[String], id: &str) -> bool {
    types.iter().any(|t| t == id)
}

#[test]
fn a_layered_document_is_offered_only_the_types_that_keep_its_layers() {
    let (mut app, files) = app();
    let flat = types(&mut app, &files, "file.saveAs");
    for lossy in ["jpg", "png", "bmp", "gif", "webp", "pdf"] {
        assert!(offers(&flat, lossy), "a flat RGB/8 document is offered {lossy}: {flat:?}");
    }
    app.run("layer.new.layer", json!({})).unwrap();
    let layered = types(&mut app, &files, "file.saveAs");
    for lossy in ["jpg", "png", "bmp", "gif", "webp", "pdf"] {
        assert!(!offers(&layered, lossy), "a layered document is not offered {lossy}: {layered:?}");
    }
    for keeps in ["psd", "psb", "pcraft", "tif"] {
        assert!(offers(&layered, keeps), "a layered document is offered {keeps}: {layered:?}");
    }
    assert!(layered.len() < flat.len(), "the layered list is shorter than the flat one");
    let at = |id: &str| layered.iter().position(|t| t == id);
    assert!(at("psb") < at("tif") && at("psd") < at("tif"), "PSD and PSB come before the rest: {layered:?}");
}

#[test]
fn save_a_copy_keeps_offering_the_lossy_types() {
    let (mut app, files) = app();
    app.run("layer.new.layer", json!({})).unwrap();
    let copy = types(&mut app, &files, "file.saveACopy");
    for lossy in ["jpg", "png", "bmp", "gif", "webp", "pdf"] {
        assert!(offers(&copy, lossy), "Save a Copy offers {lossy} for a layered document: {copy:?}");
    }
}

#[test]
fn a_customised_list_applies_on_top_in_its_order() {
    let (mut app, files) = app();
    let enabled = ["tif", "png", "psd", "jpg", "psb"];
    let disabled: Vec<&str> = SAVE_FILTERS.iter().map(|(_, exts)| exts[0]).filter(|id| !enabled.contains(id)).collect();
    app.run("edit.customizeSaveFormats", json!({"enabled": enabled, "disabled": disabled})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let layered = types(&mut app, &files, "file.saveAs");
    let rest: Vec<&str> = layered.iter().map(String::as_str).filter(|id| *id != "psd").collect();
    // The suggested PSD leads; the others keep the custom order without the types that drop layers.
    assert_eq!(rest, ["tif", "psb"], "{layered:?}");
}

#[test]
fn save_as_to_a_type_that_drops_layers_is_refused_and_names_save_a_copy() {
    let (mut app, _files) = app();
    let written = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = written.clone();
    app.services.export = Some(Box::new(|_, _, _| Ok((b"out".to_vec(), Vec::new()))));
    app.services.write = Some(Box::new(move |path, _| {
        seen.borrow_mut().push(path.to_string());
        Ok(())
    }));
    app.run("layer.new.layer", json!({})).unwrap();
    let ctx = app.ctx().clone();
    for params in [json!({"path": "art.jpg", "jpegFormat": "baseline"}), json!({"path": "art.pdf", "pdfStandard": "none"})] {
        let refused = menus::invoke(&mut app, &ctx, "file.saveAs", params.clone());
        let message = refused.expect_err("this type can't keep the layers");
        assert!(message.contains("Save a Copy"), "{params}: {message}");
        assert!(written.borrow().is_empty(), "{params}: nothing is written");
    }

    // A type that keeps the document still saves.
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({"path": "art.psd"})).unwrap();
    assert_eq!(written.borrow().as_slice(), ["art.psd"]);
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some("art.psd"));
}

/// A recorded Save As to a flat type, played on a layered document, still writes a flattened copy:
/// actions recorded before #26060 keep working.
#[test]
fn a_recorded_save_as_to_a_flat_type_still_replays_as_a_copy() {
    let (mut app, _files) = app();
    let written = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = written.clone();
    app.services.export = Some(Box::new(|_, _, _| Ok((b"out".to_vec(), Vec::new()))));
    app.services.write = Some(Box::new(move |path, _| {
        seen.borrow_mut().push(path.to_string());
        Ok(())
    }));
    app.run("layer.new.layer", json!({})).unwrap();
    app.replay_save("file.saveAs", &json!({"path": "art.jpg", "jpegFormat": "baseline"})).expect("the recorded step plays");
    assert_eq!(written.borrow().as_slice(), ["art.jpg"]);
    let st = app.session.active().unwrap();
    assert_ne!(st.path.as_deref(), Some("art.jpg"), "the copy does not become the document's file");
}

/// A TIFF saves a layered Lab document flat, so Save As neither offers it nor accepts its path, nor a PDF's (#27656).
#[test]
fn a_layered_lab_document_is_not_offered_tiff() {
    let (mut app, files) = app();
    app.run("layer.new.layer", json!({})).unwrap();
    let rgb = types(&mut app, &files, "file.saveAs");
    app.run("image.mode.lab", json!({})).unwrap();
    assert!(app.session.active().unwrap().doc.layers.len() > 1, "the Lab document is still layered");
    let lab = types(&mut app, &files, "file.saveAs");
    assert!(offers(&rgb, "tif") && !offers(&lab, "tif"), "rgb: {rgb:?}, lab: {lab:?}");
    assert!(!offers(&lab, "pdf") && offers(&lab, "psd"), "{lab:?}");
    let ctx = app.ctx().clone();
    let refused = menus::invoke(&mut app, &ctx, "file.saveAs", json!({"path": "art.tif", "tiffCompression": "none", "tiffLayers": true}));
    assert!(refused.expect_err("the TIFF would be flat").contains("Save a Copy"));
}

/// Multichannel is not measured, so it keeps every type, also for a document with no layer row
/// (an older file, or a mode-7 PSD), which is not a layered document.
#[test]
fn a_multichannel_document_without_a_layer_row_keeps_every_type() {
    let (mut app, _files) = app();
    app.run("image.mode.multichannel", json!({})).unwrap();
    let mut doc = (*app.session.active().unwrap().doc).clone();
    assert_eq!(doc.mode, ColorMode::Multichannel);
    doc.layers.clear();
    for id in ["jpg", "png", "tif", "pdf", "bmp"] {
        assert!(save_as_keeps(&doc, id), "{id}");
    }
}

/// #27779: only .pcraft stores Content Credentials that are on, but Save As offers the same types as with them off
/// (the save is a copy then), for a layered and for a flat document.
#[test]
fn content_credentials_take_no_type_off_the_list() {
    let (mut app, _files) = app();
    for layered in [false, true] {
        if layered {
            app.run("layer.new.layer", json!({})).unwrap();
        }
        let mut doc = (*app.session.active().unwrap().doc).clone();
        let kept = |doc: &photocraft_doc::Document| SAVE_FILTERS.iter().map(|(_, exts)| exts[0]).filter(|id| save_as_keeps(doc, id)).collect::<Vec<_>>();
        doc.content_credentials = false;
        let off = kept(&doc);
        doc.content_credentials = true;
        assert!(off.contains(&"psd") && off.contains(&"tif"), "{off:?}");
        assert_eq!(kept(&doc), off, "layered: {layered}");
    }
}
