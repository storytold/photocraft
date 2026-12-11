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

/// A document as a file that carries Content Credentials reads: the `CAI ` block with a whole manifest store, and the
/// flag `on` (a `.pcraft` saved with them on restores both).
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

/// A TIFF, layered or flat, can't keep the store: a layered TIFF's layer data is little-endian, and the transcoder drops
/// the `CAI ` block, whose layout it doesn't know. So both say the credentials could not be attached, and the reopened
/// file carries none.
#[test]
fn a_tiff_save_says_the_credentials_could_not_be_attached_as_it_drops_the_store() {
    let mut doc = carrying_document(true);
    let mut top = doc.layers[0].clone();
    top.name = "top".into();
    doc.layers.push(top);
    for layers in [true, false] {
        let opts = photocraft_io::ExportOptions { document_save: true, tiff_layers: layers, ..Default::default() };
        let r = photocraft_io::export(&doc, "credentials.tif", &opts).unwrap();
        assert!(r.warnings.iter().any(|w| w == photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED), "layers {layers}: {:?}", r.warnings);
        assert!(!r.warnings.iter().any(|w| w == photocraft_io::CONTENT_CREDENTIALS_NOT_UPDATED), "layers {layers}: {:?}", r.warnings);
        let reopened = photocraft_io::import_with_options("credentials.tif", &r.bytes, &Default::default()).unwrap().document;
        assert_eq!(reopened.layers.len(), if layers { 2 } else { 1 }, "layers {layers}");
        assert!(!photocraft_io::carries_content_credentials(&reopened), "layers {layers}: the TIFF has no store");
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
