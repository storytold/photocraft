//! #29996: Cancel in the Save As dialog that Close opened cancels the close.

use super::*;

/// Two documents that were never saved and have a change, in an app whose save dialog waits for `files`. Writing
/// fails while `broken` is set.
fn app(files: &Arc<ScriptedFiles>, broken: &std::rc::Rc<std::cell::Cell<bool>>) -> Box<PhotocraftApp> {
    let mut app = app_with_docs_over(2, Some(files.clone()));
    make_dirty(&mut app, 0);
    make_dirty(&mut app, 1);
    let broken = broken.clone();
    app.services.export = Some(Box::new(|_: &photocraft_doc::Document, _: &str, _: &crate::ExportSettings| Ok((b"out".to_vec(), Vec::new()))));
    app.services.write = Some(Box::new(move |_: &str, _: &[u8]| if broken.get() { Err("the disk is full".into()) } else { Ok(()) }));
    app
}

/// Answers Save, then the save dialog with `picked`.
fn save_as(h: &mut Prompted, files: &ScriptedFiles, picked: Picked) {
    answer(h, "save", false);
    h.run_steps(3);
    assert!(h.state().file_dialog_open());
    files.answer(picked);
    h.run_steps(3);
}

#[test]
fn cancel_in_save_as_ends_a_close_and_the_next_one_asks_again() {
    let (files, broken) = (Arc::new(ScriptedFiles::held()), Default::default());
    let mut h = prompt_for(app(&files, &broken), "file.close", craft::host::target::Os::Windows);
    let docs: Vec<_> = h.state().session.documents().iter().map(|d| d.doc.clone()).collect();
    save_as(&mut h, &files, Picked::Cancelled);
    assert!(h.state().discard.is_none() && !question_open(&h));
    let now = h.state().session.documents();
    assert!(now.len() == 2 && now.iter().zip(&docs).all(|(st, doc)| st.is_dirty() && Arc::ptr_eq(&st.doc, doc)), "both stay as they were");

    assert!(intercept(h.state_mut(), "file.close", &Value::Null));
    h.run_steps(3);
    save_as(&mut h, &files, Picked::Paths(vec!["/pics/kept.psd".into()]));
    assert_eq!((h.state().session.documents().len(), docs_left(&h)), (1, None), "saved and closed");
}

#[test]
fn a_failed_save_and_a_close_of_several_documents_ask_again() {
    let (files, broken) = (Arc::new(ScriptedFiles::held()), std::rc::Rc::new(std::cell::Cell::new(true)));
    let mut h = prompt_for(app(&files, &broken), "file.close", craft::host::target::Os::Windows);
    save_as(&mut h, &files, Picked::Paths(vec!["/pics/kept.psd".into()]));
    assert!(question_open(&h) && docs_left(&h) == Some(1), "the save failed");
    for command in ["file.closeAll", EXIT] {
        let mut h = prompt_for(app(&files, &broken), command, craft::host::target::Os::Windows);
        save_as(&mut h, &files, Picked::Cancelled);
        assert!(question_open(&h) && docs_left(&h) == Some(2), "{command}");
    }
}

#[test]
fn cancel_in_the_icc_question_ends_close_without_saving() {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = app(&files, &Default::default());
    app.services.write_unconfirmed = true;
    app.services.write = Some(Box::new(|_: &str, _: &[u8]| panic!("Cancel must not write a file")));
    app.run("file.new", json!({"width": 8, "height": 8, "profile": "display-p3"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    let doc = app.session.active().unwrap().doc.clone();
    let mut h = prompt_for(app, "file.close", craft::host::target::Os::Windows);
    save_as(&mut h, &files, Picked::Paths(vec!["/pics/kept.psd".into()]));
    assert!(crate::dialogs::save_as_icc_ui::pending(h.state()));
    let (ctx, id) = (h.ctx.clone(), question_id(&h));
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    assert!(h.state().discard.is_none() && !question_open(&h));
    let kept = h.state().session.active().unwrap();
    assert!(kept.is_dirty() && Arc::ptr_eq(&kept.doc, &doc));
    assert!(intercept(h.state_mut(), "file.close", &Value::Null));
}
