//! #14152: actual hosted Done/Cancel and globally remembered display units; no printer submission.
use super::super::custom_paper_tests::{app_with_document, click, fields, harness, set_fields};
use super::*;
use photocraft_engine::print_cmds::PrintExt;
use std::sync::Arc;

#[test]
fn done_remembers_only_this_documents_layout_and_reopen_uses_its_own_choices() {
    let (app, first) = app_with_document(json!({"width": 600, "height": 400, "name": "First"}), None);
    let mut h = harness(app);
    let states = h.state().session.active().unwrap().history.entries();
    set_fields(h.state_mut(), first, json!({"center": false, "left": 1.25, "scale": 75.0, "cornerCropMarks": true, "units": "pt"}));
    click(&mut h, "Done");
    let first_doc = h.state().session.active().unwrap().doc.clone();
    assert_eq!(first_doc.print_settings.unwrap().scale, 75.0);
    assert!(h.state().session.active().unwrap().is_dirty());
    assert_eq!(h.state().session.active().unwrap().history.entries(), states);
    h.state_mut().run("file.new", json!({"width": 600, "height": 400, "name": "Second"})).unwrap();
    let second = open_print(h.state_mut());
    h.run_steps(3);
    assert_eq!(fields(&h, second)["scale"], 100.0);
    assert_eq!(fields(&h, second)["left"], 0.0);
    assert_eq!(fields(&h, second)["cornerCropMarks"], false);
    assert_eq!(fields(&h, second)["units"], "pt");
    set_fields(h.state_mut(), second, json!({"scale": 50.0}));
    click(&mut h, "Done");
    h.state_mut().session.set_active(0);
    let reopened = open_print(h.state_mut());
    h.run_steps(3);
    assert_eq!(fields(&h, reopened)["scale"], 75.0);
    assert_eq!(fields(&h, reopened)["left"], 1.25);
    assert_eq!(fields(&h, reopened)["cornerCropMarks"], true);
}

#[test]
fn unchanged_done_stays_clean_and_cancel_keeps_layout_and_unit_preference() {
    let (app, _first) = app_with_document(json!({"width": 600, "height": 400}), None);
    let mut h = harness(app);
    let original = h.state().session.active().unwrap().doc.clone();
    let revision = h.state().session.active().unwrap().revision;
    click(&mut h, "Done");
    assert!(!h.state().session.active().unwrap().is_dirty());
    assert_eq!(h.state().session.active().unwrap().revision, revision);
    assert!(Arc::ptr_eq(&original, &h.state().session.active().unwrap().doc));
    let unit = h.state().session.prefs().dialogs.get(PRINT_UNIT_PREF).cloned();
    let id = open_print(h.state_mut());
    h.run_steps(3);
    set_fields(h.state_mut(), id, json!({"scale": 75.0, "units": "pt"}));
    click(&mut h, "Cancel");
    assert_eq!(h.state().session.active().unwrap().doc.print_settings, None, "Cancel cannot establish successful-print provenance");
    assert!(Arc::ptr_eq(&original, &h.state().session.active().unwrap().doc));
    assert_eq!(h.state().session.prefs().dialogs.get(PRINT_UNIT_PREF), unit.as_ref());
}

#[test]
fn display_units_survive_engine_remembering_and_a_new_app_with_the_same_preferences() {
    let (app, first) = app_with_document(json!({"width": 600, "height": 400}), None);
    let mut h = harness(app);
    set_fields(h.state_mut(), first, json!({"units": "pt"}));
    click(&mut h, "Done");
    photocraft_engine::print_cmds::remember_print(&mut h.state_mut().session, &json!({"scale": 75.0})).unwrap();
    let preferences = h.state().session.prefs().clone();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.prefs.edit(|prefs| *prefs = preferences);
    *app.session.printer_source_mut() = Some(Arc::new(Vec::new));
    app.run("file.new", json!({"width": 600, "height": 400})).unwrap();
    let id = open_print(&mut app);
    let mut h = harness(app);
    h.run_steps(3);
    assert_eq!(fields(&h, id)["units"], "pt");
    assert_eq!(fields(&h, id)["scale"], 100.0);
    let dialog = h.state().framework.dialogs.get::<HostedPrint>().unwrap();
    assert!(print_params(dialog.fields()).get("units").is_none(), "display units never enter engine/action parameters");
}

#[test]
fn pending_display_unit_is_committed_only_by_its_successful_job_and_removed_on_failure() {
    let (mut app, _) = app_with_document(json!({"width": 600, "height": 400}), None);
    remember_unit(&mut app, "cm");
    for (job, succeeded, expected) in [(101, false, "cm"), (102, true, "pt")] {
        app.ctx().data_mut(|data| data.insert_temp(egui::Id::unique(PRINT_UNIT_PENDING).with(job), "pt".to_owned()));
        completed_unit(&mut app, job, succeeded);
        assert_eq!(app.session.prefs().dialogs.get(PRINT_UNIT_PREF), Some(&json!(expected)));
        assert!(app.ctx().data(|data| data.get_temp::<String>(egui::Id::unique(PRINT_UNIT_PENDING).with(job))).is_none());
    }
    completed_unit(&mut app, 101, true);
    assert_eq!(app.session.prefs().dialogs.get(PRINT_UNIT_PREF), Some(&json!("pt")), "a failed job cannot apply its unit later");
}

#[test]
fn inline_pdf_success_saves_units_but_a_failed_print_cannot_change_them() {
    let (mut app, id) = app_with_document(json!({"width": 600, "height": 400}), None);
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("Print.pdf");
    set_fields(&mut app, id, json!({"output": path.to_string_lossy(), "dryRun": true, "units": "pt"}));
    let print = app.framework.dialogs.get::<HostedPrint>().unwrap().fields().clone();
    let result = print_confirm(&mut app, &print).unwrap();
    assert_eq!(result["sent"], false);
    assert!(std::fs::read(path).unwrap().starts_with(b"%PDF"));
    assert_eq!(app.session.prefs().dialogs.get(PRINT_UNIT_PREF), Some(&json!("pt")));
    let mut refused = print;
    refused.set("units", FieldValue::Text("mm".into()));
    refused.set("bleed", FieldValue::Number(-1.0));
    assert!(print_confirm(&mut app, &refused).is_err());
    assert_eq!(app.session.prefs().dialogs.get(PRINT_UNIT_PREF), Some(&json!("pt")));
}

#[test]
fn changing_documents_while_print_is_open_cannot_save_into_the_new_document() {
    let (app, first) = app_with_document(json!({"width": 600, "height": 400}), None);
    let mut h = harness(app);
    set_fields(h.state_mut(), first, json!({"scale": 75.0, "units": "pt"}));
    let first = h.state().session.active().unwrap().doc.clone();
    h.state_mut().run("file.new", json!({"width": 600, "height": 400})).unwrap();
    let second = h.state().session.active().unwrap().doc.clone();
    click(&mut h, "Done");
    assert!(h.state().ui.status_error);
    assert!(Arc::ptr_eq(&first, &h.state().session.documents()[0].doc));
    assert!(Arc::ptr_eq(&second, &h.state().session.active().unwrap().doc));
    assert!(!h.state().session.prefs().dialogs.contains_key(PRINT_UNIT_PREF));
}

#[test]
fn global_paper_change_with_fit_on_updates_derived_size_without_dirtying_the_document() {
    let (app, first) = app_with_document(json!({"width": 600, "height": 400}), None);
    let mut h = harness(app);
    set_fields(h.state_mut(), first, json!({"scale": 75.0, "scaleToFit": true}));
    h.run_steps(3);
    click(&mut h, "Done");
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("Fit.pcraft");
    let bytes = photocraft_format::save_to_bytes(&h.state().session.active().unwrap().doc, &photocraft_format::SaveOptions::default()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    h.state_mut().session.saved_to(path.to_string_lossy().into_owned());
    let before = h.state().session.active().unwrap().doc.clone();
    let revision = h.state().session.active().unwrap().revision;
    let next = open_print(h.state_mut());
    h.run_steps(3);
    let width = fields(&h, next)["printWidth"].as_f64().unwrap();
    set_fields(h.state_mut(), next, json!({"paper": "a4"}));
    h.run_steps(3);
    assert_ne!(fields(&h, next)["printWidth"].as_f64().unwrap(), width, "Fit updates the displayed size for the global paper");
    assert_eq!(fields(&h, next)["scale"], 75.0, "current Fit UI keeps the disabled manual Scale value");
    click(&mut h, "Done");
    assert!(!h.state().session.active().unwrap().is_dirty());
    assert_eq!(h.state().session.active().unwrap().revision, revision);
    assert!(Arc::ptr_eq(&before, &h.state().session.active().unwrap().doc));
}

#[test]
fn done_records_portable_layout_and_replays_without_printing() {
    let (app, first) = app_with_document(json!({"width": 600, "height": 400, "name": "First"}), None);
    let mut h = harness(app);
    let temp = tempfile::tempdir().unwrap();
    let output = temp.path().join("must-not-print.pdf");
    set_fields(h.state_mut(), first, json!({"scale": 75.0, "cornerCropMarks": true, "paper": "a4", "output": output, "units": "pt"}));
    h.state_mut().session.execute("actions.record", json!({"name":"Save print layout"})).unwrap();
    click(&mut h, "Done");
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    let s = &mut h.state_mut().session;
    s.execute("actions.stop", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.print_settings.unwrap().scale, 75.0);
    assert_eq!(s.prefs().dialogs.get(photocraft_engine::print_cmds::REMEMBERED).unwrap()["paper"], "a4");
    let (_, step) = s.journal.iter().find(|(id, _)| id == "file.print.remember").expect("the dialog records its layout");
    assert_eq!(step["settings"]["scale"], 75.0);
    assert!(
        step.get("rememberLocalPreferences").is_none()
            && step["settings"].get("paper").is_none()
            && step["settings"].get("output").is_none()
            && step["settings"].get("units").is_none()
    );

    s.execute("file.new", json!({"width": 600, "height": 400, "name":"Playback"})).unwrap();
    photocraft_engine::print_cmds::remember_print(s, &json!({"paper": "a5"})).unwrap();
    let preferences = s.prefs().dialogs.clone();
    let reply = s.execute("actions.play", json!({"action":"Save print layout"})).unwrap();
    assert!(reply.get("failed").is_none(), "{reply}");
    let layout = s.active().unwrap().doc.print_settings.unwrap();
    assert_eq!(layout.scale, 75.0);
    assert!(layout.corner_crop_marks);
    assert_eq!(s.prefs().dialogs, preferences, "playback cannot replace local printer preferences");
    assert!(!output.exists(), "Done and playback never print");
}
