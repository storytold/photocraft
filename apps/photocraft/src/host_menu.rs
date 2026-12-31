//! `--host-menu <file>` (`PHOTOCRAFT_HOST_MENU`): the menu file of the program that starts PhotoCraft
//! (`photocraft_ui_egui::menus::host_menu`). That program may delete the file while the app runs, so the file is read
//! once, before the window opens, and never again.
//!
//! The choices made in the menu are read over this launch's control server and nowhere else, so a launch that starts
//! none (no `--control`, agent control turned off in Preferences, the Nightly profile) adds no menu: its rows would
//! take clicks that nothing ever carries out. Neither that nor a file that gives no menu stops the launch: the app
//! opens without the menu and a notice says why.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use photocraft_ui_egui::menus::host_menu::{HostMenu, HostMenuError};
use photocraft_ui_egui::{PhotocraftApp, i18n, notices};

/// The largest menu file read, in KiB. The text of a menu at every one of its limits is tens of kilobytes at most.
const MAX_FILE_KIB: u64 = 256;

/// Why this launch has no control server, the one reader of the menu's choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoReader {
    /// The Nightly profile starts no control server, with `--control` or without.
    Nightly,
    /// Neither `--control` nor `PHOTOCRAFT_CONTROL_PORT` was given.
    NoControlFlag,
    /// `--control` was given and Preferences › AI Integrations › Allow Agent Control refused it.
    AgentControlOff,
}

/// Why nothing can read the menu's choices in this launch, or `None` when its control server runs. `asked` is whether
/// the launch named a control port, `serving` whether the server was set up: asked for and not set up means the
/// preference refused it, since a port that cannot be bound ends the launch.
pub(crate) fn no_reader(nightly: bool, asked: bool, serving: bool) -> Option<NoReader> {
    if serving {
        None
    } else if nightly {
        Some(NoReader::Nightly)
    } else if asked {
        Some(NoReader::AgentControlOff)
    } else {
        Some(NoReader::NoControlFlag)
    }
}

/// Why the launch added no menu.
#[derive(Debug)]
enum Unusable {
    NoReader(NoReader),
    Read(std::io::Error),
    /// A folder, a pipe or a device.
    NotAFile,
    TooLarge,
    Menu(HostMenuError),
}

impl Unusable {
    /// The notice's line in the interface language: one whole sentence, which names `file` when the reason is the
    /// file's, so a translation can put the name where its language wants it. A reason that is not PhotoCraft's text
    /// (the operating system's error, the JSON parser's message) is filled in as it came.
    fn message(&self, file: &Path) -> String {
        let file = file.display().to_string();
        match self {
            Self::NoReader(NoReader::Nightly) => {
                i18n::t("PhotoCraft Nightly has no control server, so no program could read what is chosen in a host menu.").to_owned()
            }
            Self::NoReader(NoReader::NoControlFlag) => {
                i18n::t("What is chosen in a host menu is read over the control server, and this launch started none. Start PhotoCraft with --control to get the menu.")
                    .to_owned()
            }
            Self::NoReader(NoReader::AgentControlOff) => i18n::t(
                "What is chosen in a host menu is read over the control server, and Preferences › AI Integrations › Allow Agent Control is off, so this launch started none.",
            )
            .to_owned(),
            Self::Read(error) => i18n::fmt(i18n::t("{file} could not be read: {error}."), &[("file", &file), ("error", &error.to_string())]),
            Self::NotAFile => i18n::fmt(i18n::t("{file} is not a file."), &[("file", &file)]),
            Self::TooLarge => i18n::fmt(i18n::t("{file} is larger than {limit} KiB."), &[("file", &file), ("limit", &MAX_FILE_KIB.to_string())]),
            Self::Menu(error) => i18n::fmt(i18n::t("{file} cannot be used: {reason}."), &[("file", &file), ("reason", &error.message())]),
        }
    }
}

/// The menu file of this launch, as it read at start-up.
pub(crate) struct Loaded {
    /// The file as the launch named it, for the notice.
    path: PathBuf,
    file: Result<Vec<u8>, Unusable>,
}

/// Reads the menu file at `path`, at most [`MAX_FILE_KIB`] of it. With `no_reader`, the reason this launch has no
/// control server ([`no_reader`]), the file is not read: no menu is added whatever it holds.
pub(crate) fn load(path: &Path, no_reader: Option<NoReader>) -> Loaded {
    let file = match no_reader {
        Some(why) => Err(Unusable::NoReader(why)),
        None => read(path),
    };
    Loaded { path: path.to_owned(), file }
}

fn read(path: &Path) -> Result<Vec<u8>, Unusable> {
    let limit = MAX_FILE_KIB * 1024;
    let mut bytes = Vec::new();
    // A pipe would hold the launch until somebody writes to it: only a regular file is a menu file.
    let file = crate::services::open_without_waiting(path).map_err(Unusable::Read)?;
    if !file.metadata().map_err(Unusable::Read)?.is_file() {
        return Err(Unusable::NotAFile);
    }
    file.take(limit + 1).read_to_end(&mut bytes).map_err(Unusable::Read)?;
    if bytes.len() as u64 > limit {
        return Err(Unusable::TooLarge);
    }
    Ok(bytes)
}

/// Gives `app` the menu, or posts the notice that says why the launch has none. Called once the window's language is
/// set: the menu's title is checked against PhotoCraft's own titles in that language, and the notice reads in it.
pub(crate) fn install(app: &mut PhotocraftApp, loaded: Loaded) {
    let why = match loaded.file.and_then(|bytes| HostMenu::parse(&bytes).map_err(Unusable::Menu)) {
        Ok(menu) => {
            app.set_host_menu(menu);
            return;
        }
        Err(why) => why,
    };
    // The log gets the reason without the file's name: a path can hold a user's name.
    log::warn!("host menu not added: {why:?}");
    notices::post(app, i18n::t("The host menu was not added"), vec![why.message(&loaded.path)], notices::Tone::Bad, None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_engine::Session;

    /// A menu file as a launcher writes it: one line of UTF-8 JSON, non-ASCII characters unescaped.
    const HOST_FILE: &str =
        r#"{"title": "Pipeline", "items": [{"id": "open", "label": "Open…"}, {"separator": true}, {"id": "publish", "label": "Publish…"}]}"#;

    fn app() -> Box<PhotocraftApp> {
        PhotocraftApp::new(Session::new(), Default::default())
    }

    fn file(dir: &tempfile::TempDir, name: &str, text: &str) -> PathBuf {
        let path = dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    /// The lines of the one notice `loaded` posts when it adds no menu.
    fn refused(loaded: Loaded, what: &str) -> Vec<String> {
        let mut app = app();
        let before = app.ui.notices.len();
        install(&mut app, loaded);
        assert!(app.host_menu().is_none(), "{what}");
        let posted = &app.ui.notices[before..];
        assert_eq!(posted.len(), 1, "{what}: {posted:?}");
        posted[0].lines.clone()
    }

    #[test]
    fn the_menu_is_read_once_and_outlives_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let loaded = load(&file(&dir, "host_menu.json", HOST_FILE), None);
        // The launcher removes the folder when its own process ends, while PhotoCraft may still run.
        dir.close().unwrap();
        let mut app = app();
        let notices = app.ui.notices.len();
        install(&mut app, loaded);
        assert!(app.host_menu().is_some(), "the file was read before its folder went");
        assert_eq!(app.ui.notices.len(), notices, "a good file posts nothing");
    }

    #[test]
    fn an_unusable_file_adds_no_menu_and_says_why_without_stopping_the_launch() {
        let dir = tempfile::tempdir().unwrap();
        // A file that is not there, a folder, and a file that breaks a rule of the menu.
        let unusable =
            [dir.path().join("missing.json"), dir.path().to_owned(), file(&dir, "rule.json", r#"{"title": "File", "items": [{"id": "a", "label": "A"}]}"#)];
        for path in unusable {
            let shown = path.display().to_string();
            let lines = refused(load(&path, None), &shown);
            let named = lines.iter().find(|line| line.contains(shown.as_str())).unwrap_or_else(|| panic!("the notice names {shown}: {lines:?}"));
            assert!(named.replace(shown.as_str(), "").trim().len() > 1, "a reason stands with the file's name: {lines:?}");
        }
    }

    /// The menu's choices have one reader, the launch's control server. Without it the menu would take clicks that
    /// nothing carries out, so it is left out and the notice says which of the three reasons applies.
    #[test]
    fn without_a_control_server_no_menu_is_added_and_a_notice_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir, "host_menu.json", HOST_FILE);
        // (Nightly, a control port was asked for): no launch of these three serves one.
        let mut said = Vec::new();
        for (nightly, asked) in [(true, true), (false, false), (false, true)] {
            let why = no_reader(nightly, asked, false).unwrap_or_else(|| panic!("nightly {nightly}, asked {asked}: nothing serves"));
            let lines = refused(load(&path, Some(why)), &format!("{why:?}"));
            assert!(lines.iter().all(|line| !line.trim().is_empty()), "{why:?}: {lines:?}");
            assert!(!said.contains(&lines), "{why:?} reads like another reason: {lines:?}");
            said.push(lines);
        }
        // The same file with the server running is the menu.
        let mut app = app();
        install(&mut app, load(&path, no_reader(false, true, true)));
        assert!(app.host_menu().is_some());
    }
}
