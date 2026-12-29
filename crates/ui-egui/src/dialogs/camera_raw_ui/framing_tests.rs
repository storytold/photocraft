use super::*;

#[test]
fn a_removed_sidecar_cannot_crop_the_queued_photo() {
    let crop = photocraft_io::camera_raw_xmp::Crop { left: 0.25, top: 0.25, right: 0.75, bottom: 0.75 };
    let packet = photocraft_io::camera_raw_xmp::save_with_crop(&CameraRaw::default(), Some(crop));
    let (mut app, dng, dir, path, _) = raw_with_sidecar("crop-removed", Some(&packet));
    app.open_file(&path, &dng).unwrap();
    assert_eq!(app.raw_shelf[0].raw.crop, Some(crop));
    std::fs::remove_file(sidecar_path(&path)).unwrap();
    let ctx = app.ctx().clone();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    let fields = describe(&app);
    assert_eq!(fields["crop"], Value::Null);
    assert_eq!(fields["sourceSize"], json!([48, 32]));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_crop_and_quarter_turn_preview_the_pixels_that_open_will_write() {
    let (mut app, dng) = raw_app();
    let ctx = app.ctx().clone();
    app.open_bytes("frame.dng", &dng).unwrap();
    let raw = take_queued(&mut app).unwrap();
    open_raw(&mut app, &ctx, raw).unwrap();
    let crop = json!({"left":0.125, "top":0.25, "right":0.625, "bottom":0.75});
    let set = json!({"ui":{"set":{"crop":crop, "geometry":{"turns":1}}}});
    let state = develop(&mut app, &ctx, set);
    assert_eq!(state["sourceSize"], json!([16, 24]));
    assert_eq!(state["proxy"], state["sourceSize"]);
    assert_eq!(state["crop"], crop);
    let preview = session(&app).source.proxy.clone();
    let original = app.session.active().unwrap();
    let filename = original.source_filename.clone();
    assert_eq!((original.doc.size.width, original.doc.size.height), (48, 32));
    let src = original.doc.layer(original.active_layer.unwrap()).unwrap().surface().unwrap();
    assert_eq!(preview[0], src.rgba(6, 23));
    let reply = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui":{"commit":true}})).unwrap().unwrap();
    assert_eq!(reply["redeveloped"], true);
    let opened = app.session.active().unwrap();
    assert_eq!(opened.source_filename, filename);
    assert_eq!((opened.doc.size.width, opened.doc.size.height), (16, 24));
    let surface = opened.doc.layer(opened.active_layer.unwrap()).unwrap().surface().unwrap();
    for (at, pixel) in preview.iter().enumerate() {
        assert_eq!(*pixel, surface.rgba((at % 16) as i32, (at / 16) as i32));
    }
}

#[test]
fn invalid_frames_keep_the_preview_and_reset_restores_the_whole_photo() {
    let (mut app, dng) = raw_app();
    let ctx = app.ctx().clone();
    app.open_bytes("frame.dng", &dng).unwrap();
    let raw = take_queued(&mut app).unwrap();
    open_raw(&mut app, &ctx, raw).unwrap();
    let full = session(&app).source.proxy.clone();
    let edit = json!({"ui":{"set":{"geometry":{"turns":1,"flipVertical":true,"angle":2.25}}}});
    menu(&mut app, &ctx, "filter.cameraRaw", &edit).unwrap().unwrap();
    let before = session(&app).source.clone();
    for bad in [
        json!({"crop":{"left":0.2,"top":0,"right":0.1,"bottom":1}}),
        json!({"crop":{"left":0,"top":0,"right":2,"bottom":1}}),
        json!({"geometry":{"angle":45.1}}),
        json!({"geometry":{"turns":4}}),
        json!({"geometry":{"madeUp":true}}),
    ] {
        assert!(menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui":{"set":bad}})).unwrap().is_err());
        assert!(Arc::ptr_eq(&session(&app).source, &before));
    }
    let reset = develop(&mut app, &ctx, json!({"ui":{"set":{"resetToOpen":true}}}));
    assert_eq!(reset["sourceSize"], json!([48, 32]));
    assert_eq!(session(&app).source.proxy, full);
}

#[test]
fn crop_button_opens_the_uncropped_image_and_cancel_discards_a_turn() {
    use egui_kittest::kittest::Queryable;
    let (_, dng) = raw_app();
    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1360., 860.)).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let services = crate::Services {
            import: Some(Box::new(|name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions| {
                photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
            })),
            ..Default::default()
        };
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services);
        app.open_bytes("frame.dng", &dng).unwrap();
        app
    });
    h.run_steps(5);
    h.get_by_label("Crop and rotate").click();
    h.run_steps(4);
    h.get_by_label("Rotate right").click();
    h.run_steps(2);
    assert!(h.get_by_label("Cancel").rect().bottom() <= 860.0);
    h.get_by_label("Cancel").click();
    h.run_steps(4);
    assert_eq!(describe(h.state())["sourceSize"], json!([48, 32]));
    h.get_by_label("Crop and rotate").click();
    h.run_steps(4);
    h.get_by_label("Rotate left").click();
    h.run_steps(2);
    assert!(h.get_by_label("Apply").rect().bottom() <= 860.0);
    h.get_by_label("Apply").click();
    h.run_steps(4);
    assert_eq!(describe(h.state())["sourceSize"], json!([32, 48]));
    h.get_by_label("Undo crop").click();
    h.run_steps(3);
    assert_eq!(describe(h.state())["sourceSize"], json!([48, 32]));
    h.get_by_label("Redo crop").click();
    h.run_steps(3);
    assert_eq!(describe(h.state())["sourceSize"], json!([32, 48]));
}
