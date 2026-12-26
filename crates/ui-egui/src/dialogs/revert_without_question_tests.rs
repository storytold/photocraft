//! #29992: Revert reloads the file at once, without a question, as Undo takes it back.

use super::*;

/// Two documents, both with an unsaved change. The first one, which is active, has a file.
fn two_changed(folder: &tempfile::TempDir) -> Box<PhotocraftApp> {
    let mut app = app_with_docs(2);
    let path = folder.path().join("saved.png");
    std::fs::write(&path, photocraft_io::export(&app.session.documents()[0].doc, "saved.png", &Default::default()).unwrap().bytes).unwrap();
    make_dirty(&mut app, 1);
    make_dirty(&mut app, 0);
    app.session.active_mut().unwrap().path = Some(path.to_string_lossy().into_owned());
    app
}

#[test]
fn a_changed_document_is_reverted_at_once_in_one_step_that_undo_takes_back() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = two_changed(&folder);
    let ctx = app.ctx().clone();
    let (changed, steps) = (app.session.documents()[0].doc.clone(), app.session.documents()[0].history.past_len());
    let other = app.session.documents()[1].doc.clone();

    crate::menus::invoke(&mut app, &ctx, "file.revert", json!({})).unwrap();
    assert!(app.discard.is_none(), "nothing is asked");
    let st = &app.session.documents()[0];
    assert!(st.doc.layers.len() < changed.layers.len() && !st.is_dirty());
    assert_eq!((st.history.past_len(), app.session.documents().len()), (steps + 1, 2));
    assert_eq!(st.history.undo_label(), Some("Revert"));
    assert!(Arc::ptr_eq(&app.session.documents()[1].doc, &other) && app.session.documents()[1].is_dirty(), "the other tab is untouched");

    app.run("edit.undo", json!({})).unwrap();
    assert!(app.session.documents()[0].doc == changed && app.session.documents()[0].is_dirty());
}

#[test]
fn closing_and_leaving_still_ask() {
    let folder = tempfile::tempdir().unwrap();
    for (command, asked) in [("file.close", &[0][..]), ("file.closeAll", &[0, 1]), ("file.closeOthers", &[1]), (EXIT, &[0, 1])] {
        let mut app = two_changed(&folder);
        assert!(intercept(&mut app, command, &Value::Null), "{command}");
        let prompt = app.discard.take().expect(command);
        let mut docs: Vec<_> = prompt.docs.iter().filter_map(|&doc| index_of(&app, doc)).collect();
        docs.sort_unstable();
        assert_eq!((prompt.id.as_str(), &docs[..]), (command, asked));
    }
}

/// Not measured: with an open Free Transform, moved or not, the question stays, and Cancel keeps the box.
#[test]
fn an_open_free_transform_still_makes_it_ask() {
    let folder = tempfile::tempdir().unwrap();
    for open in [open_transform, open_untouched_transform] {
        let mut app = two_changed(&folder);
        open(&mut app);
        let (changed, moved) = (app.session.documents()[0].doc.clone(), crate::transform_tool::unsaved_transform(&app));
        let mut h = prompt_for(app, "file.revert", craft::host::target::Os::Windows);
        assert!(question_open(&h));
        answer(&mut h, "cancel", false);
        assert!(h.state().discard.is_none() && h.state().ui.transform.is_some());
        assert_eq!(crate::transform_tool::unsaved_transform(h.state()), moved);
        assert!(h.state().session.documents()[0].doc == changed);
    }
}

/// Nor were other edits that are not in the history yet, such as a path being drawn.
#[test]
fn a_path_being_drawn_still_makes_it_ask() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = two_changed(&folder);
    let owner = crate::vector_ui::capture_pen_owner(&app);
    app.ui.pen = Some(crate::vector_ui::PenPath::corners(&[[1.0, 1.0], [6.0, 1.0]], owner));
    assert!(intercept(&mut app, "file.revert", &Value::Null));
    assert!(app.discard.as_ref().is_some_and(|prompt| prompt.id == "file.revert"));
}

/// Another question that is up is answered first, as before.
#[test]
fn a_revert_waits_for_an_open_close_question() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = two_changed(&folder);
    assert!(intercept(&mut app, "file.close", &Value::Null));
    assert!(intercept(&mut app, "file.revert", &Value::Null));
    assert!(app.discard.as_ref().is_some_and(|prompt| prompt.id == "file.close") && app.ui.status_error);
}
