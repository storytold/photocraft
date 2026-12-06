//! File › Save All (#20217): every document with unsaved changes is saved in turn, each save
//! waiting for the one before it, and a document whose save is cancelled is reported, not lost.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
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
