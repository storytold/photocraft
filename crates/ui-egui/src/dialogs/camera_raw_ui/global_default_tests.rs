use super::{
    CameraRaw, PhotocraftApp, filmstrip, menu, settings,
    tests::{raw_app, raw_with_sidecar},
};
use photocraft_engine::prefs::{RawOpeningDefault, SavedPrefsExt};
use serde_json::json;

fn dng(model: &str) -> Vec<u8> {
    use photocraft_raw::testgen::{DngSpec, mosaic, scene};
    let (w, h) = (48, 32);
    let mut spec = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 30_000));
    spec.make = "PhotoCraft Test".into();
    spec.model = model.into();
    spec.build()
}

fn configure(app: &mut PhotocraftApp) {
    let mut global = CameraRaw::default();
    global.exposure = 0.75;
    let mut camera = CameraRaw::default();
    camera.exposure = -0.5;
    app.run(
        "prefs.set",
        json!({"values": {
            "rawDefaults.openingDefault": "preset:Bright",
            "rawDefaults.overrideOpeningByCamera": true,
            "rawDefaults.cameraOpeningDefaults": [
                {"camera": {"make": "PhotoCraft Test", "model": "Studio"}, "default": "preset:Dark"}
            ],
            "rawDefaults.developPresets": [
                {"name": "Bright", "settings": global},
                {"name": "Dark", "settings": camera}
            ],
            "rawDefaults.applyAutoTone": true
        }}),
    )
    .unwrap();
}

fn pixels(app: &PhotocraftApp, index: usize) -> Vec<u8> {
    photocraft_io::document_to_image(&app.session.documents()[index].doc, &mut Vec::new()).unwrap().data().to_vec()
}

#[test]
fn the_matching_camera_uses_its_preset_while_other_raws_use_the_global_preset() {
    let (mut app, _) = raw_app();
    configure(&mut app);
    let ctx = app.ctx().clone();
    app.open_bytes("first.dng", &dng("Studio")).unwrap();
    app.open_bytes("second.dng", &dng("Travel")).unwrap();

    let mut second = app.raw_shelf[1].raw.clone();
    let (second_defaults, _) = filmstrip::first_settings(&app, &mut second);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    assert!(settings(&app).unwrap().exposure < 0.0, "an override takes precedence over the global preset and Auto");
    assert!(second_defaults.exposure > 0.0, "a never-shown raw still uses the global preset");
    filmstrip::show_raw(&mut app, &ctx, 1).unwrap();
    assert_eq!(settings(&app).unwrap(), &second_defaults, "the filmstrip and the shown raw start from the same adjustments");
}

#[test]
fn opening_a_pathless_raw_directly_uses_the_same_preset_as_opening_it_through_the_dialog() {
    let (mut app, _) = raw_app();
    configure(&mut app);
    app.run("prefs.set", json!({"path": "rawDefaults.overrideOpeningByCamera", "value": false})).unwrap();
    let ctx = app.ctx().clone();
    let dng = dng("Studio");
    app.open_bytes("interactive.dng", &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    assert!(settings(&app).unwrap().exposure > 0.0, "the disabled override uses the global preset");
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();

    app.run("prefs.set", json!({"path": "rawDefaults.openInCameraRaw", "value": false})).unwrap();
    app.open_bytes("direct.dng", &dng).unwrap();
    assert_eq!(pixels(&app, 0), pixels(&app, 1), "the same preset develops the same sensor pixels through both paths");
    app.run("prefs.set", json!({"path": "rawDefaults.openingDefault", "value": "factory"})).unwrap();
    app.run("prefs.set", json!({"path": "rawDefaults.applyAutoTone", "value": false})).unwrap();
    app.open_bytes("factory.dng", &dng).unwrap();
    assert_ne!(pixels(&app, 1), pixels(&app, 2), "the preset changes actual developed pixels");
}

#[test]
fn camera_rendering_reports_a_missing_preview_and_keeps_factory_pixels() {
    let (mut app, _) = raw_app();
    let bytes = dng("Studio");
    app.run("prefs.set", json!({"path": "rawDefaults.openInCameraRaw", "value": false})).unwrap();
    app.open_bytes("factory.dng", &bytes).unwrap();
    app.run("prefs.set", json!({"path": "rawDefaults.openingDefault", "value": "camera"})).unwrap();
    let warnings = app.open_bytes("camera.dng", &bytes).unwrap();
    assert!(warnings.iter().any(|warning| warning == photocraft_io::raw::CAMERA_MATCH_UNAVAILABLE), "{warnings:?}");
    assert_eq!(pixels(&app, 0), pixels(&app, 1));
}

#[test]
fn a_sidecar_wins_over_the_preset_without_rewriting_the_file() {
    let mut prior = CameraRaw::default();
    prior.exposure = -0.75;
    let xmp = photocraft_io::camera_raw_xmp::save(&prior);
    let (mut app, bytes, dir, path, writes) = raw_with_sidecar("opening-preset", Some(&xmp));
    configure(&mut app);
    let ctx = app.ctx().clone();
    app.open_file(&path, &bytes).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    assert!(settings(&app).unwrap().exposure < 0.0, "the per-photo sidecar wins over the positive global exposure");
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    assert!(writes.lock().unwrap().is_empty(), "opening with existing adjustments does not write a sidecar");
    let _ = std::fs::remove_file(dir.join("IMG_0100.xmp"));
    let _ = std::fs::remove_file(dir.join("IMG_0100.cr2"));
    let _ = std::fs::remove_dir(dir);
}

#[test]
fn opening_defaults_round_trip_and_old_settings_keep_the_factory_choice() {
    let mut session = photocraft_engine::Session::new();
    session.load_prefs_json(r#"{"rawDefaults":{"applyAutoTone":true}}"#).unwrap();
    assert_eq!(session.prefs().raw_defaults.opening_default, RawOpeningDefault::Factory);
    assert!(!session.prefs().raw_defaults.override_opening_by_camera);
    assert!(session.prefs().raw_defaults.apply_auto_tone);

    let (mut app, _) = raw_app();
    configure(&mut app);
    let saved = app.session.prefs().raw_defaults.clone();
    session.load_prefs_json(&app.session.prefs_to_json()).unwrap();
    assert_eq!(session.prefs().raw_defaults, saved);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_path_backed_preset_redevelops_the_admitted_photo() {
    let (mut app, _) = raw_app();
    configure(&mut app);
    app.run("prefs.set", json!({"path":"rawDefaults.openInCameraRaw","value":false})).unwrap();
    app.run("prefs.set", json!({"path":"rawDefaults.applyAutoTone","value":false})).unwrap();
    let bytes = dng("Studio");
    app.open_bytes("reference.dng", &bytes).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("replaced.dng");
    std::fs::write(&path, b"the original photo has been replaced").unwrap();
    app.open_bytes_from("replaced.dng", &bytes, Some(path.to_str().unwrap())).unwrap();
    assert_eq!(pixels(&app, 0), pixels(&app, 1));
}

#[test]
fn a_missing_opening_preset_warns_but_factory_does_not() {
    let (mut app, _) = raw_app();
    assert!(app.session.prefs().raw_defaults.opening_preset_warning(None).is_none());
    app.run("prefs.set", json!({"path":"rawDefaults.openingDefault","value":"preset:Missing"})).unwrap();
    assert!(app.session.prefs().raw_defaults.opening_preset_warning(None).is_some());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn native_background_open_develops_the_original_handle_and_then_runs_the_open_script() {
    use photocraft_engine::jobs::{OpenSource, Started};
    let (mut app, _) = raw_app();
    configure(&mut app);
    app.run("prefs.set", json!({"values": {"rawDefaults.openInCameraRaw": false, "rawDefaults.applyAutoTone": false}})).unwrap();
    let bytes = dng("Studio");
    app.open_bytes("reference.dng", &bytes).unwrap();
    app.session.execute("image.imageRotation.90cw", json!({})).unwrap();
    let reference = pixels(&app, 0);
    app.session
        .execute("file.scripts.scriptEventsManager", json!({"enabled":true,"add":{"event":"openDocument","steps":[["image.imageRotation.90cw",{}]]}}))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("native.dng");
    std::fs::write(&path, &bytes).unwrap();
    let path = path.to_str().unwrap();
    app.background_jobs = true;
    let opened = match app.session.start_open_for_user_with_background("native.dng", OpenSource::Path(path.into()), true).unwrap() {
        Started::Job(job) => app.session.wait_job(job).unwrap(),
        Started::Done(result) => result,
    };
    let document = app.session.active().unwrap().doc.id;
    let warnings: Vec<String> = serde_json::from_value(opened["warnings"].clone()).unwrap();
    std::fs::write(path, b"replaced after admission").unwrap();
    crate::jobs_ui::after_open(&mut app, document, ("native.dng", None), Some(path), &warnings, None, None).unwrap();
    let ctx = app.ctx().clone();
    let start = std::time::Instant::now();
    while !app.raw_redevelop.is_empty() && start.elapsed() < std::time::Duration::from_secs(30) {
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(app.raw_redevelop.is_empty());
    assert_eq!(pixels(&app, 1), reference, "develop the admitted sensor data, then rotate exactly once");
}

#[test]
fn out_of_range_preset_exposure_is_unavailable() {
    let (mut app, _) = raw_app();
    app.run(
        "prefs.set",
        json!({"values": {
            "rawDefaults.openingDefault":"preset:Broken",
            "rawDefaults.developPresets":[{"name":"Broken","settings":{"exposure":100}}]
        }}),
    )
    .unwrap();
    let raw = &app.session.prefs().raw_defaults;
    assert!(raw.opening_preset(None).is_none());
    assert!(raw.opening_preset_warning(None).is_some());
}
