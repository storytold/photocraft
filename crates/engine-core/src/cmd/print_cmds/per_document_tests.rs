//! #14152: real Print/Done settings ownership without invoking an OS print backend.
use super::*;
use photocraft_doc::{DocId, PrintSettings};
use std::sync::Arc;

fn document(s: &mut Session, name: &str) -> DocId {
    s.execute("file.new", json!({"width": 6, "height": 4, "name": name, "background": "#ffffff"})).unwrap();
    let st = s.active_mut().unwrap();
    st.saved_revision = st.revision;
    st.doc.id
}

fn session() -> Session {
    let mut s = crate::session();
    document(&mut s, "First");
    s
}

#[test]
fn two_documents_keep_layout_while_global_choices_follow_the_last_job() {
    let mut s = session();
    remember_print(
        &mut s,
        &json!({"center": false, "left": 1.25, "top": -0.5, "scale": 137.25,
        "cornerCropMarks": true, "emulsionDown": true, "bleed": 0.01, "printer": "First printer", "intent": "perceptual"}),
    )
    .unwrap();
    document(&mut s, "Second");
    let second = print_dialog_settings(&s);
    assert_eq!(second["center"], true);
    assert_eq!(second["scale"], 100.0);
    assert_eq!(second["left"], 0.0);
    assert_eq!(second["bleed"], 0.0);
    assert_eq!(second["cornerCropMarks"], false);
    assert_eq!(second["printer"], "First printer");
    remember_print(&mut s, &json!({"scale": 75.0, "printer": "Second printer", "intent": "relative"})).unwrap();
    s.set_active(0);
    let first = print_dialog_settings(&s);
    assert_eq!(first["scale"], 137.25);
    assert_eq!(first["left"], 1.25);
    assert_eq!(first["top"], -0.5);
    assert_eq!(first["emulsionDown"], true);
    assert_eq!(first["printer"], "Second printer");
    assert_eq!(first["intent"], "relative");
}

#[test]
fn global_only_and_unchanged_done_leave_clean_document_revision_and_arc_untouched() {
    let mut s = session();
    let before = s.active().unwrap().doc.clone();
    let revision = s.active().unwrap().revision;
    let history = s.active().unwrap().history.entries();
    remember_print(&mut s, &json!({"printer": "Office", "colorHandling": "printerManages", "intent": "relative", "bpc": false, "units": "mm"})).unwrap();
    remember_print(&mut s, &json!({"printer": "Office", "center": true, "scale": 100.0})).unwrap();
    let st = s.active().unwrap();
    assert!(!st.is_dirty());
    assert_eq!(st.revision, revision);
    assert_eq!(st.history.entries(), history);
    assert!(Arc::ptr_eq(&st.doc, &before));
}

#[test]
fn changed_done_is_one_pixel_neutral_revision_without_history_and_same_done_is_noop() {
    let mut s = session();
    let revision = s.active().unwrap().revision;
    let history = s.active().unwrap().history.entries();
    let params = json!({"center": false, "left": 1.0, "scale": 75.0});
    remember_print(&mut s, &params).unwrap();
    let changed = s.active().unwrap().doc.clone();
    let st = s.active().unwrap();
    assert!(st.is_dirty());
    assert_eq!(st.revision, revision + 1);
    assert_eq!(st.last_damage, Some(photocraft_geom::Rect::EMPTY));
    assert_eq!(st.history.entries(), history);
    remember_print(&mut s, &params).unwrap();
    assert_eq!(s.active().unwrap().revision, revision + 1);
    assert!(Arc::ptr_eq(&changed, &s.active().unwrap().doc));
}

#[test]
fn undo_redo_and_history_snapshot_retain_live_print_choices() {
    let mut s = session();
    let snapshot = s.execute("history.newSnapshot", json!({})).unwrap()["snapshot"].clone();
    s.execute("layer.new.layer", json!({"name": "Image edit"})).unwrap();
    remember_print(&mut s, &json!({"scale": 75.0, "labels": true})).unwrap();
    let settings = s.active().unwrap().doc.print_settings;
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.print_settings, settings);
    assert!(s.redo());
    assert_eq!(s.active().unwrap().doc.print_settings, settings);
    s.execute("history.selectSnapshot", json!({"snapshot": snapshot})).unwrap();
    assert_eq!(s.active().unwrap().doc.print_settings, settings);
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.print_settings, settings);
}

#[test]
fn remembering_does_not_drop_existing_redo_and_reset_updates_the_owned_record() {
    let mut s = session();
    s.execute("layer.new.layer", json!({"name": "Image edit"})).unwrap();
    assert!(s.undo());
    let redo = s.active().unwrap().history.redo_labels().count();
    remember_print(&mut s, &json!({"scale": 75.0})).unwrap();
    assert_eq!(s.active().unwrap().history.redo_labels().count(), redo);
    remember_print(&mut s, &json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.print_settings, Some(PrintSettings::default()));
    assert!(s.redo());
    assert_eq!(s.active().unwrap().doc.print_settings, Some(PrintSettings::default()));
}

#[test]
fn action_group_does_not_turn_print_only_change_into_history_or_mark_it_clean() {
    let mut s = session();
    s.prefs.edit(|prefs| prefs.actions.create_single_history_state = true);
    let history = s.active().unwrap().history.entries();
    crate::action_history::begin(&mut s, "Settings");
    crate::action_history::before_edit(&mut s);
    remember_print(&mut s, &json!({"scale": 75.0})).unwrap();
    crate::action_history::finish(&mut s);
    assert_eq!(s.active().unwrap().history.entries(), history);
    assert!(s.active().unwrap().is_dirty());
    assert_eq!(s.active().unwrap().doc.print_settings.unwrap().scale, 75.0);
}

#[test]
fn grouped_color_sampler_and_print_edits_keep_only_sampler_history() {
    let mut s = session();
    s.prefs.edit(|prefs| prefs.actions.create_single_history_state = true);
    let count = s.active().unwrap().history.entries().len();
    let pinned = vec![[3.5, 4.5], [8.5, 9.5]];
    crate::action_history::begin(&mut s, "Sampler and Print");
    s.edit_color_samplers("New Color Sampler", pinned.clone()).unwrap();
    s.execute("file.print.remember", json!({"settings": {"scale": 75.0}})).unwrap();
    crate::action_history::finish(&mut s);
    let st = s.active().unwrap();
    assert_eq!(st.history.entries().len(), count + 1);
    assert_eq!(st.history.undo_label(), Some("Action: Sampler and Print"));
    assert_eq!(st.color_samplers, pinned);
    assert!(st.is_dirty());
    let settings = st.doc.print_settings;
    assert_eq!(settings.unwrap().scale, 75.0);
    assert!(s.undo());
    let st = s.active().unwrap();
    assert!(st.color_samplers.is_empty());
    assert_eq!(st.doc.print_settings, settings);
    assert!(st.is_dirty());
    assert!(s.redo());
    let st = s.active().unwrap();
    assert_eq!(st.color_samplers, pinned);
    assert_eq!(st.doc.print_settings, settings);
    assert!(st.is_dirty());
}

#[test]
fn captured_print_origin_cannot_mutate_another_active_document() {
    let mut s = session();
    let first = s.active().unwrap().doc.id;
    document(&mut s, "Second");
    let second = s.active().unwrap().doc.clone();
    per_document::remember(&mut s, Some(first), &json!({"scale": 75.0})).unwrap();
    assert_eq!(s.documents()[0].doc.print_settings.unwrap().scale, 75.0);
    assert!(Arc::ptr_eq(&second, &s.active().unwrap().doc));
    per_document::remember(&mut s, Some(DocId::fresh()), &json!({"scale": 50.0, "printer": "Office"})).unwrap();
    assert!(Arc::ptr_eq(&second, &s.active().unwrap().doc));
    assert_eq!(print_dialog_settings(&s)["printer"], "Office");
}

#[test]
fn automation_can_remember_layout_without_printing_or_changing_local_preferences() {
    let mut s = session();
    remember_print(&mut s, &json!({"paper":"a4", "printer":"Local fixture"})).unwrap();
    let prefs = s.prefs().dialogs.clone();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("not-printed.pdf");
    s.execute("file.print.remember", json!({"settings":{"scale":75.0,"labels":true,"send":true,"output":path}})).unwrap();
    let before = s.active().unwrap().doc.clone();
    assert_eq!(before.print_settings.unwrap().scale, 75.0);
    assert!(before.print_settings.unwrap().labels);
    assert_eq!(s.prefs().dialogs, prefs);
    assert!(!path.exists());
    assert!(s.execute("file.print.remember", json!({"settings":{"bleed":-1.0,"paper":"letter"},"rememberLocalPreferences":true})).is_err());
    assert!(Arc::ptr_eq(&s.active().unwrap().doc, &before));
    assert_eq!(s.prefs().dialogs, prefs);
}

#[test]
fn malformed_done_or_failed_print_cannot_partly_change_document_or_preferences() {
    let mut s = session();
    let before = s.active().unwrap().doc.clone();
    let revision = s.active().unwrap().revision;
    let preferences = s.prefs().dialogs.clone();
    assert!(remember_print(&mut s, &json!({"bleed": "bad", "printer": "Do not store"})).is_err());
    assert!(remember_print(&mut s, &json!({"bleed": -1.0, "printer": "Do not store"})).is_err());
    assert!(s.execute("file.print", json!({"scale": 75.0, "send": false})).is_err());
    assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
    assert_eq!(s.active().unwrap().revision, revision);
    assert_eq!(s.prefs().dialogs, preferences);
}

#[test]
fn reloaded_global_preferences_cannot_seed_another_documents_placement() {
    let mut source = session();
    remember_print(&mut source, &json!({"scale": 75.0, "left": 1.0, "printer": "Office"})).unwrap();
    let preferences = source.prefs().clone();
    let mut reopened = session();
    reopened.prefs.edit(|prefs| *prefs = preferences);
    let seed = print_dialog_settings(&reopened);
    assert_eq!(seed["scale"], 100.0);
    assert_eq!(seed["left"], 0.0);
    assert_eq!(seed["printer"], "Office");
    assert_eq!(per_document::seed_one_copy(&reopened)["scale"], 75.0, "never-printed One Copy retains its legacy fallback");
}

#[test]
fn direct_history_selection_rollback_and_nonlinear_drop_keep_print_settings() {
    for route in ["select", "rollback", "drop"] {
        let mut s = session();
        s.execute("layer.new.layer", json!({"name": "Image edit"})).unwrap();
        let current = s.active().unwrap().history.past_len();
        remember_print(&mut s, &json!({"scale": 75.0, "registrationMarks": true})).unwrap();
        let settings = s.active().unwrap().doc.print_settings;
        match route {
            "select" => {
                s.execute("history.selectState", json!({"state": 0})).unwrap();
            }
            "rollback" => {
                assert!(s.rollback());
            }
            _ => {
                s.active_mut().unwrap().history.non_linear = true;
                s.execute("history.deleteState", json!({"state": current})).unwrap();
            }
        }
        assert_eq!(s.active().unwrap().doc.print_settings, settings, "{route}");
        assert!(s.active().unwrap().is_dirty(), "{route}");
    }
}

#[test]
fn action_with_an_image_edit_records_only_its_image_step_and_keeps_print_choices_on_undo() {
    let mut s = session();
    s.prefs.edit(|prefs| prefs.actions.create_single_history_state = true);
    let count = s.active().unwrap().history.entries().len();
    crate::action_history::begin(&mut s, "Image and Print");
    s.execute("layer.new.layer", json!({"name": "Image edit"})).unwrap();
    remember_print(&mut s, &json!({"scale": 75.0})).unwrap();
    crate::action_history::finish(&mut s);
    assert_eq!(s.active().unwrap().history.entries().len(), count + 1);
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.print_settings.unwrap().scale, 75.0);
    assert!(s.redo());
    assert_eq!(s.active().unwrap().doc.print_settings.unwrap().scale, 75.0);
}

#[test]
fn native_and_psd_reopened_documents_override_another_jobs_placement() {
    let mut source = session();
    remember_print(&mut source, &json!({"scale": 75.0, "left": 1.0, "cornerCropMarks": true})).unwrap();
    let doc = &source.active().unwrap().doc;
    let bytes = photocraft_format::save_to_bytes(doc, &photocraft_format::SaveOptions::default()).unwrap();
    let native = photocraft_format::load_from_bytes(&bytes).unwrap();
    let bytes = photocraft_io::document_to_psd(doc).unwrap().to_bytes().unwrap();
    let (psd, _) = photocraft_io::psd_to_document(&craft_psd::PsdFile::from_bytes(&bytes).unwrap());
    for doc in [native, psd] {
        let mut reopened = crate::session();
        reopened.file_menu.last_print = Some(json!({"scale": 25.0, "left": 9.0, "printer": "Global printer"}));
        reopened.add_document(doc, None);
        let seed = print_dialog_settings(&reopened);
        assert_eq!(seed["scale"], 75.0);
        assert_eq!(seed["left"], 1.0);
        assert_eq!(seed["cornerCropMarks"], true);
        assert_eq!(seed["printer"], "Global printer");
        assert_eq!(per_document::seed_one_copy(&reopened)["scale"], 75.0);
    }
}

#[test]
fn saving_print_metadata_clears_dirty_and_an_unchanged_done_stays_clean() {
    let mut s = session();
    let p = json!({"scale": 75.0});
    remember_print(&mut s, &p).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("Print.pcraft");
    let bytes = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &photocraft_format::SaveOptions::default()).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    s.saved_to(path.to_string_lossy().into_owned());
    let revision = s.active().unwrap().revision;
    let history = s.active().unwrap().history.entries();
    assert!(!s.active().unwrap().is_dirty());
    remember_print(&mut s, &p).unwrap();
    assert!(!s.active().unwrap().is_dirty());
    assert_eq!(s.active().unwrap().revision, revision);
    remember_print(&mut s, &json!({"scale": 50.0})).unwrap();
    assert!(s.active().unwrap().is_dirty());
    assert_eq!(s.active().unwrap().history.entries(), history);
}

#[test]
fn optional_print_value_defaults_match_the_existing_layout_and_ui_units_stay_separate() {
    let mut s = session();
    s.prefs.edit(|prefs| {
        prefs.dialogs.insert("file.print.units".into(), json!("pt"));
    });
    remember_print(&mut s, &json!({"scale": null, "center": null, "bleed": null})).unwrap();
    assert_eq!(s.active().unwrap().doc.print_settings, None);
    assert!(!s.active().unwrap().is_dirty());
    assert_eq!(s.prefs().dialogs.get("file.print.units"), Some(&json!("pt")));
    let mut params = json!({"scale": 75.0, "labelText": "Title"});
    super::journal_params(&s, "file.print", &mut params);
    assert_eq!(params, json!({"scale": 75.0}), "existing recording keeps command choices and omits its document title");
}

#[test]
fn file_info_keeps_owned_print_xmp_opaque_and_the_next_psd_save_uses_the_live_settings() {
    let mut s = session();
    remember_print(&mut s, &json!({"scale": 75.0})).unwrap();
    let (doc, _) = photocraft_io::psd_to_document(&photocraft_io::document_to_psd(&s.active().unwrap().doc).unwrap());
    let packet = doc.metadata.xmp.as_deref().unwrap().to_string();
    let mut reopened = crate::session();
    reopened.add_document(doc, None);
    reopened.execute("file.fileInfo", json!({"title": "Updated title"})).unwrap();
    let edited = reopened.active().unwrap().doc.metadata.xmp.as_deref().unwrap();
    let property = packet.split("<pcprint:SettingsV1>").nth(1).unwrap().split("</pcprint:SettingsV1>").next().unwrap();
    assert!(edited.contains(property), "File Info treats Print metadata as an unknown property");
    remember_print(&mut reopened, &json!({"scale": 50.0})).unwrap();
    let file = photocraft_io::document_to_psd(&reopened.active().unwrap().doc).unwrap();
    let (saved, _) = photocraft_io::psd_to_document(&file);
    assert_eq!(saved.print_settings.unwrap().scale, 50.0, "the retained packet cannot override newer typed settings");
    assert!(saved.metadata.xmp.as_deref().unwrap().contains("Updated title"));
}

#[test]
fn psd_template_open_keeps_print_metadata_opaque_without_a_save_path() {
    let mut source = session();
    remember_print(&mut source, &json!({"scale": 75.0})).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("Print.psdt");
    let bytes = photocraft_io::document_to_psd(&source.active().unwrap().doc).unwrap().to_bytes().unwrap();
    std::fs::write(&path, bytes).unwrap();
    source.execute("file.openAs", json!({"path": path.to_string_lossy()})).unwrap();
    let opened = source.active().unwrap();
    assert!(opened.path.is_none());
    assert_eq!(opened.doc.print_settings.unwrap().scale, 75.0);
    assert!(opened.doc.metadata.xmp.as_deref().unwrap().contains("urn:photocraft:print:1"));
}

#[test]
fn changing_only_global_paper_with_fit_on_keeps_saved_manual_scale_and_document_clean() {
    let mut s = session();
    let first = json!({"paper": "letter", "scaleToFit": true, "scale": 75.0});
    remember_print(&mut s, &first).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("Fit.pcraft");
    std::fs::write(&path, photocraft_format::save_to_bytes(&s.active().unwrap().doc, &photocraft_format::SaveOptions::default()).unwrap()).unwrap();
    s.saved_to(path.to_string_lossy().into_owned());
    let before = s.active().unwrap().doc.clone();
    let revision = s.active().unwrap().revision;
    let mut second = print_dialog_settings(&s);
    second["paper"] = json!("a4");
    assert_ne!(layout(&before, &first, "file.print").unwrap().rect, layout(&before, &second, "file.print").unwrap().rect);
    assert_eq!(second["scale"], 75.0, "Fit uses an effective render scale without overwriting the saved manual field");
    remember_print(&mut s, &second).unwrap();
    assert!(!s.active().unwrap().is_dirty());
    assert_eq!(s.active().unwrap().revision, revision);
    assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
    second["scaleToFit"] = json!(false);
    second["scale"] = json!(50.0);
    remember_print(&mut s, &second).unwrap();
    assert!(s.active().unwrap().is_dirty(), "explicitly changing Fit remains a document setting");
    assert_eq!(s.active().unwrap().doc.print_settings.unwrap().scale, 50.0);
    assert!(!s.active().unwrap().doc.print_settings.unwrap().scale_to_fit);
}

#[test]
fn successful_default_print_cannot_inherit_a_later_documents_one_copy_layout() {
    let mut s = session();
    *s.printer_source_mut() = Some(Arc::new(Vec::new));
    let temp = tempfile::tempdir().unwrap();
    let before = s.active().unwrap().doc.clone();
    let revision = s.active().unwrap().revision;
    let history = s.active().unwrap().history.entries();
    let first = s.execute("file.print", json!({"output":temp.path().join("first.pdf"),"send":false})).unwrap();
    assert_eq!(first["sent"], false);
    assert_eq!(s.active().unwrap().doc.print_settings, Some(PrintSettings::default()));
    assert!(!Arc::ptr_eq(&before, &s.active().unwrap().doc), "successful Print materializes otherwise implicit defaults");
    assert!(!s.active().unwrap().is_dirty());
    assert_eq!(s.active().unwrap().revision, revision);
    assert_eq!(s.active().unwrap().history.entries(), history);
    document(&mut s, "Second");
    s.execute("file.print", json!({"center":false,"left":1.0,"scale":75.0,"output":temp.path().join("second.pdf"),"send":false})).unwrap();
    s.set_active(0);
    let repeated = s.execute("file.printOneCopy", json!({"output":temp.path().join("repeat.pdf"),"dryRun":true})).unwrap();
    assert_eq!(repeated["scale"], 100.0);
    assert_eq!(repeated["imageRect"], first["imageRect"]);
    assert_eq!(s.documents()[1].doc.print_settings.unwrap().scale, 75.0);
    assert!(!s.active().unwrap().is_dirty());
    assert_eq!(s.active().unwrap().revision, revision);
    assert_eq!(s.active().unwrap().history.entries(), history);
}

fn print_default_pdf(s: &mut Session) {
    let temp = tempfile::tempdir().unwrap();
    let pdf = temp.path().join("default-print.pdf");
    s.execute("file.print", json!({"output":pdf,"send":false})).unwrap();
    assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF-"));
}

#[test]
fn successful_default_print_provenance_survives_native_and_psd_reopening() {
    let mut source = session();
    print_default_pdf(&mut source);
    let doc = &source.active().unwrap().doc;
    assert_eq!(doc.print_settings, Some(PrintSettings::default()));
    let native = photocraft_format::load_from_bytes(&photocraft_format::save_to_bytes(doc, &photocraft_format::SaveOptions::default()).unwrap()).unwrap();
    let bytes = photocraft_io::document_to_psd(doc).unwrap().to_bytes().unwrap();
    let (psd, _) = photocraft_io::psd_to_document(&craft_psd::PsdFile::from_bytes(&bytes).unwrap());
    for doc in [native, psd] {
        let mut reopened = crate::session();
        *reopened.printer_source_mut() = Some(Arc::new(Vec::new));
        reopened.file_menu.last_print = Some(json!({"center":false,"scale":75.0,"left":1.0}));
        reopened.add_document(doc, None);
        assert_eq!(reopened.active().unwrap().doc.print_settings, Some(PrintSettings::default()));
        let repeated = reopened.execute("file.printOneCopy", json!({"dryRun":true})).unwrap();
        assert_eq!(repeated["scale"], 100.0);
        assert!(!reopened.active().unwrap().is_dirty());
    }
}

#[test]
fn failed_validation_output_and_synthetic_spooler_cannot_establish_print_provenance() {
    if !super::tests::in_child("cmd::print_cmds::per_document_tests::failed_validation_output_and_synthetic_spooler_cannot_establish_print_provenance", &[]) {
        return;
    }
    let mut s = session();
    let temp = tempfile::tempdir().unwrap();
    // Atomic writes create missing folders. An actual file as the parent must refuse output.
    let blocked_parent = temp.path().join("blocked-parent");
    std::fs::write(&blocked_parent, b"not a directory").unwrap();
    let before = s.active().unwrap().doc.clone();
    let revision = s.active().unwrap().revision;
    let preferences = s.prefs().dialogs.clone();
    for params in [json!({"paper":"invalid","dryRun":true}), json!({"output":blocked_parent.join("page.pdf"),"dryRun":true})] {
        assert!(s.execute("file.print", params).is_err());
        assert_eq!(s.active().unwrap().doc.print_settings, None);
    }
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = calls.clone();
    *s.print_spooler_mut() = Some(Spooler {
        name: "fixture",
        preferred: true,
        run: Arc::new(move |_| {
            seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Err("fixture print refusal".into())
        }),
    });
    let error = s.execute("file.print", json!({})).unwrap_err();
    assert!(error.to_string().contains("fixture print refusal"));
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1, "only our synthetic backend is reached");
    assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
    assert_eq!(s.active().unwrap().doc.print_settings, None);
    assert_eq!(s.active().unwrap().revision, revision);
    assert_eq!(s.prefs().dialogs, preferences);
    assert!(!s.active().unwrap().is_dirty());
}

#[test]
fn confirmed_async_default_print_materializes_only_its_captured_source() {
    if !super::tests::in_child("cmd::print_cmds::per_document_tests::confirmed_async_default_print_materializes_only_its_captured_source", &[]) {
        return;
    }
    let mut s = session();
    let source = s.active().unwrap().doc.id;
    let revision = s.active().unwrap().revision;
    *s.print_spooler_mut() = Some(Spooler { name: "fixture", preferred: true, run: Arc::new(|_| Ok("fixture queue".into())) });
    let crate::jobs::Started::Job(job) = s.start("file.print", json!({})).unwrap() else { panic!("a sending Print uses its existing job route") };
    document(&mut s, "Second");
    let other = s.active().unwrap().doc.clone();
    let result = s.wait_job(job).unwrap();
    assert_eq!(result["sent"], true);
    let printed = s.documents().iter().find(|state| state.doc.id == source).unwrap();
    assert_eq!(printed.doc.print_settings, Some(PrintSettings::default()));
    assert_eq!(printed.revision, revision);
    assert!(!printed.is_dirty());
    assert!(Arc::ptr_eq(&other, &s.active().unwrap().doc));
    assert_eq!(s.active().unwrap().doc.print_settings, None);
}

#[test]
fn default_print_provenance_survives_action_undo_redo_and_named_snapshot_restore() {
    let mut s = session();
    s.prefs.edit(|prefs| prefs.actions.create_single_history_state = true);
    let snapshot = s.execute("history.newSnapshot", json!({})).unwrap()["snapshot"].clone();
    let count = s.active().unwrap().history.entries().len();
    crate::action_history::begin(&mut s, "Image and default Print");
    s.execute("layer.new.layer", json!({"name":"Image edit"})).unwrap();
    let revision = s.active().unwrap().revision;
    print_default_pdf(&mut s);
    assert_eq!(s.active().unwrap().revision, revision, "Print adds no effective-change revision at defaults");
    crate::action_history::finish(&mut s);
    assert_eq!(s.active().unwrap().history.entries().len(), count + 1);
    for redo in [false, true] {
        assert!(if redo { s.redo() } else { s.undo() });
        assert_eq!(s.active().unwrap().doc.print_settings, Some(PrintSettings::default()));
    }
    s.execute("history.selectSnapshot", json!({"snapshot":snapshot})).unwrap();
    assert_eq!(s.active().unwrap().doc.print_settings, Some(PrintSettings::default()));
}

#[test]
fn default_print_provenance_does_not_keep_an_otherwise_noop_action_dirty() {
    let mut s = session();
    s.prefs.edit(|prefs| prefs.actions.create_single_history_state = true);
    let count = s.active().unwrap().history.entries().len();
    crate::action_history::begin(&mut s, "No image change and default Print");
    // Exercise the existing consolidation rule for a recorded edit that leaves the image equal.
    s.edit("No image change", |_, _| Ok(())).unwrap();
    print_default_pdf(&mut s);
    crate::action_history::finish(&mut s);
    assert!(!s.active().unwrap().is_dirty(), "durable default provenance is not an effective Print setting change");
    assert_eq!(s.active().unwrap().history.entries().len(), count);
    assert_eq!(s.active().unwrap().doc.print_settings, Some(PrintSettings::default()));
}

/// Holds only our preferred fake backend, so the source can be closed or another tab selected
/// before the successful completion is applied. Every wait is bounded, including failure paths.
fn delayed_print(s: &mut Session, params: Value) -> (crate::jobs::JobId, std::sync::mpsc::Sender<()>) {
    let (entered_tx, entered) = std::sync::mpsc::channel();
    let (release, released_rx) = std::sync::mpsc::channel();
    let released = std::sync::Mutex::new(released_rx);
    *s.print_spooler_mut() = Some(Spooler {
        name: "fixture",
        preferred: true,
        run: Arc::new(move |_| {
            entered_tx.send(()).map_err(|error| error.to_string())?;
            released.lock().unwrap().recv_timeout(std::time::Duration::from_secs(30)).map_err(|error| error.to_string())?;
            Ok("fixture queue".into())
        }),
    });
    let crate::jobs::Started::Job(job) = s.start("file.print", params).unwrap() else { panic!("a sending Print uses its existing job route") };
    entered.recv_timeout(std::time::Duration::from_secs(30)).expect("the fake backend has received the rendered page");
    (job, release)
}

#[test]
fn delayed_success_does_not_write_into_a_native_reopen_with_the_same_persisted_id() {
    if !super::tests::in_child("cmd::print_cmds::per_document_tests::delayed_success_does_not_write_into_a_native_reopen_with_the_same_persisted_id", &[]) {
        return;
    }
    let mut s = session();
    remember_print(&mut s, &json!({"scale": 25.0})).unwrap();
    let source = s.active().unwrap().doc.id;
    let instance = s.active_tracked().unwrap().source();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("Reopened print source.pcraft");
    std::fs::write(&path, photocraft_format::save_to_bytes(&s.active().unwrap().doc, &photocraft_format::SaveOptions::default()).unwrap()).unwrap();
    let (job, release) = delayed_print(&mut s, json!({"scale": 75.0, "paper": "a4"}));
    assert!(s.job_on(source).is_none(), "Print is nonlocking and does not reserve the document");
    assert!(s.close(0).is_some());
    assert!(s.job(job).is_some(), "the nonlocking Print is allowed to finish after its source closes");
    s.execute("file.openAs", json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(s.active().unwrap().doc.id, source, "native reopen admits the persisted id after close");
    assert_ne!(s.active_tracked().unwrap().source(), instance, "the newly admitted instance is distinct");
    s.execute("layer.new.layer", json!({"name": "Replacement edit"})).unwrap();
    remember_print(&mut s, &json!({"scale": 35.0, "paper": "letter"})).unwrap();
    let replacement = s.active().unwrap().doc.clone();
    let revision = s.active().unwrap().revision;
    let history = s.active().unwrap().history.entries();
    let dirty = s.active().unwrap().is_dirty();
    release.send(()).unwrap();
    assert_eq!(s.wait_job(job).unwrap()["sent"], true);
    assert!(Arc::ptr_eq(&replacement, &s.active().unwrap().doc), "completion must not mutate the replacement document");
    assert_eq!(s.active().unwrap().doc.print_settings.unwrap().scale, 35.0);
    assert_eq!(s.active().unwrap().revision, revision);
    assert_eq!(s.active().unwrap().history.entries(), history);
    assert_eq!(s.active().unwrap().is_dirty(), dirty);
    assert_eq!(last_print(&s).unwrap()["paper"], "a4", "successful global choices are still remembered");
    assert_eq!(print_dialog_settings(&s)["scale"], 35.0, "the replacement retains its own layout");
}

#[test]
fn delayed_success_updates_the_original_open_instance_after_edit_and_tab_switch() {
    if !super::tests::in_child("cmd::print_cmds::per_document_tests::delayed_success_updates_the_original_open_instance_after_edit_and_tab_switch", &[]) {
        return;
    }
    let mut s = session();
    let source = s.active().unwrap().doc.id;
    let instance = s.active_tracked().unwrap().source();
    let (job, release) = delayed_print(&mut s, json!({"scale": 75.0, "paper": "a4"}));
    s.execute("layer.new.layer", json!({"name": "Source edit"})).unwrap();
    assert_eq!(s.active_tracked().unwrap().source(), instance, "ordinary edits retain the admission identity");
    let revision = s.active().unwrap().revision;
    let history = s.active().unwrap().history.entries();
    let other_id = document(&mut s, "Other tab");
    let other = s.active().unwrap().doc.clone();
    release.send(()).unwrap();
    assert_eq!(s.wait_job(job).unwrap()["sent"], true);
    let printed = s.documents().iter().find(|state| state.doc.id == source).unwrap();
    assert_eq!(printed.source(), instance);
    assert_eq!(printed.doc.print_settings.unwrap().scale, 75.0);
    assert_eq!(printed.revision, revision + 1);
    assert_eq!(printed.history.entries(), history, "successful Print creates no History state");
    assert_eq!(s.active().unwrap().doc.id, other_id, "completion restores the selected tab");
    assert!(Arc::ptr_eq(&other, &s.active().unwrap().doc));
    assert_eq!(s.active().unwrap().doc.print_settings, None);
    assert_eq!(last_print(&s).unwrap()["paper"], "a4");
}

#[test]
fn delayed_success_keeps_newer_layout_on_its_original_document() {
    if !super::tests::in_child("cmd::print_cmds::per_document_tests::delayed_success_keeps_newer_layout_on_its_original_document", &[]) {
        return;
    }
    let mut s = session();
    remember_print(&mut s, &json!({"scale": 25.0})).unwrap();
    let (job, release) = delayed_print(&mut s, json!({"scale": 75.0, "paper": "a4"}));
    remember_print(&mut s, &json!({"scale": 50.0, "cornerCropMarks": true})).unwrap();
    let before = s.active().unwrap();
    let (doc, revision, history) = (before.doc.clone(), before.revision, before.history.entries());
    release.send(()).unwrap();
    assert_eq!(s.wait_job(job).unwrap()["sent"], true);

    let after = s.active().unwrap();
    assert_eq!(after.doc.print_settings, doc.print_settings);
    assert_eq!(after.revision, revision);
    assert_eq!(after.history.entries(), history);
    assert!(Arc::ptr_eq(&after.doc, &doc));
    assert_eq!(print_dialog_settings(&s)["scale"], 50.0);
    assert_eq!(last_print(&s).unwrap()["paper"], "a4", "the successful job still updates the shared choices");
}

#[test]
fn delayed_success_keeps_layout_changed_back_while_spooling() {
    if !super::tests::in_child("cmd::print_cmds::per_document_tests::delayed_success_keeps_layout_changed_back_while_spooling", &[]) {
        return;
    }
    let mut s = session();
    let original = json!({"scale": 25.0});
    remember_print(&mut s, &original).unwrap();
    let (job, release) = delayed_print(&mut s, json!({"scale": 75.0, "paper": "a4"}));
    remember_print(&mut s, &json!({"scale": 50.0, "cornerCropMarks": true})).unwrap();
    remember_print(&mut s, &original).unwrap();
    let before = s.active().unwrap().doc.clone();
    release.send(()).unwrap();
    assert_eq!(s.wait_job(job).unwrap()["sent"], true);
    let after = s.active().unwrap();
    assert_eq!(after.doc.print_settings, before.print_settings, "the later Done wins even when it restores the original layout");
    assert!(Arc::ptr_eq(&after.doc, &before));
    assert_eq!(last_print(&s).unwrap()["paper"], "a4");
}

#[test]
fn unchanged_done_does_not_block_delayed_print_settings() {
    if !super::tests::in_child("cmd::print_cmds::per_document_tests::unchanged_done_does_not_block_delayed_print_settings", &[]) {
        return;
    }
    let mut s = session();
    let original = json!({"scale": 25.0});
    remember_print(&mut s, &original).unwrap();
    let (job, release) = delayed_print(&mut s, json!({"scale": 75.0}));
    remember_print(&mut s, &original).unwrap();
    release.send(()).unwrap();
    assert_eq!(s.wait_job(job).unwrap()["sent"], true);
    assert_eq!(s.active().unwrap().doc.print_settings.unwrap().scale, 75.0);
}

#[test]
fn dry_run_renders_without_changing_or_claiming_document_layout() {
    let mut s = session();
    let temp = tempfile::tempdir().unwrap();
    let pdf = temp.path().join("preview.pdf");
    for output in [None, Some(pdf.as_path())] {
        if output.is_some() {
            remember_print(&mut s, &json!({"scale": 50.0})).unwrap();
            let st = s.active_mut().unwrap();
            st.saved_revision = st.revision;
        }
        let before = s.active().unwrap();
        let (doc, revision, history) = (before.doc.clone(), before.revision, before.history.entries());
        let preview = s.execute("file.print", json!({"dryRun":true, "send":false, "output":output, "scale":75.0, "paper":"a4"})).unwrap();
        assert_eq!(preview["scale"], 75.0);
        assert_eq!(preview["sent"], false);
        assert_eq!(pdf.is_file(), output.is_some());
        let after = s.active().unwrap();
        assert_eq!(after.doc.print_settings, doc.print_settings);
        assert!(Arc::ptr_eq(&after.doc, &doc));
        assert!(!after.is_dirty());
        assert_eq!(after.revision, revision);
        assert_eq!(after.history.entries(), history);
        assert_eq!(last_print(&s).unwrap()["paper"], "a4", "the existing shared preference behavior remains");
    }
}

#[test]
fn print_completion_does_not_discard_a_locked_document_job() {
    if !super::tests::in_child("cmd::print_cmds::per_document_tests::print_completion_does_not_discard_a_locked_document_job", &[]) {
        return;
    }
    for (scale, cancel) in [(100.0, false), (75.0, false), (50.0, true)] {
        let mut s = session();
        let source = s.active().unwrap().doc.id;
        let (printing, send_print) = delayed_print(&mut s, json!({"scale":scale, "paper":"a4"}));
        let (finish_lock, wait_for_release) = std::sync::mpsc::channel();
        let crate::jobs::Started::Job(locked) = s
            .start_job(
                "test.lockedPrintDocument",
                json!({}),
                "Lock fixture",
                true,
                move |_| wait_for_release.recv_timeout(std::time::Duration::from_secs(30)).map_err(|err| crate::EngineError::Other(err.to_string())),
                |s, ()| {
                    s.execute("layer.new.layer", json!({"name":"Lock applied"})).unwrap();
                    Ok(json!({"applied":true}))
                },
            )
            .unwrap()
        else {
            panic!("expected locked background work");
        };
        assert_eq!(s.job_on(source).unwrap().id, locked);
        send_print.send(()).unwrap();
        assert_eq!(s.wait_job(printing).unwrap()["sent"], true);
        assert_eq!(last_print(&s).unwrap()["paper"], "a4");
        assert!(s.active().unwrap().doc.print_settings.is_none(), "Print does not replace the locked job's document");
        if cancel {
            assert!(s.cancel_job(locked));
            let _ = finish_lock.send(());
            s.join_cancelled_jobs();
            assert!(matches!(s.wait_job(locked), Err(crate::EngineError::Cancelled)));
        } else {
            finish_lock.send(()).unwrap();
            assert_eq!(s.wait_job(locked).unwrap()["applied"], true);
        }
        assert_eq!(s.active().unwrap().doc.print_settings.unwrap().scale, scale);
    }
}

#[test]
fn one_copy_keeps_document_layout_out_of_the_never_printed_fallback() {
    let mut s = session();
    *s.printer_source_mut() = Some(Arc::new(Vec::new));
    let temp = tempfile::tempdir().unwrap();
    remember_print(&mut s, &json!({"scale": 75.0, "labels": false, "paper": "a4"})).unwrap();

    document(&mut s, "Saved layout");
    per_document::remember_layout(&mut s, &json!({"scale": 40.0, "labels": true})).unwrap();
    let a = s.active().unwrap().doc.id;
    assert!(super::one_copy_uses_labels(&s));
    let first_file = temp.path().join("first.pdf");
    let first = s.execute("file.printOneCopy", json!({"output": first_file, "send": false})).unwrap();
    assert_eq!(first["scale"], 40.0, "the job still prints the active document's actual layout");
    assert_eq!(first["sent"], false);
    assert!(std::fs::read(&first_file).unwrap().starts_with(b"%PDF-"));

    document(&mut s, "Never printed");
    let before = s.active().unwrap().doc.clone();
    let revision = s.active().unwrap().revision;
    let history = s.active().unwrap().history.entries();
    assert_eq!(before.print_settings, None);
    assert!(!s.active().unwrap().is_dirty());
    assert!(!super::one_copy_uses_labels(&s), "saved document labels must not change the legacy fallback");
    let second_file = temp.path().join("second.pdf");
    let second = s.execute("file.printOneCopy", json!({"output": second_file, "send": false})).unwrap();
    assert_eq!(second["scale"], 75.0);
    assert_eq!(second["sent"], false);
    assert!(std::fs::read(&second_file).unwrap().starts_with(b"%PDF-"));
    let st = s.active().unwrap();
    assert_eq!(st.doc.print_settings, None, "an implicit repeat does not claim document layout");
    assert_eq!(st.revision, revision);
    assert_eq!(st.history.entries(), history);
    assert!(!st.is_dirty());
    assert!(Arc::ptr_eq(&st.doc, &before));
    assert_eq!(print_dialog_settings(&s)["scale"], 100.0, "the new document retains its own defaults");
    assert_eq!(super::last_print(&s).unwrap()["paper"], "a4");
    assert_eq!(per_document::seed_one_copy(&s)["scale"], 75.0, "the implicit global repeat remains available");

    let index = s.documents().iter().position(|state| state.doc.id == a).unwrap();
    s.set_active(index);
    let explicit = s.execute("file.printOneCopy", json!({"output": temp.path().join("explicit.pdf"), "send": false, "scale": 55.0})).unwrap();
    assert!((explicit["scale"].as_f64().unwrap() - 55.0).abs() < 1e-9, "PDF layout uses the explicit scale");
    assert_eq!(s.active().unwrap().doc.print_settings.unwrap().scale, 55.0);
    document(&mut s, "Another new document");
    assert_eq!(per_document::seed_one_copy(&s)["scale"], 55.0, "an explicit command override still updates the fallback");
    assert!(!super::one_copy_uses_labels(&s));
    let history = s.active().unwrap().history.entries();
    let explicit = s.execute("file.printOneCopy", json!({"output": temp.path().join("explicit-new.pdf"), "send": false, "scale": 60.0})).unwrap();
    assert_eq!(explicit["scale"], 60.0);
    let st = s.active().unwrap();
    assert_eq!(st.doc.print_settings.unwrap().scale, 60.0, "an explicit layout on a previously unprinted document is still owned");
    assert!(st.is_dirty());
    assert_eq!(st.history.entries(), history);
    assert_eq!(super::last_print(&s).unwrap()["scale"], 60.0);
}

#[test]
fn implicit_one_copy_does_not_claim_layout_after_fake_spooling() {
    if !super::tests::in_child("cmd::print_cmds::per_document_tests::implicit_one_copy_does_not_claim_layout_after_fake_spooling", &[]) {
        return;
    }
    let mut s = session();
    *s.printer_source_mut() = Some(Arc::new(Vec::new));
    *s.print_spooler_mut() = Some(Spooler {
        name: "fixture",
        preferred: true,
        run: Arc::new(|job| if job.pdf.starts_with(b"%PDF-") { Ok("fixture queue".into()) } else { Err("fixture expected PDF".into()) }),
    });
    remember_print(&mut s, &json!({"scale": 75.0, "paper": "a4"})).unwrap();
    document(&mut s, "Never printed");
    let before = s.active().unwrap().doc.clone();
    let revision = s.active().unwrap().revision;
    let history = s.active().unwrap().history.entries();
    assert_eq!(before.print_settings, None);
    assert!(!s.active().unwrap().is_dirty());
    let crate::jobs::Started::Job(job) = s.start("file.printOneCopy", json!({})).unwrap() else { panic!("sending One Copy uses the print job route") };
    let result = s.wait_job(job).unwrap();
    assert_eq!(result["sent"], true);
    assert_eq!(result["scale"], 75.0);
    let st = s.active().unwrap();
    assert_eq!(st.doc.print_settings, None);
    assert_eq!(st.revision, revision);
    assert_eq!(st.history.entries(), history);
    assert!(!st.is_dirty());
    assert!(Arc::ptr_eq(&st.doc, &before));
    assert_eq!(per_document::seed_one_copy(&s)["scale"], 75.0);
    assert_eq!(print_dialog_settings(&s)["scale"], 100.0);
}
