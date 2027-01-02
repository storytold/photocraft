//! #30938: a brush or gradient file dropped again loads at once, as a new numbered group beside the first one. File › Open
//! keeps its question.

use craft::ui::runtime::drag::OsFile;
use photocraft_engine::presets::PresetsExt;

use super::DropTo;
use crate::PhotocraftApp;

fn brushes() -> Vec<u8> {
    use craft_psd::abr::{LegacyBrush, LegacyTip, write_v12};
    let tip = LegacyTip::Computed { diameter: 9, hardness: 100, angle: 0, roundness: 100 };
    write_v12(2, &[LegacyBrush { name: "Chalk".into(), spacing: 25, anti_alias: true, tip }], true).unwrap()
}

fn gradients() -> Vec<u8> {
    use craft_psd::grd::{GrdColor, GrdGradient, GrdStop, write};
    let stop = |location: f32, color| GrdStop { location, midpoint: 0.5, color };
    let stops = vec![stop(0.0, GrdColor::Foreground), stop(1.0, GrdColor::Rgb([1.0, 0.0, 0.0]))];
    write(&[GrdGradient { name: "Ember".into(), stops, ..Default::default() }])
}

fn groups(app: &PhotocraftApp) -> (Vec<String>, Vec<String>) {
    let brushes = app.session.tools.presets.iter().filter(|preset| !preset.builtin).map(|preset| preset.group.clone()).collect();
    let gradients = app.session.presets().gradients.iter().map(|group| group.name.clone()).filter(|name| name.starts_with("Fire")).collect();
    (brushes, gradients)
}

fn asks(app: &PhotocraftApp) -> bool {
    crate::dialogs::alerts::prompt_tagged::<crate::preset_group_prompt::PresetClash>(app).is_some()
}

/// Drops the files as the operating system hands them over: with their paths, or with their bytes only.
fn drop_twice(files: impl Fn() -> Vec<OsFile>, to: DropTo) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.open_dropped(&ctx, files(), to);
    let first = app.session.tools.presets.iter().find(|preset| preset.group == "Kit").cloned().expect("the brush loaded");
    app.open_dropped(&ctx, files(), to);
    assert!(!asks(&app) && !app.ui.status_error, "{to:?}: {}", app.ui.status);
    let (brushes, gradients) = groups(&app);
    assert_eq!((brushes, gradients), (vec!["Kit".into(), "Kit 2".into()], vec!["Fire".into(), "Fire (2)".into()]), "{to:?}");
    assert_eq!(app.session.tools.presets.iter().find(|preset| preset.group == "Kit"), Some(&first), "the first group is untouched");
}

fn file(name: &str, bytes: Vec<u8>) -> OsFile {
    let mut file = OsFile::default();
    file.name = name.into();
    file.bytes = Some(bytes.into());
    file
}

#[test]
fn a_preset_file_dropped_again_adds_a_group_without_a_question() {
    for to in [DropTo::Window, DropTo::Slot(0), DropTo::Canvas { at: None }] {
        drop_twice(|| vec![file("Kit.abr", brushes()), file("Fire.grd", gradients())], to);
    }
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str, bytes: Vec<u8>| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let paths = [at("Kit.abr", brushes()), at("Fire.grd", gradients())];
    let on_disk = || {
        let dropped = |path: &std::path::PathBuf| {
            let mut file = OsFile::default();
            file.name = path.file_name().unwrap().to_string_lossy().into_owned();
            file.path = Some(path.clone());
            file
        };
        paths.iter().map(dropped).collect()
    };
    drop_twice(on_disk, DropTo::Window);
}

/// The browser reads a dropped file first and hands over its contents later.
#[test]
fn a_preset_file_dropped_again_in_the_browser_adds_a_group_too() {
    let inbox: crate::services::Inbox = Default::default();
    let services = crate::Services { inbox: Some(inbox.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    for _ in 0..2 {
        inbox.lock().unwrap().extend([("Kit.abr".into(), brushes()), ("Fire.grd".into(), gradients())]);
        app.drain_inbox();
        assert!(!asks(&app) && !app.ui.status_error, "{}", app.ui.status);
    }
    assert_eq!(groups(&app), (vec!["Kit".into(), "Kit 2".into()], vec!["Fire".into(), "Fire (2)".into()]));
}

#[test]
fn file_open_still_asks_about_the_group() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.open_dropped(&ctx, vec![file("Kit.abr", brushes())], DropTo::Window);
    app.open_bytes("Kit.abr", &brushes()).unwrap();
    assert!(asks(&app));
    assert_eq!(groups(&app).0, ["Kit"]);
}

/// The name with the replacement character is another file: it must not load in place of the dropped one.
#[cfg(unix)]
#[test]
fn a_dropped_path_that_is_not_unicode_loads_no_other_file() {
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in [(&b"Kit\xff.abr"[..], brushes()), (b"Fire\xff.grd", gradients())] {
        let path = dir.path().join(std::ffi::OsStr::from_bytes(name));
        std::fs::write(path.to_string_lossy().as_ref(), bytes).unwrap();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let mut file = OsFile::default();
        file.name = path.file_name().unwrap().to_string_lossy().into_owned();
        file.path = Some(path);
        let ctx = app.ctx().clone();
        app.open_dropped(&ctx, vec![file], DropTo::Window);
        assert_eq!(groups(&app), (vec![], vec![]));
        assert!(app.ui.status_error && app.ui.status.contains("not valid Unicode"), "{}", app.ui.status);
    }
}
