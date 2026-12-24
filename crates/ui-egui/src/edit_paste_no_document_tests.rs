//! Bare Paste uses an OS image to create a document on Home; ordinary Paste still needs a document.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use craft::ui::patterns::form_dialogs::HostedNewDocument;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use serde_json::{Value, json};

use crate::control::{ControlRequest, Reply, handle};
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn services(reads: Arc<AtomicUsize>, has_image: bool, read_error: bool) -> Services {
    Services {
        clipboard_get_image: Some(Box::new(move || {
            reads.fetch_add(1, Ordering::SeqCst);
            if read_error {
                Err("clipboard read failed".into())
            } else {
                let mut rgba = [0u8, 0, 255, 255].repeat(15);
                rgba[4 * 14 + 3] = 0;
                Ok(has_image.then_some((5, 3, rgba)))
            }
        })),
        ..Default::default()
    }
}

fn injected_shortcut(h: &mut AppHarness) {
    let ctx = h.state().ctx().clone();
    let (request, _) = ControlRequest::new("ui.key", json!({"key":"V", "command":true}));
    assert!(matches!(handle(h.state_mut(), &ctx, &request), Reply::AfterInput));
    h.run_steps(4);
}

fn run_control(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _) = ControlRequest::new(method, params);
    let Reply::Done(reply) = handle(app, &ctx, &request) else { panic!("{method} must reply immediately") };
    reply
}

fn shortcut(h: &mut AppHarness) {
    let mac = cfg!(target_os = "macos");
    h.key_press_modifiers(Modifiers { ctrl: !mac, mac_cmd: mac, command: true, ..Modifiers::NONE }, Key::V);
    h.run_steps(4);
}

#[test]
fn no_document_paste_shortcut_opens_a_clipboard_image() {
    let reads = Arc::new(AtomicUsize::new(0));
    let clipboard_reads = reads.clone();
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services(clipboard_reads.clone(), true, false))
    });
    h.run_steps(4);

    let paste = crate::menus::menu_rows(h.state()).into_iter().find(|row| row.command.id == "edit.paste").unwrap();
    assert!(!paste.enabled, "the menu command stays document-bound");
    assert!(crate::menus::is_enabled(h.state(), "file.newFromClipboard"), "the dedicated command remains available");
    assert_eq!(reads.load(Ordering::SeqCst), 0, "enablement never reads the clipboard");

    // Ctrl/Cmd+V on Home creates a document from the image and preserves its transparent pixel.
    shortcut(&mut h);
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!((doc.size.width, doc.size.height), (5, 3));
    let layer = doc.layer(h.state().session.active().unwrap().active_layer.unwrap()).unwrap();
    assert_eq!(layer.surface().unwrap().rgba(4, 2)[3], 0.0);
    assert_eq!(reads.load(Ordering::SeqCst), 1);

    // With a document open, the same shortcut remains an ordinary Paste.
    let layers = h.state().session.active().unwrap().doc.layers.len();
    shortcut(&mut h);
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), layers + 1);
    assert_eq!(reads.load(Ordering::SeqCst), 2);
}

#[test]
fn home_paste_accepts_an_unchanged_os_image_after_a_fresh_read() {
    let reads = Arc::new(AtomicUsize::new(0));
    let clipboard_reads = reads.clone();
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services(clipboard_reads.clone(), true, false))
    });
    h.run_steps(4);
    assert!(h.state_mut().import_os_clipboard().unwrap(), "the first read imports the image");
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    shortcut(&mut h);
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!((doc.size.width, doc.size.height), (5, 3));
    assert_eq!(reads.load(Ordering::SeqCst), 2, "the shortcut uses a fresh read even when the image signature is unchanged");
}

#[test]
fn a_text_only_os_clipboard_does_not_create_a_document_from_home() {
    let reads = Arc::new(AtomicUsize::new(0));
    let clipboard_reads = reads.clone();
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services(clipboard_reads.clone(), false, false))
    });
    h.run_steps(4);
    let bounds = photocraft_geom::Rect::new(0, 0, 1, 1);
    let stale_surface = photocraft_raster::Surface::from_interleaved(photocraft_color::PixelFormat::RGBA8, bounds, &[255, 0, 0, 255]);
    *h.state_mut().session.clipboard = Some(photocraft_engine::edit_cmds::Clip {
        components: None,
        surface: stale_surface,
        bounds,
        layers: None,
        resolution: None,
        source: None,
        svg: None,
        board: None,
        canvas: None,
    });
    h.state_mut().clip_unmirrored = true;
    h.state_mut().os_clip_sig = Some(123);
    let reply = run_control(h.state_mut(), "engine.execute", json!({"command":"edit.paste"}));
    assert_eq!(reply["ok"], false, "headless Paste still requires a document: {reply}");
    assert_eq!(reads.load(Ordering::SeqCst), 0, "refused headless Paste never reads the OS clipboard");
    let reply = run_control(h.state_mut(), "ui.menu.invoke", json!({"id":"edit.paste"}));
    assert_eq!(reply["ok"], false, "menu Paste still requires a document: {reply}");
    assert_eq!(reads.load(Ordering::SeqCst), 0, "refused menu Paste never reads the OS clipboard");
    injected_shortcut(&mut h);
    assert!(h.state().session.documents().is_empty(), "synthetic Paste keeps the existing no-document refusal");
    assert_eq!(reads.load(Ordering::SeqCst), 0, "synthetic Paste cannot read the OS clipboard");
    shortcut(&mut h);
    assert!(h.state().session.documents().is_empty());
    assert!(!h.state().ui.status_error);
    assert_eq!(h.state().session.clipboard.as_ref().unwrap().bounds, bounds, "text clipboard leaves internal copy intact");
    assert!(h.state().clip_unmirrored);
    assert_eq!(h.state().os_clip_sig, None, "a successful text-only read clears the stale signature");
    assert_eq!(reads.load(Ordering::SeqCst), 1, "the explicit paste reads the OS clipboard once");
}

#[test]
fn a_failed_os_clipboard_read_does_not_trust_an_old_signature() {
    let reads = Arc::new(AtomicUsize::new(0));
    let clipboard_reads = reads.clone();
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services(clipboard_reads.clone(), false, true))
    });
    h.run_steps(4);
    let bounds = photocraft_geom::Rect::new(0, 0, 1, 1);
    let stale_surface = photocraft_raster::Surface::from_interleaved(photocraft_color::PixelFormat::RGBA8, bounds, &[255, 0, 0, 255]);
    *h.state_mut().session.clipboard = Some(photocraft_engine::edit_cmds::Clip {
        components: None,
        surface: stale_surface,
        bounds,
        layers: None,
        resolution: None,
        source: None,
        svg: None,
        board: None,
        canvas: None,
    });
    h.state_mut().clip_unmirrored = true;
    h.state_mut().os_clip_sig = Some(123);
    shortcut(&mut h);
    assert!(h.state().session.documents().is_empty());
    assert_eq!(h.state().os_clip_sig, Some(123), "the ordinary import path retains the prior signature on read failure");
    assert_eq!(h.state().session.clipboard.as_ref().unwrap().bounds, bounds);
    assert_eq!(reads.load(Ordering::SeqCst), 1);
}

#[test]
fn clipboard_file_commands_still_work_without_an_open_document() {
    let mut from_clipboard = PhotocraftApp::new(photocraft_engine::Session::new(), services(Arc::new(AtomicUsize::new(0)), true, false));
    let ctx = from_clipboard.ctx().clone();
    crate::menus::invoke(&mut from_clipboard, &ctx, "file.newFromClipboard", json!({})).unwrap();
    let doc = &from_clipboard.session.active().unwrap().doc;
    assert_eq!((doc.size.width, doc.size.height), (5, 3));

    let mut from_preset = PhotocraftApp::new(photocraft_engine::Session::new(), services(Arc::new(AtomicUsize::new(0)), true, false));
    let ctx = from_preset.ctx().clone();
    let dialog = crate::new_doc_ui::open(&mut from_preset);
    let new = from_preset.framework.dialogs.get_by_id::<HostedNewDocument>(dialog).unwrap();
    assert_eq!((new.options().size.width, new.options().size.height), (5, 3));
    from_preset.framework.dialogs.confirm::<HostedNewDocument>(&ctx);
    crate::new_doc_ui::take(&mut from_preset, &ctx);
    let doc = &from_preset.session.active().unwrap().doc;
    assert_eq!((doc.size.width, doc.size.height), (5, 3));
}
