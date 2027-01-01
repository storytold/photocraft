//! #31009: a save's PDF passwords and limits. Refusals never echo a password, and the passwords
//! never reach the journal, a recorded action or a recorded save step.

use super::pdf_security::{NOT_RECORDED, PDF_SECURITY_KEYS, pdf_security_params};
use super::*;
use photocraft_io::{PdfChanges, PdfEncryption, PdfPrinting};

fn tmp() -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("photocraft-31009-{}-", std::process::id())).tempdir().unwrap()
}

fn with_doc() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    s
}

fn bad(p: Value) -> String {
    pdf_security_params(&p, "file.saveACopy").expect_err("refused").to_string()
}

fn holds_a_secret(v: &Value) -> bool {
    let text = v.to_string();
    text.contains("hunter2") || text.contains("swordfish")
}

#[test]
fn empty_or_equal_passwords_are_refused_without_echoing_them() {
    let e = bad(json!({"pdfOpenPassword": ""}));
    assert!(e.contains("can't be empty"), "{e}");
    let e = bad(json!({"pdfPermissionsPassword": ""}));
    assert!(e.contains("can't be empty"), "{e}");
    let e = bad(json!({"pdfOpenPassword": "hunter2", "pdfPermissionsPassword": "hunter2"}));
    assert!(e.contains("different") && !e.contains("hunter2"), "{e}");
    // A password of the wrong type, or in the wrong key, is not echoed either.
    for p in [
        json!({"pdfOpenPassword": ["hunter2"]}),
        json!({"pdfPermissionsPassword": {"x": "hunter2"}}),
        json!({"pdfPrinting": "hunter2", "pdfPermissionsPassword": "a"}),
        json!({"pdfChanges": "hunter2", "pdfPermissionsPassword": "a"}),
        json!({"pdfEncryption": "hunter2", "pdfOpenPassword": "a"}),
    ] {
        let e = bad(p);
        assert!(!e.contains("hunter2"), "{e}");
    }
    let e = bad(json!({"pdfEncryption": "rc4-128"}));
    assert!(e.contains("choose a password"), "an encryption alone has no password: {e}");
}

#[test]
fn limits_need_a_permissions_password() {
    for key in ["pdfPrinting", "pdfChanges", "pdfCopy", "pdfScreenReaders", "pdfPlainMetadata"] {
        let value = match key {
            "pdfPrinting" => json!("low"),
            "pdfChanges" => json!("pages"),
            _ => json!(true),
        };
        let mut p = json!({"pdfOpenPassword": "a"});
        p[key] = value;
        assert!(bad(p).contains("need a `pdfPermissionsPassword`"), "{key}");
    }
    // A limit spelled out at its documented default limits nothing.
    let defaults =
        json!({"pdfOpenPassword": "a", "pdfPrinting": "none", "pdfChanges": "none", "pdfCopy": false, "pdfScreenReaders": false, "pdfPlainMetadata": false});
    assert!(pdf_security_params(&defaults, "x").unwrap().is_some());
    // Defaults and no password protect nothing, so they are no security rather than a refusal.
    for p in [json!({"pdfCopy": false}), json!({"pdfEncryption": "aes256"}), json!({"pdfPrinting": "none"})] {
        assert!(pdf_security_params(&p, "x").unwrap().is_none(), "{p}");
    }
    assert!(bad(json!({"pdfEncryption": "rc4-128"})).contains("choose a password"));
}

#[test]
fn the_params_build_the_security() {
    let p = json!({
        "pdfOpenPassword": "a",
        "pdfPermissionsPassword": "b",
        "pdfPrinting": "low",
        "pdfChanges": "comments",
        "pdfCopy": true,
        "pdfScreenReaders": true,
        "pdfEncryption": "rc4-128",
    });
    let security = pdf_security_params(&p, "file.saveACopy").unwrap().expect("security");
    assert_eq!(security.open.as_ref().map(|pw| pw.expose()), Some("a"));
    let (owner, limits) = security.permissions.as_ref().expect("permissions");
    assert_eq!(owner.expose(), "b");
    assert_eq!((limits.printing, limits.changes, limits.copy, limits.screen_readers), (PdfPrinting::LowResolution, PdfChanges::Comments, true, true));
    assert_eq!(security.encryption, PdfEncryption::Rc4_128);
    assert_eq!(pdf_security_params(&json!({"pdfOpenPassword": "a"}), "x").unwrap().unwrap().encryption, PdfEncryption::Aes256, "AES-256 by default");
    assert!(pdf_security_params(&json!({"pdfStandard": "none"}), "x").unwrap().is_none());
    assert!(pdf_security_params(&json!({"pdfOpenPassword": null}), "x").unwrap().is_none(), "null is unset");
    // The plain PDF params carry it.
    let params = pdf_params(&json!({"pdfOpenPassword": "a"}), "x").unwrap().expect("a PDF choice");
    assert_eq!(params.standard, None);
    assert!(params.security.is_some());
}

#[test]
fn plain_metadata_needs_aes() {
    let e = bad(json!({"pdfPermissionsPassword": "a", "pdfPlainMetadata": true, "pdfEncryption": "rc4-128"}));
    assert!(e.contains("256-bit AES"), "{e}");
    assert!(pdf_security_params(&json!({"pdfPermissionsPassword": "a", "pdfPlainMetadata": true}), "x").unwrap().is_some());
}

#[test]
fn a_protected_copy_can_not_replace_the_documents_own_pdf() {
    let dir = tmp();
    let mut s = with_doc();
    let path = dir.path().join("own.pdf").to_string_lossy().into_owned();
    s.execute("file.saveACopy", json!({"path": path})).unwrap();
    s.execute("file.openAs", json!({"path": path})).unwrap();
    let e = s.execute("file.saveACopy", json!({"path": path, "overwrite": true, "pdfOpenPassword": "hunter2"})).expect_err("refused").to_string();
    assert!(e.contains("own file") && !e.contains("hunter2"), "{e}");
    assert!(!std::fs::read(&path).unwrap().windows(8).any(|w| w == b"/Encrypt"), "the file is untouched");
}

#[test]
fn copying_and_screen_readers_cannot_disagree_and_an_aes_password_has_a_length() {
    let e = bad(json!({"pdfPermissionsPassword": "p", "pdfCopy": true, "pdfScreenReaders": false}));
    assert!(e.contains("pdfScreenReaders") && !e.contains("\"p\""), "{e}");
    let long = "x".repeat(128);
    let e = bad(json!({"pdfOpenPassword": long}));
    assert!(e.contains("127") && !e.contains(&long), "{e}");
    assert!(pdf_security_params(&json!({"pdfOpenPassword": "x".repeat(127)}), "x").unwrap().is_some());
}

#[test]
fn a_protected_copy_over_the_own_file_is_refused_before_it_asks_for_overwrite() {
    let dir = tmp();
    let mut s = with_doc();
    let path = dir.path().join("own.pdf").to_string_lossy().into_owned();
    s.execute("file.saveACopy", json!({"path": path})).unwrap();
    s.execute("file.openAs", json!({"path": path})).unwrap();
    let e = s.execute("file.saveACopy", json!({"path": path, "pdfOpenPassword": "hunter2"})).expect_err("refused").to_string();
    assert!(e.contains("can't replace") && !e.contains("overwrite"), "{e}");
}

#[test]
fn a_stored_step_says_when_it_lost_its_passwords() {
    let mut s = with_doc();
    use crate::actions_cmds::{Action, ActionsExt};
    s.actions_mut().list.push(Action::new("A", Vec::new())).unwrap();
    let step = json!({"action": "A", "id": "file.saveACopy", "params": {"path": "p.pdf", "pdfOpenPassword": "hunter2"}});
    let r = s.execute("actions.insert", step).unwrap();
    assert_eq!(r["warnings"], json!([NOT_RECORDED]), "{r}");
    // A limit at its default is no password: nothing was lost.
    let step = json!({"action": "A", "id": "file.saveACopy", "params": {"path": "p.pdf", "pdfCopy": false}});
    assert!(s.execute("actions.insert", step).unwrap().get("warnings").is_none());
    let stored: Vec<Value> = s.actions().list.actions()[0].steps.iter().map(|st| st.params.clone()).collect();
    assert!(!holds_a_secret(&json!(stored)), "{stored:?}");
}

#[test]
fn security_beside_pdf_x_is_refused() {
    let p = json!({"pdfStandard": "x4-2008", "pdfOpenPassword": "hunter2"});
    let e = pdf_params(&p, "file.saveACopy").expect_err("refused").to_string();
    assert!(e.contains("can't be encrypted") && !e.contains("hunter2"), "{e}");
    // An invalid password beside PDF/X is not asked to be fixed first: the file can't be encrypted at all.
    let e = pdf_params(&json!({"pdfStandard": "x4-2008", "pdfOpenPassword": ""}), "file.saveACopy").expect_err("refused").to_string();
    assert!(e.contains("can't be encrypted"), "{e}");
    let dir = tmp();
    let mut s = with_doc();
    let path = dir.path().join("x.pdf").to_string_lossy().into_owned();
    let e = s.execute("file.saveACopy", json!({"path": path, "pdfStandard": "x4-2008", "pdfOpenPassword": "hunter2"})).expect_err("refused").to_string();
    assert!(!e.contains("hunter2"), "{e}");
    assert!(std::fs::metadata(&path).is_err(), "nothing written");
}

#[test]
fn save_a_copy_writes_a_protected_pdf_and_warns_that_nothing_is_recorded() {
    let dir = tmp();
    let mut s = with_doc();
    let path = dir.path().join("p.pdf").to_string_lossy().into_owned();
    let r = s.execute("file.saveACopy", json!({"path": path, "pdfOpenPassword": "hunter2", "pdfPermissionsPassword": "swordfish"})).unwrap();
    assert!(r["warnings"].as_array().unwrap().iter().any(|w| w == NOT_RECORDED), "{r}");
    assert!(!holds_a_secret(&r), "{r}");
    // Encrypted with 256-bit AES by default (the io tests open such files with and without the
    // password); the /Encrypt dictionary itself is written in the clear.
    let bytes = std::fs::read(&path).unwrap();
    let has = |n: &[u8]| bytes.windows(n.len()).any(|w| w == n);
    assert!(has(b"/Encrypt") && has(b"/V 5/R 6"), "protected with 256-bit AES");
    assert!(!has(b"hunter2") && !has(b"swordfish"), "no password in the file");
    // Another format ignores the PDF keys, as it ignores the other PDF choices, also ones a PDF would refuse.
    let png = dir.path().join("p.png").to_string_lossy().into_owned();
    let r = s.execute("file.saveACopy", json!({"path": png, "pdfOpenPassword": "hunter2"})).unwrap();
    assert!(!r["warnings"].as_array().unwrap().iter().any(|w| w == NOT_RECORDED), "{r}");
    s.execute("file.saveACopy", json!({"path": png, "pdfEncryption": "aes256", "overwrite": true})).expect("no password asked of a PNG");
}

#[test]
fn passwords_never_reach_the_journal_or_a_recorded_step() {
    let dir = tmp();
    let mut s = with_doc();
    s.execute("actions.record", json!({"name": "Protect"})).unwrap();
    let path = dir.path().join("p.pdf").to_string_lossy().into_owned();
    let p = json!({"path": path, "pdfOpenPassword": "hunter2", "pdfPermissionsPassword": "swordfish", "pdfPrinting": "high", "pdfCopy": true});
    s.execute("file.saveACopy", p).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let (id, step) = s.journal.iter().rev().find(|(id, _)| id == "file.saveACopy").expect("journaled").clone();
    assert_eq!(id, "file.saveACopy");
    assert!(!holds_a_secret(&step), "{step}");
    for k in PDF_SECURITY_KEYS {
        assert!(step.get(k).is_none(), "{k} in the journal: {step}");
    }
    assert!(!s.journal.iter().any(|(_, p)| holds_a_secret(p)));
    let steps = s.execute("actions.get", json!({"action": "Protect"})).unwrap()["steps"].clone();
    assert!(!holds_a_secret(&steps), "{steps}");
    assert!(steps.to_string().contains("file.saveACopy"), "the save is recorded: {steps}");
    // A recorded save step holds no security, even one that had it.
    let mut step = json!({"path": "a.pdf", "pdfOpenPassword": "hunter2", "pdfPermissionsPassword": "swordfish", "pdfPrinting": "low"});
    let params = pdf_params(&step, "file.saveAs").unwrap().unwrap();
    params.record(&mut step);
    assert_eq!(step, json!({"path": "a.pdf", "pdfStandard": "none"}));
    // Nor does debug output of the save's options.
    let opts = SaveOpts::from_params(&s, &json!({"pdfOpenPassword": "hunter2"}), "file.saveACopy").unwrap();
    assert!(!format!("{opts:?}").contains("hunter2"));
    assert!(!format!("{params:?}").contains("hunter2"));
}

/// A save nested in a script's steps, an inserted action step and a Script Events binding keep their passwords out
/// of the journal, the actions and the preferences too.
#[test]
fn nested_saves_keep_their_passwords_out_too() {
    let dir = tmp();
    let mut s = with_doc();
    let path = dir.path().join("n.pdf").to_string_lossy().into_owned();
    let save = json!({"path": path, "pdfOpenPassword": "hunter2", "pdfPermissionsPassword": "swordfish", "pdfPrinting": "low"});
    s.execute("file.scripts.browse", json!({"steps": [["file.saveACopy", save]]})).unwrap();
    assert!(std::fs::read(&path).unwrap().windows(8).any(|w| w == b"/Encrypt"), "the nested save is protected");
    assert!(!s.journal.iter().any(|(_, p)| holds_a_secret(p)), "{:?}", s.journal);
    s.execute("actions.record", json!({"name": "Held"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    s.execute("actions.insert", json!({"action": "Held", "id": "file.saveACopy", "params": save})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Held"})).unwrap()["steps"].clone();
    assert!(steps.to_string().contains("file.saveACopy") && !holds_a_secret(&steps), "{steps}");
    s.execute("file.scripts.scriptEventsManager", json!({"add": {"event": "export", "steps": [["file.saveACopy", save]]}})).unwrap();
    let prefs = serde_json::to_value(&s.prefs().script_events).unwrap();
    assert!(prefs.to_string().contains("file.saveACopy") && !holds_a_secret(&prefs), "{prefs}");
    assert!(!s.journal.iter().any(|(_, p)| holds_a_secret(p)), "{:?}", s.journal);
}

#[test]
fn a_save_without_security_keys_is_unchanged() {
    let s = with_doc();
    let opts = SaveOpts::from_params(&s, &json!({"path": "a.pdf"}), "file.saveACopy").unwrap();
    assert!(opts.pdf_security.is_none() && opts.pdf.is_none());
    assert_eq!(pdf_params(&json!({"pdfStandard": "none"}), "x").unwrap(), Some(PdfParams::PLAIN));
    let dir = tmp();
    let mut s = with_doc();
    let path = dir.path().join("plain.pdf").to_string_lossy().into_owned();
    let r = s.execute("file.saveACopy", json!({"path": path})).unwrap();
    assert!(!r["warnings"].as_array().unwrap().iter().any(|w| w == NOT_RECORDED));
    let bytes = std::fs::read(&path).unwrap();
    assert!(!bytes.windows(8).any(|w| w == b"/Encrypt"));
}

/// Batch and Export Layers to Files don't take the keys (their recorded steps never hold them).
#[test]
fn batch_and_layers_to_files_refuse_the_keys() {
    let dir = tmp();
    let mut s = with_doc();
    let out = dir.path().to_string_lossy().into_owned();
    let e = s.execute("file.export.layersToFiles", json!({"dir": out, "format": "pdf", "pdfOpenPassword": "hunter2"})).expect_err("refused").to_string();
    assert!(e.contains("unknown parameter `pdfOpenPassword`") && !e.contains("hunter2"), "{e}");
    let e = s
        .execute(
            "file.automate.batch",
            json!({"source": "open", "steps": [], "destination": "folder", "output": out, "format": "pdf", "pdfOpenPassword": "hunter2"}),
        )
        .expect_err("refused")
        .to_string();
    assert!(e.contains("PDF passwords") && !e.contains("hunter2"), "{e}");
}
