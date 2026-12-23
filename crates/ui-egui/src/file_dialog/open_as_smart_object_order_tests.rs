//! #28779: files picked together in File › Open as Smart Object open as documents in the order the dialog hands
//! them over, with and without background jobs, the last one active, as File › Open does (#14056). A file that
//! cannot be opened does not stop the others.

use std::path::PathBuf;
use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};

use crate::{PhotocraftApp, Services};

/// An app whose file dialog stays open until the test answers it.
fn app_with(background: bool) -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let services = Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.background_jobs = background;
    (app, files)
}

/// A small white PNG.
fn png_bytes() -> Vec<u8> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", serde_json::json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    photocraft_io::export(&s.active().unwrap().doc, "p.png", &Default::default()).unwrap().bytes
}

/// Files named `names` in a fresh directory for `tag`: PNGs, except `bad.png`, which is no image.
fn files(tag: &str, names: &[&str]) -> (PathBuf, Vec<String>) {
    let dir = std::env::temp_dir().join(format!("photocraft-open-as-so-order-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let paths = names
        .iter()
        .map(|name| {
            let path = dir.join(name);
            let bytes = if *name == "bad.png" { b"not an image".to_vec() } else { png_bytes() };
            std::fs::write(&path, bytes).unwrap();
            path.to_string_lossy().into_owned()
        })
        .collect();
    (dir, paths)
}

fn doc_names(app: &PhotocraftApp) -> Vec<String> {
    app.session.documents().iter().map(|d| d.doc.name.clone()).collect()
}

fn active_name(app: &PhotocraftApp) -> Option<String> {
    app.session.active().map(|s| s.doc.name.clone())
}

/// File › Open as Smart Object, answered with `paths` in the order given, run until every open is done.
fn pick(app: &mut PhotocraftApp, files: &ScriptedFiles, paths: &[String]) {
    let ctx = egui::Context::default();
    app.open_dialog_as_smart_object().unwrap();
    files.answer(Picked::Paths(paths.iter().map(PathBuf::from).collect())).expect("a dialog is open");
    app.poll_file_dialog();
    let t = std::time::Instant::now();
    while !app.jobs.opens.is_empty() {
        assert!(t.elapsed() < std::time::Duration::from_secs(30), "not done after 30 s");
        crate::jobs_ui::tick(app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn files_open_in_the_order_picked_and_the_last_is_active() {
    for background in [false, true] {
        let (dir, paths) = files(if background { "bg" } else { "fg" }, &["trans.png", "layered.png"]);
        let (mut app, files) = app_with(background);
        pick(&mut app, &files, &paths);
        assert_eq!(doc_names(&app), ["trans-1", "layered-1"], "background jobs: {background}");
        assert_eq!(active_name(&app).as_deref(), Some("layered-1"), "background jobs: {background}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn an_unreadable_file_does_not_stop_the_others() {
    for background in [false, true] {
        let (dir, paths) = files(if background { "bad-bg" } else { "bad-fg" }, &["zeta.png", "bad.png", "alpha.png"]);
        let (mut app, files) = app_with(background);
        pick(&mut app, &files, &paths);
        assert_eq!(doc_names(&app), ["zeta-1", "alpha-1"], "background jobs: {background}");
        assert_eq!(active_name(&app).as_deref(), Some("alpha-1"), "background jobs: {background}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
