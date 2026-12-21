//! #14230: Edit › Color Settings has a Preview box, on the first time the dialog opens and
//! remembered across opens. With it on, a changed working RGB shows at once on an untagged RGB
//! 8-bit document while the dialog is open; off, the canvas shows the committed settings. Cancel
//! goes back to the committed display; the document's pixels and its history never change.
//!
//! The canvas side is read through the entry point the canvas pass uses (`ensure_filter_preview`),
//! computed inline so each pass is deterministic. What the canvas shows is the preview document
//! through the session's display, compared with what the same document shows once the setting is
//! committed: the reference's absolute numbers are its own profile tables (#14224 reports them
//! rather than asserting them). Not measured, so they keep today's display: 16 and 32-bit, CMYK
//! and Grayscale documents.

use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_engine::color_cmds::ColorExt as _;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const COMMAND: &str = "edit.colorSettings";

/// The measured fixture's red, 200,30,30.
const RED: &str = "#c81e1e";

/// A fresh app with an untagged 8 x 8 RGB document filled with `RED` (or a tagged one).
fn app_with(depth: u32, tagged: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 8, "height": 8, "background": RED, "depth": depth})).expect("a document");
    let profile = if tagged { "srgb" } else { "none" };
    app.run("edit.assignProfile", json!({"profile": profile})).expect("assign the profile");
    app.sync_views();
    app
}

fn untagged() -> Box<PhotocraftApp> {
    app_with(8, false)
}

/// Edit › Color Settings… as its menu item opens it, then the passes that load the form.
fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, COMMAND, json!({})).expect("the command opens its dialog");
    crate::dialogs::testing::show(app);
    let dialog = app.framework.dialogs.get::<HostedParamDialog>().expect("a parameter dialog is open");
    assert_eq!(dialog.key(), Some(COMMAND), "the open form is Color Settings");
    dialog.id()
}

fn previewing(app: &PhotocraftApp, id: DialogId) -> bool {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").is_previewing()
}

fn set_field(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|error| panic!("the Color Settings form takes {key}: {error}"));
}

fn close(app: &mut PhotocraftApp, id: DialogId, confirm: bool) {
    let ctx = app.ctx().clone();
    if confirm {
        crate::dialogs::confirm(app, &ctx, id).expect("OK");
    } else {
        crate::dialogs::cancel(app, &ctx, id).expect("Cancel");
    }
    crate::dialogs::testing::show(app);
    assert!(app.framework.dialogs.get_dyn(id).is_none(), "the dialog closed");
}

/// The document the canvas shows from the open dialog's preview, or None while it shows the document.
fn previewed(app: &mut PhotocraftApp) -> Option<photocraft_doc::Document> {
    let ctx = app.ctx().clone();
    crate::canvas::ensure_filter_preview(app, 0, &ctx)?;
    app.filter_preview.as_ref().and_then(|preview| preview.result.clone()).map(|doc| (*doc).clone())
}

/// What the canvas shows of `doc`'s centre pixel through `app`'s session display, as 8-bit codes.
fn on_screen(app: &PhotocraftApp, doc: &photocraft_doc::Document) -> [u8; 3] {
    let buf = photocraft_compose::flatten(doc);
    let img = app.session.color().canvas_display(doc).expect("a display").to_rgba8(&buf);
    let k = ((doc.size.height / 2 * doc.size.width + doc.size.width / 2) * 4) as usize;
    [img.pixels[k], img.pixels[k + 1], img.pixels[k + 2]]
}

/// What the canvas shows with no preview: the active document through the committed settings.
fn committed_screen(app: &PhotocraftApp) -> [u8; 3] {
    on_screen(app, &app.session.active().expect("a document").doc)
}

/// What the document shows once ProPhoto RGB is the committed working RGB: a second app, OK'd.
fn prophoto_screen(depth: u32) -> [u8; 3] {
    let mut app = app_with(depth, false);
    app.run(COMMAND, json!({"workingRgb": "prophoto-compat"})).expect("Color Settings");
    committed_screen(&app)
}

fn near(a: [u8; 3], b: [u8; 3], tol: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tol)
}

/// The document's pixels, its History length and the committed working RGB: none of them change
/// while the dialog previews.
fn untouched(app: &PhotocraftApp) -> (Vec<u8>, usize, String) {
    let st = app.session.active().expect("a document");
    let px = photocraft_compose::flatten(&st.doc).to_rgba8().pixels;
    (px, st.history.past_len(), app.session.color().settings.working_rgb.clone())
}

#[test]
fn the_dialog_has_a_preview_box_on_the_first_time_it_opens() {
    let mut app = untagged();
    let id = open(&mut app);
    assert!(previewing(&app, id), "Color Settings has a Preview box, on at the first open");
}

/// The measured case: with Preview on, ProPhoto RGB shows on the untagged document at once, as it
/// does after OK, and the document and its History stay as they were.
#[test]
fn a_working_rgb_change_shows_on_an_untagged_document_while_the_dialog_is_open() {
    let mut app = untagged();
    let before = untouched(&app);
    let plain = committed_screen(&app);
    assert!(near(plain, [200, 30, 30], 1), "sRGB working RGB shows the values as they are: {plain:?}");
    let id = open(&mut app);
    set_field(&mut app, id, "workingRgb", json!("prophoto-compat"));
    let shown = previewed(&mut app).expect("with Preview on the canvas shows the previewed working space");
    let want = prophoto_screen(8);
    assert!(!near(want, plain, 8), "ProPhoto RGB moves the red on screen: {want:?}");
    assert!(near(on_screen(&app, &shown), want, 2), "the preview shows what OK will: {:?} vs {want:?}", on_screen(&app, &shown));
    assert_eq!(untouched(&app), before, "no pixel, History step or committed setting changes while previewing");
    assert!(near(committed_screen(&app), plain, 0), "the session's own display is still the committed one");
}

#[test]
fn unchecking_preview_shows_the_committed_settings_at_once() {
    let mut app = untagged();
    let id = open(&mut app);
    set_field(&mut app, id, "workingRgb", json!("prophoto-compat"));
    assert!(previewed(&mut app).is_some(), "previewing first");
    set_field(&mut app, id, "preview", json!(false));
    assert!(previewed(&mut app).is_none(), "Preview off: the canvas shows the document through the committed settings");
    set_field(&mut app, id, "preview", json!(true));
    assert!(previewed(&mut app).is_some(), "Preview on again shows the pending working space");
}

#[test]
fn cancel_restores_the_committed_display_and_ok_commits_it() {
    let mut app = untagged();
    let before = untouched(&app);
    let plain = committed_screen(&app);
    let id = open(&mut app);
    set_field(&mut app, id, "workingRgb", json!("prophoto-compat"));
    assert!(previewed(&mut app).is_some());
    close(&mut app, id, false);
    assert!(previewed(&mut app).is_none(), "no preview after Cancel");
    assert_eq!(untouched(&app), before, "Cancel keeps the settings, the pixels and History");
    assert!(near(committed_screen(&app), plain, 0));

    // With Preview off nothing changes while the dialog is open; OK changes the screen.
    let id = open(&mut app);
    set_field(&mut app, id, "preview", json!(false));
    set_field(&mut app, id, "workingRgb", json!("prophoto-compat"));
    assert!(previewed(&mut app).is_none());
    assert!(near(committed_screen(&app), plain, 0), "Preview off: the screen keeps the committed settings");
    close(&mut app, id, true);
    assert_eq!(app.session.color().settings.working_rgb, "prophoto-compat", "OK commits the setting");
    assert!(near(committed_screen(&app), prophoto_screen(8), 0), "OK updates the screen");
    assert_eq!(app.session.active().unwrap().history.past_len(), before.1, "no History step either way");
}

#[test]
fn the_preview_box_is_remembered_across_opens() {
    let mut app = untagged();
    let id = open(&mut app);
    set_field(&mut app, id, "preview", json!(false));
    close(&mut app, id, false);
    let id = open(&mut app);
    assert!(!previewing(&app, id), "off after it was turned off and the dialog cancelled");
    set_field(&mut app, id, "preview", json!(true));
    close(&mut app, id, true);
    let id = open(&mut app);
    assert!(previewing(&app, id), "on again after it was turned on and OK'd");
}

/// A tagged document keeps its own profile whatever the working space (#14224), so the preview
/// shows it as it is; 16-bit is not measured and keeps today's display.
#[test]
fn tagged_and_16_bit_documents_keep_their_display_while_previewing() {
    for (depth, tagged) in [(8, true), (16, false)] {
        let mut app = app_with(depth, tagged);
        let plain = committed_screen(&app);
        let id = open(&mut app);
        set_field(&mut app, id, "workingRgb", json!("prophoto-compat"));
        if let Some(shown) = previewed(&mut app) {
            assert!(near(on_screen(&app, &shown), plain, 0), "depth {depth}, tagged {tagged}: {:?} vs {plain:?}", on_screen(&app, &shown));
        }
        close(&mut app, id, false);
    }
}

/// The preview never runs Color Settings: its run sets the text gamma for the whole process, which
/// a pending value must not reach before OK. 2.37 is a gamma no other test uses, so tests running
/// alongside can't make this pass or fail.
#[test]
fn previewing_a_text_gamma_does_not_apply_it() {
    let mut app = untagged();
    let id = open(&mut app);
    set_field(&mut app, id, "blendTextGamma", json!(2.37));
    set_field(&mut app, id, "workingRgb", json!("prophoto-compat"));
    assert!(previewed(&mut app).is_some(), "previewing");
    assert!((photocraft_compose::psblend::text_gamma() - 2.37).abs() > 1e-3, "the pending text gamma stays in the dialog");
    close(&mut app, id, false);
}

/// Switching the working RGB back within one opening shows the committed colours again. The GPU
/// canvas rebuilds the preview's display only when its display signature changes, and the
/// signature hashes the preview's profile, so a profile-only change is never cached away.
#[test]
fn switching_back_within_one_opening_shows_the_committed_colours_again() {
    let mut app = untagged();
    let plain = committed_screen(&app);
    let id = open(&mut app);
    set_field(&mut app, id, "workingRgb", json!("prophoto-compat"));
    let prophoto = previewed(&mut app).expect("previewing ProPhoto RGB");
    set_field(&mut app, id, "workingRgb", json!("srgb"));
    let srgb = previewed(&mut app).expect("previewing sRGB");
    assert!(near(on_screen(&app, &srgb), plain, 1), "back to the committed colours: {:?} vs {plain:?}", on_screen(&app, &srgb));
    let signature = |doc| app.session.color().display_signature_for(doc, None);
    assert_ne!(signature(&prophoto), signature(&srgb), "the canvas rebuilds its display for the new profile");
    close(&mut app, id, false);
}
