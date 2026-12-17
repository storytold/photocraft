//! #13938: File > Import > WIA Support… with no WIA device answers the menu item with the
//! "WIA Support" error alert instead of doing nothing. The active document stays unchanged, and
//! with no document open none is created. The cases the reference application was not measured
//! with — off Windows, and a result that reports devices — keep today's silent path.

use serde_json::{Value, json};

#[cfg(target_os = "windows")]
use craft::ui::dialog::StackDialog;
#[cfg(target_os = "windows")]
use egui::{Key, accesskit::Role, vec2};
#[cfg(target_os = "windows")]
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

use crate::PhotocraftApp;
use crate::menus::invoke;

/// The alert's message while device enumeration is not wired: the engine reports
/// `enumerated: false`, so the alert says the search is not available instead of blaming a device
/// it never queried. Only the Windows tests read it; off Windows the item opens nothing.
#[cfg(target_os = "windows")]
const MESSAGE: &str = "PhotoCraft cannot search for WIA devices yet.";

/// An app without a document, or with a 60 x 40 white one.
fn app_with(document: bool) -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    if document {
        app.run("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
    }
    app.sync_views();
    let ctx = app.ctx().clone();
    (app, ctx)
}

/// The messages of the plain alerts open on the host: the house `HostedAlert` keys as "alert".
fn alert_messages(app: &PhotocraftApp) -> Vec<String> {
    app.framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .filter(|d| d.key.as_deref() == Some("alert"))
        .filter_map(|d| d.fields.as_ref()?.get("message").and_then(Value::as_str).map(str::to_string))
        .collect()
}

/// History states and layer count of the active document. Only the Windows tests read it.
#[cfg(target_os = "windows")]
fn doc_state(app: &PhotocraftApp) -> (usize, usize) {
    let st = app.session.active().expect("a document");
    (st.history.past_len(), st.doc.layers.len())
}

/// Without a document: the alert answers the menu item, and no document is created.
#[cfg(target_os = "windows")]
#[test]
fn no_device_without_a_document_shows_the_alert_and_creates_no_document() {
    let (mut app, ctx) = app_with(false);
    let r = invoke(&mut app, &ctx, "file.import.wiaSupport", json!({})).unwrap();
    assert_eq!(r["available"], json!(true), "the command still answers the click");
    assert_eq!(alert_messages(&app), vec![MESSAGE.to_string()], "the alert answers the menu item");
    assert!(app.session.active().is_none(), "no document is created");
}

/// With a document: the alert answers the menu item; same document, no History state,
/// the layers unchanged.
#[cfg(target_os = "windows")]
#[test]
fn no_device_with_a_document_shows_the_alert_and_leaves_it_unchanged() {
    let (mut app, ctx) = app_with(true);
    let before = doc_state(&app);
    let id = app.session.active().expect("a document").doc.id;
    invoke(&mut app, &ctx, "file.import.wiaSupport", json!({})).unwrap();
    assert_eq!(alert_messages(&app), vec![MESSAGE.to_string()], "the alert answers the menu item");
    let st = app.session.active().expect("the document stays open");
    assert_eq!(st.doc.id, id, "the same document");
    assert_eq!((st.history.past_len(), st.doc.layers.len()), before, "no History state, the layers unchanged");
}

/// OK closes the alert and leaves the document unchanged.
#[cfg(target_os = "windows")]
#[test]
fn ok_closes_the_alert_and_the_document_stays_unchanged() {
    let (mut app, ctx) = app_with(true);
    let before = doc_state(&app);
    invoke(&mut app, &ctx, "file.import.wiaSupport", json!({})).unwrap();
    let alert = app.framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some("alert")).expect("the alert is open").id;
    crate::dialogs::confirm(&mut app, &ctx, alert).expect("OK answers the alert");
    assert!(alert_messages(&app).is_empty(), "OK closes the alert");
    assert_eq!(doc_state(&app), before, "the document is unchanged");
}

/// Mount the real app and invoke the menu through the same path as a click.
#[cfg(target_os = "windows")]
fn mounted_alert(document: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        if document {
            app.run("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
        }
        app
    });
    h.run_steps(3);
    let ctx = h.ctx.clone();
    invoke(h.state_mut(), &ctx, "file.import.wiaSupport", json!({})).unwrap();
    h.run_steps(4);
    h
}

/// Escape leaves the notice open. Pointer, Enter and Space still answer the focused OK.
#[cfg(target_os = "windows")]
#[test]
fn wia_requires_ok_without_changing_the_document() {
    crate::i18n::with_language(crate::i18n::Lang::EN, || {
        for document in [false, true] {
            for answer in [None, Some(Key::Enter), Some(Key::Space)] {
                let mut h = mounted_alert(document);
                let before = h.state().session.active().map(|st| (st.doc.id, st.history.past_len(), st.doc.layers.len()));
                let alert = h.get_by_role(Role::AlertDialog);
                assert!(alert.query_by_role_and_label(Role::Button, "Close").is_none(), "no title-bar close button");
                assert!(alert.get_by_label("OK").is_focused(), "OK receives initial focus");
                h.key_press(Key::Escape);
                h.run_steps(4);
                assert_eq!(alert_messages(h.state()), [MESSAGE], "Escape leaves the same notice open");
                if let Some(key) = answer {
                    h.key_press(key);
                } else {
                    h.get_by_role(Role::AlertDialog).get_by_label("OK").click();
                }
                h.run_steps(4);
                assert!(alert_messages(h.state()).is_empty(), "OK answers the notice");
                assert_eq!(h.state().session.active().map(|st| (st.doc.id, st.history.past_len(), st.doc.layers.len())), before);
            }
        }
    });
}

/// Other alerts keep the shared default Escape behavior.
#[cfg(target_os = "windows")]
#[test]
fn ordinary_alert_still_closes_on_escape() {
    crate::i18n::with_language(crate::i18n::Lang::EN, || {
        let mut h = mounted_alert(false);
        let id = h.state().framework.dialogs.get::<craft::ui::dialog::HostedAlert>().unwrap().id();
        let ctx = h.ctx.clone();
        crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
        crate::dialogs::alerts::alert(h.state_mut(), "Ordinary notice");
        h.run_steps(4);
        assert_eq!(alert_messages(h.state()), ["Ordinary notice"]);
        h.key_press(Key::Escape);
        h.run_steps(4);
        assert!(alert_messages(h.state()).is_empty());
    });
}

/// Off Windows the menu item keeps today's behaviour: the command answers that the feature is
/// unavailable, with no alert and no document (not measured in the reference application).
#[cfg(not(target_os = "windows"))]
#[test]
fn off_windows_the_menu_item_keeps_todays_silent_path() {
    let (mut app, ctx) = app_with(false);
    let r = invoke(&mut app, &ctx, "file.import.wiaSupport", json!({})).unwrap();
    assert_eq!(r["available"], json!(false), "the engine reports the feature unavailable");
    assert!(alert_messages(&app).is_empty(), "no alert off Windows");
    assert!(app.session.active().is_none(), "no document is created");
}

/// Only a result that reports an empty device list opens the alert: once real enumeration names
/// a device, the menu item is silent as it is today, and a result without the list changes nothing.
/// The "check the device" advice belongs to an empty list from a real enumeration only; without
/// one (today's builds) a connected scanner is missed too, so the alert must not blame the device.
/// The helper it pins belongs to the Windows arm.
#[cfg(target_os = "windows")]
#[test]
fn only_an_empty_device_list_reads_as_no_device() {
    let searched = invoke::wia_no_device_text(&json!({"enumerated": true, "devices": []})).expect("an empty list reports no device");
    assert_eq!(searched.0, "No WIA-compatible device was found.");
    assert!(searched.1.contains("connected"), "a real empty search asks to check the device: {}", searched.1);
    let not_searched = invoke::wia_no_device_text(&json!({"enumerated": false, "devices": []})).expect("the alert still answers the click");
    assert_ne!(not_searched, searched, "an empty list nobody searched does not read as a measured missing device");
    assert!(!not_searched.1.contains("switched on"), "no advice to check a device that was never queried: {}", not_searched.1);
    assert!(invoke::wia_no_device_text(&json!({"devices": ["WIA Imaging Device"]})).is_none(), "a reported device stays silent");
    assert!(invoke::wia_no_device_text(&json!({})).is_none(), "a result without the list changes nothing");
}
