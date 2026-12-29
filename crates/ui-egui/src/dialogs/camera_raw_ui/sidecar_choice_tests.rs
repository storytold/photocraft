use super::*;
use serde_json::json;

#[test]
fn geometry_alone_writes_a_sidecar_and_the_next_open_applies_it_once() {
    let (mut app, dng, dir, path, written) = raw_with_sidecar("transform", None);
    let ctx = app.ctx().clone();
    open_dialog_at(&mut app, &ctx, &dng, &path);
    let geometry = photocraft_io::raw::RawGeometry { turns: 1, flip_horizontal: true, angle: 2.0, ..Default::default() };
    let preview = develop(&mut app, &ctx, json!({"ui":{"set":{"geometry":geometry}}}));
    assert_eq!(preview["sourceSize"], json!([32, 48]));
    assert_eq!(preview["geometry"], json!(geometry));
    let open = json!({"ui": {"commit": true}});
    menu(&mut app, &ctx, "filter.cameraRaw", &open).unwrap().unwrap();
    let bytes = written.lock().unwrap()[0].1.clone();
    let report = photocraft_io::camera_raw_xmp::load(&mut CameraRaw::default(), &bytes).unwrap();
    assert_eq!(report.geometry, geometry);
    std::fs::write(sidecar_path(&path), bytes).unwrap();
    open_dialog_at(&mut app, &ctx, &dng, &path);
    let raw = app.raw.as_ref().unwrap().raw_open.as_ref().unwrap();
    assert_eq!(raw.geometry, geometry);
    assert!(!raw.geometry_edited());
    menu(&mut app, &ctx, "filter.cameraRaw", &open).unwrap().unwrap();
    assert_eq!(written.lock().unwrap().len(), 1, "opening an unchanged sidecar must not rewrite it");
    app.run("prefs.set", json!({"path": "rawDefaults.openInCameraRaw", "value": false})).unwrap();
    app.open_file(&path, &dng).unwrap();
    assert_eq!(app.session.documents().len(), 3);
    for state in app.session.documents() {
        assert_eq!((state.doc.size.width, state.doc.size.height), (32, 48));
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn explicit_framing_survives_ignore_and_stays_with_its_filmstrip_entry() {
    let files = Arc::new(ScriptedFiles::answering([]));
    let (mut app, dng, dir, path, written) = raw_with_sidecar_and_files("transform-ignore", None, Some(files.clone()));
    let ctx = app.ctx().clone();
    app.run("prefs.set", json!({"path": "rawDefaults.ignoreXmpSidecars", "value": true})).unwrap();
    app.open_file(&path, &dng).unwrap();
    app.open_bytes("second.dng", &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    let crop = photocraft_io::camera_raw_xmp::Crop { top: 0.25, left: 0.25, bottom: 0.75, right: 0.75 };
    let geometry = photocraft_io::raw::RawGeometry { turns: 3, ..Default::default() };
    let preset = photocraft_io::camera_raw_xmp::save_sidecar_with_geometry(&CameraRaw::default(), Some(crop), &Default::default(), geometry);
    files.queue(Picked::Contents(vec![("Manual.xmp".into(), preset.into_bytes())]));
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"loadSettings": true}})).unwrap().unwrap();
    frame(&mut app);
    app.poll_file_dialog();
    frame(&mut app);
    filmstrip::show_raw(&mut app, &ctx, 1).unwrap();
    let inputs = super::super::save_images::inputs(&app, &[0, 1]);
    assert_eq!((inputs[0].crop, inputs[0].geometry), (Some(crop), geometry));
    assert_eq!((inputs[1].crop, inputs[1].geometry), (None, Default::default()));
    assert!(done(&mut app, &ctx).is_err(), "Done cannot save geometry while sidecars are off");
    filmstrip::show_raw(&mut app, &ctx, 0).unwrap();
    let raw = app.raw.as_ref().unwrap().raw_open.as_ref().unwrap();
    assert_eq!((raw.crop, raw.geometry), (Some(crop), geometry));
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set":{"selectAll":true}, "commit":true}})).unwrap().unwrap();
    let sizes: Vec<_> = app.session.documents().iter().map(|st| (st.doc.size.width, st.doc.size.height)).collect();
    assert_eq!(sizes, [(16, 24), (48, 32)]);
    assert!(written.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_raw_preferences_offer_only_the_two_supported_sidecar_choices() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};
    use photocraft_engine::prefs::SavedPrefsExt;

    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 800.0)).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.load_prefs_json(r#"{"interface":{"language":"en"},"rawDefaults":{"writeXmpSidecars":false}}"#).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
        crate::prefs::prefs_ui::open_preferences(&mut app, "rawDefaults");
        app
    });
    h.run_steps(4);
    let sidecars = h.get_by_role_and_label(Role::ComboBox, "Sidecars");
    assert_eq!(sidecars.accesskit_node().value().as_deref(), Some("Ignore sidecar XMP files"), "old settings that disable writing select Ignore");
    sidecars.click();
    h.run_steps(2);
    assert!(h.query_by_label("Ignore sidecar XMP files").is_some());
    assert!(h.query_by_label("Use sidecars, write only on Done").is_none());
    assert!(h.query_by_label("Embed XMP in DNG").is_none());
    h.get_by_label("Always use sidecar XMP files").click();
    h.run_steps(4);
    crate::prefs::prefs_ui::apply_window(h.state_mut()).unwrap();
    let saved = &h.state().session.prefs().raw_defaults;
    assert!(saved.write_xmp_sidecars && !saved.ignore_xmp_sidecars, "picking Always switches both saved flags");
}

#[test]
fn old_raw_defaults_reload_as_the_canonical_ignore_state() {
    use photocraft_engine::prefs::SavedPrefsExt;

    let mut session = photocraft_engine::Session::new();
    session.load_prefs_json(r#"{"rawDefaults":{"writeXmpSidecars":false}}"#).unwrap();
    let mut restored = photocraft_engine::Session::new();
    restored.load_prefs_json(&session.prefs_to_json()).unwrap();
    let raw = &restored.prefs().raw_defaults;
    assert!(!raw.write_xmp_sidecars && raw.ignore_xmp_sidecars, "legacy write opt-outs reload as Ignore");
}

#[test]
fn both_sidecar_preferences_select_only_the_two_supported_states() {
    let (mut app, _) = raw_app();
    app.run("prefs.set", json!({"path": "rawDefaults.ignoreXmpSidecars", "value": true})).unwrap();
    assert!(app.session.prefs().raw_defaults.ignore_xmp_sidecars);
    assert!(!app.session.prefs().raw_defaults.write_xmp_sidecars, "ignore disables automatic writes");

    // Returning to Always from Ignore updates both parts of the selector's draft.
    app.run("prefs.set", json!({"values": {"rawDefaults.writeXmpSidecars": true, "rawDefaults.ignoreXmpSidecars": false}})).unwrap();
    assert!(app.session.prefs().raw_defaults.write_xmp_sidecars);
    assert!(!app.session.prefs().raw_defaults.ignore_xmp_sidecars);

    // A legacy pair opts out and becomes Ignore instead of exposing a third policy.
    app.run("prefs.set", json!({"values": {"rawDefaults.writeXmpSidecars": false, "rawDefaults.ignoreXmpSidecars": false}})).unwrap();
    assert!(!app.session.prefs().raw_defaults.write_xmp_sidecars);
    assert!(app.session.prefs().raw_defaults.ignore_xmp_sidecars);

    // Either key can select the policy on its own, including through a section object and reset.
    app.run("prefs.set", json!({"path": "rawDefaults", "value": {"ignoreXmpSidecars": false}})).unwrap();
    assert!(app.session.prefs().raw_defaults.write_xmp_sidecars);
    assert!(!app.session.prefs().raw_defaults.ignore_xmp_sidecars);
    app.run("prefs.set", json!({"path": "rawDefaults.writeXmpSidecars", "value": false})).unwrap();
    assert!(!app.session.prefs().raw_defaults.write_xmp_sidecars);
    assert!(app.session.prefs().raw_defaults.ignore_xmp_sidecars);
    app.run("prefs.reset", json!({"path": "rawDefaults.ignoreXmpSidecars"})).unwrap();
    assert!(app.session.prefs().raw_defaults.write_xmp_sidecars);
    assert!(!app.session.prefs().raw_defaults.ignore_xmp_sidecars);

    // A rejected sibling change cannot leave the preference half-normalized.
    assert!(app.run("prefs.set", json!({"values": {"rawDefaults.ignoreXmpSidecars": true, "rawDefaults.colorSpace": "unsupported"}}),).is_err());
    assert!(app.session.prefs().raw_defaults.write_xmp_sidecars);
    assert!(!app.session.prefs().raw_defaults.ignore_xmp_sidecars);
}

/// Ignore skips sidecar reads for filmstrip and no-dialog opens, leaves the file untouched, and
/// suppresses both automatic Open and explicit Done writes. Explicit Load Settings stays separate.
#[test]
fn ignore_sidecar_choice_skips_open_routes_but_keeps_explicit_file_import() {
    let mut source_settings = CameraRaw::default();
    source_settings.exposure = 1.0;
    let crop = photocraft_io::camera_raw_xmp::Crop { top: 0.25, left: 0.125, bottom: 0.75, right: 0.625 };
    let sidecar = photocraft_io::camera_raw_xmp::save_with_crop(&source_settings, Some(crop));
    let files = Arc::new(ScriptedFiles::answering([]));
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar_and_files("ignored-choice", Some(&sidecar), Some(files.clone()));
    let before = std::fs::read_to_string(sidecar_path(&raw_path)).unwrap();
    let ctx = app.ctx().clone();

    // File-list admission may have captured a crop before the user changes the choice. Ignore
    // must still take effect when that queued filmstrip entry is shown.
    app.open_file(&raw_path, &dng).unwrap();
    let second_path = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
    std::fs::write(&second_path, &dng).unwrap();
    std::fs::write(sidecar_path(&second_path), &sidecar).unwrap();
    app.open_file(&second_path, &dng).unwrap();
    assert_eq!(app.raw_shelf.len(), 2);
    app.run("prefs.set", json!({"path": "rawDefaults.ignoreXmpSidecars", "value": true})).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    assert_eq!(shown(&app).exposure, 0.0, "the ignored sidecar does not fill RAW Develop");
    let opened = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 15, "selectAll": true}, "commit": true}})).unwrap().unwrap();
    assert_eq!(opened["opened"].as_array().map(Vec::len), Some(2));
    let sizes: Vec<_> = app.session.documents().iter().map(|st| (st.doc.size.width, st.doc.size.height)).collect();
    assert_eq!(sizes, [(48, 32); 2], "the shown and never-shown raws both ignore cached sidecar crops");
    assert!(written.lock().unwrap().is_empty(), "Ignore suppresses automatic filmstrip writes");
    assert_eq!(std::fs::read_to_string(sidecar_path(&raw_path)).unwrap(), before);
    assert_eq!(std::fs::read_to_string(sidecar_path(&second_path)).unwrap(), sidecar);

    // The no-dialog open uses the same Ignore setting.
    app.run("prefs.set", json!({"path": "rawDefaults.openInCameraRaw", "value": false})).unwrap();
    let third_path = dir.join("IMG_0102.cr2").to_string_lossy().into_owned();
    std::fs::write(&third_path, &dng).unwrap();
    std::fs::write(sidecar_path(&third_path), &sidecar).unwrap();
    app.open_file(&third_path, &dng).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!((st.doc.size.width, st.doc.size.height), (48, 32), "the no-dialog path ignores the crop too");
    assert_eq!(st.saved_revision, st.revision);

    // The old write preference also opts out of sidecars on explicit Done, which cannot save in Ignore mode.
    // Keep both edited raws in the filmstrip so Open can still apply the edits.
    app.run("prefs.set", json!({"path": "rawDefaults.openInCameraRaw", "value": true})).unwrap();
    app.run("prefs.set", json!({"path": "rawDefaults.writeXmpSidecars", "value": false})).unwrap();
    let fourth_path = dir.join("IMG_0103.cr2").to_string_lossy().into_owned();
    std::fs::write(&fourth_path, &dng).unwrap();
    let fifth_path = dir.join("IMG_0104.cr2").to_string_lossy().into_owned();
    std::fs::write(&fifth_path, &dng).unwrap();
    app.open_file(&fourth_path, &dng).unwrap();
    app.open_file(&fifth_path, &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 20}}})).unwrap().unwrap();
    filmstrip::show_raw(&mut app, &ctx, 1).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 35}}})).unwrap().unwrap();
    let docs = app.session.documents().len();
    let refused = done(&mut app, &ctx).unwrap_err();
    assert_eq!(refused, tl!("RAW Defaults is set to ignore sidecars. Choose Open to apply your edits."));
    assert_eq!(app.ui.status, refused);
    assert!(app.ui.status_error);
    assert_eq!(app.session.documents().len(), docs);
    assert_eq!(app.raw_shelf.len(), 2);
    assert_eq!(shown(&app).contrast, 35.0, "the shown raw keeps its edit");
    filmstrip::show_raw(&mut app, &ctx, 0).unwrap();
    assert_eq!(shown(&app).contrast, 20.0, "the held raw keeps its edit");
    assert!(written.lock().unwrap().is_empty(), "Done cannot write in Ignore mode");
    assert!(!std::path::Path::new(&sidecar_path(&fourth_path)).exists());
    assert!(!std::path::Path::new(&sidecar_path(&fifth_path)).exists());

    // The explicit Load Settings picker remains available even though automatic sidecar reads are ignored.
    files.queue(Picked::Contents(vec![("Manual.xmp".into(), {
        let mut settings = CameraRaw::default();
        settings.exposure = 0.75;
        photocraft_io::camera_raw_xmp::save(&settings).into_bytes()
    })]));
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"loadSettings": true}})).unwrap().unwrap();
    frame(&mut app);
    app.poll_file_dialog();
    frame(&mut app);
    assert!(matches!(files.requests().as_slice(), [request] if request.kind == PickKind::Open), "Load Settings asks for one file");
    assert_eq!(shown(&app).exposure, 0.75, "explicit file import remains available");
    let opened = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"selectAll": true}, "commit": true}})).unwrap().unwrap();
    assert_eq!(opened["opened"].as_array().map(Vec::len), Some(2), "Open still opens both retained raws");
    assert!(app.raw.is_none() && app.raw_shelf.is_empty());
    assert!(written.lock().unwrap().is_empty(), "Open still cannot write in Ignore mode");

    let _ = std::fs::remove_dir_all(&dir);
}

/// An edit made with an unshown raw selected keeps the crop of the sidecar it started from: once the raw keeps
/// settings, Open no longer reads its sidecar.
#[test]
fn a_synced_edit_keeps_the_sidecar_crop_of_an_unshown_raw() {
    use photocraft_io::camera_raw_xmp::{Crop, save_with_crop};

    let crop = Crop { top: 0.25, left: 0.125, bottom: 0.75, right: 0.625 };
    let mut settings = CameraRaw::default();
    settings.exposure = 1.0;
    let (mut app, dng, dir, first_path, _written) = raw_with_sidecar("synced-crop", None);
    let ctx = app.ctx().clone();
    let second_path = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
    std::fs::write(&second_path, &dng).unwrap();
    std::fs::write(sidecar_path(&second_path), save_with_crop(&settings, Some(crop))).unwrap();
    app.run("prefs.set", json!({"path": "rawDefaults.ignoreXmpSidecars", "value": true})).unwrap();
    app.open_file(&first_path, &dng).unwrap();
    app.open_file(&second_path, &dng).unwrap();
    assert!(app.raw_shelf[1].raw.crop.is_none(), "Ignore omits the queued crop");
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    app.run("prefs.set", json!({"path": "rawDefaults.ignoreXmpSidecars", "value": false})).unwrap();

    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"select": [1]}}})).unwrap().unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 10}}})).unwrap().unwrap();
    for _ in 0..3 {
        crate::canvas::testing::frame(&mut app);
    }
    // The tile took its settings while Ignore was on: the edit starts from the defaults, as the dialog showed them.
    assert_eq!(app.raw_shelf[1].kept.as_ref().map(|(p, _)| p.contrast), Some(10.0), "the raw keeps the edit");
    assert_eq!(app.raw_shelf[1].raw.crop, Some(crop), "and keeps its crop");
    let opened = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    assert_eq!(opened["opened"].as_array().map(Vec::len), Some(2), "{opened}");
    let sizes: Vec<_> = app.session.documents().iter().map(|s| (s.doc.size.width, s.doc.size.height)).collect();
    assert_eq!(sizes, [(48, 32), (24, 16)], "Open crops the synced raw");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Save Images develops the raws the way Open does: with Ignore XMP Sidecars turned on while the dialog is open, the
/// sidecar's exposure and saturation do not reach the files, for the shown raw and for one not shown yet or shown since.
#[test]
fn save_images_under_ignore_leaves_out_the_sidecars_edits() {
    let mut settings = CameraRaw::default();
    settings.exposure = 1.0;
    settings.saturation = 30.0;
    let sidecar = photocraft_io::camera_raw_xmp::save(&settings);
    let (mut app, dng, dir, first_path, _written) = raw_with_sidecar("ignore-save-images", Some(&sidecar));
    let ctx = app.ctx().clone();
    let second_path = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
    std::fs::write(&second_path, &dng).unwrap();
    std::fs::write(sidecar_path(&second_path), &sidecar).unwrap();
    app.open_file(&first_path, &dng).unwrap();
    app.open_file(&second_path, &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();

    let before = super::super::save_images::inputs(&app, &[0, 1]);
    assert_eq!(before.iter().map(|input| input.settings.exposure).collect::<Vec<_>>(), [1.0, 1.0], "with sidecars on, the sidecar's settings are saved");

    app.run("prefs.set", json!({"path": "rawDefaults.ignoreXmpSidecars", "value": true})).unwrap();
    for shown_second in [false, true] {
        if shown_second {
            filmstrip::show_raw(&mut app, &ctx, 1).unwrap();
        }
        let inputs = super::super::save_images::inputs(&app, &[0, 1]);
        assert_eq!(inputs.len(), 2);
        for input in &inputs {
            assert_eq!((input.settings.exposure, input.settings.saturation), (0.0, 0.0), "{} is saved without its sidecar's edits", input.name);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An edit synced onto a never-shown raw after Ignore is turned on starts from the sidecar settings its tile was
/// loaded with, so Open carries only the edit onto the defaults.
#[test]
fn a_synced_edit_under_ignore_rebases_an_unshown_raw_loaded_from_its_sidecar() {
    let mut settings = CameraRaw::default();
    settings.exposure = 1.0;
    settings.saturation = 30.0;
    let sidecar = photocraft_io::camera_raw_xmp::save(&settings);
    let (mut app, dng, dir, first_path, _written) = raw_with_sidecar("ignore-synced-unshown", Some(&sidecar));
    let ctx = app.ctx().clone();
    let second_path = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
    std::fs::write(&second_path, &dng).unwrap();
    std::fs::write(sidecar_path(&second_path), &sidecar).unwrap();
    app.open_file(&first_path, &dng).unwrap();
    app.open_file(&second_path, &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    app.run("prefs.set", json!({"path": "rawDefaults.ignoreXmpSidecars", "value": true})).unwrap();

    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"select": [1]}}})).unwrap().unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 10}}})).unwrap().unwrap();
    for _ in 0..3 {
        crate::canvas::testing::frame(&mut app);
    }
    let held = &app.raw_shelf[1];
    assert!(held.raw.original_from_sidecar, "the raw started from its sidecar");
    let (kept, original) = held.kept.clone().expect("the raw keeps the edit");
    assert_eq!(original.exposure, 1.0, "its start is the sidecar's settings");
    let mut raw = held.raw.clone();
    let (resumed, baseline) = filmstrip::resume_settings(&app, &mut raw, (kept, original)).unwrap();
    assert_eq!((resumed.exposure, resumed.saturation, resumed.contrast), (0.0, 0.0, 10.0), "only the edit reaches the defaults");
    assert_eq!(baseline.exposure, 0.0);
    assert!(!raw.original_from_sidecar);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ignore_sidecar_done_closes_an_untouched_filmstrip() {
    for (tag, auto_tone) in [("ignored-done-defaults", false), ("ignored-done-auto", true)] {
        let (mut app, dng, dir, first_path, written) = raw_with_sidecar(tag, None);
        let ctx = app.ctx().clone();
        let second_path = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
        std::fs::write(&second_path, &dng).unwrap();
        app.run("prefs.set", json!({"values": {"rawDefaults.ignoreXmpSidecars": true, "rawDefaults.applyAutoTone": auto_tone}})).unwrap();
        let docs = app.session.documents().len();
        app.open_file(&first_path, &dng).unwrap();
        app.open_file(&second_path, &dng).unwrap();
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        assert_eq!(shown(&app).is_identity(), !auto_tone, "the first raw starts with the chosen defaults");
        filmstrip::show_raw(&mut app, &ctx, 1).unwrap();
        assert_eq!(shown(&app).is_identity(), !auto_tone, "the second raw starts with the chosen defaults");
        filmstrip::show_raw(&mut app, &ctx, 0).unwrap();
        assert_eq!(app.raw_shelf.len(), 2);
        assert_eq!(app.session.documents().len(), docs + 2);

        let reply = done(&mut app, &ctx).unwrap();

        assert_eq!(reply, json!({"done": true, "saved": [], "trashed": [], "notTrashed": []}));
        assert_eq!(app.ui.status, tl!("Nothing to save: these raws are at their default settings"));
        assert!(!app.ui.status_error);
        assert!(app.raw.is_none() && app.raw_shelf.is_empty());
        assert_eq!(app.session.documents().len(), docs);
        assert!(written.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn ignore_sidecar_done_keeps_mixed_edited_and_default_raws_open() {
    for (tag, edit_held, auto_tone) in
        [("ignored-done-shown-edit", false, false), ("ignored-done-held-edit", true, false), ("ignored-done-held-auto-edit", true, true)]
    {
        let (mut app, dng, dir, first_path, written) = raw_with_sidecar(tag, None);
        let ctx = app.ctx().clone();
        let second_path = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
        std::fs::write(&second_path, &dng).unwrap();
        app.run("prefs.set", json!({"values": {"rawDefaults.ignoreXmpSidecars": true, "rawDefaults.applyAutoTone": auto_tone}})).unwrap();
        app.open_file(&first_path, &dng).unwrap();
        app.open_file(&second_path, &dng).unwrap();
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        let first_contrast = shown(&app).contrast;
        let changed_contrast = |contrast| if contrast == 20.0 { 35.0 } else { 20.0 };
        if edit_held {
            menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": changed_contrast(first_contrast)}}})).unwrap().unwrap();
        }
        filmstrip::show_raw(&mut app, &ctx, 1).unwrap();
        let second_contrast = shown(&app).contrast;
        if !edit_held {
            menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": changed_contrast(second_contrast)}}})).unwrap().unwrap();
        }
        let shown_contrast = if edit_held { second_contrast } else { changed_contrast(second_contrast) };
        let held_contrast = if edit_held { changed_contrast(first_contrast) } else { first_contrast };
        assert_eq!(shown(&app).contrast, shown_contrast);
        let docs = app.session.documents().len();

        let refused = done(&mut app, &ctx).unwrap_err();

        assert_eq!(refused, tl!("RAW Defaults is set to ignore sidecars. Choose Open to apply your edits."));
        assert_eq!(app.ui.status, refused);
        assert!(app.ui.status_error);
        assert_eq!(app.session.documents().len(), docs);
        assert_eq!(app.raw_shelf.len(), 2);
        assert_eq!(shown(&app).contrast, shown_contrast);
        filmstrip::show_raw(&mut app, &ctx, 0).unwrap();
        assert_eq!(shown(&app).contrast, held_contrast);
        assert!(written.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn enabling_sidecars_after_queueing_applies_and_preserves_the_unshown_crop() {
    use photocraft_io::camera_raw_xmp::{Crop, load, save_with_crop};

    let crop = Crop { top: 0.25, left: 0.125, bottom: 0.75, right: 0.625 };
    let mut settings = CameraRaw::default();
    settings.exposure = 1.0;
    for (tag, save_only) in [("unshown-crop-open", false), ("unshown-crop-done", true)] {
        let (mut app, dng, dir, first_path, written) = raw_with_sidecar(tag, None);
        let ctx = app.ctx().clone();
        let second_path = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
        let second_sidecar = sidecar_path(&second_path);
        std::fs::write(&second_path, &dng).unwrap();
        std::fs::write(&second_sidecar, save_with_crop(&settings, Some(crop))).unwrap();

        app.run("prefs.set", json!({"path": "rawDefaults.ignoreXmpSidecars", "value": true})).unwrap();
        app.open_file(&first_path, &dng).unwrap();
        app.open_file(&second_path, &dng).unwrap();
        assert_eq!(app.raw_shelf.len(), 2);
        assert!(app.raw_shelf[1].raw.crop.is_none(), "Ignore omits the queued crop");
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        app.run("prefs.set", json!({"values": {"rawDefaults.writeXmpSidecars": true, "rawDefaults.ignoreXmpSidecars": false}})).unwrap();

        if save_only {
            let reply = done(&mut app, &ctx).unwrap();
            assert_eq!(reply["saved"], json!(["IMG_0101.xmp"]));
            let writes = written.lock().unwrap();
            let [(path, bytes)] = writes.as_slice() else { panic!("expected one sidecar write") };
            assert_eq!(path, &second_sidecar);
            let mut saved = CameraRaw::default();
            assert_eq!(load(&mut saved, bytes).unwrap().crop, Some(crop));
            assert_eq!(saved.exposure, settings.exposure);
        } else {
            let opened = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"selectAll": true}, "commit": true}})).unwrap().unwrap();
            assert_eq!(opened["opened"].as_array().map(Vec::len), Some(2));
            let sizes: Vec<_> = app.session.documents().iter().map(|s| (s.doc.size.width, s.doc.size.height)).collect();
            assert_eq!(sizes, [(48, 32), (24, 16)], "Open All applies the crop to the unshown raw");
            assert!(written.lock().unwrap().is_empty(), "opening unchanged settings does not rewrite the sidecar");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn open_all_ignores_sidecars_already_loaded_into_shown_raws() {
    let mut settings = CameraRaw::default();
    settings.exposure = 1.0;
    let sidecar = photocraft_io::camera_raw_xmp::save(&settings);
    let (mut app, dng, dir, first_path, written) = raw_with_sidecar("ignore-shown-open", Some(&sidecar));
    let ctx = app.ctx().clone();
    let second_path = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
    std::fs::write(&second_path, &dng).unwrap();
    std::fs::write(sidecar_path(&second_path), &sidecar).unwrap();

    app.open_file(&first_path, &dng).unwrap();
    app.open_file(&second_path, &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    assert_eq!(shown(&app).exposure, 1.0);
    filmstrip::show_raw(&mut app, &ctx, 1).unwrap();
    assert_eq!(shown(&app).exposure, 1.0);
    app.run("prefs.set", json!({"path": "rawDefaults.ignoreXmpSidecars", "value": true})).unwrap();

    let reply = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"selectAll": true}, "commit": true}})).unwrap().unwrap();
    let opened = reply["opened"].as_array().unwrap();
    assert_eq!(opened.len(), 2);
    assert!(opened.iter().all(|raw| raw["redeveloped"] == false), "neither cached exposure reaches the raw develop: {reply}");
    assert!(written.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn revisiting_a_held_raw_with_ignored_sidecars_keeps_its_edits_over_auto() {
    let mut settings = CameraRaw::default();
    settings.exposure = 1.0;
    settings.hsl_hue[0] = 14.0;
    let sidecar = photocraft_io::camera_raw_xmp::save(&settings);
    let (mut app, dng, dir, first_path, _) = raw_with_sidecar("ignore-shown-revisit", Some(&sidecar));
    let ctx = app.ctx().clone();
    app.open_file(&first_path, &dng).unwrap();
    app.open_bytes("second.dng", &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    assert_eq!((shown(&app).exposure, shown(&app).hsl_hue[0]), (1.0, 14.0));
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 25, "hslHue": [14, 11, 0, 0, 0, 0, 0, 0]}}})).unwrap().unwrap();
    filmstrip::show_raw(&mut app, &ctx, 1).unwrap();
    app.run("prefs.set", json!({"values": {"rawDefaults.ignoreXmpSidecars": true, "rawDefaults.applyAutoTone": true}})).unwrap();

    let mut raw = app.raw_shelf[0].raw.clone();
    let (mut expected, _) = filmstrip::first_settings(&app, &mut raw);
    expected.contrast = 25.0;
    expected.hsl_hue[1] = 11.0;
    filmstrip::show_raw(&mut app, &ctx, 0).unwrap();
    assert_eq!(shown(&app), expected, "Auto is the baseline and only edited controls survive");
    let _ = std::fs::remove_dir_all(&dir);
}
