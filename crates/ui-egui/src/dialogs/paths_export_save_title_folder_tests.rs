//! #15145: the Paths command supplies its own native Save title, type and session directory.

use super::{answer, app, asked, ok, open};
use crate::PhotocraftApp;
use craft::host::{PickRequest, Picked, ScriptedFiles};
use serde_json::{Value, json};

fn paths_save(app: &mut PhotocraftApp, files: &ScriptedFiles) -> PickRequest {
    let dialog = open(app);
    ok(app, dialog);
    asked(files)
}

#[test]
fn title_ai_filter_and_initial_export_folder() {
    let remembered = tempfile::tempdir().unwrap();
    let (mut app, files) = app("paths");
    app.session.prefs.edit(|prefs| prefs.export.last_folder = remembered.path().to_string_lossy().into_owned());

    let request = paths_save(&mut app, &files);
    assert_eq!(request.title.as_deref(), Some(tl!("Choose where to save the paths")));
    assert_eq!(request.filters.len(), 1);
    assert_eq!(request.filters[0].extensions, ["ai"]);
    assert_eq!(request.directory.as_deref(), Some(remembered.path()));
}

#[test]
fn latest_open_folder_or_save_choice_is_used_across_documents() {
    let doc_dir = tempfile::tempdir().unwrap();
    let open_dir = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let save_dir = tempfile::tempdir().unwrap();
    let (mut app, files) = app("first");

    let input = open_dir.path().join("preset.txt");
    std::fs::write(&input, "sample").unwrap();
    app.pick_file_bytes(|_, _, bytes| {
        assert_eq!(bytes, b"sample");
        Ok(Value::Null)
    })
    .unwrap();
    answer(&mut app, &files, Picked::Paths(vec![input]));

    app.run("file.new", json!({"width": 30, "height": 20, "name": "second"})).unwrap();
    app.session.active_mut().unwrap().path = Some(doc_dir.path().join("second.pcraft").to_string_lossy().into_owned());
    assert_eq!(paths_save(&mut app, &files).directory.as_deref(), Some(open_dir.path()));
    answer(&mut app, &files, Picked::Cancelled);
    assert_eq!(paths_save(&mut app, &files).directory.as_deref(), Some(open_dir.path()));
    answer(&mut app, &files, Picked::Cancelled);

    // Framework form rows take their picker answers directly from the host.
    let host = app.framework.host().clone();
    let ticket = host.files().pick(PickRequest::folder("dialog"));
    let picked = Picked::Paths(vec![folder.path().to_path_buf()]);
    files.answer(picked.clone()).unwrap();
    assert_eq!(host.files().take_answer(ticket), Some(picked));
    assert_eq!(paths_save(&mut app, &files).directory.as_deref(), Some(folder.path()));
    answer(&mut app, &files, Picked::Cancelled);

    app.pick_save("second.pcraft", |_, _| Ok(Value::Null)).unwrap();
    answer(&mut app, &files, Picked::Saved { path: save_dir.path().join("second.pcraft"), file_type: None });
    assert_eq!(paths_save(&mut app, &files).directory.as_deref(), Some(save_dir.path()));
}
