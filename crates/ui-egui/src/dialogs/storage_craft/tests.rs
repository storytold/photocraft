//! The window against a real Storage Craft server (`STORAGE_CRAFT_REPO`; skipped without it).

use std::path::Path;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use photocraft_storage::{Options, RemoteFile};
use serde_json::json;

use super::{COMMAND, StorageWindow};
use crate::PhotocraftApp;

#[path = "../../../../storage/tests/it/server.rs"]
mod server;
use server::Server;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The app with a real file service for PNG, and the pages it opens in the browser.
fn app(options: Option<Options>) -> (H, Receiver<String>) {
    let (pages, opened) = channel();
    let mut h = Harness::builder().with_size(egui::vec2(1280.0, 800.0)).with_max_steps(8).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let services = crate::Services {
            storage_craft: options,
            open_url: Some(Box::new(move |url: &str| pages.send(url.to_owned()).map_err(|e| e.to_string()))),
            import: Some(Box::new(|name, bytes, _| photocraft_io::import(name, bytes).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string()))),
            export: Some(Box::new(|doc, path, _| {
                photocraft_io::export(doc, path, &Default::default()).map(|r| (r.bytes, r.warnings)).map_err(|e| e.to_string())
            })),
            write: Some(Box::new(|path, bytes| std::fs::write(path, bytes).map_err(|e| e.to_string()))),
            file_stamp: Some(Box::new(|path: &str| {
                let data = std::fs::metadata(path).ok()?;
                Some(crate::FileStamp { len: data.len(), modified: data.modified().ok() })
            })),
            ..Default::default()
        };
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services)
    });
    h.run_steps(4);
    (h, opened)
}

/// Runs frames until `done`, or fails with what the window says.
fn until(h: &mut H, what: &str, done: impl Fn(&mut PhotocraftApp) -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done(h.state_mut()) {
        assert!(Instant::now() < end, "{what}: {}", h.state().ui.status);
        std::thread::sleep(Duration::from_millis(10));
        h.step();
    }
    h.run_steps(4);
}

fn idle(app: &mut PhotocraftApp) -> bool {
    app.storage_craft.as_ref().is_some_and(|storage| !storage.worker.snapshot().busy)
}

fn press(h: &mut H, label: &str) {
    h.get_by_role_and_label(egui::accesskit::Role::Button, label).click();
    h.run_steps(4);
}

fn show(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    h.run_steps(8);
}

fn connect(h: &mut H, server: &Server, pages: &Receiver<String>) {
    show(h);
    press(h, "Connect");
    consent(h, server, pages, &[]);
}

/// Answers the consent page the last press opened, choosing `files`.
fn consent(h: &mut H, server: &Server, pages: &Receiver<String>, files: &[&RemoteFile]) {
    let end = Instant::now() + Duration::from_secs(20);
    let page = loop {
        h.step();
        if let Ok(page) = pages.try_recv() {
            break page;
        }
        assert!(Instant::now() < end, "no consent page");
        std::thread::sleep(Duration::from_millis(10));
    };
    server.approve(&page, files);
    until(h, "connected", |app| idle(app) && app.storage_craft.as_ref().is_some_and(|storage| storage.worker.snapshot().craft_id.is_some()));
}

/// Draws over the whole document and saves it as a person does.
fn paint_and_save(h: &mut H, path: &Path, color: &str) {
    let app = h.state_mut();
    app.run("edit.fill", json!({"color": color})).unwrap();
    if app.session.active().unwrap().path.is_some() {
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "file.save", json!({})).unwrap();
        return;
    }
    let doc = app.session.active().unwrap().doc.id;
    let revision = app.session.active().unwrap().revision;
    let bytes = photocraft_io::export(&app.session.active().unwrap().doc, &path.to_string_lossy(), &Default::default()).unwrap().bytes;
    std::fs::write(path, bytes).unwrap();
    app.saved(doc, revision, &path.to_string_lossy(), &[], false);
}

fn red(h: &H) -> f32 {
    h.state().session.active().unwrap().doc.layers[0].surface().unwrap().pixel(1, 1)[0]
}

#[test]
fn two_people_edit_one_document_and_choose_the_current_version() {
    let Some(server) = Server::start(true) else { return };
    let folder = tempfile::tempdir().unwrap();
    let (mut mine, pages) = app(Some(server.options("photocraft", &folder.path().join("mine"))));
    let path = folder.path().join("poster.png");
    mine.state_mut().run("file.new", json!({"width": 8, "height": 8})).unwrap();
    paint_and_save(&mut mine, &path, "#ff0000");
    connect(&mut mine, &server, &pages);
    press(&mut mine, "Add to Storage Craft");
    until(&mut mine, "added", |app| app.storage_craft.as_ref().unwrap().worker.snapshot().links.iter().any(|link| !link.version.is_empty() && !link.waiting));

    until(&mut mine, "listed", |app| app.storage_craft.as_ref().unwrap().files.iter().any(|file| file.name == "poster.png"));
    let added = mine.state().storage_craft.as_ref().unwrap().worker.snapshot().links[0].clone();
    let shared = RemoteFile { id: added.file, name: added.name, version: added.version, size: 0, parent: None, can_edit: true, granted: true };

    // Another app on another computer is given the same file.
    let (mut theirs, pages) = app(Some(server.options("lightcraft", &folder.path().join("theirs"))));
    connect(&mut theirs, &server, &pages);
    press(&mut theirs, "Choose Files from Other Apps…");
    consent(&mut theirs, &server, &pages, &[&shared]);
    theirs.get_by_label("poster.png").click();
    theirs.run_steps(4);
    press(&mut theirs, "Open");
    until(&mut theirs, "opened", |app| app.session.active().is_some());
    assert!(!theirs.state().framework.dialogs.is_open::<StorageWindow>(), "opening a file closes the window");
    let copy = std::path::PathBuf::from(theirs.state().session.active().unwrap().path.clone().unwrap());
    paint_and_save(&mut theirs, &copy, "#00ff00");
    until(&mut theirs, "sent", |app| app.ui.status.contains("to Storage Craft"));

    // My save started from the first version, so both are kept and I am asked.
    paint_and_save(&mut mine, &path, "#0000ff");
    until(&mut mine, "conflict", |app| app.storage_craft.as_ref().unwrap().worker.snapshot().links[0].conflict.is_some());
    let file = mine.state().storage_craft.as_ref().unwrap().worker.snapshot().links[0].file.clone();
    assert_eq!(server.versions(&file).len(), 3, "every save is a version");

    // Edits that are only in the open document are never replaced.
    mine.state_mut().run("edit.fill", json!({"color": "#ffffff"})).unwrap();
    mine.run_steps(4);
    press(&mut mine, "Use Theirs");
    assert!(mine.state().ui.status.contains("Save or revert"), "{}", mine.state().ui.status);
    mine.state_mut().run("edit.undo", json!({})).unwrap();
    let app = mine.state_mut();
    let st = app.session.active_mut().unwrap();
    st.saved_revision = st.revision;
    mine.run_steps(4);
    press(&mut mine, "Use Theirs");
    until(&mut mine, "replaced", |app| app.ui.status.contains("latest version"));
    assert!(red(&mine) < 0.01, "their version is on the canvas");
    assert!(!mine.state().session.active().unwrap().is_dirty());
    assert_eq!(server.versions(&file).len(), 3, "my version stays in history");

    // An agent's save stays here and says so.
    mine.state_mut().automation_input = true;
    paint_and_save(&mut mine, &path, "#0000ff");
    mine.state_mut().automation_input = false;
    until(&mut mine, "idle", idle);
    assert_eq!(server.versions(&file).len(), 3);
    assert!(!mine.state().storage_craft.as_ref().unwrap().worker.snapshot().links[0].waiting);
    assert!(mine.state().ui.status.contains("An agent saved"), "{}", mine.state().ui.status);
}

#[test]
fn a_download_that_ends_during_a_drag_waits_for_it() {
    let Some(server) = Server::start(true) else { return };
    let folder = tempfile::tempdir().unwrap();
    let (mut mine, pages) = app(Some(server.options("photocraft", &folder.path().join("mine"))));
    let path = folder.path().join("poster.png");
    mine.state_mut().run("file.new", json!({"width": 8, "height": 8})).unwrap();
    paint_and_save(&mut mine, &path, "#ff0000");
    connect(&mut mine, &server, &pages);
    press(&mut mine, "Add to Storage Craft");
    until(&mut mine, "listed", |app| idle(app) && app.storage_craft.as_ref().unwrap().files.iter().any(|file| file.name == "poster.png"));

    // The same person's second computer saves a newer version.
    let (mut other, other_pages) = app(Some(server.options("photocraft", &folder.path().join("other"))));
    connect(&mut other, &server, &other_pages);
    until(&mut other, "listed", |app| !app.storage_craft.as_ref().unwrap().files.is_empty());
    other.get_by_label("poster.png").click();
    other.run_steps(4);
    press(&mut other, "Open");
    until(&mut other, "opened", |app| app.session.active().is_some());
    let copy = std::path::PathBuf::from(other.state().session.active().unwrap().path.clone().unwrap());
    paint_and_save(&mut other, &copy, "#0000ff");
    until(&mut other, "sent", |app| app.ui.status.contains("to Storage Craft"));

    press(&mut mine, "Choose Files from Other Apps…");
    assert!(mine.query_by_label("Cancel Connection").is_some(), "a second connection can be cancelled");
    let newest = other.state().storage_craft.as_ref().unwrap().worker.snapshot().links[0].clone();
    let file = RemoteFile { id: newest.file, name: newest.name, version: newest.version, size: 0, parent: None, can_edit: true, granted: true };
    consent(&mut mine, &server, &pages, &[&file]);
    let ctx = mine.ctx.clone();
    mine.state_mut().framework.dialogs.cancel::<StorageWindow>(&ctx);
    let button =
        |pressed| egui::Event::PointerButton { pos: egui::pos2(640.0, 400.0), button: egui::PointerButton::Middle, pressed, modifiers: Default::default() };
    mine.input_mut().events.push(button(true));
    mine.step();
    super::run(mine.state_mut(), &ctx, super::Ask::Refresh(path));
    until(&mut mine, "downloaded", |app| !app.storage_craft.as_ref().unwrap().held.is_empty());
    assert!(red(&mine) > 0.9, "the document does not change during the drag");
    mine.input_mut().events.push(button(false));
    until(&mut mine, "shown", |app| app.ui.status.contains("latest version"));
    assert!(red(&mine) < 0.01);

    // The file watcher saw the new file too, but showing it is one step to undo.
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(10));
        mine.step();
    }
    mine.state_mut().run("edit.undo", json!({})).unwrap();
    assert!(red(&mine) > 0.9);

    // Save a Copy over the linked file is a save of it.
    let link = mine.state().storage_craft.as_ref().unwrap().worker.snapshot().links[0].clone();
    let app = mine.state_mut();
    let doc = app.session.active().unwrap().doc.clone();
    crate::view_cmds::write_copy(app, &doc, &link.path.to_string_lossy(), Default::default()).unwrap();
    until(&mut mine, "copy sent", |app| idle(app) && app.storage_craft.as_ref().unwrap().worker.snapshot().links[0].version != link.version);
    assert_eq!(server.versions(&link.file).len(), 3);
}

#[test]
fn saving_an_ordinary_file_starts_no_connection() {
    let folder = tempfile::tempdir().unwrap();
    let options = Options {
        origin: "https://storage.craft.ing".into(),
        app: "photocraft".into(),
        callback: "/storage/callback".into(),
        folder: folder.path().join("links"),
        page: Default::default(),
    };
    let (mut h, _pages) = app(Some(options));
    h.state_mut().run("file.new", json!({"width": 8, "height": 8})).unwrap();
    paint_and_save(&mut h, &folder.path().join("plain.png"), "#ff0000");
    h.run_steps(4);
    assert!(h.state().storage_craft.is_none());
    assert!(!folder.path().join("links").exists());
}

#[test]
fn the_command_is_greyed_without_a_connection_to_use() {
    let (mut h, _pages) = app(None);
    assert!(!crate::menus::is_enabled(h.state(), COMMAND));
    let ctx = h.ctx.clone();
    assert!(crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).is_err());
}
