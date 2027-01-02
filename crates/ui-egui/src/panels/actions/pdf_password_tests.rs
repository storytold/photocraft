use super::*;
use craft::ui::dialog::DialogId;
use photocraft_engine::actions_cmds::ActionStep;

const PASSWORD: &str = "fixture-password";

// Our own 12 × 10 red rectangle, generated from the following PostScript with Ghostscript's
// pdfwrite device (PDF 1.4, EncryptionR=3, KeyLength=128, OmitInfoDate/OmitXMP=true,
// UserPassword=fixture-password, OwnerPassword=fixture-owner). No third-party PDF content.
// << /PageSize [12 10] >> setpagedevice
// 1 0 0 setrgbcolor 0 0 12 10 rectfill showpage
const LOCKED_PDF: &str = concat!(
    "JVBERi0xLjQKJcfsj6IKJSVJbnZvY2F0aW9uOiBwYXRoL2dzIC1xIC1kQkFUQ0ggLWROT1BBVVNF",
    "IC1zREVWSUNFPXBkZndyaXRlIC1kQ29tcGF0aWJpbGl0eUxldmVsPTEuNCAtZE9taXRJbmZvRGF0",
    "ZT10cnVlIC1kT21pdFhNUD10cnVlIC1zT3duZXJQYXNzd29yZD0/IC1zVXNlclBhc3N3b3JkPT8g",
    "LWRFbmNyeXB0aW9uUj0zIC1kS2V5TGVuZ3RoPTEyOCAtc091dHB1dEZpbGU9PyA/CjUgMCBvYmoK",
    "PDwvTGVuZ3RoIDYgMCBSL0ZpbHRlciAvRmxhdGVEZWNvZGU+PgpzdHJlYW0KbuVDotMsieXmXSKT",
    "b0hRhsvOneMbldD1tkKtDr6tXq//1sGgrWG+ZW5kc3RyZWFtCmVuZG9iago2IDAgb2JqCjM5CmVu",
    "ZG9iago0IDAgb2JqCjw8L1R5cGUvUGFnZS9NZWRpYUJveCBbMCAwIDEyIDEwXQovUGFyZW50IDMg",
    "MCBSCi9SZXNvdXJjZXM8PC9Qcm9jU2V0Wy9QREZdCj4+Ci9Db250ZW50cyA1IDAgUgo+PgplbmRv",
    "YmoKMyAwIG9iago8PCAvVHlwZSAvUGFnZXMgL0tpZHMgWwo0IDAgUgpdIC9Db3VudCAxCj4+CmVu",
    "ZG9iagoxIDAgb2JqCjw8L1R5cGUgL0NhdGFsb2cgL1BhZ2VzIDMgMCBSCj4+CmVuZG9iagoyIDAg",
    "b2JqCjw8L1Byb2R1Y2VyKFwzNDJcMzcycEV0XDI2M19cMjQzXDMyNFwyNTFcMjUwXDAyMVwwMzJc",
    "MDE2XjNcMDAwX1wzMzVcKVwyNTFcMzM3dik+PmVuZG9iago3IDAgb2JqCjw8L0ZpbHRlciAvU3Rh",
    "bmRhcmQgL1YgMiAvTGVuZ3RoIDEyOCAvUiAzIC9QIC00IC9PIChBTumfFR6o6lwoE50G2yyP5Huw",
    "x1JhNhkGP1xuQcbNh2oMKQovVSAoJgn/HE3bXChDOYoYtDWj6XNcKL9OXk51ikFkAE5W//oBCCk+",
    "PgplbmRvYmoKeHJlZgowIDgKMDAwMDAwMDAwMCA2NTUzNSBmIAowMDAwMDAwNTE4IDAwMDAwIG4g",
    "CjAwMDAwMDA1NjYgMDAwMDAgbiAKMDAwMDAwMDQ1OSAwMDAwMCBuIAowMDAwMDAwMzQ3IDAwMDAw",
    "IG4gCjAwMDAwMDAyMjAgMDAwMDAgbiAKMDAwMDAwMDMyOSAwMDAwMCBuIAowMDAwMDAwNjYyIDAw",
    "MDAwIG4gCnRyYWlsZXIKPDwgL1NpemUgOCAvUm9vdCAxIDAgUiAvSW5mbyAyIDAgUgovSUQgWzxC",
    "NDM3RjRFQjYwRUU0NTlFOTBEMUE3QzA5RjBGQTJDRD48QjQzN0Y0RUI2MEVFNDU5RTkwRDFBN0Mw",
    "OUYwRkEyQ0Q+XQovRW5jcnlwdCA3IDAgUiA+PgpzdGFydHhyZWYKODA3CiUlRU9GCg==",
);

fn app_with_pdf(command: &str) -> (Box<PhotocraftApp>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("locked.pdf");
    std::fs::write(&path, photocraft_engine::paint::tile::b64_decode(LOCKED_PDF).unwrap()).unwrap();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 6})).unwrap();
    let params = if command == "file.placeLinked" { json!({"path": path}) } else { json!({"path": path, "page": 1, "resolution": 72, "crop": "mediaBox"}) };
    app.session
        .actions_mut()
        .list
        .push(Action::new(
            "Protected PDF",
            vec![
                ActionStep::new("layer.new.layer", json!({"name": "Before PDF"})),
                ActionStep::new(command, params),
                ActionStep::new("layer.new.layer", json!({"name": "After PDF"})),
            ],
        ))
        .unwrap();
    (app, dir)
}

fn start(app: &mut PhotocraftApp) -> DialogId {
    let report = play_targets(app, &[0], 0, 0).unwrap().unwrap();
    assert!(report.get("failed").is_none(), "{report}");
    assert_eq!(report["ran"], 1, "only the prefix ran: {report}");
    serde_json::from_value(report["paused"]["dialog"].clone()).unwrap()
}

fn answer(app: &mut PhotocraftApp, dialog: DialogId, password: &str) -> Result<(), String> {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, dialog, "password", json!(password)).unwrap();
    crate::dialogs::confirm(app, &ctx, dialog)
}

fn has_layer(app: &PhotocraftApp, name: &str) -> bool {
    app.session.active().unwrap().doc.walk().iter().any(|(_, _, layer)| layer.name == name)
}

#[test]
fn pdf_password_retry_runs_the_recorded_open_or_place_and_forgets_credentials() {
    for command in ["file.openAs", "file.placeEmbedded"] {
        let (mut app, _dir) = app_with_pdf(command);
        let original = app.session.actions().list.action(0).unwrap().clone();
        let dialog = start(&mut app);
        assert_eq!(answer(&mut app, dialog, "wrong"), Err("That isn't the PDF's password.".into()));
        assert!(app.framework.dialogs.stack().contains(dialog));
        assert!(!has_layer(&app, "After PDF"));
        assert_eq!(app.session.documents().len(), 1, "a wrong answer opened nothing");
        // A second wrong answer must not consume the suspended history or end the continuation.
        assert!(answer(&mut app, dialog, "still wrong").is_err());
        answer(&mut app, dialog, PASSWORD).unwrap();
        assert!(has_layer(&app, "After PDF"));
        super::stop_tests::assert_idle(&app);
        assert!(!app.ui.status_error, "{}", app.ui.status);
        assert_eq!(app.session.documents().len(), if command == "file.openAs" { 2 } else { 1 });
        if command == "file.openAs" {
            let size = app.session.active().unwrap().doc.size;
            assert_eq!((size.width, size.height), (12, 10), "the recorded 72 ppi and crop survive the retry");
        } else {
            assert!(app.session.active().unwrap().doc.walk().iter().any(|(_, _, layer)| layer.name.contains("locked")), "the PDF was placed");
            assert!(app.session.undo(), "the action is one history state");
            assert!(!has_layer(&app, "Before PDF") && !has_layer(&app, "After PDF"));
        }
        assert_eq!(app.session.actions().list.action(0), Some(&original), "the action never receives the password");
        assert!(app.session.journal.iter().all(|(_, params)| params.get("password").is_none()), "the journal feeds saved scripts");
        assert!(app.framework.captured.keys().all(|key| !key.starts_with("pdf.password.")));
        let dialog = start(&mut app);
        let form = app.framework.dialogs.get_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(dialog).unwrap();
        assert_eq!(form.fields().text("password"), Some(""), "a successful password is not reused by another Play");
        crate::dialogs::testing::cancel(&mut app, dialog).unwrap();
        super::stop_tests::assert_idle(&app);
    }
}

#[test]
fn pdf_password_cancel_after_a_wrong_answer_stops_and_keeps_only_the_prefix() {
    let (mut app, _dir) = app_with_pdf("file.placeEmbedded");
    let dialog = start(&mut app);
    assert!(answer(&mut app, dialog, "wrong").is_err());
    crate::dialogs::testing::cancel(&mut app, dialog).unwrap();
    super::stop_tests::assert_idle(&app);
    assert!(has_layer(&app, "Before PDF") && !has_layer(&app, "After PDF"));
    assert!(!app.ui.status_error);
    assert!(app.session.undo());
    assert!(!has_layer(&app, "Before PDF"));
    let dialog = start(&mut app);
    let form = app.framework.dialogs.get_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(dialog).unwrap();
    assert_eq!(form.fields().text("password"), Some(""), "a new Play cannot reuse the cancelled password");
    crate::dialogs::testing::cancel(&mut app, dialog).unwrap();
}

#[test]
fn pdf_password_headless_playback_still_fails_without_a_dialog() {
    for command in ["file.openAs", "file.placeEmbedded", "file.placeLinked"] {
        for automated in [true, false] {
            let (mut app, _dir) = app_with_pdf(command);
            app.automation_input = automated;
            app.programmatic_playback = !automated;
            let report = play(&mut app, &json!({"action": 0})).unwrap();
            assert!(report["failed"]["error"].as_str().unwrap().ends_with(photocraft_io::pdf_import::PASSWORD_REQUIRED), "{report}");
            assert!(report.get("paused").is_none(), "{report}");
            assert!(!has_layer(&app, "After PDF"));
            super::stop_tests::assert_idle(&app);
        }
    }
}

#[test]
fn pdf_password_linked_placement_explains_the_embedded_alternative() {
    let (mut app, _dir) = app_with_pdf("file.placeLinked");
    let report = play(&mut app, &json!({"action": 0})).unwrap();
    assert!(report["failed"]["error"].as_str().unwrap().contains("Place Embedded"), "{report}");
    assert!(report.get("paused").is_none(), "a link cannot retain the password: {report}");
    assert!(!has_layer(&app, "After PDF"));
    super::stop_tests::assert_idle(&app);
}

#[test]
fn pdf_password_retry_preserves_nested_callers_and_the_rest_of_a_set() {
    let (mut app, _dir) = app_with_pdf("file.placeEmbedded");
    app.session
        .actions_mut()
        .list
        .push(Action::new(
            "Caller",
            vec![ActionStep::new("actions.play", json!({"action": "Protected PDF"})), ActionStep::new("layer.new.layer", json!({"name": "Caller tail"}))],
        ))
        .unwrap();
    app.session.actions_mut().list.push(Action::new("Last", vec![ActionStep::new("layer.new.layer", json!({"name": "Set tail"}))])).unwrap();
    let report = play_targets(&mut app, &[1, 2], 0, 0).unwrap().unwrap();
    let dialog = serde_json::from_value(report["paused"]["dialog"].clone()).unwrap();
    answer(&mut app, dialog, PASSWORD).unwrap();
    assert!(has_layer(&app, "After PDF") && has_layer(&app, "Caller tail") && has_layer(&app, "Set tail"));
    super::stop_tests::assert_idle(&app);
}

#[test]
fn pdf_password_retry_keeps_the_captured_authorization_gate() {
    fn deny_retry(command: &str, params: &Value) -> photocraft_engine::Result<()> {
        if command == "file.placeEmbedded" && params.get("password").is_some() {
            return Err(photocraft_engine::EngineError::Other("PDF retry denied".into()));
        }
        Ok(())
    }

    let (mut app, _dir) = app_with_pdf("file.placeEmbedded");
    app.session.authorize = Some(deny_retry);
    let dialog = start(&mut app);
    app.session.authorize = None;
    assert_eq!(answer(&mut app, dialog, PASSWORD), Err("PDF retry denied".into()));
    assert!(!has_layer(&app, "After PDF"));
    crate::dialogs::testing::cancel(&mut app, dialog).unwrap();
    super::stop_tests::assert_idle(&app);
}

#[test]
fn pdf_password_retry_refuses_a_changed_receiver_or_action() {
    for change_action in [false, true] {
        let (mut app, _dir) = app_with_pdf("file.placeEmbedded");
        let dialog = start(&mut app);
        if change_action {
            app.session.actions_mut().list.replace_step(0, 2, ActionStep::new("layer.new.layer", json!({"name": "Changed tail"}))).unwrap();
        } else {
            app.session.execute("layer.new.layer", json!({"name": "Outside edit"})).unwrap();
        }
        assert!(answer(&mut app, dialog, PASSWORD).is_err());
        assert!(!has_layer(&app, "After PDF") && !has_layer(&app, "Changed tail"));
        crate::dialogs::testing::cancel(&mut app, dialog).unwrap();
        super::stop_tests::assert_idle(&app);
    }
}
