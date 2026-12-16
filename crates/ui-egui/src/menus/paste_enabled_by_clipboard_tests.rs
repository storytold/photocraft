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
    services.clipboard_has_image = Some(Box::new(move || Some(has_image)));
    services
}

/// A host that installs the image getter and the text probe but no image probe.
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

/// The desktop shell on Windows and macOS: an image probe that cannot list the formats says `None`, and text beside a
/// bitmap (copied cells) cannot be told from text alone, so Paste is not greyed on a guess.
#[test]
fn an_image_probe_that_cannot_list_formats_keeps_image_paste_beside_text() {
    for has_text in [true, false] {
        let mut services = without_image_probe(has_text);
        services.clipboard_has_image = Some(Box::new(|| None));
        let app = doc_app(services);
        assert!(paste_row(&app, "edit.paste"), "text: {has_text}");
        assert!(paste_row(&app, "edit.pasteSpecial.pasteInPlace"), "text: {has_text}");
        assert!(paste_row(&app, "file.newFromClipboard"), "text: {has_text}");
    }
}

#[test]
fn a_clipboard_known_to_hold_no_image_greys_image_paste_and_one_that_holds_an_image_keeps_it() {
    let none = doc_app(with_os(true, false, true));
    assert!(!paste_row(&none, "edit.paste"));
    assert!(!paste_row(&none, "edit.pasteSpecial.pasteInPlace"));
    assert!(!paste_row(&none, "file.newFromClipboard"));
    let image = doc_app(with_os(false, true, true));
    assert!(paste_row(&image, "edit.paste"));
    assert!(paste_row(&image, "file.newFromClipboard"));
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

    let (has_image, reads) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0u32)));
    let (probe_image, probe_reads) = (has_image.clone(), reads.clone());
    let services = Services {
        clipboard_get_image: Some(Box::new(|| Ok(None))),
        clipboard_has_image: Some(Box::new(move || {
            probe_reads.set(probe_reads.get() + 1);
            Some(probe_image.get())
        })),
        ..Services::default()
    };
    let mut app = doc_app(services);
    let ctx = app.ctx().clone();
    let model_row = |app: &mut PhotocraftApp| crate::menus::row(crate::menus::model(app, &ctx).rows(), "edit.paste").map(|row| row.enabled);
    assert_eq!(model_row(&mut app), Some(false), "no image on the clipboard: image Paste is greyed");
    let seen = reads.get();
    assert!(seen > 0);
    // Another application copies an image: nothing reads the clipboard until the window comes back to the front.
    has_image.set(true);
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

/// The kinds the OS clipboard holds, shared by the probes and the setter of a test host.
#[derive(Clone)]
struct OsKinds {
    text: std::rc::Rc<std::cell::Cell<bool>>,
    image: std::rc::Rc<std::cell::Cell<bool>>,
}

impl OsKinds {
    fn new(text: bool) -> Self {
        Self { text: std::rc::Rc::new(std::cell::Cell::new(text)), image: std::rc::Rc::default() }
    }

    fn services(&self) -> Services {
        let (text, image, set, get) = (self.text.clone(), self.image.clone(), self.clone(), self.image.clone());
        Services {
            clipboard_has_text: Some(Box::new(move || text.get())),
            clipboard_has_image: Some(Box::new(move || Some(image.get()))),
            clipboard_set_image: Some(Box::new(move |_, _, _| {
                set.text.set(false);
                set.image.set(true);
                Ok(())
            })),
            clipboard_get_image: Some(Box::new(move || Ok(get.get().then(|| (2, 2, [255u8, 0, 0, 255].repeat(4)))))),
            ..Services::default()
        }
    }
}

/// #18253: another application (a screenshot hotkey, a clipboard manager) replaces the text with an image without
/// this window losing focus. The Paste shortcut reads the clipboard again instead of trusting the kinds probed before.
#[test]
fn the_paste_shortcut_probes_again_when_the_clipboard_changed_without_a_focus_change() {
    let os = OsKinds::new(true);
    let mut app = doc_app(os.services());
    assert!(!paste_row(&app, "edit.paste"), "text only: Paste is greyed");
    os.text.set(false);
    os.image.set(true);
    assert!(!paste_row(&app, "edit.paste"), "the kinds are kept until something asks again");
    let ctx = app.ctx().clone();
    crate::input::shortcut_dispatch::dispatch(&mut app, &ctx, "edit.paste");
    assert!(!app.ui.status.contains("not available"), "{}", app.ui.status);
    assert!(app.session.clipboard.is_some(), "the screenshot was pasted");
}

/// #18253: the desktop converts a copy on a worker thread and puts it on the OS clipboard in a later frame. The kinds
/// probed before it landed (text) must not outlive it.
#[test]
fn a_copy_that_reaches_the_os_clipboard_later_refreshes_the_probed_kinds() {
    let os = OsKinds::new(true);
    let mut app = doc_app(os.services());
    app.background_jobs = true;
    copy_pixels(&mut app);
    assert!(app.os_clip_export.is_some(), "the conversion runs on a worker thread");
    start_type_edit(&mut app);
    // The menu is built before the image lands: the clipboard still holds the old text.
    assert!(paste_row(&app, "edit.paste"));
    let ctx = app.ctx().clone();
    let start = std::time::Instant::now();
    while app.os_clip_export.is_some() && start.elapsed() < std::time::Duration::from_secs(10) {
        app.poll_os_clipboard_export(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(os.image.get(), "the image reached the OS clipboard");
    assert!(!paste_row(&app, "edit.paste"), "no text on the clipboard now: Paste is greyed while editing type");
}
