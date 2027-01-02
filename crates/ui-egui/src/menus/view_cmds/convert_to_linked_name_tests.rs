//! Layer > Smart Objects > Convert to Linked: the suggested file name is the layer's name (#26920).

use super::convert_to_linked_suggestion;
use crate::{PhotocraftApp, Services, menus};
use craft::host::{PickKind, PickRequest, Picked, ScriptedFiles};
use serde_json::json;
use std::sync::Arc;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

fn convert_to_linked_name(layer: &str, name: &str, bytes: &[u8]) -> String {
    convert_to_linked_suggestion(layer, name, bytes).0
}

#[test]
fn the_filter_tracks_the_contents_even_when_the_layer_already_has_the_suffix() {
    assert_eq!(convert_to_linked_suggestion("Shot.PSD", "Original.psd", b"8BPS").1.as_deref(), Some("psd"));
    assert_eq!(convert_to_linked_suggestion("Art", "art.XCF.GZ", b"").1.as_deref(), Some("xcf.gz"));
    assert_eq!(convert_to_linked_suggestion("Pages", "doc.pdf", b"%PDF").1, None);
}

#[test]
fn the_layer_name_gets_the_extension_of_the_embedded_file() {
    assert_eq!(convert_to_linked_name("SO-PSD", "layered-120x90-72.psd", b"8BPS"), "SO-PSD.psd");
    assert_eq!(convert_to_linked_name("SO-PNG", "small-100x60-72.png", PNG), "SO-PNG.png");
    assert_eq!(convert_to_linked_name("SO-Pixel", "Layer 1.pcraft", b""), "SO-Pixel.pcraft");
    assert_eq!(convert_to_linked_name("Photo", "IMG_0001.JPG", b""), "Photo.JPG");
    // A gzipped XCF is only recognised by `.xcf.gz`, so the pair is one extension.
    assert_eq!(convert_to_linked_name("Art", "art.xcf.gz", b"\x1f\x8b"), "Art.xcf.gz");
    assert_eq!(convert_to_linked_name("art.xcf", "art.xcf.gz", b"\x1f\x8b"), "art.xcf.gz");
    assert_eq!(convert_to_linked_name("Art.XCF", "art.xcf.gz", b"\x1f\x8b"), "Art.xcf.gz");
    assert_eq!(convert_to_linked_name("Art", "ART.XCF.GZ", b"\x1f\x8b"), "Art.XCF.GZ");
}

#[test]
fn a_long_layer_name_gives_a_name_that_fits_in_a_file_name() {
    let name = convert_to_linked_name(&"a".repeat(300), "small.png", PNG);
    assert!(name.len() <= 200, "{}", name.len());
    assert!(name.ends_with(".png"));
    // Cut at a character boundary: 3-byte characters, with the cut inside one.
    let name = convert_to_linked_name(&"字".repeat(100), "small.png", PNG);
    assert!(name.len() <= 200, "{}", name.len());
    assert!(name.ends_with(".png"));
    let name = convert_to_linked_name(&"a".repeat(300), "art.xcf.gz", b"\x1f\x8b");
    assert!(name.len() <= 200 && name.ends_with(".xcf.gz"), "{name}");
    // A device name exposed by the cut still fits.
    let name = convert_to_linked_name(&format!("nul{}", "a".repeat(300)), "small.png", PNG);
    assert!(name.len() <= 200);
}

#[test]
fn characters_a_file_name_cannot_hold_become_underscores() {
    // `/ : * ? " < > |` are nine characters, each one `_`.
    assert_eq!(convert_to_linked_name("a/b:c*?\"<>|d", "small.png", PNG), "a_b_c______d.png");
}

#[test]
fn an_empty_or_blank_layer_name_does_not_leave_a_bare_extension() {
    for layer in ["", "   ", ".", "..."] {
        assert_eq!(convert_to_linked_name(layer, "small.png", PNG), "layer.png", "{layer:?}");
    }
    assert_eq!(convert_to_linked_name("nul", "small.png", PNG), "nul_.png");
}

// Not measured in the reference application: these keep suggesting the embedded file's name, as before.
#[test]
fn contents_not_measured_keep_the_embedded_file_name() {
    assert_eq!(convert_to_linked_name("Logo", "logo.svg", b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"), "logo.svg");
    assert_eq!(convert_to_linked_name("Logo", "logo.ai", b""), "logo.ai");
    assert_eq!(convert_to_linked_name("Pages", "doc.pdf", b"%PDF-1.7"), "doc.pdf");
    assert_eq!(convert_to_linked_name("Pages", "renamed", b"%PDF-1.7"), "renamed");
    assert_eq!(convert_to_linked_name("Photo", "IMG_0001.CR2", b""), "IMG_0001.CR2");
}

#[test]
fn a_layer_name_already_ending_in_the_extension_keeps_the_embedded_file_name() {
    assert_eq!(convert_to_linked_name("shot.png", "small.png", PNG), "small.png");
    assert_eq!(convert_to_linked_name("shot.PNG", "small.png", PNG), "small.png");
}

#[test]
fn an_embedded_file_without_an_extension_keeps_its_name() {
    assert_eq!(convert_to_linked_name("Layer", "contents", b""), "contents");
}

/// An app with a smart object (embedded PNG) on the active layer, named `layer_name`, whose dialogs stay open.
fn app_with_smart_object(layer_name: &str) -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let services = Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 4, 4), &[0.0, 0.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let doc = &app.session.active().unwrap().doc;
    let png = photocraft_io::export(doc, "png", &Default::default()).unwrap().bytes;
    let ctx = egui::Context::default();
    menus::invoke(&mut app, &ctx, "layer.smartObjects.replaceContents", json!({})).unwrap();
    files.answer(Picked::Contents(vec![("small-100x60-72.png".into(), png)])).unwrap();
    app.poll_file_dialog();
    app.run("layer.renameLayer", json!({"name": layer_name})).unwrap();
    (app, files)
}

fn convert_request(app: &mut PhotocraftApp, files: &ScriptedFiles) -> PickRequest {
    let ctx = egui::Context::default();
    menus::invoke(app, &ctx, "layer.smartObjects.convertToLinked", json!({})).unwrap();
    let request = files.requests().pop().expect("a request");
    assert_eq!(request.kind, PickKind::Save);
    files.answer(Picked::Cancelled).unwrap();
    app.poll_file_dialog();
    request
}

#[test]
fn the_dialog_suggests_the_renamed_layers_name() {
    let (mut app, files) = app_with_smart_object("SO-PNG");
    let request = convert_request(&mut app, &files);
    assert_eq!(request.file_name.as_deref(), Some("SO-PNG.png"));
    assert_eq!(request.filters.len(), 1);
    assert_eq!(request.filters[0].extensions, ["png"]);
    assert_eq!(request.suggested_extension.as_deref(), Some("png"));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn convert_to_linked_completes_only_bare_names() {
    use craft::dialogs::service::FilePanels;
    use std::path::Path;

    let (mut app, files) = app_with_smart_object("Picture");
    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "layer.smartObjects.convertToLinked", json!({})).unwrap();
    let request = files.requests().pop().unwrap();
    let settle = |name: &str| FilePanels::settled_save_path(app.save_extension_policy(), Path::new(name), &request, Some(0));
    assert_eq!(settle("Picture"), Path::new("Picture.png"));
    assert_eq!(settle("Picture.jpg"), Path::new("Picture.jpg"));
    files.answer(Picked::Cancelled).unwrap();
    app.poll_file_dialog();
    app.pick_save("Picture.png", |_, _| Ok(json!({}))).unwrap();
    assert!(app.save_extension_policy().picked_type);
}

#[test]
fn convert_to_linked_offers_only_the_embedded_extension_even_for_a_layer() {
    let (mut app, files) = app_with_smart_object("Picture");
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let request = convert_request(&mut app, &files);
    assert_eq!(request.suggested_extension.as_deref(), Some("pcraft"));
    assert_eq!(request.filters.len(), 1);
    assert_eq!(request.filters[0].extensions, ["pcraft"]);
}

#[test]
fn a_layer_name_with_a_slash_opens_the_dialog_in_the_same_folder_as_any_other_name() {
    let (mut plain, plain_files) = app_with_smart_object("SO-PNG");
    let plain = convert_request(&mut plain, &plain_files);
    let (mut odd, odd_files) = app_with_smart_object("a/b:c");
    let odd = convert_request(&mut odd, &odd_files);
    assert_eq!(odd.directory, plain.directory);
    assert_eq!(odd.file_name.as_deref(), Some("a_b_c.png"));
}

#[test]
fn an_empty_layer_name_opens_the_dialog_with_a_usable_name() {
    let (mut app, files) = app_with_smart_object("x");
    app.session
        .edit("rename", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().name = String::new();
            Ok(())
        })
        .unwrap();
    let request = convert_request(&mut app, &files);
    assert_eq!(request.file_name.as_deref(), Some("layer.png"));
}
