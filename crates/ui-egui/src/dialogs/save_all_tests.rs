//! File › Save All (#20217): every document with unsaved changes is saved in turn, each save
//! waiting for the one before it, and a document whose save is cancelled is reported, not lost.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use craft::ui::dialog::StackDialog as _;
use craft::ui::patterns::form_dialogs::HostedFormatOptions;
use photocraft_engine::actions_cmds::ActionsExt;
use serde_json::json;

use super::*;

type Saving = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

/// An app over `files` with one document per entry of `docs`: its own file (`None`: untitled) and
/// whether it has unsaved changes. Every write is recorded in `written`.
fn app_with(files: Arc<ScriptedFiles>, docs: &[(Option<&str>, bool)], written: &Rc<RefCell<Vec<String>>>) -> Saving {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { files: Some(files), ..Default::default() });
    for &(path, dirty) in docs {
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
        app.session.active_mut().unwrap().path = path.map(str::to_owned);
        if dirty {
            app.run("layer.new.layer", json!({})).unwrap();
        }
    }
    app.sync_views();
    app.services.export = Some(Box::new(|_: &photocraft_doc::Document, _: &str, _: &crate::ExportSettings| Ok((b"out".to_vec(), Vec::new()))));
    let w = written.clone();
    app.services.write = Some(Box::new(move |p: &str, _: &[u8]| {
        w.borrow_mut().push(p.to_string());
        Ok(())
    }));
    let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(800.0, 600.0)).build_ui_state(
        |ui, app| {
            crate::dialogs::run(app, ui);
            app.poll_file_dialog();
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(2);
    h
}

fn save_all(h: &mut Saving) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    h.run_steps(3);
}

fn dirty(h: &Saving) -> Vec<bool> {
    h.state().session.documents().iter().map(|d| d.is_dirty()).collect()
}

#[test]
fn every_unsaved_document_is_saved_in_turn_and_the_active_tab_comes_back() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(None, true), (Some("/pics/a.psd"), true), (Some("/pics/clean.psd"), false)], &written);
    let active = h.state().session.active().map(|d| d.doc.id);
    assert!(enabled(h.state()), "two documents have unsaved changes");
    save_all(&mut h);
    // The untitled document comes first and asks for its file; the next save waits for it.
    assert!(h.state().file_dialog_open());
    assert!(written.borrow().is_empty(), "nothing else is written while the Save dialog is open");
    files.answer(Picked::Paths(vec!["/pics/new.psd".into()]));
    h.run_steps(6);
    assert_eq!(*written.borrow(), ["/pics/new.psd", "/pics/a.psd"], "the document without changes is not written");
    assert_eq!(dirty(&h), [false, false, false]);
    assert!(h.state().save_all.is_none());
    assert_eq!(h.state().session.active().map(|d| d.doc.id), active, "the tab active before Save All is shown again");
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    assert!(!enabled(h.state()), "nothing is left to save");
}

#[test]
fn a_tab_chosen_while_save_all_waits_stays_in_the_order_of_use() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let docs = [(None, true), (Some("/pics/chosen.psd"), false), (Some("/pics/other.psd"), true), (Some("/pics/start.psd"), false)];
    let mut h = app_with(files.clone(), &docs, &written);
    let id = |h: &Saving, i: usize| h.state().session.documents()[i].doc.id;
    let (chosen, start) = (id(&h, 1), id(&h, 3));
    save_all(&mut h);
    assert!(h.state().file_dialog_open());
    assert!(h.state_mut().session.set_active(1));
    files.answer(Picked::Paths(vec!["/pics/new.psd".into()]));
    h.run_steps(6);
    assert!(h.state().save_all.is_none());
    assert_eq!(h.state().session.active().map(|d| d.doc.id), Some(start));
    h.state_mut().run("file.close", json!({})).unwrap();
    assert_eq!(h.state().session.active().map(|d| d.doc.id), Some(chosen));
}

#[test]
fn a_cancelled_save_skips_its_document_and_is_reported() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(None, true), (Some("/pics/a.psd"), true)], &written);
    let untitled = h.state().session.documents()[0].doc.name.clone();
    save_all(&mut h);
    assert!(h.state().file_dialog_open());
    files.answer(Picked::Cancelled);
    h.run_steps(6);
    assert_eq!(*written.borrow(), ["/pics/a.psd"], "the rest is still saved");
    assert_eq!(dirty(&h), [true, false], "the cancelled document keeps its changes");
    assert!(h.state().save_all.is_none());
    assert!(h.state().ui.status_error, "the status says not everything was saved");
    let reported = h.state().ui.notices.iter().any(|n| n.tone == Tone::Bad && n.lines.contains(&untitled));
    assert!(reported, "a notice names the unsaved document: {:?}", h.state().ui.notices);
}

/// A save that fails after the Save dialog answers, inline or in its background write, is
/// reported with the reason, not only the document's name, also when another tab was activated
/// while the dialog was open (a background open does that).
#[test]
fn a_save_that_fails_after_its_save_dialog_is_reported_with_the_reason() {
    for background in [false, true] {
        let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
        let mut h = app_with(files.clone(), &[(None, true), (Some("/pics/a.psd"), true)], &written);
        let full = |p: &str| if p == "/pics/full.psd" { Err("disk full".to_string()) } else { Ok(()) };
        h.state_mut().services.write = Some(Box::new(move |p: &str, _: &[u8]| full(p)));
        if background {
            h.state_mut().background_jobs = true;
            h.state_mut().services.save_file =
                Some(Arc::new(move |_: &photocraft_doc::Document, p: &str, _: &crate::ExportSettings, _: &crate::jobs_ui::SaveCtl| {
                    full(p).map(|()| Vec::new())
                }));
        }
        let name = h.state().session.documents()[0].doc.name.clone();
        save_all(&mut h);
        assert!(h.state().file_dialog_open());
        h.state_mut().session.set_active(1);
        files.answer(Picked::Paths(vec!["/pics/full.psd".into()]));
        let ctx = h.ctx.clone();
        for _ in 0..200 {
            h.run_steps(1);
            if h.state().save_all.is_none() {
                break;
            }
            crate::jobs_ui::tick(h.state_mut(), &ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(h.state().save_all.is_none(), "background={background}: the run ended");
        assert_eq!(dirty(&h), [true, false], "background={background}: the rest is still saved");
        let lines: Vec<String> = h.state().ui.notices.iter().filter(|n| n.tone == Tone::Bad).flat_map(|n| n.lines.clone()).collect();
        assert!(
            lines.iter().any(|l| l.starts_with(&name) && l.contains("disk full")),
            "background={background}: the report names the document and why: {lines:?}"
        );
    }
}

/// A web download leaves its document marked unsaved, so the run counts what was written, not
/// what was asked: a cancelled Save dialog is still reported.
#[test]
fn on_the_web_only_a_written_download_counts_as_saved() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(None, true), (None, true)], &written);
    h.state_mut().services.write_unconfirmed = true;
    let cancelled = h.state().session.documents()[0].doc.name.clone();
    save_all(&mut h);
    files.answer(Picked::Cancelled);
    h.run_steps(6);
    assert!(h.state().file_dialog_open(), "the second document asks next");
    files.answer(Picked::Paths(vec!["/pics/second.psd".into()]));
    h.run_steps(6);
    assert_eq!(*written.borrow(), ["/pics/second.psd"]);
    assert!(h.state().save_all.is_none());
    let lines: Vec<String> = h.state().ui.notices.iter().filter(|n| n.tone == Tone::Bad).flat_map(|n| n.lines.clone()).collect();
    assert_eq!(lines, [cancelled], "only the cancelled document is reported; the downloaded one counts as saved");
}

/// A later save over another document's file takes that file from it (#6597): the report names
/// that document as unsaved, whether it had been saved earlier in the run or had nothing to save.
#[test]
fn a_document_whose_file_a_later_save_took_is_reported_unsaved() {
    for first_dirty in [true, false] {
        let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
        let mut h = app_with(files.clone(), &[(Some("/pics/a.psd"), first_dirty), (None, true)], &written);
        let first = h.state().session.documents()[0].doc.id;
        save_all(&mut h);
        assert!(h.state().file_dialog_open(), "the untitled document asks");
        files.answer(Picked::Paths(vec!["/pics/a.psd".into()]));
        h.run_steps(6);
        assert_eq!(written.borrow().len(), if first_dirty { 2 } else { 1 }, "first saved: {first_dirty}");
        assert!(h.state().save_all.is_none());
        assert!(h.state().ui.status_error, "first saved: {first_dirty}: {}", h.state().ui.status);
        let name = h.state().session.documents().iter().find(|d| d.doc.id == first).map(|d| d.doc.name.clone()).expect("still open");
        let reported = h.state().ui.notices.iter().any(|n| n.tone == Tone::Bad && n.lines == [name.clone()]);
        assert!(reported, "first saved: {first_dirty}: the first document, now without its file, is named: {:?}", h.state().ui.notices);
    }
}

/// The same when the later save has stopped waiting to hear whose file it wrote (#32920): the report waits for it.
#[test]
fn the_report_waits_to_hear_whose_file_a_save_took() {
    static ANSWER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    fn same_file(own: &str, _: &str) -> Option<bool> {
        while !ANSWER.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Some(own == "/link/a.psd")
    }
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(Some("/link/a.psd"), false), (None, true), (Some("/share/c.psd"), true)], &written);
    h.state_mut().other_files.same_file = same_file;
    let name = h.state().session.documents()[0].doc.name.clone();
    save_all(&mut h);
    files.answer(Picked::Paths(vec!["/pics/a.psd".into()]));
    h.run_steps(6);
    assert_eq!(*written.borrow(), ["/pics/a.psd"]);
    assert!(h.state().save_all.is_some(), "not reported while it is not known");
    assert!(!h.state().file_dialog_open(), "the last document has a file of its own, and waits to hear that");
    ANSWER.store(true, std::sync::atomic::Ordering::SeqCst);
    while !h.state().other_files.is_idle() {
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.state_mut().poll_other_files();
    }
    h.run_steps(6);
    assert_eq!(*written.borrow(), ["/pics/a.psd", "/share/c.psd"]);
    assert!(h.state().save_all.is_none());
    let reported = h.state().ui.notices.iter().any(|n| n.tone == Tone::Bad && n.lines == [name.clone()]);
    assert!(reported, "the document that lost its file is named: {:?}", h.state().ui.notices);
}

/// Esc ends the wait for a file that has not answered: a document the run saved, and a later save may have written over, is not
/// known to be saved, so it is not counted as saved and is named.
#[test]
fn a_saved_document_still_held_when_esc_ends_the_run_is_reported_unsaved() {
    fn silent(_: &str, _: &str) -> Option<bool> {
        loop {
            std::thread::park();
        }
    }
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(Some("/link/a.psd"), true), (None, true)], &written);
    h.state_mut().other_files.same_file = silent;
    let first = h.state().session.documents()[0].doc.id;
    save_all(&mut h);
    files.answer(Picked::Paths(vec!["/pics/a.psd".into()]));
    h.run_steps(6);
    assert!(h.state().save_all.is_some(), "the run waits to hear about the first document's file");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().save_all.is_none());
    assert_eq!(*written.borrow(), ["/link/a.psd", "/pics/a.psd"]);
    assert!(h.state().ui.status_error, "{}", h.state().ui.status);
    assert!(h.state().ui.status.contains("Documents saved: 1. Not saved: 1"), "only the second counts: {}", h.state().ui.status);
    // A save names the document after its file.
    let name = h.state().session.documents().iter().find(|d| d.doc.id == first).map(|d| d.doc.name.clone()).expect("still open");
    let reported = h.state().ui.notices.iter().any(|n| n.tone == Tone::Bad && n.lines == [name.clone()]);
    assert!(reported, "the held document is named: {:?}", h.state().ui.notices);
}

/// A file that never answers can be given up with Esc, and one that cannot be read is not waited for: the run ends, and a
/// document without edits is neither saved nor reported.
#[test]
fn a_file_that_does_not_answer_does_not_keep_save_all_running() {
    fn silent(_: &str, _: &str) -> Option<bool> {
        loop {
            std::thread::park();
        }
    }
    fn unread(_: &str, _: &str) -> Option<bool> {
        None
    }
    for (same_file, esc) in [(silent as fn(&str, &str) -> Option<bool>, true), (unread, false)] {
        let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
        let mut h = app_with(files, &[(Some("/share/a.psd"), false), (Some("/pics/b.psd"), true)], &written);
        h.state_mut().other_files.same_file = same_file;
        save_all(&mut h);
        assert_eq!(h.state().save_all.is_some(), esc);
        if esc {
            h.key_press(egui::Key::Escape);
            h.run_steps(3);
        }
        assert!(h.state().save_all.is_none());
        assert_eq!(*written.borrow(), ["/pics/b.psd"]);
        assert_eq!(dirty(&h), [true, false], "the first is held, so closing it asks");
        assert!(!h.state().ui.notices.iter().any(|n| n.tone == Tone::Bad), "{:?}", h.state().ui.notices);
        h.state_mut().session.set_active(0);
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "file.save", json!({})).unwrap();
        assert!(h.state().file_dialog_open(), "its own Save asks for a name");
        assert_eq!(written.borrow().len(), 1);
    }
}

/// On the web, a layered TIFF saved with its layers discarded downloads only a flat copy: the
/// report names the document as unsaved, as on the desktop.
#[test]
fn on_the_web_a_download_that_discards_the_layers_is_reported() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(None, true)], &written);
    h.state_mut().services.write_unconfirmed = true;
    let name = h.state().session.documents()[0].doc.name.clone();
    save_all(&mut h);
    files.answer(Picked::Paths(vec!["/pics/a.tif".into()]));
    h.run_steps(3);
    let save = h.state_mut().parked_save.take().expect("the layered TIFF asks TIFF Options");
    let mut options = craft::ui::patterns::form_dialogs::TiffOptions::default();
    options.discard_layers = true;
    let ctx = h.ctx.clone();
    crate::dialogs::tiff_options_ui::finish(h.state_mut(), &ctx, save, options);
    h.run_steps(6);
    assert_eq!(*written.borrow(), ["/pics/a.tif"], "the copy was downloaded");
    assert!(h.state().save_all.is_none());
    assert!(h.state().ui.status_error, "{}", h.state().ui.status);
    let lines: Vec<String> = h.state().ui.notices.iter().filter(|n| n.tone == Tone::Bad).flat_map(|n| n.lines.clone()).collect();
    assert_eq!(lines, [name], "the document whose layers the download dropped is named");
}

/// A download counts as saved only while its document holds what was downloaded: one edited while
/// the run waits on the next document's Save dialog is reported unsaved.
#[test]
fn on_the_web_a_download_edited_later_in_the_run_is_reported() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(None, true), (None, true)], &written);
    h.state_mut().services.write_unconfirmed = true;
    let first = h.state().session.documents()[0].doc.id;
    save_all(&mut h);
    files.answer(Picked::Paths(vec!["/pics/first.psd".into()]));
    h.run_steps(6);
    assert!(h.state().file_dialog_open(), "the second document asks next");
    h.state_mut().with_document(first, |app| app.run("layer.new.layer", json!({}))).unwrap();
    files.answer(Picked::Paths(vec!["/pics/second.psd".into()]));
    h.run_steps(6);
    assert_eq!(*written.borrow(), ["/pics/first.psd", "/pics/second.psd"]);
    assert!(h.state().save_all.is_none());
    assert!(h.state().ui.status_error, "{}", h.state().ui.status);
    let name = h.state().session.documents().iter().find(|d| d.doc.id == first).map(|d| d.doc.name.clone()).expect("still open");
    let lines: Vec<String> = h.state().ui.notices.iter().filter(|n| n.tone == Tone::Bad).flat_map(|n| n.lines.clone()).collect();
    assert_eq!(lines, [name], "the first document, edited after its download, is named");
}

/// The report is of the documents still open: one closed while the run waits is not named, even
/// though its own save was cancelled.
#[test]
fn a_document_closed_during_the_run_is_not_reported() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(None, true), (None, true)], &written);
    save_all(&mut h);
    files.answer(Picked::Cancelled);
    h.run_steps(6);
    assert!(h.state().file_dialog_open(), "the second document asks next");
    h.state_mut().session.close(0).expect("the first document is open");
    h.state_mut().sync_views();
    files.answer(Picked::Paths(vec!["/pics/second.psd".into()]));
    h.run_steps(6);
    assert_eq!(*written.borrow(), ["/pics/second.psd"]);
    assert!(h.state().save_all.is_none());
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    assert!(!h.state().ui.notices.iter().any(|n| n.tone == Tone::Bad), "{:?}", h.state().ui.notices);
}

/// Save All is not recorded, since its saves would play back on one document: while an action is
/// recorded, the documents are still saved, the saves stay out of the action, and a notice says so.
#[test]
fn recording_an_action_leaves_save_all_out_and_says_so() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files, &[(Some("/pics/a.psd"), true), (Some("/pics/b.psd"), true)], &written);
    h.state_mut().run("actions.record", json!({"name": "Saves"})).unwrap();
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    save_all(&mut h);
    h.run_steps(6);
    h.state_mut().run("actions.stop", json!({})).unwrap();
    assert_eq!(*written.borrow(), ["/pics/a.psd", "/pics/b.psd"], "both documents are saved");
    let action = h.state().session.actions().list.actions().iter().find(|a| a.name == "Saves").expect("recorded");
    let steps: Vec<&str> = action.steps.iter().map(|s| s.command.as_str()).collect();
    assert!(steps.contains(&"layer.new.layer"), "the step before Save All is recorded: {steps:?}");
    assert!(!steps.iter().any(|id| is_save(id)), "no save is recorded: {steps:?}");
    let told = h.state().ui.notices.iter().any(|n| n.tone == Tone::Neutral && n.title == tl!("Save All is not recorded"));
    assert!(told, "{:?}", h.state().ui.notices);
}

/// A document whose save in the run was cancelled but that is saved before the run ends (marked
/// saved here as a save of its own, e.g. one finishing in the background, leaves it) is not
/// reported.
#[test]
fn a_document_saved_after_its_cancelled_save_is_not_reported() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(None, true), (None, true)], &written);
    let first = h.state().session.documents()[0].doc.id;
    save_all(&mut h);
    files.answer(Picked::Cancelled);
    h.run_steps(6);
    assert!(h.state().file_dialog_open(), "the second document asks next");
    let saved = |app: &mut PhotocraftApp| {
        let st = app.session.active_mut().ok_or("no document")?;
        st.saved_revision = st.revision;
        Ok(())
    };
    h.state_mut().with_document(first, saved).unwrap();
    files.answer(Picked::Paths(vec!["/pics/second.psd".into()]));
    h.run_steps(6);
    assert!(h.state().save_all.is_none());
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    assert!(!h.state().ui.notices.iter().any(|n| n.tone == Tone::Bad), "{:?}", h.state().ui.notices);
}

/// A save journals its step as it writes, before the run judges it: stopping the recording right
/// then still leaves the save out of the action.
#[test]
fn stopping_the_recording_while_a_save_waits_to_be_judged_leaves_it_out() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files, &[(Some("/pics/a.psd"), true), (None, true)], &written);
    h.state_mut().run("actions.record", json!({"name": "Saves"})).unwrap();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    assert_eq!(*written.borrow(), ["/pics/a.psd"], "the first save wrote at once");
    assert!(h.state().save_all.as_ref().is_some_and(|run| run.current.is_some()), "the run has not judged it yet");
    h.state_mut().run("actions.stop", json!({})).unwrap();
    let action = h.state().session.actions().list.actions().iter().find(|a| a.name == "Saves").expect("recorded");
    let steps: Vec<&str> = action.steps.iter().map(|s| s.command.as_str()).collect();
    assert!(!steps.iter().any(|id| is_save(id)), "no save is recorded: {steps:?}");
    let told = h.state().ui.notices.iter().any(|n| n.tone == Tone::Neutral && n.title == tl!("Save All is not recorded"));
    assert!(told, "{:?}", h.state().ui.notices);
}

/// A "Save Document" script event that edits the document runs after the download was written:
/// the download doesn't hold that edit, so the document is reported unsaved.
#[test]
fn on_the_web_a_document_a_save_script_edits_after_its_download_is_reported() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(None, true)], &written);
    h.state_mut().services.write_unconfirmed = true;
    let event = json!({"enabled": true, "add": {"event": "saveDocument", "steps": [["layer.new.layer", {}]]}});
    h.state_mut().run("file.scripts.scriptEventsManager", event).unwrap();
    let layers = h.state().session.active().map(|d| d.doc.layer_count()).unwrap();
    save_all(&mut h);
    files.answer(Picked::Paths(vec!["/pics/only.psd".into()]));
    h.run_steps(6);
    assert_eq!(*written.borrow(), ["/pics/only.psd"]);
    assert!(h.state().session.active().unwrap().doc.layer_count() > layers, "the script event ran after the save");
    assert!(h.state().save_all.is_none());
    assert!(h.state().ui.status_error, "{}", h.state().ui.status);
    let doc = h.state().session.active().map(|d| d.doc.name.clone()).unwrap();
    let lines: Vec<String> = h.state().ui.notices.iter().filter(|n| n.tone == Tone::Bad).flat_map(|n| n.lines.clone()).collect();
    assert_eq!(lines, [doc], "the document, edited after its download, is named");
}

/// Only the run's own saves leave the recording: a File › Save of another document while the run
/// waits to judge its save is the user's and is recorded.
#[test]
fn a_save_of_its_own_during_the_run_stays_in_the_recording() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files, &[(Some("/pics/a.psd"), true), (Some("/pics/c.psd"), false)], &written);
    let other = h.state().session.documents()[1].doc.id;
    h.state_mut().run("actions.record", json!({"name": "Saves"})).unwrap();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    assert!(h.state().save_all.as_ref().is_some_and(|run| run.current.is_some()), "the run has not judged its save yet");
    h.state_mut()
        .with_document(other, |app| {
            app.run("layer.new.layer", json!({}))?;
            crate::menus::invoke_unguarded(app, &ctx, "file.save", json!({}))
        })
        .unwrap();
    h.run_steps(6);
    assert!(h.state().save_all.is_none());
    h.state_mut().run("actions.stop", json!({})).unwrap();
    assert_eq!(*written.borrow(), ["/pics/a.psd", "/pics/c.psd"]);
    let action = h.state().session.actions().list.actions().iter().find(|a| a.name == "Saves").expect("recorded");
    let saves = action.steps.iter().filter(|s| is_save(&s.command)).count();
    assert_eq!(saves, 1, "the user's own save is recorded, the run's is not: {:?}", action.steps);
}

/// The Save dialog's answer writes after the pass's own turn: stopping the recording before the
/// next pass still leaves that save out of the action.
#[test]
fn stopping_the_recording_right_after_the_save_dialog_answers_leaves_the_save_out() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(None, true)], &written);
    h.state_mut().run("actions.record", json!({"name": "Saves"})).unwrap();
    save_all(&mut h);
    assert!(h.state().file_dialog_open());
    files.answer(Picked::Paths(vec!["/pics/new.psd".into()]));
    h.state_mut().poll_file_dialog();
    assert_eq!(*written.borrow(), ["/pics/new.psd"], "the answer wrote the file");
    h.state_mut().run("actions.stop", json!({})).unwrap();
    let action = h.state().session.actions().list.actions().iter().find(|a| a.name == "Saves").expect("recorded");
    let steps: Vec<&str> = action.steps.iter().map(|s| s.command.as_str()).collect();
    assert!(!steps.iter().any(|id| is_save(id)), "no save is recorded: {steps:?}");
}

/// A format prompt's answer writes after the run's own turn: answered by automation, its next
/// request can save another document before any pass. That save is the user's and stays in the
/// recording, while the run's TIFF save leaves it.
#[test]
fn a_save_of_its_own_right_after_a_format_prompt_answers_stays_in_the_recording() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files, &[(Some("/pics/a.tif"), false), (Some("/pics/c.psd"), false)], &written);
    // Unsaved with its one layer, so File › Save writes the TIFF in place behind TIFF Options.
    let (tiff, other) = (h.state().session.documents()[0].doc.id, h.state().session.documents()[1].doc.id);
    h.state_mut().session.document_mut(tiff).expect("open").saved_revision = u64::MAX;
    h.state_mut().run("actions.record", json!({"name": "Saves"})).unwrap();
    save_all(&mut h);
    assert!(h.state().parked_save.is_some(), "the TIFF asks TIFF Options");
    let ctx = h.ctx.clone();
    let prompt = h.state().framework.dialogs.get::<HostedFormatOptions>().expect("TIFF Options is open").id();
    crate::dialogs::confirm(h.state_mut(), &ctx, prompt).unwrap();
    assert_eq!(*written.borrow(), ["/pics/a.tif"], "the answer wrote the TIFF");
    assert!(h.state().save_all.as_ref().is_some_and(|run| run.current.is_some()), "the run has not judged its save yet");
    h.state_mut()
        .with_document(other, |app| {
            app.run("layer.new.layer", json!({}))?;
            crate::menus::invoke_unguarded(app, &ctx, "file.save", json!({}))
        })
        .unwrap();
    h.run_steps(6);
    assert!(h.state().save_all.is_none());
    h.state_mut().run("actions.stop", json!({})).unwrap();
    let action = h.state().session.actions().list.actions().iter().find(|a| a.name == "Saves").expect("recorded");
    let saves: Vec<_> = action.steps.iter().filter(|s| is_save(&s.command)).collect();
    assert_eq!(saves.len(), 1, "{:?}", action.steps);
    assert!(saves[0].params.get("tiffCompression").is_none(), "the user's plain save is kept, not the run's TIFF save: {saves:?}");
}

/// Contents saved as a flat file that can no longer hold them: Save updates the smart object and
/// then asks for a file name, since that file is still out of date (#27790).
#[test]
fn save_asks_for_a_file_when_the_contents_own_file_is_out_of_date() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files, &[(Some("/pics/parent.psd"), false)], &written);
    let app = h.state_mut();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("layer.smartObjects.editContents", json!({})).unwrap();
    app.session.active_mut().unwrap().path = Some("/pics/contents.png".into());
    app.run("layer.new.layer", json!({})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "file.save", json!({})).unwrap();
    assert!(app.file_dialog_open(), "a name is asked for");
    assert!(app.session.active().unwrap().is_dirty());
}

/// An Edit Contents document saves back into its smart object, which journals Save Contents, not
/// `file.save`: that step stays out of the recording too.
#[test]
fn recording_leaves_out_an_edit_contents_document_saved_into_its_smart_object() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files, &[(Some("/pics/parent.psd"), false)], &written);
    let app = h.state_mut();
    // The white Background becomes the smart object.
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let parent = app.session.active_mut().unwrap();
    parent.saved_revision = parent.revision;
    app.run("layer.smartObjects.editContents", json!({})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    assert_eq!(dirty(&h), [false, true], "only the contents document has unsaved changes");
    h.state_mut().run("actions.record", json!({"name": "Saves"})).unwrap();
    save_all(&mut h);
    h.run_steps(6);
    assert!(h.state().save_all.is_none());
    assert!(!dirty(&h)[1], "the contents document was saved into its smart object");
    h.state_mut().run("actions.stop", json!({})).unwrap();
    let action = h.state().session.actions().list.actions().iter().find(|a| a.name == "Saves").expect("recorded");
    let steps: Vec<&str> = action.steps.iter().map(|s| s.command.as_str()).collect();
    let saves = ["file.save", "file.saveAs", "layer.smartObjects.saveContents"];
    assert!(!steps.iter().any(|id| saves.contains(id)), "no save is recorded: {steps:?}");
}

/// Contents saved as a flat file of their own save into the smart object and then ask for a file
/// name: the dialog's answer is a second save of the run, and stays out of the recording too.
#[test]
fn recording_leaves_out_an_edit_contents_document_saved_into_its_smart_object_and_its_own_file() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(Some("/pics/parent.psd"), false)], &written);
    let app = h.state_mut();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let parent = app.session.active_mut().unwrap();
    parent.saved_revision = parent.revision;
    app.run("layer.smartObjects.editContents", json!({})).unwrap();
    app.session.active_mut().unwrap().path = Some("/pics/contents.png".into());
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    h.state_mut().run("actions.record", json!({"name": "Saves"})).unwrap();
    save_all(&mut h);
    assert!(h.state().file_dialog_open(), "the contents' own file is out of date: a name is asked for");
    files.answer(Picked::Paths(vec!["/pics/contents.psd".into()]));
    h.run_steps(6);
    assert!(h.state().save_all.is_none());
    assert_eq!(*written.borrow(), ["/pics/contents.psd"], "the answer wrote the contents' file");
    h.state_mut().run("actions.stop", json!({})).unwrap();
    let action = h.state().session.actions().list.actions().iter().find(|a| a.name == "Saves").expect("recorded");
    let steps: Vec<&str> = action.steps.iter().map(|s| s.command.as_str()).collect();
    let saves = ["file.save", "file.saveAs", "layer.smartObjects.saveContents"];
    assert!(!steps.iter().any(|id| saves.contains(id)), "no save is recorded: {steps:?}");
}

/// A cancelled Save dialog after the smart object was updated leaves the contents' file unsaved,
/// which the report names.
#[test]
fn a_cancelled_dialog_after_saving_into_the_smart_object_is_reported() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(Some("/pics/parent.psd"), false)], &written);
    let app = h.state_mut();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let parent = app.session.active_mut().unwrap();
    parent.saved_revision = parent.revision;
    app.run("layer.smartObjects.editContents", json!({})).unwrap();
    app.session.active_mut().unwrap().path = Some("/pics/contents.png".into());
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    let contents = h.state().session.active().unwrap().doc.name.clone();
    h.state_mut().services.write_unconfirmed = true;
    save_all(&mut h);
    files.answer(Picked::Cancelled);
    h.run_steps(6);
    assert!(h.state().save_all.is_none());
    assert!(h.state().ui.status_error, "{}", h.state().ui.status);
    let reported = h.state().ui.notices.iter().any(|n| n.tone == Tone::Bad && n.lines.contains(&contents));
    assert!(reported, "a notice names the unsaved contents: {:?}", h.state().ui.notices);
}

/// #35375: on the web (`write_unconfirmed`), Save All reports started downloads instead of
/// claiming documents were saved, while desktop keeps "Documents saved: ...".
#[test]
fn on_the_web_save_all_status_reports_downloads_instead_of_saved() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(None, true), (None, true)], &written);
    h.state_mut().services.write_unconfirmed = true;
    save_all(&mut h);
    files.answer(Picked::Paths(vec!["/pics/first.psd".into()]));
    h.run_steps(6);
    files.answer(Picked::Paths(vec!["/pics/second.psd".into()]));
    h.run_steps(6);
    assert!(h.state().save_all.is_none());
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    assert_eq!(h.state().ui.status, "Downloads started: 2");
    assert!(!h.state().ui.status.contains("Documents saved"), "{}", h.state().ui.status);

    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(None, true), (None, true)], &written);
    h.state_mut().services.write_unconfirmed = true;
    save_all(&mut h);
    files.answer(Picked::Cancelled);
    h.run_steps(6);
    files.answer(Picked::Paths(vec!["/pics/second.psd".into()]));
    h.run_steps(6);
    assert!(h.state().save_all.is_none());
    assert!(h.state().ui.status_error, "{}", h.state().ui.status);
    assert_eq!(h.state().ui.status, "Downloads started: 1. Not downloaded: 1");
    let notice = h.state().ui.notices.iter().find(|n| n.tone == Tone::Bad).expect("failure notice");
    assert_eq!(notice.title, "Some documents were not downloaded");

    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(Some("/pics/desktop.psd"), true)], &written);
    save_all(&mut h);
    assert!(h.state().save_all.is_none());
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    assert_eq!(h.state().ui.status, "Documents saved: 1");
}

/// On the web, a document whose download started and was then edited by a Save Document script
/// still counts as a started download and is reported as having unsaved changes rather than not
/// downloaded, both on its own and alongside a cancelled download.
#[test]
fn on_the_web_save_all_distinguishes_newer_edits_from_cancelled_downloads() {
    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(None, true)], &written);
    h.state_mut().services.write_unconfirmed = true;
    let event = json!({"enabled": true, "add": {"event": "saveDocument", "steps": [["layer.new.layer", {}]]}});
    h.state_mut().run("file.scripts.scriptEventsManager", event.clone()).unwrap();
    save_all(&mut h);
    files.answer(Picked::Paths(vec!["/pics/edited.psd".into()]));
    h.run_steps(6);
    assert!(h.state().save_all.is_none());
    assert!(h.state().ui.status_error, "{}", h.state().ui.status);
    assert_eq!(h.state().ui.status, "Downloads started: 1. Unsaved changes: 1");
    let notice = h.state().ui.notices.iter().find(|n| n.tone == Tone::Bad).expect("unsaved notice");
    assert_eq!(notice.title, "Some documents have unsaved changes");

    let (files, written) = (Arc::new(ScriptedFiles::held()), Rc::default());
    let mut h = app_with(files.clone(), &[(None, true), (None, true)], &written);
    h.state_mut().services.write_unconfirmed = true;
    h.state_mut().run("file.scripts.scriptEventsManager", event).unwrap();
    let cancelled = h.state().session.documents()[0].doc.name.clone();
    save_all(&mut h);
    files.answer(Picked::Cancelled);
    h.run_steps(6);
    files.answer(Picked::Paths(vec!["/pics/edited.psd".into()]));
    h.run_steps(6);
    assert!(h.state().save_all.is_none());
    assert!(h.state().ui.status_error, "{}", h.state().ui.status);
    assert_eq!(h.state().ui.status, "Downloads started: 1. Not downloaded: 1. Unsaved changes: 1");
    let edited = h.state().session.documents()[1].doc.name.clone();
    let notice = h.state().ui.notices.iter().find(|n| n.tone == Tone::Bad).expect("mixed notice");
    assert_eq!(notice.title, "Some documents were not downloaded or have unsaved changes");
    assert_eq!(notice.lines, [cancelled, edited]);
}
