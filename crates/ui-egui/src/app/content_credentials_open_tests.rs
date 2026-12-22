//! #16839: opening a file that carries Content Credentials follows Preferences › History & Content Credentials ›
//! Document Settings: None with Ask when opening asks "Enable Content Credentials (Beta)?", None without it opens them
//! off, and either Enable choice opens them on. A file without them never asks and opens them off. Automation never
//! asks, and a malformed or cut-short manifest store counts as none.

use std::sync::Arc;

use craft::ui::dialog::{PromptChoice, StackDialog as _, StandardPrompt};
use photocraft_engine::Session;
use serde_json::{Value, json};

use crate::dialogs::alerts;
use crate::open_prompt::{CREDENTIALS_HEADING, CREDENTIALS_TEXT, CREDENTIALS_TITLE, CredentialsTag};
use crate::{PhotocraftApp, Services, control};

/// A C2PA manifest store superbox (C2PA specification): `jumb`, then its `jumd` description with the store's type and
/// label, then `extra` bytes of content.
fn manifest_store(extra: usize) -> Vec<u8> {
    let mut jumd = Vec::new();
    jumd.extend_from_slice(b"jumd");
    jumd.extend_from_slice(&[0x63, 0x32, 0x70, 0x61, 0x00, 0x11, 0x00, 0x10, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]);
    jumd.push(0x03);
    jumd.extend_from_slice(b"c2pa\0");
    let jumd_len = (jumd.len() + 4) as u32;
    let total = (8 + jumd_len as usize + extra) as u32;
    let mut out = total.to_be_bytes().to_vec();
    out.extend_from_slice(b"jumb");
    out.extend_from_slice(&jumd_len.to_be_bytes());
    out.extend_from_slice(&jumd);
    out.extend(std::iter::repeat_n(0x5a, extra));
    out
}

/// The 33-byte superbox whose description ends right after its toggles byte: no label, which C2PA requires.
fn description_without_label() -> Vec<u8> {
    let mut out = 33u32.to_be_bytes().to_vec();
    out.extend_from_slice(b"jumb");
    out.extend_from_slice(&25u32.to_be_bytes());
    out.extend_from_slice(b"jumd");
    out.extend_from_slice(&[0x63, 0x32, 0x70, 0x61, 0x00, 0x11, 0x00, 0x10, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]);
    out.push(0x03);
    assert_eq!(out.len(), 33);
    out
}

/// A document as a file that carries Content Credentials reads: the `CAI ` block with a whole manifest store (after an
/// 8-byte header, not in the descriptor form of [`descriptor_block`]), and the flag `on` (a `.pcraft` saved with them on restores both).
fn carrying_document(on: bool) -> photocraft_doc::Document {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let mut doc = (*s.active().unwrap().doc).clone();
    doc.metadata.psd_global_blocks.push((*b"8BIM", *b"CAI ", Arc::new([vec![0, 0, 0, 3, 0, 0, 0, 0], manifest_store(64)].concat())));
    doc.content_credentials = on;
    doc
}

/// A PSD carrying `cai` as its `CAI ` block, or none.
fn psd(cai: Option<Vec<u8>>) -> Vec<u8> {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let mut doc = (*s.active().unwrap().doc).clone();
    if let Some(data) = cai {
        doc.metadata.psd_global_blocks.push((*b"8BIM", *b"CAI ", Arc::new(data)));
    }
    photocraft_io::export(&doc, "credentials.psd", &Default::default()).unwrap().bytes
}

/// A block with an 8-byte header before a whole manifest store.
fn with_credentials() -> Vec<u8> {
    psd(Some([vec![0, 0, 0, 3, 0, 0, 0, 0], manifest_store(64)].concat()))
}

fn app(document: &str, ask: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(
        Session::new(),
        Services {
            import: Some(Box::new(|name, bytes, opts| {
                photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
            })),
            ..Default::default()
        },
    );
    app.background_jobs = false;
    let values = json!({"historyLog.contentCredentials.document": document, "historyLog.contentCredentials.askWhenOpening": ask});
    app.run("prefs.set", json!({"values": values})).unwrap();
    app
}

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let (req, _rx) = control::ControlRequest::new(method, params);
    let ctx = app.ctx().clone();
    let reply = match control::handle(app, &ctx, &req) {
        control::Reply::Done(v) => v,
        _ => panic!("{method}: expected an immediate reply"),
    };
    ctx.run_ui(Default::default(), |ui| crate::dialogs::run(app, ui)).textures_delta.clear();
    reply
}

fn asking(app: &PhotocraftApp) -> bool {
    alerts::prompt_tagged::<CredentialsTag>(app).is_some()
}

/// The open documents' Content Credentials flags.
fn flags(app: &PhotocraftApp) -> Vec<bool> {
    app.session.documents().iter().map(|st| st.doc.content_credentials).collect()
}

fn ask_when_opening(app: &PhotocraftApp) -> bool {
    app.session.prefs().history_log.content_credentials.ask_when_opening
}

/// Answers the prompt with `choice` (`proceed`: Enable, `alternate`: Not now) and Don't show again `skip`.
fn answer(app: &mut PhotocraftApp, choice: &str, skip: bool) {
    let ctx = app.ctx().clone();
    let id = alerts::prompt_tagged::<CredentialsTag>(app).expect("the Content Credentials prompt is up");
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(skip)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

#[test]
fn opening_follows_the_document_settings_table() {
    let carrying = with_credentials();
    let plain = psd(None);
    // (document, ask when opening) → (prompt?, flag) for a file with credentials; a file without never asks, off.
    for (document, ask, prompt, on) in
        [("none", true, true, None), ("none", false, false, Some(false)), ("saved", true, false, Some(true)), ("all", false, false, Some(true))]
    {
        let mut app = app(document, ask);
        app.open_bytes("with.psd", &carrying).unwrap();
        assert_eq!(asking(&app), prompt, "{document} / {ask}: prompt");
        match on {
            Some(on) => assert_eq!(flags(&app), [on], "{document} / {ask}"),
            None => assert!(app.session.documents().is_empty(), "{document} / {ask}: the file waits for the answer"),
        }
        let mut app = self::app(document, ask);
        app.open_bytes("without.psd", &plain).unwrap();
        assert!(!asking(&app), "{document} / {ask}: a file without credentials never asks");
        assert_eq!(flags(&app), [false], "{document} / {ask}: without");
    }
}

#[test]
fn the_prompt_has_the_title_text_checkbox_and_buttons_with_enable_the_default() {
    let mut app = app("none", true);
    app.open_bytes("with.psd", &with_credentials()).unwrap();
    let host = app.framework.host();
    let prompt = app.framework.dialogs.get::<StandardPrompt>().expect("the prompt is open");
    assert_eq!(prompt.shown_title(host), CREDENTIALS_TITLE);
    assert_eq!(prompt.shown_message(host), CREDENTIALS_HEADING);
    assert_eq!(prompt.shown_paragraphs(host), [CREDENTIALS_TEXT]);
    assert_eq!(CREDENTIALS_TITLE, "Content Credentials (Beta)");
    assert_eq!(CREDENTIALS_HEADING, "Enable Content Credentials (Beta)?");
    assert!(CREDENTIALS_TEXT.starts_with("This document has Content Credentials attached to it. Edit, activity, or attribution"));
    let buttons = prompt.shown_buttons(host);
    assert_eq!(buttons, [(PromptChoice::Alternate, "Not now".to_string()), (PromptChoice::Proceed, "Enable".to_string())]);
    let fields = prompt.json_fields().unwrap();
    assert_eq!(fields["choice"], json!("proceed"), "Enable is the default");
    assert_eq!(fields["skip"], json!(false), "Don't show again starts unchecked");
}

#[test]
fn enable_opens_them_on_and_not_now_off_without_changing_preferences() {
    let mut app = app("none", true);
    app.open_bytes("with.psd", &with_credentials()).unwrap();
    answer(&mut app, "proceed", false);
    assert_eq!(flags(&app), [true], "Enable");
    assert!(!asking(&app));
    app.open_bytes("with.psd", &with_credentials()).unwrap();
    answer(&mut app, "alternate", false);
    assert_eq!(flags(&app), [true, false], "Not now");
    let prefs = app.session.prefs().history_log.content_credentials.clone();
    assert_eq!((prefs.document, prefs.ask_when_opening), (photocraft_engine::prefs::CredentialsDocuments::None, true));
}

#[test]
fn dont_show_again_with_not_now_turns_ask_when_opening_off() {
    let mut app = app("none", true);
    let before = app.session.prefs().clone();
    app.open_bytes("with.psd", &with_credentials()).unwrap();
    answer(&mut app, "alternate", true);
    assert_eq!(flags(&app), [false]);
    assert!(!ask_when_opening(&app), "Ask when opening is off");
    // No other preference changed.
    let mut expected = before;
    expected.history_log.content_credentials.ask_when_opening = false;
    assert_eq!(app.session.prefs().to_json(), expected.to_json());
    // A file already waiting behind the prompt follows the answer too.
    let mut queued = self::app("none", true);
    queued.open_bytes("first.psd", &with_credentials()).unwrap();
    queued.open_bytes("second.psd", &with_credentials()).unwrap();
    assert_eq!(queued.held_opens.len(), 2, "the second file waits behind the first's prompt");
    answer(&mut queued, "alternate", true);
    assert!(!asking(&queued), "no prompt for the waiting file");
    assert_eq!(flags(&queued), [false, false]);
    // The next open of the same file asks no more, and they stay off.
    app.open_bytes("with.psd", &with_credentials()).unwrap();
    assert!(!asking(&app));
    assert_eq!(flags(&app), [false, false]);
}

#[test]
fn dont_show_again_with_enable_and_the_close_button_change_no_preference() {
    // Don't show again with Enable was not measured: it opens them on and keeps the preference.
    let mut app = app("none", true);
    app.open_bytes("with.psd", &with_credentials()).unwrap();
    answer(&mut app, "proceed", true);
    assert_eq!(flags(&app), [true]);
    assert!(ask_when_opening(&app));
    // Closing the prompt counts as Not now.
    app.open_bytes("with.psd", &with_credentials()).unwrap();
    let id = alerts::prompt_tagged::<CredentialsTag>(&app).unwrap();
    assert_eq!(call(&mut app, "ui.dialog.cancel", json!({"dialog": id.value().to_string()}))["ok"], true);
    assert_eq!(flags(&app), [true, false], "closed: opened with them off");
    assert!(ask_when_opening(&app));
    assert!(!asking(&app));
}

#[test]
fn automation_opens_never_ask() {
    let carrying = with_credentials();
    let mut app = app("none", true);
    app.open_automation_bytes("with.psd", &carrying).unwrap();
    assert!(!asking(&app) && app.framework.dialogs.is_empty());
    assert_eq!(flags(&app), [false], "None + Ask: off");
    // The engine's open (CLI, MCP, scripts) neither.
    let mut s = Session::new();
    s.execute("prefs.set", json!({"values": {"historyLog.contentCredentials.document": "all"}})).unwrap();
    photocraft_engine::file_cmds::open_bytes_as(&mut s, "with.psd", &carrying, None, None).unwrap();
    assert!(s.active().unwrap().doc.content_credentials, "Enable for new and saved: on");
    let mut s = Session::new();
    photocraft_engine::file_cmds::open_bytes_as(&mut s, "with.psd", &carrying, None, None).unwrap();
    assert!(!s.active().unwrap().doc.content_credentials, "None + Ask: off");
    let mut app = self::app("saved", true);
    app.open_automation_bytes("with.psd", &carrying).unwrap();
    assert_eq!(flags(&app), [true], "Enable for saved: on");
}

#[test]
fn a_malformed_or_cut_short_manifest_opens_them_off_without_asking() {
    let whole = manifest_store(64);
    let mut wrong_type = whole.clone();
    wrong_type[12] ^= 0xff;
    let mut too_long = whole.clone();
    too_long[..4].copy_from_slice(&u32::MAX.to_be_bytes());
    // The description box says it is longer than the superbox around it.
    let mut description_too_long = whole.clone();
    description_too_long[8..12].copy_from_slice(&100u32.to_be_bytes());
    // The toggles byte, then the label `c2pa\0`, at these offsets of `manifest_store`'s output.
    let (toggles, nul) = (32, 37);
    let mut label_toggle_off = whole.clone();
    label_toggle_off[toggles] = 0x01;
    let mut unterminated_label = whole.clone();
    unterminated_label[nul] = b'x';
    let mut signature_missing = whole.clone();
    signature_missing[toggles] = 0x0b;
    // A whole description whose label is not the manifest store's `c2pa`.
    let mut other_label = whole.clone();
    other_label[toggles + 1..nul].copy_from_slice(b"nope");
    for (what, block) in [
        ("cut short", whole[..whole.len() - 10].to_vec()),
        ("only the header", whole[..10].to_vec()),
        ("another JUMBF type", wrong_type),
        ("a length past the block", too_long),
        ("a description past its superbox", description_too_long),
        ("no superbox", b"jumd c2pa garbage".to_vec()),
        ("a description that ends after its toggles", description_without_label()),
        ("a description without Label Present", label_toggle_off),
        ("a label without its terminating NUL", unterminated_label),
        ("a signature toggle without the signature", signature_missing),
        ("a label other than c2pa", other_label),
        ("empty", Vec::new()),
    ] {
        for (document, ask) in [("none", true), ("all", true)] {
            let mut app = app(document, ask);
            app.open_bytes("bad.psd", &psd(Some(block.clone()))).unwrap();
            assert!(!asking(&app), "{what} / {document}: no prompt");
            assert_eq!(flags(&app), [false], "{what} / {document}: off");
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_background_open_asks_before_the_document_opens() {
    let mut app = app("none", true);
    app.background_jobs = true;
    app.open_bytes("with.psd", &with_credentials()).unwrap();
    let jobs: Vec<_> = app.session.jobs().iter().map(|j| j.id).collect();
    for id in jobs {
        app.session.wait_job(id).unwrap();
    }
    let ctx = app.ctx().clone();
    crate::jobs_ui::tick(&mut app, &ctx);
    assert!(asking(&app), "the prompt is up");
    assert!(app.session.documents().is_empty(), "the file waits for the answer");
    answer(&mut app, "proceed", false);
    assert_eq!(flags(&app), [true]);

    // Under Enable for saved documents the background open turns them on without asking.
    let mut app = self::app("saved", true);
    app.background_jobs = true;
    app.open_bytes("with.psd", &with_credentials()).unwrap();
    let jobs: Vec<_> = app.session.jobs().iter().map(|j| j.id).collect();
    for id in jobs {
        app.session.wait_job(id).unwrap();
    }
    crate::jobs_ui::tick(&mut app, &ctx);
    assert!(!asking(&app));
    assert_eq!(flags(&app), [true]);
}

#[test]
fn none_opens_a_flag_the_file_restored_on_as_off() {
    for ask in [true, false] {
        let app = app("none", ask);
        let mut doc = carrying_document(true);
        assert!(photocraft_io::carries_content_credentials(&doc));
        let asks = photocraft_engine::file_cmds::content_credentials_on_open(&app.session, &mut doc);
        assert_eq!(asks, ask, "ask when opening {ask}");
        assert!(!doc.content_credentials, "None leaves them off (ask when opening {ask})");
    }
    // A file without a manifest store keeps its own flag.
    let app = app("none", true);
    let mut doc = carrying_document(true);
    doc.metadata.psd_global_blocks.clear();
    assert!(!photocraft_engine::file_cmds::content_credentials_on_open(&app.session, &mut doc));
    assert!(doc.content_credentials);
}

#[test]
fn saving_a_psd_that_keeps_its_manifest_store_says_it_could_not_be_updated() {
    let opts = photocraft_io::ExportOptions { document_save: true, ..Default::default() };
    let warned = |doc: &photocraft_doc::Document, name: &str| photocraft_io::export(doc, name, &opts).unwrap();
    let doc = carrying_document(true);
    for name in ["kept.psd", "kept.psb"] {
        let r = warned(&doc, name);
        assert!(r.warnings.iter().any(|w| w == photocraft_io::CONTENT_CREDENTIALS_NOT_UPDATED), "{name}: {:?}", r.warnings);
        assert!(!r.warnings.iter().any(|w| w == photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED), "{name}: {:?}", r.warnings);
        assert!(r.bytes.windows(4).any(|w| w == b"CAI "), "{name}: the block is kept");
    }
    // A PNG can't keep the block: it is written without them.
    let r = warned(&doc, "flat.png");
    assert!(r.warnings.iter().any(|w| w == photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED), "{:?}", r.warnings);
    // A PSD of a document without a store: nothing is kept.
    let mut plain = carrying_document(true);
    plain.metadata.psd_global_blocks.clear();
    let r = warned(&plain, "plain.psd");
    assert!(r.warnings.iter().any(|w| w == photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED), "{:?}", r.warnings);
}

/// A `CAI ` block in the descriptor form, the layout craft-psd's TIFF transcoder and ag-psd read: a 32-bit version (3),
/// then a versioned descriptor, here holding the manifest store as raw data (`tdta`), then 8 zero bytes.
fn descriptor_block() -> Vec<u8> {
    use craft_psd::descriptor::{Descriptor, Value, VersionedDescriptor};
    let descriptor = Descriptor::new("null").with("enab", Value::Boolean(true)).with("c2pa", Value::RawData(manifest_store(64)));
    [3u32.to_be_bytes().to_vec(), VersionedDescriptor::new(descriptor).to_bytes(), vec![0; 8]].concat()
}

/// [`carrying_document`] with `cai` (signed `signature`) as its only `CAI ` block, and a second layer, so a TIFF save
/// with layers on writes layer data.
fn layered_carrying(signature: [u8; 4], cai: Vec<u8>) -> photocraft_doc::Document {
    let mut doc = carrying_document(true);
    doc.metadata.psd_global_blocks = vec![(signature, *b"CAI ", Arc::new(cai))];
    let mut top = doc.layers[0].clone();
    top.name = "top".into();
    doc.layers.push(top);
    doc
}

/// Saves `doc` as a TIFF (`layers`: with layer data when it has any) and reopens it: the save's warnings and whether the
/// reopened file carries a manifest store.
fn tiff_round_trip(doc: &photocraft_doc::Document, layers: bool) -> (Vec<String>, bool) {
    let opts = photocraft_io::ExportOptions { document_save: true, tiff_layers: layers, ..Default::default() };
    let r = photocraft_io::export(doc, "credentials.tif", &opts).unwrap();
    let reopened = photocraft_io::import_with_options("credentials.tif", &r.bytes, &Default::default()).unwrap().document;
    (r.warnings, photocraft_io::carries_content_credentials(&reopened))
}

fn says(warnings: &[String], warning: &str) -> bool {
    warnings.iter().any(|w| w == warning)
}

/// A layered TIFF keeps a `CAI ` block in the descriptor form: the transcoder converts it to the layer data's
/// little-endian order, the reopened file carries the store, and the save says the credentials could not be updated,
/// as a PSD does.
#[test]
fn a_layered_tiff_save_keeps_a_descriptor_form_store_and_says_it_could_not_be_updated() {
    let doc = layered_carrying(*b"8BIM", descriptor_block());
    assert!(photocraft_io::carries_content_credentials(&doc));
    let (warnings, carries) = tiff_round_trip(&doc, true);
    assert!(says(&warnings, photocraft_io::CONTENT_CREDENTIALS_NOT_UPDATED), "{warnings:?}");
    assert!(!says(&warnings, photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED), "{warnings:?}");
    assert!(carries, "the reopened TIFF carries the store");
}

/// A flat TIFF has no layer data, so no global blocks: the store is not written, whatever the block's form.
#[test]
fn a_flat_tiff_save_says_the_credentials_could_not_be_attached() {
    let layered = layered_carrying(*b"8BIM", descriptor_block());
    // A lone Background writes no layer data even with layers on.
    let mut background = carrying_document(true);
    background.metadata.psd_global_blocks = layered.metadata.psd_global_blocks.clone();
    assert!(!photocraft_io::tiff_layers::would_write_layers(&background));
    for (name, doc, layers) in [("layers off", &layered, false), ("lone Background", &background, true)] {
        let (warnings, carries) = tiff_round_trip(doc, layers);
        assert!(says(&warnings, photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED), "{name}: {warnings:?}");
        assert!(!says(&warnings, photocraft_io::CONTENT_CREDENTIALS_NOT_UPDATED), "{name}: {warnings:?}");
        assert!(!carries, "{name}: the TIFF has no store");
    }
}

/// A `CAI ` block that isn't in the descriptor form (here the store after an 8-byte header) can't be read by the
/// transcoder, which drops it from a layered TIFF's little-endian layer data: the save says the credentials could not
/// be attached, and the reopened file carries none.
#[test]
fn a_layered_tiff_save_drops_a_block_the_transcoder_cannot_read_and_says_it_could_not_be_attached() {
    let doc = layered_carrying(*b"8BIM", [vec![0, 0, 0, 3, 0, 0, 0, 0], manifest_store(64)].concat());
    let (warnings, carries) = tiff_round_trip(&doc, true);
    if photocraft_codecs::tiff_writes_little_endian() {
        assert!(says(&warnings, photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED), "{warnings:?}");
        assert!(!says(&warnings, photocraft_io::CONTENT_CREDENTIALS_NOT_UPDATED), "{warnings:?}");
        assert!(!carries, "the TIFF has no store");
    }
}

/// A block kept as stored from a little-endian TIFF (a foreign-order signature) goes back into a layered TIFF as it was,
/// but a PSD save drops it: the PSD says the credentials could not be attached.
#[test]
fn a_foreign_order_block_stays_in_a_layered_tiff_and_leaves_a_psd() {
    let doc = layered_carrying(*b"MIB8", [vec![0, 0, 0, 3, 0, 0, 0, 0], manifest_store(64)].concat());
    assert!(photocraft_io::carries_content_credentials(&doc));
    let opts = photocraft_io::ExportOptions { document_save: true, ..Default::default() };
    let r = photocraft_io::export(&doc, "foreign.psd", &opts).unwrap();
    assert!(says(&r.warnings, photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED), "{:?}", r.warnings);
    assert!(!says(&r.warnings, photocraft_io::CONTENT_CREDENTIALS_NOT_UPDATED), "{:?}", r.warnings);
    if photocraft_codecs::tiff_writes_little_endian() {
        let (warnings, carries) = tiff_round_trip(&doc, true);
        assert!(says(&warnings, photocraft_io::CONTENT_CREDENTIALS_NOT_UPDATED), "{warnings:?}");
        assert!(carries, "the reopened TIFF carries the store");
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_background_open_that_asks_keeps_the_open_tabs_and_the_active_one() {
    let mut app = app("none", true);
    app.run("file.new", json!({"width": 4, "height": 4, "name": "A"})).unwrap();
    app.run("file.new", json!({"width": 4, "height": 4, "name": "B"})).unwrap();
    app.session.set_active(0);
    let ids = |app: &PhotocraftApp| app.session.documents().iter().map(|st| st.doc.id).collect::<Vec<_>>();
    let (before, active) = (ids(&app), app.session.active().unwrap().doc.id);
    app.background_jobs = true;
    app.open_bytes("with.psd", &with_credentials()).unwrap();
    let jobs: Vec<_> = app.session.jobs().iter().map(|j| j.id).collect();
    for id in jobs {
        app.session.wait_job(id).unwrap();
    }
    let ctx = app.ctx().clone();
    crate::jobs_ui::tick(&mut app, &ctx);
    assert!(asking(&app), "the prompt is up");
    assert_eq!(ids(&app), before, "the file waits outside the tabs");
    assert_eq!(app.session.active().unwrap().doc.id, active, "A stays active while the prompt is up");
    answer(&mut app, "proceed", false);
    assert_eq!(app.session.documents().len(), 3);
    assert!(flags(&app)[2], "the file opens with them on");
}

/// File › Revert reads the file again but keeps the Content Credentials flag the open set or the prompt answered, so
/// Revert and Open of the same file end the same way.
#[test]
fn revert_keeps_the_content_credentials_the_open_set() {
    let dir = std::env::temp_dir().join(format!("photocraft-cc-revert-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("with.psd").to_string_lossy().into_owned();
    let bytes = with_credentials();
    std::fs::write(&path, &bytes).unwrap();
    let on = |s: &Session| s.active().unwrap().doc.content_credentials;
    // Enable for saved documents: the open turns them on, and Revert keeps them on.
    let mut s = Session::new();
    s.execute("prefs.set", json!({"values": {"historyLog.contentCredentials.document": "saved"}})).unwrap();
    photocraft_engine::file_cmds::open_bytes_as(&mut s, &path, &bytes, None, Some(path.clone())).unwrap();
    assert!(on(&s), "opened on");
    s.execute("file.revert", json!({})).unwrap();
    assert!(on(&s), "Revert keeps them on");
    // None, answered Enable at the prompt: Revert keeps the answer.
    let mut s = Session::new();
    photocraft_engine::file_cmds::open_bytes_as(&mut s, &path, &bytes, None, Some(path.clone())).unwrap();
    assert!(!on(&s), "None opens them off");
    s.edit("Enable Content Credentials", |doc, _| {
        doc.content_credentials = true;
        Ok(())
    })
    .unwrap();
    s.execute("file.revert", json!({})).unwrap();
    assert!(on(&s), "Revert keeps the prompt's Enable");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `app.open` of a directory `.pcraft` follows the same rule as the other opens, without asking: under None a flag the
/// file restored on opens off, and under Enable for saved a carrying file opens on.
#[test]
fn app_open_of_a_directory_pcraft_follows_the_open_rule() {
    for (document, restored, expected) in [("none", true, false), ("saved", false, true)] {
        let mut app = app(document, true);
        let doc = carrying_document(restored);
        app.services.automation_open_pcraft = Some(Box::new(move |_path: &str| Ok(Some(("dir.pcraft".to_string(), doc.clone())))));
        let reply = call(&mut app, "app.open", json!({"path": "dir.pcraft"}));
        assert!(reply.get("error").is_none(), "{document}: {reply}");
        assert!(!asking(&app), "{document}: automation never asks");
        assert_eq!(flags(&app), [expected], "{document}, restored {restored}");
    }
}
