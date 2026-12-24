//! #14074: File › Package asks for the destination with the platform folder picker, titled "Choose package
//! destination" and starting in the document's folder every time. The chosen folder is packaged into; Cancel writes
//! nothing and shows no message. No form opens.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use craft::host::{PickKind, Picked, ScriptedFiles};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::frame;

/// An app over `files` with a document saved (as far as the session knows) at `<home>/report.pcraft`.
fn app(files: Arc<ScriptedFiles>, home: &Path) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { files: Some(files), ..Default::default() });
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.session.active_mut().unwrap().path = Some(home.join("report.pcraft").to_string_lossy().into_owned());
    app
}

fn package(app: &mut PhotocraftApp) -> serde_json::Value {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, "file.package", json!({})).unwrap();
    // The frames that deliver the pick, then the app's poll that hands the answer back.
    frame(app);
    app.poll_file_dialog();
    frame(app);
    reply
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).map(|it| it.filter_map(|e| e.ok().map(|e| e.path())).collect()).unwrap_or_default()
}

#[test]
fn package_asks_for_a_folder_and_packages_into_it() {
    let (home, dest) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let files = Arc::new(ScriptedFiles::answering([Picked::Paths(vec![dest.path().to_path_buf()])]));
    let mut app = app(files.clone(), home.path());
    let reply = package(&mut app);
    assert!(reply.get("dialog").is_none() && app.framework.dialogs.open_dialogs().is_empty(), "no form opens: {reply}");
    let asked = files.requests();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].kind, PickKind::Folder);
    assert_eq!(asked[0].title.as_deref(), Some("Choose package destination"));
    assert_eq!(asked[0].directory.as_deref(), Some(home.path()), "starts in the document's folder");
    assert!(!entries(dest.path()).is_empty(), "the package was written into the chosen folder");
    assert!(
        app.session.journal.iter().any(|(id, p)| id == "file.package" && p["dir"] == json!(dest.path().to_string_lossy())),
        "file.package ran with that dir"
    );
}

#[test]
fn the_picker_starts_in_the_documents_folder_every_time() {
    let (home, dest) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let files = Arc::new(ScriptedFiles::answering([Picked::Paths(vec![dest.path().to_path_buf()]), Picked::Cancelled]));
    let mut app = app(files.clone(), home.path());
    package(&mut app);
    package(&mut app);
    let asked = files.requests();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1].directory.as_deref(), Some(home.path()), "not the folder picked last time");
}

#[test]
fn cancel_writes_nothing_and_says_nothing() {
    let (home, dest) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let files = Arc::new(ScriptedFiles::answering([Picked::Cancelled]));
    let mut app = app(files, home.path());
    package(&mut app);
    assert!(entries(dest.path()).is_empty() && entries(home.path()).is_empty(), "nothing written");
    assert!(!app.session.journal.iter().any(|(id, _)| id == "file.package"), "file.package did not run");
    assert!(!app.ui.status_error, "no message: {:?}", app.ui.status);
}

/// #13098: the package folder is the document's name with " Folder" appended, in the interface
/// language, also when the Package step is played from an action.
#[test]
fn the_package_folder_is_the_documents_name_with_folder_in_the_interface_language() {
    let (home, dest) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let files = Arc::new(ScriptedFiles::answering([Picked::Paths(vec![dest.path().to_path_buf()])]));
    let mut app = app(files, home.path());
    package(&mut app);
    assert_eq!(entries(dest.path()), [dest.path().join("report Folder")]);
    assert!(dest.path().join("report Folder").join("report.pcraft").is_file());

    // A recorded Package step played in the app, with the interface in a language whose catalog
    // translates the name.
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt as _};
    let de = home.path().join("de");
    let step = ActionStep::new("file.package", json!({"dir": de.to_string_lossy()}));
    app.session.actions_mut().list.push(Action::new("Package", vec![step])).unwrap();
    let german = crate::i18n::fixture_lang("de", "\t{name} Folder\t{name} Ordner\n");
    let played = crate::i18n::with_language(german, || app.run("actions.play", json!({"action": "Package"}))).unwrap();
    assert_eq!(played["ran"], 1, "{played}");
    assert_eq!(entries(&de), [de.join("report Ordner")]);
    assert!(de.join("report Ordner").join("report.pcraft").is_file());
}

/// #13098: after the interface language changes, a Package step run straight on the session (as an
/// Open Document script does when a file finishes opening) names the folder in the new language,
/// not the one the hook was made for before the switch.
#[test]
fn a_package_after_a_language_switch_uses_the_new_language() {
    let (home, dest) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let files = Arc::new(ScriptedFiles::answering([]));
    let mut app = app(files, home.path());
    let german = crate::i18n::fixture_lang("de", "\t{name} Folder\t{name} Ordner\n");
    crate::i18n::with_language(german, || {
        // The switch itself runs while German is drawn.
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, craft::menu::LANGUAGE_COMMAND, json!({"lang": "en"})).unwrap();
        app.session.execute("file.package", json!({"dir": dest.path().to_string_lossy()})).unwrap();
    });
    assert_eq!(entries(dest.path()), [dest.path().join("report Folder")]);
}

/// #13098: the name the app installs is made for the interface language when it is made, so a
/// Batch job's worker thread, whose own current language is English, gets the translated name.
#[test]
fn the_installed_name_is_translated_on_another_thread() {
    let german = crate::i18n::fixture_lang("de", "\t{name} Folder\t{name} Ordner\n");
    let named = crate::i18n::with_language(german, super::package_folder_name);
    let on_worker = std::thread::spawn(move || named("Artwork")).join().unwrap();
    assert_eq!(on_worker, "Artwork Ordner");
}
