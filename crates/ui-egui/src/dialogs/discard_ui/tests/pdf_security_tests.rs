//! #31009: the Security section of Save as PDF: a password to open the file and a permissions
//! password with its limits, each typed twice, masked, never remembered or recorded.
use super::*;
use crate::pdf_options_ui::PdfOptionsDialog;
use craft::host::{Picked, ScriptedFiles};
use craft::ui::dialog::StackDialog as _;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_io::{PdfEncryption, PdfSecurity};
use std::{cell::RefCell, rc::Rc, sync::Arc};

/// Each write: the path and the security its export was asked for.
type Writes = Rc<RefCell<Vec<(String, Option<PdfSecurity>)>>>;

/// One document in a harness running the dialogs and answering a save dialog with `to`; its
/// exports record the security they were asked for (with the passwords, in this test only).
fn app(to: &str) -> (Prompted, Writes) {
    let mut app = app_with_docs_over(1, Some(Arc::new(ScriptedFiles::answering([Picked::Paths(vec![to.into()])]))));
    let asked: Writes = Rc::default();
    let writes: Writes = Rc::default();
    let (seen, written) = (asked.clone(), writes.clone());
    app.services.export = Some(Box::new(move |_, _, settings| {
        seen.borrow_mut().push((String::new(), settings.pdf_security.clone()));
        Ok((Vec::new(), Vec::new()))
    }));
    app.services.write = Some(Box::new(move |path, _| {
        let security = asked.borrow_mut().pop().and_then(|(_, s)| s);
        written.borrow_mut().push((path.to_string(), security));
        Ok(())
    }));
    let builder = egui_kittest::Harness::builder().with_size(egui::vec2(900.0, 900.0)).with_context(app.ctx().clone());
    let builder = if std::env::var_os("PHOTOCRAFT_PDF_SNAPSHOTS").is_some() { builder.wgpu() } else { builder };
    let h = builder.build_ui_state(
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

fn capture(h: &mut Prompted, name: &str) {
    if let Some(dir) = std::env::var_os("PHOTOCRAFT_PDF_SNAPSHOTS") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        h.render().unwrap().save(dir.join(format!("{name}.png"))).unwrap();
    }
}

fn ask(h: &mut Prompted) {
    h.state_mut().save_as(None).unwrap();
    h.run_steps(3);
    assert!(open(h), "Save as PDF asks");
}

fn open(h: &Prompted) -> bool {
    h.state().framework.dialogs.is_open::<PdfOptionsDialog>()
}

fn fields(h: &Prompted) -> Value {
    h.state().framework.dialogs.get::<PdfOptionsDialog>().and_then(|d| d.json_fields()).expect("Save as PDF is open")
}

fn try_set(h: &mut Prompted, field: &str, value: Value) -> Result<(), String> {
    let ctx = h.ctx.clone();
    let id = h.state().framework.dialogs.get::<PdfOptionsDialog>().expect("Save as PDF is open").id();
    let set = h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, value);
    h.run_steps(2);
    set
}

fn set(h: &mut Prompted, field: &str, value: Value) {
    try_set(h, field, value).unwrap();
}

fn save_pdf(h: &mut Prompted) {
    h.get_by_label("Save PDF").click();
    h.run_steps(3);
}

fn disabled(h: &Prompted, name: &str) -> bool {
    h.get_by_label(name).accesskit_node().is_disabled()
}

/// Both passwords typed twice, on the Security section.
fn both_passwords(h: &mut Prompted, open: &str, permissions: &str) {
    set(h, "section", json!("security"));
    set(h, "pdfSecurityOpen", json!(true));
    set(h, "pdfOpenPassword", json!(open));
    set(h, "pdfOpenPasswordRetype", json!(open));
    set(h, "pdfSecurityPermissions", json!(true));
    set(h, "pdfPermissionsPassword", json!(permissions));
    set(h, "pdfPermissionsPasswordRetype", json!(permissions));
}

fn holds_a_secret(v: &Value) -> bool {
    let text = v.to_string();
    text.contains("hunter2") || text.contains("swordfish")
}

#[test]
fn the_security_page_sits_between_output_and_summary() {
    let (mut h, writes) = app("t.pdf");
    ask(&mut h);
    set(&mut h, "section", json!("security"));
    assert_eq!(fields(&h)["section"], "security");
    capture(&mut h, "31009-security");
    // Nothing on: a plain PDF as before.
    let f = fields(&h);
    assert_eq!(
        (f["pdfSecurityOpen"].as_bool(), f["pdfSecurityPermissions"].as_bool(), f["compatibility"].as_str()),
        (Some(false), Some(false), Some("PDF 1.4"))
    );
    save_pdf(&mut h);
    assert_eq!(writes.borrow().as_slice(), &[("t.pdf".to_string(), None)]);
}

#[test]
fn limits_are_greyed_until_the_permissions_password_is_on() {
    let (mut h, _) = app("t.pdf");
    ask(&mut h);
    set(&mut h, "section", json!("security"));
    let limits = ["Allow copying the content", "Allow screen readers to read the text", "Leave the metadata unencrypted"];
    for name in limits {
        assert!(disabled(&h, name), "{name} is greyed without a permissions password");
    }
    set(&mut h, "pdfSecurityPermissions", json!(true));
    for name in limits {
        assert!(!disabled(&h, name), "{name} is enabled with a permissions password");
    }
    // 128-bit RC4 (PDF 1.4) always encrypts the metadata.
    set(&mut h, "pdfEncryption", json!("rc4-128"));
    assert!(disabled(&h, "Leave the metadata unencrypted"));
    capture(&mut h, "31009-security-permissions");
}

#[test]
fn allowing_copying_shows_screen_readers_allowed_and_greyed() {
    let (mut h, _) = app("t.pdf");
    ask(&mut h);
    set(&mut h, "section", json!("security"));
    set(&mut h, "pdfSecurityPermissions", json!(true));
    let readers = "Allow screen readers to read the text";
    assert!(!disabled(&h, readers));
    assert_eq!(fields(&h)["pdfScreenReaders"], false);
    set(&mut h, "pdfCopy", json!(true));
    assert!(disabled(&h, readers), "copying already allows what a screen reader reads");
    assert_eq!(fields(&h)["pdfScreenReaders"], true);
    assert!(h.get_by_label(readers).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True), "the drawn box is ticked");
    let e = try_set(&mut h, "pdfScreenReaders", json!(false)).unwrap_err();
    assert!(e.contains("pdfScreenReaders"), "{e}");
}

#[test]
fn a_wrong_retype_empties_it_and_keeps_the_dialog() {
    let (mut h, writes) = app("t.pdf");
    ask(&mut h);
    both_passwords(&mut h, "hunter2", "swordfish");
    set(&mut h, "pdfPrinting", json!("low"));
    set(&mut h, "pdfOpenPasswordRetype", json!("hunter3"));
    assert_eq!(fields(&h)["problem"], Value::Null, "Save PDF stays enabled: the Re-type is checked when it is pressed");
    save_pdf(&mut h);
    assert!(open(&h) && writes.borrow().is_empty(), "still asking, nothing written");
    let f = fields(&h);
    assert_eq!((f["retypeRefused"].as_bool(), f["retypeMismatch"].as_bool()), (Some(true), Some(true)), "{f}");
    assert_eq!(f["pdfPrinting"], "low", "the other settings are kept");
    assert!(h.query_by_label_contains("The re-typed password doesn't match").is_some(), "the dialog says so");
    capture(&mut h, "31009-retype-refused");
    // The emptied field is typed again: the save goes through.
    set(&mut h, "pdfOpenPasswordRetype", json!("hunter2"));
    save_pdf(&mut h);
    assert!(!open(&h));
    let w = writes.borrow();
    let security = w.first().and_then(|(_, s)| s.clone()).expect("a protected save");
    assert_eq!(security.open.as_ref().map(|pw| pw.expose()), Some("hunter2"));
    assert_eq!(security.permissions.as_ref().map(|(pw, l)| (pw.expose(), l.printing)), Some(("swordfish", photocraft_io::PdfPrinting::LowResolution)));
    assert_eq!(security.encryption, PdfEncryption::Aes256, "256-bit AES by default");
}

/// `ui.dialog.confirm` takes the same path as Save PDF.
#[test]
fn confirm_refuses_a_wrong_retype_too() {
    let (mut h, writes) = app("t.pdf");
    ask(&mut h);
    both_passwords(&mut h, "hunter2", "swordfish");
    set(&mut h, "pdfPermissionsPasswordRetype", json!("sword"));
    let ctx = h.ctx.clone();
    assert!(!h.state_mut().framework.dialogs.confirm::<PdfOptionsDialog>(&ctx), "not confirmed");
    assert_eq!(fields(&h)["retypeRefused"], true);
    h.run_steps(2);
    assert!(open(&h) && writes.borrow().is_empty());
}

#[test]
fn empty_or_equal_passwords_block_save_pdf() {
    let (mut h, writes) = app("t.pdf");
    ask(&mut h);
    set(&mut h, "section", json!("security"));
    set(&mut h, "pdfSecurityOpen", json!(true));
    assert!(fields(&h)["problem"].as_str().is_some_and(|p| p.contains("Type a password")), "{}", fields(&h));
    both_passwords(&mut h, "hunter2", "hunter2");
    let problem = fields(&h)["problem"].as_str().unwrap_or_default().to_owned();
    assert!(problem.contains("must be different") && !problem.contains("hunter2"), "{problem}");
    save_pdf(&mut h);
    assert!(open(&h) && writes.borrow().is_empty(), "still asking, nothing written");
    capture(&mut h, "31009-equal-refused");
}

#[test]
fn passwords_are_masked_and_not_in_json_fields() {
    let (mut h, _) = app("t.pdf");
    ask(&mut h);
    both_passwords(&mut h, "hunter2", "swordfish");
    let f = fields(&h);
    assert!(!holds_a_secret(&f), "{f}");
    assert_eq!((f["pdfOpenPasswordSet"].as_bool(), f["pdfPermissionsPasswordSet"].as_bool()), (Some(true), Some(true)));
    // The fields expose no value to assistive technology, and no node shows the text.
    for label in ["Password to Open", "Re-type Password to Open", "Password for Limits", "Re-type Password for Limits"] {
        let nodes: Vec<_> = h.get_all_by_label(label).collect();
        assert!(!nodes.is_empty(), "{label} is there");
        for field in nodes {
            assert!(field.accesskit_node().value().is_none_or(|v| !v.contains("hunter2") && !v.contains("swordfish")));
        }
    }
    assert!(h.query_by_label_contains("hunter2").is_none() && h.query_by_label_contains("swordfish").is_none());
    // A wrong value is not echoed either.
    let e = try_set(&mut h, "pdfOpenPassword", json!(["hunter2"])).unwrap_err();
    assert!(!e.contains("hunter2"), "{e}");
}

#[test]
fn passwords_and_limits_are_neither_remembered_nor_recorded() {
    let (mut h, writes) = app("t.pdf");
    ask(&mut h);
    both_passwords(&mut h, "hunter2", "swordfish");
    set(&mut h, "pdfCopy", json!(true));
    save_pdf(&mut h);
    assert!(!open(&h));
    assert!(writes.borrow().first().is_some_and(|(_, s)| s.is_some()), "the file was protected");
    let (id, step) = h.state().session.journal.last().cloned().expect("a recorded step");
    assert_eq!(id, "file.saveAs");
    assert_eq!(step, json!({"path": "t.pdf", "pdfStandard": "none"}), "the step saves without protection");
    assert!(!h.state().session.journal.iter().any(|(_, p)| holds_a_secret(p)));
    // The next Save as PDF opens with nothing on.
    crate::pdf_options_ui::park(h.state_mut(), "again.pdf".into(), "file.saveAs", Default::default()).unwrap();
    h.run_steps(2);
    let f = fields(&h);
    assert_eq!(
        (f["pdfSecurityOpen"].as_bool(), f["pdfOpenPasswordSet"].as_bool(), f["pdfSecurityPermissions"].as_bool(), f["pdfCopy"].as_bool()),
        (Some(false), Some(false), Some(false), Some(false))
    );
}

/// PhotoCraft can't open a protected PDF again, so it is written as a copy: the document keeps its own file, whose
/// Save and Revert keep working.
#[test]
fn a_protected_pdf_never_becomes_the_documents_file() {
    let (mut h, writes) = app("t.pdf");
    let own = h.state().session.active().unwrap().path.clone();
    ask(&mut h);
    set(&mut h, "section", json!("security"));
    set(&mut h, "pdfSecurityOpen", json!(true));
    set(&mut h, "pdfOpenPassword", json!("hunter2"));
    set(&mut h, "pdfOpenPasswordRetype", json!("hunter2"));
    save_pdf(&mut h);
    assert!(writes.borrow().first().is_some_and(|(p, s)| p.ends_with("t.pdf") && s.is_some()), "the file was protected");
    assert_eq!(h.state().session.active().unwrap().path, own, "Save As kept the document's file");
    let ctx = h.ctx.clone();
    let r = crate::menus::invoke(h.state_mut(), &ctx, "file.saveAs", json!({"path": "s.pdf", "pdfOpenPassword": "hunter2"})).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().session.active().unwrap().path, own, "a script's Save As too");
    assert!(r.to_string().contains(photocraft_engine::file_cmds::pdf_security::NOT_RECORDED), "{r}");
}

/// The refusal is one of the dialog's own problems: Save PDF stays blocked with the reason shown and the typed
/// passwords kept, instead of closing the dialog and losing them.
#[test]
fn a_protected_pdf_over_the_documents_own_file_keeps_the_dialog_and_its_passwords() {
    let (mut h, writes) = app("t.pdf");
    h.state_mut().session.active_mut().unwrap().path = Some("t.pdf".into());
    ask(&mut h);
    set(&mut h, "section", json!("security"));
    set(&mut h, "pdfSecurityOpen", json!(true));
    set(&mut h, "pdfOpenPassword", json!("hunter2"));
    set(&mut h, "pdfOpenPasswordRetype", json!("hunter2"));
    let problem = fields(&h)["problem"].as_str().unwrap_or_default().to_owned();
    assert!(problem.contains("own file") && !problem.contains("hunter2"), "{problem}");
    save_pdf(&mut h);
    assert!(open(&h) && writes.borrow().is_empty(), "still asking, nothing written");
    assert_eq!(fields(&h)["pdfOpenPasswordSet"], json!(true), "the typed password is kept");
    // Without the passwords the same file can be saved.
    set(&mut h, "pdfSecurityOpen", json!(false));
    assert!(fields(&h)["problem"].is_null(), "{}", fields(&h));
    save_pdf(&mut h);
    assert!(!open(&h) && writes.borrow().len() == 1);
}

#[test]
fn a_script_passes_the_passwords_without_being_asked_and_records_none() {
    let (mut h, writes) = app("t.pdf");
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.saveAs", json!({"path": "s.pdf", "pdfOpenPassword": "hunter2", "pdfEncryption": "rc4-128"})).unwrap();
    h.run_steps(2);
    assert!(!open(&h), "scripts are never asked");
    let security = writes.borrow().first().and_then(|(_, s)| s.clone()).expect("protected");
    assert_eq!((security.open.as_ref().map(|pw| pw.expose()), security.encryption), (Some("hunter2"), PdfEncryption::Rc4_128));
    assert!(!h.state().session.journal.iter().any(|(_, p)| holds_a_secret(p)));
    let e =
        crate::menus::invoke(h.state_mut(), &ctx, "file.saveAs", json!({"path": "b.pdf", "pdfOpenPassword": "hunter2", "pdfPermissionsPassword": "hunter2"}))
            .unwrap_err();
    assert!(!e.contains("hunter2"), "{e}");
}

#[test]
fn pdf_x_greys_the_security_page() {
    let (mut h, _) = app("t.pdf");
    ask(&mut h);
    set(&mut h, "section", json!("security"));
    set(&mut h, "pdfStandard", json!("x4-2008"));
    assert!(disabled(&h, "Ask for a password before the file opens"));
    assert!(h.query_by_label_contains("PDF/X files can't be encrypted").is_some());
    // Passwords turned on before PDF/X was chosen stop the save until they are turned off.
    set(&mut h, "pdfStandard", json!("none"));
    set(&mut h, "pdfSecurityOpen", json!(true));
    set(&mut h, "pdfStandard", json!("x4-2008"));
    assert!(fields(&h)["problem"].as_str().is_some_and(|p| p.contains("can't be encrypted")));
    assert!(!disabled(&h, "Ask for a password before the file opens"), "it can still be turned off");
}

#[test]
fn the_page_names_the_encryption_method() {
    let (mut h, _) = app("t.pdf");
    ask(&mut h);
    set(&mut h, "section", json!("security"));
    set(&mut h, "pdfSecurityOpen", json!(true));
    let level = |h: &Prompted| h.get_by_label("Encryption Method").accesskit_node().value().unwrap_or_default();
    assert!(level(&h).contains("256-bit AES"), "{}", level(&h));
    assert_eq!(fields(&h)["compatibility"], "PDF 1.7", "the version the AES file declares");
    set(&mut h, "pdfEncryption", json!("rc4-128"));
    assert!(level(&h).contains("128-bit RC4") && level(&h).contains("weak"), "RC4 is named weak: {}", level(&h));
    assert_eq!(fields(&h)["compatibility"], "PDF 1.4");
    capture(&mut h, "31009-rc4");
    set(&mut h, "section", json!("summary"));
    assert!(h.query_by_label_contains("128-bit RC4").is_some(), "the summary names the method");
    capture(&mut h, "31009-summary");
}
