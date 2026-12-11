use super::*;

fn new_document(app: &mut PhotocraftApp, mode: &str, depth: u8) {
    app.run("file.new", json!({"width": 4, "height": 4, "name": "Sample", "mode": mode, "depth": depth, "background": "transparent"})).unwrap();
}

fn formats(files: &ScriptedFiles) -> Vec<String> {
    last_request(files).filters.into_iter().map(|f| f.extensions[0].clone()).collect()
}

#[test]
fn rgb8_save_copy_omits_only_the_three_other_depth_formats() {
    let (mut app, files, _) = app();
    let ctx = app.ctx().clone();
    new_document(&mut app, "rgb", 8);
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("channel.new", json!({"name": "Alpha"})).unwrap();
    app.run("channel.newSpot", json!({"name": "Spot"})).unwrap();
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    let mut expected = formats(&files);
    expected.retain(|ext| !matches!(ext.as_str(), "cin" | "exr" | "hdr"));
    cancel(&files);
    app.poll_file_dialog();

    menus::invoke(&mut app, &ctx, "file.saveACopy", json!({})).unwrap();
    assert_eq!(formats(&files), expected);
}

#[test]
fn rgb32_save_copy_offers_float_formats_and_defaults_to_psd() {
    let (mut app, files, _) = app();
    let ctx = app.ctx().clone();
    new_document(&mut app, "rgb", 32);
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    let save_as = formats(&files);
    assert!(save_as.iter().any(|ext| ext == "jpg"));
    assert!(save_as.iter().any(|ext| ext == "png"));
    cancel(&files);
    app.poll_file_dialog();

    menus::invoke(&mut app, &ctx, "file.saveACopy", json!({})).unwrap();
    assert_eq!(asked_save(&files), "Sample.psd");
    assert_eq!(formats(&files), ["psd", "psb", "pcraft", "fits", "pnm", "exr", "hdr", "tif"]);
}

#[test]
fn cmyk8_save_copy_offers_ink_preserving_formats() {
    let (mut app, files, _) = app();
    let ctx = app.ctx().clone();
    new_document(&mut app, "cmyk", 8);
    menus::invoke(&mut app, &ctx, "file.saveACopy", json!({})).unwrap();
    assert_eq!(formats(&files), ["psd", "psb", "pcraft", "jpg", "pdf", "tif"]);
}

#[test]
fn other_modes_and_depths_keep_the_save_as_format_list() {
    let (mut app, files, _) = app();
    let ctx = app.ctx().clone();
    for (mode, depth) in [("rgb", 16), ("cmyk", 16), ("gray", 8), ("lab", 8)] {
        new_document(&mut app, mode, depth);
        menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
        let expected = formats(&files);
        cancel(&files);
        app.poll_file_dialog();

        menus::invoke(&mut app, &ctx, "file.saveACopy", json!({})).unwrap();
        assert_eq!(formats(&files), expected, "{mode}/{depth}");
        cancel(&files);
        app.poll_file_dialog();
    }
}

#[test]
fn explicit_path_save_copy_still_writes_a_converting_format() {
    let dir = tempfile::tempdir().unwrap();
    let jpg = dir.path().join("copy.jpg");
    let (mut app, files, _) = app();
    new_document(&mut app, "rgb", 32);
    app.session.execute("file.saveACopy", json!({"path": jpg})).unwrap();
    let bytes = std::fs::read(jpg).unwrap();
    assert_eq!(photocraft_codecs::detect(&bytes), Some(photocraft_codecs::Format::Jpeg));
    assert!(files.requests().is_empty());
}

#[test]
fn typing_an_unavailable_format_into_save_copy_does_not_write_it() {
    let (mut app, files, written) = app();
    let ctx = app.ctx().clone();
    new_document(&mut app, "rgb", 32);
    menus::invoke(&mut app, &ctx, "file.saveACopy", json!({})).unwrap();
    answer(&files, chose("/pics/copy.JPG"));
    app.poll_file_dialog();
    assert!(app.ui.status_error, "the user gets an error for an unavailable format");
    assert!(!app.dialog_open(), "there is no JPEG Options prompt");
    assert!(written.borrow().is_empty());

    menus::invoke(&mut app, &ctx, "file.saveACopy", json!({})).unwrap();
    answer(&files, chose("/pics/copy.PSB"));
    app.poll_file_dialog();
    assert_eq!(*written.borrow(), ["/pics/copy.PSB"]);
}

#[test]
fn typed_compatible_extensions_reach_the_copy_writer() {
    for (depth, path) in [(32, "/pics/copy.FTS"), (8, "/pics/copy.qoi")] {
        let (mut app, files, written) = app();
        let ctx = app.ctx().clone();
        new_document(&mut app, "rgb", depth);
        menus::invoke(&mut app, &ctx, "file.saveACopy", json!({})).unwrap();
        answer(&files, chose(path));
        app.poll_file_dialog();
        assert_eq!(*written.borrow(), [path]);
    }
}

#[test]
fn a_disallowed_suggestion_falls_back_to_psd_in_the_same_folder() {
    let request = save_request("document", "scans/image.JPG", Some(SaveCopyFormats::Rgb32), &filters::SaveFormats::default());
    assert_eq!(request.file_name.as_deref(), Some("image.psd"));
    assert_eq!(request.suggested_extension.as_deref(), Some("psd"));
    assert_eq!(request.directory.as_deref(), Some(Path::new("scans")));
    assert!(request.filters[0].extensions.iter().any(|ext| ext == "psd"));
    assert!(request.filters.iter().all(|filter| filter.extensions.iter().all(|ext| ext != "jpg")));
}

#[test]
fn save_as_and_save_a_copy_respect_customized_save_formats() {
    let (mut app, files, _) = app();
    let ctx = app.ctx().clone();
    new_document(&mut app, "rgb", 8);
    let mut customized = app.session.prefs().save_formats.clone();
    customized.enabled.retain(|id| !matches!(id.as_str(), "gif" | "bmp" | "jpg"));
    customized.disabled = vec!["gif".into(), "bmp".into(), "jpg".into()];
    // Put PNG ahead of PSD in the custom enabled order.
    customized.enabled.retain(|id| id != "png");
    customized.enabled.insert(0, "png".into());
    app.run(photocraft_engine::prefs::save_formats::COMMAND, json!(customized)).unwrap();

    // Save As omits disabled formats and preserves the custom enabled order.
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    let save_as = formats(&files);
    assert!(!save_as.iter().any(|ext| matches!(ext.as_str(), "gif" | "bmp" | "jpg")), "disabled formats hidden: {save_as:?}");
    let png_pos = save_as.iter().position(|e| e == "png").expect("png enabled");
    let tif_pos = save_as.iter().position(|e| e == "tif").expect("tif enabled");
    assert!(png_pos < tif_pos, "custom enabled order preserved: {save_as:?}");
    cancel(&files);
    app.poll_file_dialog();

    // Save a Copy also omits disabled formats.
    menus::invoke(&mut app, &ctx, "file.saveACopy", json!({})).unwrap();
    let save_copy = formats(&files);
    assert!(!save_copy.iter().any(|ext| matches!(ext.as_str(), "gif" | "bmp" | "jpg")), "disabled formats hidden in Save a Copy: {save_copy:?}");
    cancel(&files);
    app.poll_file_dialog();

    // A suggested filename whose format was disabled falls back to .psd instead of re-adding it.
    let req = save_request("document", "photos/shot.jpeg", None, &customized);
    assert_eq!(req.file_name.as_deref(), Some("shot.psd"));
    assert_eq!(req.suggested_extension.as_deref(), Some("psd"));
    assert!(req.filters.iter().all(|f| f.extensions.iter().all(|e| e != "jpg" && e != "jpeg")));

    // Codec aliases (such as .fts for FITS) also fall back when their save format is disabled,
    // while remaining allowed when enabled.
    let enabled_fts = save_request("document", "astro/frame.fts", None, &customized);
    assert_eq!(enabled_fts.file_name.as_deref(), Some("frame.fts"));
    let mut no_fits = customized.clone();
    no_fits.enabled.retain(|id| id != "fits");
    no_fits.disabled.push("fits".into());
    let disabled_fts = save_request("document", "astro/frame.fts", None, &no_fits);
    assert_eq!(disabled_fts.file_name.as_deref(), Some("frame.psd"));
    assert_eq!(disabled_fts.suggested_extension.as_deref(), Some("psd"));
    assert!(disabled_fts.filters.iter().all(|f| f.extensions.iter().all(|e| !matches!(e.as_str(), "fits" | "fit" | "fts"))));
}
