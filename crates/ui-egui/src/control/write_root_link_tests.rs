//! #26102: the write root is given through a link to folder X, the session saves or opens a file there, and then
//! the link is pointed at folder Y. The document's recorded file goes through the link, so without its folder pinned
//! a save without a path, the mockup export's guard and the detaching of other tabs followed it into Y.
//!
//! The services stand in for `AuthorizedWorkspace`: writes go into X (the held handle), and a write's location is
//! spelled through the link while it still leads to X, else below X.
//!
//! Unix only: the links are symlinks. Windows junctions are not covered here.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::*;

fn call(app: &mut PhotocraftApp, ctx: &egui::Context, method: &str, params: Value) -> Value {
    let (req, _rx) = ControlRequest::new(method, params);
    match handle(app, ctx, &req) {
        Reply::Done(v) => v,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

struct Roots {
    _dir: tempfile::TempDir,
    /// The held folder, resolved.
    x: PathBuf,
    /// The folder the link is pointed at later, resolved.
    y: PathBuf,
    /// The write root as configured: a link to X.
    link: PathBuf,
}

impl Roots {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for name in ["x", "y"] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
        }
        let link = dir.path().join("root");
        std::os::unix::fs::symlink(dir.path().join("x"), &link).unwrap();
        let x = std::fs::canonicalize(dir.path().join("x")).unwrap();
        let y = std::fs::canonicalize(dir.path().join("y")).unwrap();
        Roots { _dir: dir, x, y, link }
    }

    /// Points the write root's link at Y.
    fn retarget(&self) {
        std::fs::remove_file(&self.link).unwrap();
        std::os::unix::fs::symlink(&self.y, &self.link).unwrap();
    }

    fn at(&self, name: &str) -> String {
        self.link.join(name).to_string_lossy().into_owned()
    }
}

/// A request path relative to the root, as `AuthorizedWorkspace` scopes it: the configured or the held spelling
/// stripped from an absolute one.
fn relative(link: &Path, x: &Path, path: &str) -> PathBuf {
    let p = Path::new(path);
    p.strip_prefix(link).or_else(|_| p.strip_prefix(x)).map_or_else(|_| p.to_path_buf(), Path::to_path_buf)
}

/// Where a write of `path` lands, as `AuthorizedWorkspace::write_location` names it.
fn write_location(link: &Path, x: &Path, path: &str) -> Option<String> {
    let held = std::fs::canonicalize(link).is_ok_and(|now| now == x);
    let root = if held { link } else { x };
    root.join(relative(link, x, path)).to_str().map(str::to_owned)
}

/// The writes of each kind: the automation's (through the handle on X) and the window's own (by path).
#[derive(Clone, Default)]
struct Writes {
    automation: Arc<Mutex<Vec<String>>>,
    user: Arc<Mutex<Vec<String>>>,
}

fn app_for(roots: &Roots, writes: &Writes) -> Box<PhotocraftApp> {
    use photocraft_color::{ColorMode, SampleType};
    use photocraft_doc::Document;
    use photocraft_geom::Size;
    let (link, x) = (roots.link.clone(), roots.x.clone());
    let (l1, x1, l2, x2, l3, x3) = (link.clone(), x.clone(), link.clone(), x.clone(), link.clone(), x.clone());
    let (automation, user) = (writes.automation.clone(), writes.user.clone());
    let services = crate::Services {
        export: Some(Box::new(|_: &photocraft_doc::Document, _: &str, _: &crate::ExportSettings| Ok((b"saved".to_vec(), Vec::new())))),
        write: Some(Box::new(move |path: &str, bytes: &[u8]| {
            user.lock().unwrap().push(path.to_owned());
            std::fs::write(path, bytes).map_err(|e| e.to_string())
        })),
        automation_write: Some(Box::new(move |path: &str, bytes: &[u8]| {
            automation.lock().unwrap().push(path.to_owned());
            std::fs::write(x1.join(relative(&l1, &x1, path)), bytes).map_err(|e| photocraft_engine::EngineError::Other(e.to_string()))
        })),
        automation_write_location: Some(Box::new(move |path: &str| write_location(&l2, &x2, path))),
        automation_replaces_file: Some(Box::new(move |path: &str, source: &str| {
            write_location(&l3, &x3, path).is_some_and(|target| photocraft_engine::file_cmds::same_destination(target, source))
        })),
        import: Some(Box::new(|name: &str, _: &[u8], _: &photocraft_io::ImportOptions| {
            Ok((Document::new(name, Size::new(24, 24), ColorMode::Rgb, SampleType::U8), Vec::new()))
        })),
        automation_read: Some(Box::new(move |path: &str| {
            let bytes = std::fs::read(x.join(relative(&link, &x, path))).map_err(|e| photocraft_engine::EngineError::Other(e.to_string()))?;
            Ok(crate::AutomationReadResult { name: path.rsplit('/').next().unwrap_or(path).to_string(), bytes, save_path: Some(path.to_string()) })
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.background_jobs = false;
    app
}

/// Case 1: after an automation save, File › Save and `app.save` without a path write the file while the link
/// leads to X; once it leads to Y both are refused with what to do instead, and nothing goes into Y.
#[test]
fn a_save_without_a_path_is_refused_once_the_write_roots_link_moves() {
    let roots = Roots::new();
    let writes = Writes::default();
    let mut app = app_for(&roots, &writes);
    let ctx = app.ctx().clone();
    app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.save_automation(Some("t.psd".into())).unwrap();
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some(roots.at("t.psd").as_str()));

    // While the link leads to X: unchanged.
    app.session.execute("layer.new.layer", json!({})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
    assert_eq!(*writes.user.lock().unwrap(), [roots.at("t.psd")], "File › Save writes the recorded file");

    roots.retarget();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    let refused = app.save_automation(None).unwrap_err();
    assert!(refused.contains("now leads somewhere else") && refused.contains("pass `path`"), "{refused}");
    let menu = crate::menus::invoke(&mut app, &ctx, "file.save", json!({}));
    assert!(menu.as_ref().is_err_and(|e| e.contains("now leads somewhere else")), "File › Save: {menu:?}");
    let user = writes.user.lock().unwrap().clone();
    assert_eq!(user.len(), 1, "no further write by path: {user:?}");
    assert_eq!(*writes.automation.lock().unwrap(), ["t.psd"], "no further automation write");
    assert!(!roots.y.join("t.psd").exists(), "nothing went into Y");
    assert!(app.session.active().unwrap().is_dirty(), "the document stays unsaved");

    // A save with a path still writes, below X.
    app.save_automation(Some("t.psd".into())).unwrap();
    assert_eq!(writes.automation.lock().unwrap().len(), 2);
    let recorded = app.session.active().unwrap().path.clone().unwrap();
    assert_eq!(Path::new(&recorded), roots.x.join("t.psd"), "the file is recorded below X");
}

/// Case 2: a document opened from X's `source.psd` becomes a mockup. Saving it as `source.psd` would flatten the
/// editable original, and the guard refuses that also after the link moved to a folder with another `source.psd`.
#[test]
fn the_mockup_guard_finds_the_editable_original_after_the_link_moves() {
    let roots = Roots::new();
    std::fs::write(roots.x.join("source.psd"), b"original").unwrap();
    std::fs::write(roots.y.join("source.psd"), b"another file").unwrap();
    let writes = Writes::default();
    let mut app = app_for(&roots, &writes);
    let ctx = app.ctx().clone();
    let r = call(&mut app, &ctx, "app.open", json!({"path": "source.psd"}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some(roots.at("source.psd").as_str()));
    let base = app.run("layer.new.layer", json!({"name": "Base"})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ffffff"})).unwrap();
    let art = app.run("layer.new.layer", json!({"name": "Artwork"})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#444444"})).unwrap();
    app.run("layer.select", json!({"layers": [base["layer"].clone(), art["layer"].clone()]})).unwrap();
    app.run("layer.convertToMockup", json!({})).unwrap();

    let refused = |app: &mut PhotocraftApp| app.save_automation(Some("source.psd".into())).err().unwrap_or_default();
    assert!(refused(&mut app).contains("preserve the editable original"), "while the link leads to X");
    roots.retarget();
    let after = refused(&mut app);
    assert!(after.contains("preserve the editable original"), "after the link moved: {after:?}");
    let automation = writes.automation.lock().unwrap().clone();
    assert!(automation.is_empty(), "{automation:?}");
    assert_eq!(std::fs::read(roots.x.join("source.psd")).unwrap(), b"original");
}

/// Case 3: tab A was saved to `a.psd` through the link. After the link moved, tab B saves `a.psd` (below X, through
/// the handle): that is A's file, so A is detached. A tab bound to Y's `a.psd` is another file and keeps it.
#[test]
fn a_save_detaches_the_tab_whose_file_it_wrote_after_the_link_moves() {
    let roots = Roots::new();
    std::fs::write(roots.y.join("a.psd"), b"in y").unwrap();
    let writes = Writes::default();
    let mut app = app_for(&roots, &writes);
    app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let a = app.session.active().unwrap().doc.id;
    app.save_automation(Some("a.psd".into())).unwrap();
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some(roots.at("a.psd").as_str()));

    roots.retarget();
    app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let in_y = roots.y.join("a.psd").to_string_lossy().into_owned();
    app.session.saved_to(in_y.clone());
    let c = app.session.active().unwrap().doc.id;
    app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.save_automation(Some("a.psd".into())).unwrap();

    let path_of = |app: &PhotocraftApp, doc| app.session.documents().iter().find(|st| st.doc.id == doc).and_then(|st| st.path.clone());
    assert_eq!(path_of(&app, a), None, "tab A's file was written over: it is detached");
    assert_eq!(path_of(&app, c), Some(in_y), "the tab bound to Y's a.psd keeps its file");
    assert_eq!(std::fs::read(roots.y.join("a.psd")).unwrap(), b"in y");
}

/// The pin itself: a folder that can't be resolved pins nothing; one moved away, or replaced by another folder under
/// the same path, counts as moved; the pinned file keeps the folder it was in.
#[test]
fn a_pin_notices_a_removed_or_replaced_folder() {
    use crate::app::write_pin::WritePin;
    let roots = Roots::new();
    assert!(WritePin::new(&roots.y.join("missing/f.psd").to_string_lossy()).is_none(), "no such folder");
    assert!(WritePin::new("f.psd").is_none(), "no folder at all");

    let pin = WritePin::new(&roots.at("f.psd")).unwrap();
    assert!(!pin.moved());
    assert_eq!(pin.pinned_file().map(PathBuf::from), Some(roots.x.join("f.psd")));
    roots.retarget();
    assert!(pin.moved(), "the link leads to Y");
    assert_eq!(pin.pinned_file().map(PathBuf::from), Some(roots.x.join("f.psd")), "still X's file");
    // X itself moved away and another folder took its path: where the file is isn't known.
    std::fs::rename(&roots.x, roots.y.join("x-old")).unwrap();
    std::fs::create_dir(&roots.x).unwrap();
    assert_eq!(pin.pinned_file(), None);

    let sub = roots.y.join("sub");
    std::fs::create_dir(&sub).unwrap();
    let pin = WritePin::new(&sub.join("f.psd").to_string_lossy()).unwrap();
    // Moved away (kept, so its inode can't be reused by the folder made next).
    std::fs::rename(&sub, roots.y.join("old")).unwrap();
    assert!(pin.moved(), "gone from the path");
    std::fs::create_dir(&sub).unwrap();
    assert!(pin.moved(), "another folder under the same path");
}

/// After the link moved, a Save As the user points at the recorded path writes there (into Y) and ends the pin:
/// File › Save then writes that file again.
#[test]
fn a_save_as_to_the_recorded_path_after_the_link_moves_ends_the_pin() {
    let roots = Roots::new();
    let writes = Writes::default();
    let mut app = app_for(&roots, &writes);
    let ctx = app.ctx().clone();
    app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.save_automation(Some("t.psd".into())).unwrap();
    roots.retarget();
    app.save_as_with(Some(roots.at("t.psd")), crate::FormatChoices::default()).unwrap();
    assert!(roots.y.join("t.psd").exists(), "the Save As wrote into Y");
    app.session.execute("layer.new.layer", json!({})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
    let user = writes.user.lock().unwrap().clone();
    assert_eq!(user, [roots.at("t.psd"), roots.at("t.psd")]);
    assert!(!app.session.active().unwrap().is_dirty());
}

/// A File › Save whose format prompt (here JPEG Options) is answered after the link moved is refused too: the check
/// runs again when the answered save writes, and nothing goes into Y.
#[test]
fn a_file_save_answered_in_a_format_prompt_after_the_link_moves_is_refused() {
    let roots = Roots::new();
    let writes = Writes::default();
    let mut app = app_for(&roots, &writes);
    let ctx = app.ctx().clone();
    app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.save_automation(Some("t.psd".into())).unwrap();
    let doc = app.session.active().unwrap().doc.id;
    roots.retarget();
    let settings = app.save_settings();
    app.write_answered_save(&ctx, doc, roots.at("t.psd"), &settings, false, ("file.save", json!({})));
    assert!(app.ui.status_error && app.ui.status.contains("now leads somewhere else"), "{}", app.ui.status);
    assert!(writes.user.lock().unwrap().is_empty(), "no write by path");
}

/// A plain File › Save that wrote X and is recorded only after the link moved (a background save) keeps the pin: the
/// next File › Save is refused. Only a Save As the user points at the recorded path ends it.
#[test]
fn a_plain_save_recorded_after_the_link_moves_keeps_the_pin() {
    let roots = Roots::new();
    let writes = Writes::default();
    let mut app = app_for(&roots, &writes);
    let ctx = app.ctx().clone();
    app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.save_automation(Some("t.psd".into())).unwrap();
    let (doc, revision) = {
        let st = app.session.active().unwrap();
        (st.doc.id, st.revision)
    };
    roots.retarget();
    // What the background File › Save's completion records: its worker saw the file in the folder the path leads to
    // now (the stand-in writes no file), which is not the pinned one.
    let wrote = crate::app::write_pin::Folder::holding(&roots.at("t.psd"));
    assert!(wrote.is_some());
    app.saved_in(doc, revision, &roots.at("t.psd"), &[], false, wrote);
    app.session.execute("layer.new.layer", json!({})).unwrap();
    let menu = crate::menus::invoke(&mut app, &ctx, "file.save", json!({}));
    assert!(menu.as_ref().is_err_and(|e| e.contains("now leads somewhere else")), "File › Save: {menu:?}");
}

/// A second save of the same document, refused because the first one still runs, leaves the first one's pin: once the
/// first save is recorded, the replaced folder still counts as moved.
#[test]
fn a_refused_second_save_leaves_the_running_saves_pin() {
    use std::sync::Condvar;
    use std::time::Duration;
    let roots = Roots::new();
    let writes = Writes::default();
    let gate: Arc<(Mutex<bool>, Condvar)> = Arc::default();
    let held = gate.clone();
    let mut app = app_for(&roots, &writes);
    app.services.automation_save = Some(Arc::new(move |_: &photocraft_doc::Document, _: &str, _: &crate::ExportSettings, _: &crate::jobs_ui::SaveCtl| {
        let (open, wake) = &*held;
        let mut open = open.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut waited = 0;
        while !*open && waited < 200 {
            open = wake.wait_timeout(open, Duration::from_millis(50)).unwrap_or_else(std::sync::PoisonError::into_inner).0;
            waited += 1;
        }
        Ok(Vec::new())
    }));
    app.background_jobs = true;
    let ctx = app.ctx().clone();
    app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let first = app.save_automation(Some("a.psd".into())).unwrap();
    assert_eq!(first["pending"], true, "{first}");
    // X moves away and another folder takes its path: the link leads there.
    std::fs::rename(&roots.x, roots.y.join("x-old")).unwrap();
    std::fs::create_dir(&roots.x).unwrap();
    let second = app.save_automation(Some("a.psd".into()));
    assert!(second.is_err(), "the second save waits for the first: {second:?}");
    {
        let (open, wake) = &*gate;
        *open.lock().unwrap() = true;
        wake.notify_all();
    }
    for _ in 0..2000 {
        if !app.saving() {
            break;
        }
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.saving(), "the first save finished");
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some(roots.at("a.psd").as_str()));
    let refused = app.save_automation(None);
    assert!(refused.as_ref().is_err_and(|e| e.contains("now leads somewhere else")), "the folder the first save pinned moved: {refused:?}");
}

/// Review of #35000: a recorded `file.saveAs` replayed to the recorded file after the link moved writes there and
/// ends the pin, as the menu's Save As does: File › Save then writes that file again.
#[test]
fn a_replayed_save_as_after_the_link_moves_ends_the_pin() {
    let roots = Roots::new();
    let writes = Writes::default();
    let mut app = app_for(&roots, &writes);
    let ctx = app.ctx().clone();
    app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.save_automation(Some("t.psd".into())).unwrap();
    roots.retarget();
    app.replay_save("file.saveAs", &json!({"path": roots.at("t.psd")})).unwrap();
    assert!(roots.y.join("t.psd").exists(), "the replayed Save As wrote into Y");
    app.session.execute("layer.new.layer", json!({})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
    assert_eq!(*writes.user.lock().unwrap(), [roots.at("t.psd"), roots.at("t.psd")]);
}

/// A user's background save whose worker waits until the gate opens, then reports nothing.
fn gated_user_save(gate: &Arc<(Mutex<bool>, std::sync::Condvar)>) -> crate::SaveFileFn {
    let held = gate.clone();
    Arc::new(move |_: &photocraft_doc::Document, _: &str, _: &crate::ExportSettings, _: &crate::jobs_ui::SaveCtl| {
        let (open, wake) = &*held;
        let mut open = open.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut waited = 0;
        while !*open && waited < 200 {
            open = wake.wait_timeout(open, std::time::Duration::from_millis(50)).unwrap_or_else(std::sync::PoisonError::into_inner).0;
            waited += 1;
        }
        Ok(Vec::new())
    })
}

/// Opens `gate` and ticks the app until its background save is recorded.
fn finish_save(app: &mut PhotocraftApp, ctx: &egui::Context, gate: &Arc<(Mutex<bool>, std::sync::Condvar)>) {
    {
        let (open, wake) = &**gate;
        *open.lock().unwrap() = true;
        wake.notify_all();
    }
    for _ in 0..2000 {
        if !app.saving() {
            break;
        }
        crate::jobs_ui::tick(app, ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!app.saving(), "the save finished");
}

/// Review of #35000: a Save As to the recorded file after the link moved runs in the background; a second Save As,
/// refused because the first still runs, leaves the first one's record, so the first still ends the pin once written.
#[test]
fn a_refused_second_save_as_leaves_the_running_save_as_ending_the_pin() {
    let roots = Roots::new();
    let writes = Writes::default();
    let gate: Arc<(Mutex<bool>, std::sync::Condvar)> = Arc::default();
    let mut app = app_for(&roots, &writes);
    let ctx = app.ctx().clone();
    app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.save_automation(Some("t.psd".into())).unwrap();
    roots.retarget();
    app.services.save_file = Some(gated_user_save(&gate));
    app.background_jobs = true;
    let first = app.save_as_with(Some(roots.at("t.psd")), crate::FormatChoices::default()).unwrap();
    assert_eq!(first["pending"], true, "{first}");
    // Another path, so that its record would replace the first one's if the refused start kept it.
    let second = app.save_as_with(Some(roots.at("other.psd")), crate::FormatChoices::default());
    assert!(second.is_err(), "the second Save As waits for the first: {second:?}");
    assert_eq!(app.save_as_writes.len(), 1, "the refused start left the running Save As's record");
    finish_save(&mut app, &ctx, &gate);
    app.session.execute("layer.new.layer", json!({})).unwrap();
    let saved = crate::menus::invoke(&mut app, &ctx, "file.save", json!({}));
    assert!(saved.is_ok(), "the first Save As ended the pin: {saved:?}");
}

/// Review of #35000: a Save As that started while the link still led to the pinned folder and finished after the link
/// was pointed elsewhere wrote where the path led when the worker was done: the worker reports that folder (the
/// stand-in writes no file, so it is the folder of the path), which is not the pinned one, so the document's file is
/// in the new folder and the pin ends. A File › Save then writes there.
#[test]
fn a_save_as_started_before_the_link_moved_and_written_after_it_ends_the_pin() {
    let roots = Roots::new();
    let writes = Writes::default();
    let gate: Arc<(Mutex<bool>, std::sync::Condvar)> = Arc::default();
    let mut app = app_for(&roots, &writes);
    let ctx = app.ctx().clone();
    app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.save_automation(Some("t.psd".into())).unwrap();
    app.services.save_file = Some(gated_user_save(&gate));
    app.background_jobs = true;
    let first = app.save_as_with(Some(roots.at("t.psd")), crate::FormatChoices::default()).unwrap();
    assert_eq!(first["pending"], true, "{first}");
    roots.retarget();
    finish_save(&mut app, &ctx, &gate);
    app.session.execute("layer.new.layer", json!({})).unwrap();
    let saved = crate::menus::invoke(&mut app, &ctx, "file.save", json!({}));
    assert!(saved.is_ok(), "the file is in the new folder, so the pin ended: {saved:?}");
}

/// The same background Save As with the link left alone keeps the pin: the worker saw the file in the pinned folder.
#[test]
fn a_save_as_written_in_the_pinned_folder_keeps_the_pin() {
    let roots = Roots::new();
    let writes = Writes::default();
    let gate: Arc<(Mutex<bool>, std::sync::Condvar)> = Arc::default();
    let mut app = app_for(&roots, &writes);
    let ctx = app.ctx().clone();
    app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.save_automation(Some("t.psd".into())).unwrap();
    app.services.save_file = Some(gated_user_save(&gate));
    app.background_jobs = true;
    let first = app.save_as_with(Some(roots.at("t.psd")), crate::FormatChoices::default()).unwrap();
    assert_eq!(first["pending"], true, "{first}");
    finish_save(&mut app, &ctx, &gate);
    roots.retarget();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    let saved = crate::menus::invoke(&mut app, &ctx, "file.save", json!({}));
    assert!(saved.as_ref().is_err_and(|e| e.contains("now leads somewhere else")), "File › Save: {saved:?}");
}
