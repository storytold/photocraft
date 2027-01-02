//! #28779: files picked together in File › Open as Smart Object, a raw among them, leave the last pick active once the
//! open-time Camera Raw dialog is done, though its Open makes the raw active.

use super::*;

/// A small PNG.
fn png_bytes() -> Vec<u8> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    photocraft_io::export(&s.active().unwrap().doc, "p.png", &Default::default()).unwrap().bytes
}

#[test]
fn a_raw_picked_before_a_png_leaves_the_png_active_once_the_dialog_is_accepted() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut app, dng) = raw_app_with_files(Some(files.clone()));
    app.background_jobs = false;
    let ctx = app.ctx().clone();
    let dir = tempfile::Builder::new().prefix("photocraft-open-as-so-raw-").tempdir().unwrap();
    let (raw_path, png_path) = (dir.path().join("IMG_0001.dng"), dir.path().join("pic.png"));
    std::fs::write(&raw_path, &dng).unwrap();
    std::fs::write(&png_path, png_bytes()).unwrap();
    app.open_dialog_as_smart_object().unwrap();
    files.answer(Picked::Paths(vec![raw_path, png_path])).expect("a dialog is open");
    app.poll_file_dialog();
    let active = |app: &PhotocraftApp| app.session.active().map(|st| st.doc.id);
    assert_eq!((app.session.documents().len(), app.raw_shelf.len()), (1, 1), "the raw waits for its dialog");
    let png = active(&app).expect("a document is active");
    // The dialog opens on the raw, which is no document yet.
    frame(&mut app);
    assert!(app.raw.is_some(), "the dialog is open");
    assert_eq!(active(&app), Some(png));
    // Accepted with its settings as they are.
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    frame(&mut app);
    assert!(app.raw.is_none() && app.raw_shelf.is_empty(), "the dialog is done");
    let place = app.session.documents().iter().position(|st| st.doc.id == png);
    assert_eq!((app.session.documents().len(), place), (2, Some(1)), "the raw's tab goes before the file picked after it");
    assert_eq!(active(&app), Some(png), "the last pick is active again");
    assert!(app.jobs.batches.is_empty(), "the set is forgotten once the dialog is done");
}

#[test]
fn a_cancelled_dialog_leaves_the_last_pick_active_too() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut app, dng) = raw_app_with_files(Some(files.clone()));
    app.background_jobs = false;
    let ctx = app.ctx().clone();
    let dir = tempfile::Builder::new().prefix("photocraft-open-as-so-raw-cancel-").tempdir().unwrap();
    let (first, raw_path, last) = (dir.path().join("a.png"), dir.path().join("IMG_0002.dng"), dir.path().join("z.png"));
    std::fs::write(&first, png_bytes()).unwrap();
    std::fs::write(&raw_path, &dng).unwrap();
    std::fs::write(&last, png_bytes()).unwrap();
    app.open_dialog_as_smart_object().unwrap();
    files.answer(Picked::Paths(vec![first, raw_path, last])).expect("a dialog is open");
    app.poll_file_dialog();
    let png = app.session.active().map(|st| st.doc.id).expect("a document is active");
    frame(&mut app);
    assert!(app.raw.is_some(), "the dialog is open");
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"cancel": true}})).unwrap().unwrap();
    frame(&mut app);
    assert!(app.raw.is_none());
    assert_eq!(app.session.documents().len(), 2, "the cancelled raw is closed");
    assert_eq!(app.session.active().map(|st| st.doc.id), Some(png), "the last pick is active");
}

/// Two raws of one name have both left the open documents before either is opened there: Open numbers them as it opens them.
#[test]
fn raws_of_one_name_get_a_number_each() {
    let (mut app, dng) = raw_app();
    let ctx = app.ctx().clone();
    let dir = tempfile::Builder::new().prefix("photocraft-open-as-so-raw-names-").tempdir().unwrap();
    for folder in ["a", "b"] {
        let path = dir.path().join(folder).join("photo.dng");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &dng).unwrap();
        crate::jobs_ui::start_open_as_smart_object(&mut app, &path.to_string_lossy(), None).unwrap();
    }
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"selectAll": true}, "commit": true}})).unwrap().unwrap();
    let names: Vec<_> = app.session.documents().iter().map(|st| st.doc.name.clone()).collect();
    assert_eq!(names, ["photo-1", "photo-2"]);
}
