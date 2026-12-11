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
    for (what, block) in [
        ("cut short", whole[..whole.len() - 10].to_vec()),
        ("only the header", whole[..10].to_vec()),
        ("another JUMBF type", wrong_type),
        ("a length past the block", too_long),
        ("a description past its superbox", description_too_long),
        ("no superbox", b"jumd c2pa garbage".to_vec()),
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
