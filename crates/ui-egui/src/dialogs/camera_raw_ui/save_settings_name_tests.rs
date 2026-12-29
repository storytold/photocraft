//! #28701: Save Settings… in RAW Develop suggests the shown raw photo's name with `.xmp`,
//! still asks through the save picker when a sidecar of that name already exists, and keeps
//! `"RAW Develop Settings.xmp"` in the filter.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use craft::host::{PickKind, Picked, ScriptedFiles};
use serde_json::json;

use super::super::tests::hold_raw_open_turn;
use super::super::{filmstrip, menu};
use super::sidecar_path;
use crate::canvas::testing::frame;
use crate::{PhotocraftApp, Services};

const DEFAULT_NAME: &str = "RAW Develop Settings.xmp";

type Written = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

fn test_dng() -> Vec<u8> {
    use photocraft_raw::testgen::{DngSpec, mosaic, scene};
    let (w, h) = (48, 32);
    let mut spec = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 30000));
    spec.as_shot_neutral = Some([0.5, 1.0, 0.7]);
    spec.build()
}

fn raw_app_with_scripted_files(answers: impl IntoIterator<Item = Picked>) -> (Box<PhotocraftApp>, Arc<ScriptedFiles>, Written) {
    hold_raw_open_turn();
    let files = Arc::new(ScriptedFiles::answering(answers));
    let written: Written = Arc::default();
    let sink = written.clone();
    let services = Services {
        import: Some(Box::new(|name: &str, b: &[u8], opts: &photocraft_io::ImportOptions| {
            photocraft_io::import_with_options(name, b, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
        })),
        write: Some(Box::new(move |p: &str, b: &[u8]| {
            sink.lock().unwrap().push((p.to_string(), b.to_vec()));
            Ok(())
        })),
        files: Some(files.clone()),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("prefs.set", json!({"path": "rawDefaults.colorSpace", "value": "proPhoto"})).unwrap();
    (app, files, written)
}

fn deliver_save_settings(app: &mut PhotocraftApp, ctx: &egui::Context) {
    menu(app, ctx, "filter.cameraRaw", &json!({"ui": {"saveSettings": true}})).unwrap().unwrap();
    frame(app);
    app.poll_file_dialog();
    frame(app);
}

#[test]
fn save_settings_suggests_the_shown_raw_photos_name_across_filmstrip_switches() {
    let dng = test_dng();
    let (mut app, files, _) = raw_app_with_scripted_files([Picked::Cancelled, Picked::Cancelled]);
    let ctx = app.ctx().clone();
    let base = std::env::temp_dir().join(format!("photocraft-save-settings-name-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let dir_a = base.join("day1");
    let dir_b = base.join("day2");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();
    let first_path = dir_a.join("DSC_0001.dng").to_string_lossy().into_owned();
    let second_path = dir_b.join("Harbour at dawn.v2.cr2").to_string_lossy().into_owned();
    std::fs::write(&first_path, &dng).unwrap();
    std::fs::write(&second_path, &dng).unwrap();

    app.open_file(&first_path, &dng).unwrap();
    app.open_file(&second_path, &dng).unwrap();
    assert_eq!(app.raw_shelf.len(), 2);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();

    deliver_save_settings(&mut app, &ctx);
    let asked = files.requests();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].kind, PickKind::Save);
    assert_eq!(asked[0].file_name.as_deref(), Some("DSC_0001.xmp"));
    assert_eq!(asked[0].suggested_extension.as_deref(), Some("xmp"));
    assert_eq!(asked[0].directory.as_deref(), Some(dir_a.as_path()));

    // Switch the filmstrip to the second photo: Save Settings must follow the shown photo.
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"show": 1}}})).unwrap().unwrap();
    for _ in 0..3 {
        frame(&mut app);
    }
    deliver_save_settings(&mut app, &ctx);
    let asked = files.requests();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1].kind, PickKind::Save);
    assert_eq!(asked[1].file_name.as_deref(), Some("Harbour at dawn.v2.xmp"));
    assert_eq!(asked[1].suggested_extension.as_deref(), Some("xmp"));
    assert_eq!(asked[1].directory.as_deref(), Some(dir_b.as_path()));

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn save_settings_uses_save_picker_when_sidecar_already_exists_in_folder() {
    let dng = test_dng();
    let dir = std::env::temp_dir().join(format!("photocraft-save-settings-overwrite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let raw_path = dir.join("IMG_0100.cr2").to_string_lossy().into_owned();
    let existing_xmp = sidecar_path(&raw_path);
    let original_xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:Exposure2012="+0.50"/></rdf:RDF></x:xmpmeta>"#;
    std::fs::write(&raw_path, &dng).unwrap();
    std::fs::write(&existing_xmp, original_xmp).unwrap();

    // First cancel (declining to overwrite), then confirm saving to the existing sidecar path.
    let (mut app, files, written) = raw_app_with_scripted_files([Picked::Cancelled, Picked::Saved { path: PathBuf::from(&existing_xmp), file_type: None }]);
    let ctx = app.ctx().clone();
    app.open_file(&raw_path, &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": 1.25}}})).unwrap().unwrap();

    deliver_save_settings(&mut app, &ctx);
    let asked = files.requests();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].kind, PickKind::Save);
    assert_eq!(asked[0].file_name.as_deref(), Some("IMG_0100.xmp"));
    assert_eq!(asked[0].directory.as_deref(), Some(dir.as_path()));
    assert!(written.lock().unwrap().is_empty(), "cancelling the save picker must not overwrite the existing sidecar");
    assert_eq!(std::fs::read_to_string(&existing_xmp).unwrap(), original_xmp);

    deliver_save_settings(&mut app, &ctx);
    let writes = written.lock().unwrap().clone();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].0, existing_xmp);
    assert!(String::from_utf8_lossy(&writes[0].1).contains("crs:Exposure2012=\"+1.25\""));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn save_settings_in_filter_keeps_the_default_name() {
    let files = Arc::new(ScriptedFiles::answering([Picked::Cancelled]));
    let services = Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 16, "height": 16, "name": "portrait.png"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({})).unwrap().unwrap();

    deliver_save_settings(&mut app, &ctx);
    let asked = files.requests();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].kind, PickKind::Save);
    assert_eq!(asked[0].file_name.as_deref(), Some(DEFAULT_NAME));
    assert_eq!(asked[0].suggested_extension.as_deref(), Some("xmp"));
}

#[test]
fn save_settings_name_handles_extensions_dotfiles_and_missing_names() {
    let dng = test_dng();
    let (mut app, files, _) = raw_app_with_scripted_files([]);
    let ctx = app.ctx().clone();
    app.open_bytes("trip.01.nef", &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();

    let cases = [
        ("trip.01.nef", None, "trip.01.xmp"),
        ("IMG_0001", None, "IMG_0001.xmp"),
        (".hidden", None, ".hidden.xmp"),
        (".hidden.dng", None, ".hidden.xmp"),
        ("photo.", None, "photo.xmp"),
        ("   ", Some("/photos/fallback.cr2"), "fallback.xmp"),
        ("", None, DEFAULT_NAME),
        ("   ", None, DEFAULT_NAME),
        (".", None, DEFAULT_NAME),
        ("..", None, DEFAULT_NAME),
    ];

    for (name, path, expected) in cases {
        let raw = app.raw.as_mut().and_then(|s| s.raw_open.as_mut()).expect("raw open session");
        raw.name = name.to_string();
        raw.path = path.map(str::to_string);
        files.queue(Picked::Cancelled);
        deliver_save_settings(&mut app, &ctx);
        let asked = files.requests();
        let last = asked.last().expect("save request");
        assert_eq!(last.kind, PickKind::Save);
        assert_eq!(last.file_name.as_deref(), Some(expected), "name={name:?}, path={path:?}");
        assert_eq!(last.suggested_extension.as_deref(), Some("xmp"));
        if path.is_none() && expected != DEFAULT_NAME {
            assert_eq!(sidecar_path(name), expected);
            assert_eq!(sidecar_path(&format!("/photos/{name}")), format!("/photos/{expected}"));
            assert_eq!(sidecar_path(&format!("C:\\photos\\{name}")), format!("C:\\photos\\{expected}"));
        }
    }
}
