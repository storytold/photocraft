//! #16838 (first part): Preferences › History & Content Credentials keeps the Content Credentials (Beta): Document
//! Settings group's values, and each document carries a Content Credentials flag. With "new and saved documents" a new
//! document starts with it on. `.pcraft` keeps the flag, and a save of a document that has it on says the credentials
//! could not be attached, since PhotoCraft can't write them yet (#1050).

use serde_json::{Value, json};

use super::{Preferences, SECTIONS, Session};

fn credentials(s: &mut Session) -> Value {
    s.execute("prefs.get", json!({})).unwrap()["historyLog"]["contentCredentials"].clone()
}

fn set(s: &mut Session, path: &str, value: Value) -> crate::Result<Value> {
    s.execute("prefs.set", json!({"path": path, "value": value}))
}

fn new_document_flag(s: &mut Session) -> Value {
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("document.inspect", json!({})).unwrap()["contentCredentials"].clone()
}

#[test]
fn the_page_and_menu_entry_read_history_and_content_credentials() {
    let title = SECTIONS.iter().find(|(id, _)| *id == "historyLog").map(|(_, title)| *title);
    assert_eq!(title, Some("History & Content Credentials"));
    let spec = super::cmds::specs().into_iter().find(|c| c.id == "edit.preferences.historyLog").expect("the page's command keeps its id");
    assert_eq!(spec.label, "History & Content Credentials…");
}

#[test]
fn defaults_are_none_and_ask_when_opening() {
    let mut s = crate::session();
    assert_eq!(credentials(&mut s), json!({"document": "none", "askWhenOpening": true}));
    // The History Log settings are where they were.
    let log = s.execute("prefs.get", json!({})).unwrap()["historyLog"].clone();
    assert_eq!(log["enabled"], json!(false));
    assert_eq!(log["detail"], json!("concise"));
}

#[test]
fn prefs_set_takes_the_three_values_and_the_checkbox() {
    let mut s = crate::session();
    for value in ["saved", "all", "none"] {
        set(&mut s, "historyLog.contentCredentials.document", json!(value)).unwrap();
        assert_eq!(credentials(&mut s)["document"], json!(value));
    }
    set(&mut s, "historyLog.contentCredentials.askWhenOpening", json!(false)).unwrap();
    assert_eq!(credentials(&mut s)["askWhenOpening"], json!(false));
}

#[test]
fn an_unknown_value_is_an_error_and_changes_nothing() {
    let mut s = crate::session();
    set(&mut s, "historyLog.contentCredentials.document", json!("saved")).unwrap();
    for bad in [json!("everything"), json!(""), json!(2), json!(null), json!(["all"])] {
        assert!(set(&mut s, "historyLog.contentCredentials.document", bad.clone()).is_err(), "{bad} is refused");
    }
    assert!(set(&mut s, "historyLog.contentCredentials.askWhenOpening", json!("yes")).is_err());
    assert!(set(&mut s, "historyLog.contentCredentials.other", json!(true)).is_err());
    assert_eq!(credentials(&mut s), json!({"document": "saved", "askWhenOpening": true}));
}

#[test]
fn reset_section_restores_the_defaults() {
    let mut s = crate::session();
    set(&mut s, "historyLog.contentCredentials.document", json!("all")).unwrap();
    set(&mut s, "historyLog.contentCredentials.askWhenOpening", json!(false)).unwrap();
    s.execute("prefs.reset", json!({"path": "historyLog"})).unwrap();
    assert_eq!(credentials(&mut s), json!({"document": "none", "askWhenOpening": true}));
}

#[test]
fn saved_preferences_keep_the_values_and_older_ones_load_the_defaults() {
    let mut prefs = Preferences::default();
    prefs.history_log.content_credentials.document = super::CredentialsDocuments::All;
    prefs.history_log.content_credentials.ask_when_opening = false;
    let back: Preferences = serde_json::from_value(serde_json::to_value(&prefs).unwrap()).unwrap();
    assert_eq!(back.history_log.content_credentials, prefs.history_log.content_credentials);
    // A file from before the group: the History Log keys alone.
    let older: Preferences = serde_json::from_value(json!({"historyLog": {"enabled": true, "detail": "detailed"}})).unwrap();
    assert!(older.history_log.enabled);
    assert_eq!(older.history_log.content_credentials, super::ContentCredentials::default());
}

#[test]
fn only_new_and_saved_starts_a_new_document_with_credentials_on() {
    let mut s = crate::session();
    assert_eq!(new_document_flag(&mut s), json!(false), "none");
    set(&mut s, "historyLog.contentCredentials.document", json!("saved")).unwrap();
    assert_eq!(new_document_flag(&mut s), json!(false), "saved");
    set(&mut s, "historyLog.contentCredentials.document", json!("all")).unwrap();
    assert_eq!(new_document_flag(&mut s), json!(true), "all");
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("file.newFromClipboard", json!({})).unwrap();
    assert_eq!(s.execute("document.inspect", json!({})).unwrap()["contentCredentials"], json!(true), "from the clipboard");
    // Documents already open keep their own flag when the preference changes.
    set(&mut s, "historyLog.contentCredentials.document", json!("none")).unwrap();
    assert_eq!(s.execute("document.inspect", json!({})).unwrap()["contentCredentials"], json!(true));
    assert_eq!(new_document_flag(&mut s), json!(false), "none again");
}

#[test]
fn pcraft_keeps_the_flag_and_older_files_open_with_it_off() {
    let mut s = crate::session();
    set(&mut s, "historyLog.contentCredentials.document", json!("all")).unwrap();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let doc = (*s.active().unwrap().doc).clone();
    let opts = photocraft_io::ExportOptions::default();
    let on = photocraft_io::export(&doc, "on.pcraft", &opts).unwrap();
    assert!(on.warnings.iter().all(|w| w != photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED), "the native file keeps the flag itself");
    assert!(photocraft_io::import("on.pcraft", &on.bytes).unwrap().document.content_credentials);

    let mut off = doc;
    off.content_credentials = false;
    let off = photocraft_io::export(&off, "off.pcraft", &opts).unwrap();
    assert!(!photocraft_io::import("off.pcraft", &off.bytes).unwrap().document.content_credentials, "off, as files without the key open");
}

#[test]
fn new_from_clipboard_starts_with_credentials_off_whatever_the_preference() {
    let mut s = crate::session();
    set(&mut s, "historyLog.contentCredentials.document", json!("all")).unwrap();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("file.newFromClipboard", json!({})).unwrap();
    assert!(!s.active().unwrap().doc.content_credentials, "as on main: the preference applies to File › New only");
}

#[test]
fn only_a_document_save_says_credentials_could_not_be_attached() {
    let mut s = crate::session();
    set(&mut s, "historyLog.contentCredentials.document", json!("all")).unwrap();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let on = (*s.active().unwrap().doc).clone();
    let has = |r: &photocraft_io::ExportResult| r.warnings.iter().any(|w| w == photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED);
    let save = photocraft_io::ExportOptions { document_save: true, ..Default::default() };
    for name in ["a.psd", "a.png", "a.jpg", "a.tif"] {
        let r = photocraft_io::export(&on, name, &save).unwrap();
        assert!(has(&r), "Save of {name}: {:?}", r.warnings);
    }
    // A .pcraft save keeps the flag itself, so nothing is lost.
    assert!(!has(&photocraft_io::export(&on, "a.pcraft", &save).unwrap()));
    // Export As, Quick Export and batch outputs are not saves: no warning, as on main.
    let export = photocraft_io::ExportOptions::default();
    for name in ["a.psd", "a.png", "a.jpg", "a.tif"] {
        let r = photocraft_io::export(&on, name, &export).unwrap();
        assert!(!has(&r), "export of {name}: {:?}", r.warnings);
    }
    // With the flag off, a save is as before.
    let mut off = on;
    off.content_credentials = false;
    for name in ["a.psd", "a.png"] {
        assert!(!has(&photocraft_io::export(&off, name, &save).unwrap()), "{name}");
    }
}
