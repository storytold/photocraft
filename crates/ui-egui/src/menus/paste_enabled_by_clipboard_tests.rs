//! #18253: Edit › Paste and Paste Special follow the clipboard kind and whether type is being edited.

use serde_json::json;

use crate::PhotocraftApp;
use crate::Services;

fn paste_row(app: &PhotocraftApp, id: &str) -> bool {
    crate::menus::is_enabled(app, id)
}

fn with_os(has_text: bool, has_image: bool, get_image: bool) -> Services {
    let mut services = Services::default();
    if get_image {
        services.clipboard_get_image = Some(Box::new(|| Ok(None)));
    }
    services.clipboard_has_text = Some(Box::new(move || has_text));
    services.clipboard_has_image = Some(Box::new(move || has_image));
    services
}

/// A host that installs the image getter and the text probe but cannot probe image content, as the desktop shell does.
fn without_image_probe(has_text: bool) -> Services {
    Services { clipboard_get_image: Some(Box::new(|| Ok(None))), clipboard_has_text: Some(Box::new(move || has_text)), ..Services::default() }
}

fn doc_app(services: Services) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 120, "height": 80, "background": "white"})).unwrap();
    app.sync_views();
    app
}

fn start_type_edit(app: &mut PhotocraftApp) {
    let layer = app.run("type.create", json!({"x": 4, "y": 24, "text": "Sample"})).unwrap()["layer"].as_u64().unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "type.editText", json!({"layer": layer})).unwrap();
    assert!(app.ui.text_edit.is_some());
}

fn copy_pixels(app: &mut PhotocraftApp) {
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("edit.copy", json!({})).unwrap();
    assert!(app.session.clipboard.is_some());
}

fn copy_layer(app: &mut PhotocraftApp) {
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#00ff00"})).unwrap();
    app.run("layer.new.groupFromLayers", json!({})).unwrap();
    app.run("select.deselect", json!({})).ok();
    app.run("edit.copy", json!({})).unwrap();
    assert!(app.session.clipboard.as_ref().is_some_and(|c| c.layers.is_some()));
}

#[test]
fn editing_type_with_text_enables_paste_and_greys_paste_special() {
    let mut app = doc_app(with_os(true, false, true));
    start_type_edit(&mut app);
    assert!(paste_row(&app, "edit.paste"));
    assert!(!paste_row(&app, "edit.pasteSpecial.pasteInPlace"));
    assert!(!paste_row(&app, "edit.pasteSpecial.pasteInto"));
    assert!(!paste_row(&app, "edit.pasteSpecial.pasteOutside"));
}

#[test]
fn editing_type_with_pixel_clipboard_greys_paste() {
    let mut app = doc_app(with_os(false, false, true));
    copy_pixels(&mut app);
    start_type_edit(&mut app);
    assert!(app.session.clipboard.is_some());
    assert!(!paste_row(&app, "edit.paste"));
    assert!(!paste_row(&app, "edit.pasteSpecial.pasteInPlace"));
}

#[test]
fn editing_type_with_layer_clipboard_greys_paste() {
    let mut app = doc_app(with_os(false, false, true));
    copy_layer(&mut app);
    start_type_edit(&mut app);
    assert!(!paste_row(&app, "edit.paste"));
    assert!(!paste_row(&app, "edit.pasteSpecial.pasteInPlace"));
}

#[test]
fn editing_type_with_empty_clipboard_greys_paste() {
    let mut app = doc_app(with_os(false, false, true));
    start_type_edit(&mut app);
    assert!(app.session.clipboard.is_none());
    assert!(!paste_row(&app, "edit.paste"));
    assert!(!paste_row(&app, "edit.pasteSpecial.pasteInPlace"));
}

#[test]
fn not_editing_with_only_text_greys_paste() {
    let app = doc_app(with_os(true, false, true));
    assert!(app.ui.text_edit.is_none());
    assert!(!paste_row(&app, "edit.paste"));
    assert!(!paste_row(&app, "edit.pasteSpecial.pasteInPlace"));
    assert!(!paste_row(&app, "file.newFromClipboard"));
}

#[test]
fn not_editing_with_pixel_clipboard_keeps_paste_enabled() {
    let mut app = doc_app(with_os(false, false, true));
    copy_pixels(&mut app);
    assert!(paste_row(&app, "edit.paste"));
    assert!(paste_row(&app, "edit.pasteSpecial.pasteInPlace"));
}

#[test]
fn editing_type_without_text_probe_keeps_paste_enabled_until_pixels_copied() {
    let mut app = doc_app(Services::default());
    start_type_edit(&mut app);
    assert!(paste_row(&app, "edit.paste"));
    copy_pixels(&mut app);
    start_type_edit(&mut app);
    assert!(!paste_row(&app, "edit.paste"));
}

#[test]
fn without_an_image_probe_a_text_only_clipboard_greys_image_paste_and_other_content_keeps_it() {
    let text_only = doc_app(without_image_probe(true));
    assert!(!paste_row(&text_only, "edit.paste"));
    assert!(!paste_row(&text_only, "edit.pasteSpecial.pasteInPlace"));
    assert!(!paste_row(&text_only, "file.newFromClipboard"));
    let other = doc_app(without_image_probe(false));
    assert!(paste_row(&other, "edit.paste"));
    assert!(paste_row(&other, "edit.pasteSpecial.pasteInPlace"));
    assert!(paste_row(&other, "file.newFromClipboard"));
}

#[test]
fn an_image_probe_that_says_image_keeps_paste_enabled_beside_text() {
    let app = doc_app(with_os(true, true, true));
    assert!(paste_row(&app, "edit.paste"));
    assert!(paste_row(&app, "edit.pasteSpecial.pasteInPlace"));
    assert!(paste_row(&app, "file.newFromClipboard"));
}

#[test]
fn text_on_the_os_clipboard_enables_paste_while_editing_type_after_an_earlier_pixel_copy() {
    let mut app = doc_app(with_os(true, false, true));
    copy_pixels(&mut app);
    start_type_edit(&mut app);
    assert!(app.session.clipboard.is_some(), "the session still holds the pixel copy");
    assert!(paste_row(&app, "edit.paste"));
}

/// The Edit menu is built from `MenuFacts`: the Paste row follows the OS clipboard only if the probed kinds are among
/// them, and the probes run again when the window regains focus, not on every read.
#[test]
fn the_edit_menu_paste_row_follows_the_os_clipboard_after_the_window_regains_focus() {
    use std::cell::Cell;
    use std::rc::Rc;

    let (has_text, reads) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(0u32)));
    let (probe_text, probe_reads) = (has_text.clone(), reads.clone());
    let services = Services {
        clipboard_get_image: Some(Box::new(|| Ok(None))),
        clipboard_has_text: Some(Box::new(move || {
            probe_reads.set(probe_reads.get() + 1);
            probe_text.get()
        })),
        ..Services::default()
    };
    let mut app = doc_app(services);
    let ctx = app.ctx().clone();
    let model_row = |app: &mut PhotocraftApp| crate::menus::row(crate::menus::model(app, &ctx).rows(), "edit.paste").map(|row| row.enabled);
    assert_eq!(model_row(&mut app), Some(false), "text only: image Paste is greyed");
    let seen = reads.get();
    assert!(seen > 0);
    // Another application copies an image: nothing reads the clipboard until the window comes back to the front.
    has_text.set(false);
    assert_eq!(model_row(&mut app), Some(false), "the probed kinds are kept between focus changes");
    assert_eq!(reads.get(), seen, "no idle read of the OS clipboard");
    crate::menus::forget_clipboard_kinds(&ctx);
    assert_eq!(model_row(&mut app), Some(true), "the menu model is rebuilt once the probe answers differently");
}

#[test]
fn a_text_copy_inside_the_app_refreshes_the_probed_clipboard_kinds() {
    use std::cell::Cell;
    use std::rc::Rc;

    // The first probe sees a bitmap; the app then copies text (Copy Color's Hex Code) without touching its own clipboard.
    let has_text = Rc::new(Cell::new(false));
    let probe = has_text.clone();
    let services =
        Services { clipboard_get_image: Some(Box::new(|| Ok(None))), clipboard_has_text: Some(Box::new(move || probe.get())), ..Services::default() };
    let mut app = doc_app(services);
    assert!(!paste_row(&app, "edit.paste") || app.ui.text_edit.is_none());
    start_type_edit(&mut app);
    assert!(!paste_row(&app, "edit.paste"), "no text on the clipboard: Paste is greyed while editing type");
    has_text.set(true);
    assert!(!paste_row(&app, "edit.paste"), "kept until something says the clipboard changed");
    let ctx = app.ctx().clone();
    ctx.copy_text("#ff0000".into());
    crate::menus::forget_clipboard_kinds_after_copy(&ctx);
    assert!(paste_row(&app, "edit.paste"), "the text the app copied can be pasted into the type edit");
}
