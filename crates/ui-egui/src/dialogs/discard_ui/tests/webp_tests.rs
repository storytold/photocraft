//! WebP Options on Save As and Save a Copy (#35748): Lossy (0–100) vs Lossless, live file size
//! readout, in-document canvas preview, remembering the last answer, explicit params that skip
//! the prompt, and action recording / playback.
use super::jpeg_tests::{parked, steps};
use super::*;
use crate::webp_options_ui::{REMEMBER_KEY, Remembered, WebpOptionsDialog};
use craft::automation::actions::ActionStep;
use craft::host::{Picked, ScriptedFiles};
use craft::ui::dialog::StackDialog as _;
use craft::ui::runtime::memory::saved_value;
use egui_kittest::kittest::Queryable;
use std::{cell::RefCell, rc::Rc, sync::Arc};

/// Each write: the path and the real WebP bytes written.
type Writes = Rc<RefCell<Vec<(String, Vec<u8>)>>>;

/// One 32×32 RGB document with varied pixels (so quality 0 vs 100 vs lossless visibly differ),
/// wired to the real WebP exporter and an in-memory writer, in a harness running the dialogs.
fn webp_app(to: &str) -> (Prompted, Writes) {
    let mut app = app_with_docs_over(0, Some(Arc::new(ScriptedFiles::answering([Picked::Paths(vec![to.into()])]))));
    app.run("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    if let Some(surface) = app.session.active_mut().and_then(|st| Arc::make_mut(st.doc_mut()).layers.first_mut()).and_then(|l| l.surface_mut()) {
        for y in 0..32i32 {
            for x in 0..32i32 {
                let r = ((x * 7 + y * 3) & 0xFF) as f32 / 255.0;
                let g = ((x * 11 + y * 13) & 0xFF) as f32 / 255.0;
                let b = ((x * 17 + y * 5) & 0xFF) as f32 / 255.0;
                surface.write_pixel(x, y, &[r, g, b, 1.0]);
            }
        }
    }
    app.sync_views();
    let writes: Writes = Rc::default();
    let written = writes.clone();
    app.services.export = Some(Box::new(|doc, path, settings| {
        photocraft_io::export(doc, path, &settings.io_options()).map(|r| (r.bytes, r.warnings)).map_err(|e| e.to_string())
    }));
    app.services.write = Some(Box::new(move |path, bytes| {
        written.borrow_mut().push((path.to_string(), bytes.to_vec()));
        Ok(())
    }));
    let h = egui_kittest::Harness::builder().with_size(egui::vec2(800.0, 600.0)).with_context(app.ctx().clone()).build_ui_state(
        |ui, app| {
            crate::dialogs::run(app, ui);
            app.poll_file_dialog();
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    craft::ui::testing::windows::set_os(&h.ctx, craft::host::target::Os::Windows);
    (h, writes)
}

fn webp_fields(h: &Prompted) -> Value {
    h.state().framework.dialogs.get::<WebpOptionsDialog>().and_then(|d| d.json_fields()).expect("WebP Options dialog is open")
}

fn set_webp_field(h: &mut Prompted, field: &str, value: Value) {
    let ctx = h.ctx.clone();
    let id = h.state().framework.dialogs.get::<WebpOptionsDialog>().expect("WebP Options dialog is open").id();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, value).unwrap();
    h.run_steps(2);
}

/// Save As to `.webp` opens WebP Options, supports Lossy all the way from 0 to 100 as well as
/// Lossless, reports a real file size, and writes the corresponding WebP bitstream.
#[test]
fn save_as_to_webp_asks_for_webp_options_and_writes_lossy_and_lossless() {
    let (mut h, writes) = webp_app("unused.webp");
    h.state_mut().save_as(Some("low.webp".into())).unwrap();
    h.run_steps(2);
    assert_eq!(parked(&h), Some(("low.webp".to_string(), false)));
    assert!(h.query_all_by_label("WebP Options").next().is_some());
    assert!(writes.borrow().is_empty(), "nothing is written before OK");
    assert!(h.state_mut().save_as(Some("other.webp".into())).is_err(), "one save at a time");

    // Choose Lossy at quality 0.
    set_webp_field(&mut h, "compression", json!("lossy"));
    set_webp_field(&mut h, "quality", json!(0));
    let f = webp_fields(&h);
    assert_eq!((f["compression"].as_str(), f["lossless"].as_bool(), f["quality"].as_u64()), (Some("lossy"), Some(false), Some(0)));
    assert!(f["sizeBytes"].as_u64().is_some_and(|n| n > 0), "size readout computed: {f}");
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(h.state().parked_save.is_none());

    // Save As again: remembers Lossy at quality 0; switch to quality 100.
    h.state_mut().save_as(Some("high.webp".into())).unwrap();
    h.run_steps(2);
    assert_eq!((webp_fields(&h)["lossless"].as_bool(), webp_fields(&h)["quality"].as_u64()), (Some(false), Some(0)));
    set_webp_field(&mut h, "quality", json!(100));
    h.key_press(Key::Enter);
    h.run_steps(3);

    // Save As again: switch to Lossless.
    h.state_mut().save_as(Some("lossless.webp".into())).unwrap();
    h.run_steps(2);
    set_webp_field(&mut h, "compression", json!("lossless"));
    h.key_press(Key::Enter);
    h.run_steps(3);

    let saved = writes.borrow();
    assert_eq!(saved.len(), 3);
    assert_eq!(saved[0].0, "low.webp");
    assert_eq!(saved[1].0, "high.webp");
    assert_eq!(saved[2].0, "lossless.webp");
    assert!(saved[0].1.windows(4).any(|w| w == b"VP8 "), "quality 0 writes lossy VP8");
    assert!(saved[1].1.windows(4).any(|w| w == b"VP8 "), "quality 100 writes lossy VP8");
    assert!(saved[2].1.windows(4).any(|w| w == b"VP8L"), "lossless writes VP8L");
    assert!(saved[0].1.len() < saved[1].1.len(), "quality 0 ({}) should be smaller than quality 100 ({})", saved[0].1.len(), saved[1].1.len());

    let remembered: Remembered = saved_value(&h.ctx, &REMEMBER_KEY);
    assert_eq!(remembered.lossless, Some(true));
    assert_eq!(remembered.quality, Some(100));
}

/// Live in-document preview shows the round-tripped WebP image on the canvas while Preview is
/// checked, restores the original when unchecked, and restores & writes nothing on Cancel.
#[test]
fn webp_options_preview_in_document_and_cancel() {
    let (mut h, writes) = webp_app("unused.webp");
    let orig_surface = h.state().session.active().unwrap().doc.layers[0].surface().unwrap().clone();
    let orig_px = orig_surface.pixel(15, 15);

    h.state_mut().save_as(Some("preview.webp".into())).unwrap();
    h.run_steps(2);
    set_webp_field(&mut h, "compression", json!("lossy"));
    set_webp_field(&mut h, "quality", json!(0));
    set_webp_field(&mut h, "preview", json!(true));
    h.run_steps(2);

    // Canvas display_doc shows the WebP-compressed preview (non-zero preview key, lossy pixels).
    let (shown_doc, preview_key) = crate::canvas::display_doc(h.state_mut(), 0);
    assert_ne!(preview_key, 0, "in-document WebP preview is active on the canvas");
    let preview_px = shown_doc.layers[0].surface().unwrap().pixel(15, 15);
    assert_ne!(preview_px, orig_px, "quality 0 WebP preview visibly differs from the uncompressed original");

    // Unchecking Preview restores the original document on the canvas immediately.
    set_webp_field(&mut h, "preview", json!(false));
    let (_, key_off) = crate::canvas::display_doc(h.state_mut(), 0);
    assert_eq!(key_off, 0, "unchecking Preview restores the original document");

    // Re-checking Preview and pressing Escape (Cancel) writes nothing and restores the canvas.
    set_webp_field(&mut h, "preview", json!(true));
    assert_ne!(crate::canvas::display_doc(h.state_mut(), 0).1, 0);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.state().parked_save.is_none());
    assert!(writes.borrow().is_empty(), "Cancel writes nothing");
    assert_eq!(crate::canvas::display_doc(h.state_mut(), 0).1, 0, "Cancel restores the original document");
}

/// Save a Copy to `.webp` prompts, records the WebP choices in the action, and replays without
/// prompting.
#[test]
fn save_a_copy_to_webp_records_and_replays_without_prompt() {
    let (mut h, writes) = webp_app("copy.webp");
    h.state_mut().run("actions.record", json!({})).unwrap();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.saveACopy", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(parked(&h), Some(("copy.webp".to_string(), true)));
    set_webp_field(&mut h, "compression", json!("lossy"));
    set_webp_field(&mut h, "quality", json!(42));
    h.key_press(Key::Enter);
    h.run_steps(3);
    h.state_mut().run("actions.stop", json!({})).unwrap();

    assert_eq!(writes.borrow().len(), 1);
    assert!(writes.borrow()[0].1.windows(4).any(|w| w == b"VP8 "));
    assert_eq!(steps(&h), &vec![ActionStep::new("file.saveACopy", json!({"path": "copy.webp", "webpLossless": false, "webpQuality": 42}))]);

    // Replay writes the same file without opening WebP Options.
    writes.borrow_mut().clear();
    let played = h.state_mut().run("actions.play", json!({"action": 0})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    h.run_steps(2);
    assert!(h.state().parked_save.is_none());
    assert_eq!(writes.borrow().len(), 1);
    assert!(writes.borrow()[0].1.windows(4).any(|w| w == b"VP8 "));
}

/// Re-saving an opened WebP starts at its own encoding (`file_encoding`), whether lossy or lossless,
/// and confirming it unchanged preserves the previously remembered defaults for new documents.
#[test]
fn resaving_an_opened_webp_starts_at_its_own_encoding() {
    let (mut h, _writes) = webp_app("unused.webp");
    // Seed a remembered choice from a normal document save (lossy at quality 30).
    h.state_mut().save_as(Some("seed.webp".into())).unwrap();
    h.run_steps(2);
    set_webp_field(&mut h, "compression", json!("lossy"));
    set_webp_field(&mut h, "quality", json!(30));
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(saved_value::<Remembered>(&h.ctx, &REMEMBER_KEY).quality, Some(30));

    {
        let doc = Arc::make_mut(h.state_mut().session.active_mut().unwrap().doc_mut());
        doc.file_encoding.webp_lossless = Some(false);
        doc.file_encoding.webp_quality = Some(60);
    }
    h.state_mut().save_as(Some("again.webp".into())).unwrap();
    h.run_steps(2);
    let f = webp_fields(&h);
    assert_eq!((f["lossless"].as_bool(), f["quality"].as_u64()), (Some(false), Some(60)));
    // Confirming unchanged keeps the previously remembered defaults (lossy, 30).
    h.key_press(Key::Enter);
    h.run_steps(3);
    let kept: Remembered = saved_value(&h.ctx, &REMEMBER_KEY);
    assert_eq!((kept.lossless, kept.quality), (Some(false), Some(30)), "unchanged opened WebP does not overwrite remembered defaults");

    {
        let doc = Arc::make_mut(h.state_mut().session.active_mut().unwrap().doc_mut());
        doc.file_encoding.webp_lossless = Some(true);
        doc.file_encoding.webp_quality = None;
    }
    h.state_mut().save_as(Some("again2.webp".into())).unwrap();
    h.run_steps(2);
    assert_eq!(webp_fields(&h)["lossless"].as_bool(), Some(true));
    h.key_press(Key::Enter);
    h.run_steps(3);
    let kept2: Remembered = saved_value(&h.ctx, &REMEMBER_KEY);
    assert_eq!((kept2.lossless, kept2.quality), (Some(false), Some(30)), "unchanged lossless opened WebP does not overwrite remembered defaults");
}

/// Explicit `webpLossless` / `webpQuality` params and legacy `quality` (0–12) bypass WebP Options
/// and reach the encoder, and automation can also open, configure and confirm WebP Options through
/// `format_prompts::open`.
#[test]
fn explicit_params_bypass_prompt_and_automation_drives_webp_options() {
    let (mut h, writes) = webp_app("unused.webp");
    let choices = crate::FormatChoices::from_params(&json!({"webpLossless": false, "webpQuality": 25}), "file.saveAs").unwrap();
    h.state_mut().save_as_with(Some("direct.webp".into()), choices).unwrap();
    h.run_steps(2);
    assert!(h.state().parked_save.is_none(), "explicit WebP params bypass the dialog");
    assert_eq!(writes.borrow().len(), 1);
    assert!(writes.borrow()[0].1.windows(4).any(|w| w == b"VP8 "));

    // Legacy `quality` (0–12) bypasses WebP Options and writes lossy VP8 at the mapped quality
    // rather than silently writing lossless VP8L.
    writes.borrow_mut().clear();
    let legacy_low = crate::FormatChoices::from_params(&json!({"quality": 0}), "file.saveAs").unwrap();
    let legacy_high = crate::FormatChoices::from_params(&json!({"quality": 12}), "file.saveAs").unwrap();
    h.state_mut().save_as_with(Some("legacy_low.webp".into()), legacy_low).unwrap();
    h.state_mut().save_as_with(Some("legacy_high.webp".into()), legacy_high).unwrap();
    h.run_steps(2);
    assert!(h.state().parked_save.is_none(), "legacy quality bypasses WebP Options");
    assert_eq!(writes.borrow().len(), 2);
    assert!(writes.borrow()[0].1.windows(4).any(|w| w == b"VP8 "), "legacy quality 0 writes lossy VP8");
    assert!(writes.borrow()[1].1.windows(4).any(|w| w == b"VP8 "), "legacy quality 12 writes lossy VP8");
    assert!(
        writes.borrow()[0].1.len() < writes.borrow()[1].1.len(),
        "legacy quality 0 ({}) should be smaller than legacy quality 12 ({})",
        writes.borrow()[0].1.len(),
        writes.borrow()[1].1.len()
    );

    // Automation `formatOptions` with `format: "webp"` opens WebP Options.
    writes.borrow_mut().clear();
    let ctx = h.ctx.clone();
    let id = crate::format_prompts::open(h.state_mut(), &ctx, &json!({"format": "webp", "path": "auto.webp"})).unwrap();
    h.run_steps(2);
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "compression", json!("lossless")).unwrap();
    h.state_mut().framework.dialogs.confirm::<WebpOptionsDialog>(&ctx);
    crate::webp_options_ui::take(h.state_mut(), &ctx);
    assert!(h.state().parked_save.is_none());
    assert_eq!(writes.borrow().len(), 1);
    assert_eq!(writes.borrow()[0].0, "auto.webp");
    assert!(writes.borrow()[0].1.windows(4).any(|w| w == b"VP8L"));
}
