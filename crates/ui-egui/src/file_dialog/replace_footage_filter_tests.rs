//! #31794: Replace Footage offers image types and an unrestricted default.
use super::*;
use crate::{Services, menus};
use craft::host::{FileFilter, ScriptedFiles};
use std::sync::Arc;

#[test]
fn replace_footage_leaves_all_formats_open_and_omits_presets() {
    let files = Arc::new(ScriptedFiles::held());
    let services = Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    let dir = tempfile::tempdir().unwrap();
    // A lone still must have a digit in its name to become a video layer.
    let frame = dir.path().join("frame1.png");
    app.run("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    app.run("file.saveACopy", json!({"path": frame})).unwrap();
    app.run("layer.videoLayers.newVideoLayerFromFile", json!({"path": frame})).unwrap();
    *app.ui.recent_files = vec!["/project/frame1.png".into()];
    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "layer.videoLayers.replaceFootage", json!({})).unwrap();
    let request = files.requests().pop().unwrap();
    assert_eq!(request.kind, PickKind::Open);
    assert_eq!(request.directory.as_deref(), Some(Path::new("/project")));
    if cfg!(target_os = "macos") {
        assert!(request.filters.is_empty());
    } else {
        check_footage_groups(&request);
    }
    files.answer(Picked::Cancelled).unwrap();
    app.poll_file_dialog();
    app.open_dialog_file().unwrap();
    let open = files.requests().pop().unwrap();
    assert_eq!(open.filters[0], FileFilter::new("All Formats", filters::OPEN_EXTS));
    assert!(open.filters.contains(&FileFilter::new("Brushes", &["abr"])));
    assert_eq!(web_open_extensions(&open), None);
}

fn check_footage_groups(request: &PickRequest) {
    let all = &request.filters[0];
    assert_eq!(all.name, "All Formats");
    // The desktop portal and Windows take `*` as it is.
    assert!(all.extensions.iter().any(|e| e == "*"), "{all:?}");
    if cfg!(all(unix, not(target_vendor = "apple"))) {
        // rfd's zenity fallback writes `*.{extension}`, and zenity splits that on spaces.
        let matches_every_name = all.extensions.iter().any(|e| format!("*.{e}").split(' ').any(|pattern| pattern == "*"));
        assert!(matches_every_name, "zenity would hide names with no dot: {all:?}");
    } else {
        assert_eq!(all.extensions, ["*"]);
    }
    let offers = |ext: &str| request.filters[1..].iter().any(|f| f.extensions.iter().any(|e| e == ext));
    for ext in ["png", "gif", "jpg", "tif", "webp", "psd", "exr", "dng"] {
        assert!(offers(ext), "{ext}");
    }
    for ext in ["abr", "grd", "asl", "pat", "aco", "act", "ase", "kys", "atn", "raw", "mp4", "wav"] {
        assert!(!offers(ext), "{ext}");
    }
}

#[test]
fn mac_open_panel_receives_no_extension_restriction() {
    assert!(filters::footage_request(true).filters.is_empty());
    check_footage_groups(&filters::footage_request(false));
}

#[test]
fn footage_picker_hands_off_a_desktop_path_without_reading_it() {
    let files = Arc::new(ScriptedFiles::held());
    let services = Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("not-yet-readable.png");
    let seen = std::rc::Rc::new(std::cell::RefCell::new(None));
    let answer = seen.clone();
    app.pick_footage(move |_, file| {
        *answer.borrow_mut() = Some(file);
        Ok(Value::Null)
    })
    .unwrap();
    files.answer(Picked::Paths(vec![path.clone()])).unwrap();
    app.poll_file_dialog();
    assert!(matches!(&*seen.borrow(), Some(PickedFile::Path(got)) if Path::new(got) == path));
}

#[test]
fn web_footage_passes_an_empty_extension_list_instead_of_the_open_defaults() {
    let extensions = web_open_extensions(&filters::footage_request(false)).expect("None uses File › Open's filters");
    assert!(extensions.is_empty());
}

#[test]
fn web_picker_still_restricts_commands_with_specific_filters() {
    let req = PickRequest::open("table").filter("Color Table", &["act", "aco"]).filter("Palette", &["pal"]);
    assert_eq!(web_open_extensions(&req).unwrap(), ["act", "aco", "pal"]);
}
