//! #21759: RAW Develop's ratings, labels and deletion marks reach the raw's sidecar on Done and come back on the next
//! open; Done moves a raw marked for deletion to the system's trash, and never deletes it for good.

use super::*;
use serde_json::json;

/// The rating and label of the sidecar bytes `bytes`.
fn marks_of(bytes: &[u8]) -> photocraft_io::camera_raw_xmp::Marks {
    let mut settings = CameraRaw::default();
    photocraft_io::camera_raw_xmp::load(&mut settings, bytes).expect("a sidecar PhotoCraft reads").marks
}

/// The trash calls the app made, and the app with a trash that records them.
fn recording_trash(app: &mut PhotocraftApp) -> Arc<std::sync::Mutex<Vec<String>>> {
    let moved: Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let sink = moved.clone();
    app.services.trash = Some(Box::new(move |path: &str| {
        sink.lock().unwrap().push(path.to_string());
        Ok(())
    }));
    moved
}

#[test]
fn done_writes_the_rating_and_label_and_the_next_open_shows_them() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("marks", None);
    let ctx = app.ctx().clone();
    open_dialog_at(&mut app, &ctx, &dng, &raw_path);
    let reply = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 4, "label": "approved"}}})).unwrap().unwrap();
    assert_eq!(reply["photos"][0]["rating"], json!(4), "the reply shows the mark: {reply}");
    let r = done(&mut app, &ctx).unwrap();
    assert_eq!(r["saved"], json!(["IMG_0100.xmp"]), "a rating and a label alone are worth a sidecar: {r}");
    let bytes = written.lock().unwrap().last().map(|(_, b)| b.clone()).expect("the sidecar was written");
    let marks = marks_of(&bytes);
    assert_eq!((marks.rating, marks.label.as_deref()), (4, Some("Approved")), "written as xmp:Rating and xmp:Label");

    // The next open reads them back into the dialog's tile.
    std::fs::write(sidecar_path(&raw_path), &bytes).unwrap();
    open_dialog_at(&mut app, &ctx, &dng, &raw_path);
    let reply = describe(&app);
    assert_eq!((reply["photos"][0]["rating"].clone(), reply["photos"][0]["label"].clone()), (json!(4), json!("approved")), "{reply}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn done_saves_the_edit_of_a_raw_marked_for_deletion_before_moving_it() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("trash", None);
    let ctx = app.ctx().clone();
    let moved = recording_trash(&mut app);
    // The sidecar follows only once the photo is gone from its place.
    let log = moved.clone();
    app.services.trash = Some(Box::new(move |path: &str| {
        log.lock().unwrap().push(path.to_string());
        std::fs::rename(path, format!("{path}.moved")).map_err(|e| e.to_string())
    }));
    open_dialog_at(&mut app, &ctx, &dng, &raw_path);
    let docs = app.session.documents().len();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 20, "markedForDeletion": true}}})).unwrap().unwrap();
    let r = done(&mut app, &ctx).unwrap();
    assert_eq!(r["trashed"], json!(["IMG_0100.cr2"]), "{r}");
    assert_eq!(moved.lock().unwrap().clone(), vec![raw_path.clone(), sidecar_path(&raw_path)], "the raw file goes to the trash, and then its sidecar");
    assert_eq!(written.lock().unwrap().len(), 1, "the edit is saved beside the file that goes to the trash");
    assert!(app.raw.is_none() && app.session.documents().len() < docs, "Done closes it");
    assert!(app.ui.status.contains("trash"), "the status says where it went: {}", app.ui.status);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn without_a_trash_the_marked_raw_stays_and_the_user_is_told() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("no-trash", None);
    let ctx = app.ctx().clone();
    app.services.trash = Some(Box::new(|_: &str| Err("the volume has no trash".to_string())));
    open_dialog_at(&mut app, &ctx, &dng, &raw_path);
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true, "rating": 3, "contrast": 20}}})).unwrap().unwrap();
    let r = done(&mut app, &ctx).unwrap();
    assert_eq!((r["trashed"].clone(), r["notTrashed"].clone()), (json!([]), json!(["IMG_0100.cr2"])), "{r}");
    // The raw that stays keeps its edits in its sidecar.
    let bytes = written.lock().unwrap().last().map(|(_, b)| b.clone()).expect("the kept raw's sidecar was written");
    let mut back = CameraRaw::default();
    let report = photocraft_io::camera_raw_xmp::load(&mut back, &bytes).unwrap();
    assert_eq!((back.contrast, report.marks.rating), (20.0, 3), "its settings and rating are kept");
    assert!(std::path::Path::new(&raw_path).exists(), "the file is never deleted for good");
    assert!(app.ui.notices.iter().any(|n| n.title.contains("IMG_0100.cr2") && n.title.contains("trash")), "a notice says it was kept");

    // With no trash service at all (the web), nothing moves either.
    app.services.trash = None;
    open_dialog_at(&mut app, &ctx, &dng, &raw_path);
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
    let r = done(&mut app, &ctx).unwrap();
    assert_eq!(r["notTrashed"], json!(["IMG_0100.cr2"]), "{r}");
    assert!(std::path::Path::new(&raw_path).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_unmarked_raw_is_never_moved_and_open_keeps_the_marks_in_its_sidecar() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("open-marks", None);
    let ctx = app.ctx().clone();
    let moved = recording_trash(&mut app);
    open_dialog_at(&mut app, &ctx, &dng, &raw_path);
    // Marked and unmarked again: Open develops it and writes its sidecar with the rating, and nothing moves.
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": false, "rating": 2, "contrast": 10}}})).unwrap().unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    assert!(moved.lock().unwrap().is_empty(), "Open moves nothing to the trash");
    let bytes = written.lock().unwrap().last().map(|(_, b)| b.clone()).expect("Open writes the sidecar");
    assert_eq!(marks_of(&bytes).rating, 2, "the sidecar Open writes keeps the rating");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn open_keeps_a_rating_given_without_changing_any_setting() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("open-rating-only", None);
    let ctx = app.ctx().clone();
    open_dialog_at(&mut app, &ctx, &dng, &raw_path);
    // Only a rating, no slider moved: Open still writes it beside the raw.
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 2}}})).unwrap().unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    let bytes = written.lock().unwrap().last().map(|(_, b)| b.clone()).expect("Open writes the sidecar for a new rating");
    assert_eq!(marks_of(&bytes).rating, 2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// PhotoCraft's sidecar text for contrast `contrast`, rating `rating` and label `label`.
fn own_sidecar(contrast: f32, rating: u8, label: Option<&str>) -> String {
    let mut settings = CameraRaw::default();
    settings.contrast = contrast;
    photocraft_io::camera_raw_xmp::save_sidecar(&settings, None, &photocraft_io::camera_raw_xmp::Marks { rating, label: label.map(str::to_owned) })
}

#[test]
fn open_without_changes_keeps_a_label_the_dialog_has_no_colour_for() {
    let text = own_sidecar(10.0, 2, Some("custom"));
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("open-custom-label", Some(&text));
    let ctx = app.ctx().clone();
    open_dialog_at(&mut app, &ctx, &dng, &raw_path);
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    assert!(written.lock().unwrap().is_empty(), "nothing changed: no new sidecar is made");
    assert_eq!(std::fs::read_to_string(sidecar_path(&raw_path)).unwrap(), text, "the sidecar and its label stay as they are");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn open_without_changes_keeps_a_sidecar_saved_meanwhile() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("open-saved-meanwhile", Some(&own_sidecar(10.0, 2, None)));
    let ctx = app.ctx().clone();
    open_dialog_at(&mut app, &ctx, &dng, &raw_path);
    // Another PhotoCraft saves newer settings and marks while this dialog shows.
    std::fs::write(sidecar_path(&raw_path), own_sidecar(20.0, 4, None)).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    assert!(written.lock().unwrap().is_empty(), "nothing changed in this dialog: no new sidecar is made");
    assert_eq!(std::fs::read_to_string(sidecar_path(&raw_path)).unwrap(), own_sidecar(20.0, 4, None), "the newer sidecar is not overwritten");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn open_without_changes_keeps_a_sidecar_saved_before_a_queued_raw_is_shown() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("open-saved-while-queued", Some(&own_sidecar(10.0, 2, None)));
    let ctx = app.ctx().clone();
    app.open_bytes("IMG_0100.cr2", &dng).unwrap();
    let raw = take_queued(&mut app).unwrap();
    // Queued with the sidecar's rating 2: its filmstrip tile shows that.
    super::super::open::queue_open_dialog(&mut app, raw.document, &raw.name, Some(&raw_path), raw.bytes.as_ref(), &[]).unwrap();
    // Another PhotoCraft saves rating 4 before the raw is shown.
    std::fs::write(sidecar_path(&raw_path), own_sidecar(10.0, 4, None)).unwrap();
    super::super::filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    assert!(written.lock().unwrap().is_empty(), "nothing changed in this dialog: no new sidecar is made");
    assert_eq!(std::fs::read_to_string(sidecar_path(&raw_path)).unwrap(), own_sidecar(10.0, 4, None), "the newer sidecar is not overwritten");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_new_rating_keeps_a_label_the_dialog_has_no_colour_for() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("open-rate-custom-label", Some(&own_sidecar(10.0, 2, Some("custom"))));
    let ctx = app.ctx().clone();
    open_dialog_at(&mut app, &ctx, &dng, &raw_path);
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 3}}})).unwrap().unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    assert!(written.lock().unwrap().is_empty(), "the sidecar there is is edited, not replaced");
    let marks = marks_of(&std::fs::read(sidecar_path(&raw_path)).unwrap());
    assert_eq!((marks.rating, marks.label.as_deref()), (3, Some("custom")));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Another application's sidecar can't take the edit, so a failed move to the trash must not close
/// the raw. The sidecar already has four stars: the rating set here has to differ from it.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_failed_trash_beside_a_foreign_sidecar_keeps_edits_and_marks_open() {
    for (tag, edit) in [("rating", json!({"rating": 2})), ("label", json!({"label": "approved"})), ("develop", json!({"contrast": 20}))] {
        let (mut app, dng, dir, raw_path, written) = raw_with_sidecar(&format!("refused-{tag}"), Some(LIGHTROOM_SIDECAR));
        let writable = read_only(&sidecar_path(&raw_path));
        let ctx = app.ctx().clone();
        app.services.trash = Some(Box::new(|_: &str| Err("synthetic refusal".to_string())));
        open_dialog_at(&mut app, &ctx, &dng, &raw_path);
        assert_eq!(describe(&app)["photos"][0]["rating"], json!(4));
        let docs = app.session.documents().len();
        let mut set = edit.clone();
        set["markedForDeletion"] = json!(true);
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": set}})).unwrap().unwrap();
        let before = describe(&app)["photos"][0].clone();
        let result = done(&mut app, &ctx);
        assert!(result.is_err() && app.ui.status_error, "{tag}: {result:?}: {}", app.ui.status);
        assert!(app.raw.is_some(), "{tag}");
        assert_eq!(describe(&app)["photos"][0], before, "{tag}");
        assert_eq!(app.session.documents().len(), docs, "{tag}");
        assert!(written.lock().unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(sidecar_path(&raw_path)).unwrap(), LIGHTROOM_SIDECAR);
        assert_eq!(std::fs::read(&raw_path).unwrap(), dng);
        std::fs::set_permissions(sidecar_path(&raw_path), writable).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_failed_trash_and_a_failed_sidecar_write_keep_the_raw_open() {
    let (mut app, dng, dir, raw_path, _) = raw_with_sidecar("refused-write", None);
    let ctx = app.ctx().clone();
    app.services.trash = Some(Box::new(|_: &str| Err("synthetic refusal".to_string())));
    app.services.write_new = Some(Box::new(|_: &str, _: &[u8]| Err("synthetic full disk".to_string())));
    open_dialog_at(&mut app, &ctx, &dng, &raw_path);
    let docs = app.session.documents().len();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 3, "markedForDeletion": true}}})).unwrap().unwrap();
    let result = done(&mut app, &ctx);
    assert!(result.is_err() && app.ui.status_error, "{result:?}: {}", app.ui.status);
    assert!(app.raw.is_some());
    assert_eq!(describe(&app)["photos"][0]["rating"], json!(3));
    assert_eq!(app.session.documents().len(), docs);
    let _ = std::fs::remove_dir_all(&dir);
}

/// One raw goes to the trash, another stays and can't be saved: the status names the file moved, the
/// review comes back without it, and it is never offered to the trash again. A raw never shown comes
/// back as it was.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_raw_already_trashed_is_not_retried_when_another_stays_open() {
    {
        let (mut app, dng, dir, first, written) = raw_with_sidecar("part-trash", None);
        let ctx = app.ctx().clone();
        app.run("prefs.set", json!({"values": {"rawDefaults.applyAutoTone": true}})).unwrap();
        let second = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
        std::fs::write(&second, &dng).unwrap();
        let (sink, full) = (written.clone(), sidecar_path(&second));
        app.services.write_new = Some(Box::new(move |p: &str, b: &[u8]| {
            if p == full {
                return Err("synthetic full disk".to_string());
            }
            sink.lock().unwrap().push((p.to_string(), b.to_vec()));
            std::fs::write(p, b).map_err(|e| e.to_string())
        }));
        let calls: Arc<std::sync::Mutex<Vec<String>>> = Default::default();
        let (sink, refused) = (calls.clone(), second.clone());
        app.services.trash = Some(Box::new(move |path: &str| {
            sink.lock().unwrap().push(path.to_string());
            if path == refused { Err("synthetic refusal".to_string()) } else { Ok(()) }
        }));
        let third = dir.join("IMG_0102.cr2").to_string_lossy().into_owned();
        std::fs::write(&third, &dng).unwrap();
        open_read(&mut app, &first, &dng);
        open_read(&mut app, &second, &dng);
        open_read(&mut app, &third, &dng);
        filmstrip::open_held(&mut app, &ctx, 1).unwrap();
        let docs = app.session.documents().len();
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"show": 0}}})).unwrap().unwrap();
        for _ in 0..3 {
            frame(&mut app);
        }
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();

        let result = done(&mut app, &ctx);
        let moved = "Moved IMG_0100.cr2 to the trash";
        assert!(matches!(&result, Err(e) if e.contains(moved) && e.contains("Kept IMG_0101.cr2")), "{result:?}");
        for _ in 0..3 {
            frame(&mut app);
        }
        assert!(app.ui.status_error && app.ui.status.contains(moved), "{}", app.ui.status);
        assert!(app.raw.is_some(), "the review comes back");
        assert!(app.ui.notices.iter().any(|n| n.title.contains(moved)), "a notice keeps it when the next raw takes the status line");
        let photos = describe(&app)["photos"].clone();
        assert_eq!(photos.as_array().map(Vec::len), Some(2), "{photos}");
        assert_eq!(app.session.documents().len(), docs - 1);
        assert!(app.raw_shelf.iter().any(|held| held.raw.name == "IMG_0102.cr2" && held.kept.is_none()), "never shown");

        let again = done(&mut app, &ctx);
        assert!(again.is_err(), "{again:?}");
        assert_eq!(*calls.lock().unwrap(), vec![first.clone(), second.clone(), second.clone()]);
        assert!(!std::path::Path::new(&sidecar_path(&second)).exists());
        assert_eq!(std::fs::read(&second).unwrap(), dng);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The dialog that comes back shows a raw for the first time, whose settings from its sidecar the status line names
/// otherwise. What could not be saved, and what is in the trash, stays there instead.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_status_line_still_says_what_done_could_not_keep_once_the_dialog_is_back() {
    let (mut app, dng, dir, first, _) = raw_with_sidecar("status-kept", Some(LIGHTROOM_SIDECAR));
    let ctx = app.ctx().clone();
    let [second, third] = ["IMG_0101.cr2", "IMG_0102.cr2"].map(|name| dir.join(name).to_string_lossy().into_owned());
    std::fs::write(&second, &dng).unwrap();
    std::fs::write(&third, &dng).unwrap();
    // The starting settings of the one that stays (Auto's) can't be saved.
    app.run("prefs.set", json!({"values": {"rawDefaults.applyAutoTone": true}})).unwrap();
    let full = sidecar_path(&third);
    app.services.write_new = Some(Box::new(
        move |p: &str, b: &[u8]| if p == full { Err("synthetic full disk".to_string()) } else { std::fs::write(p, b).map_err(|e| e.to_string()) },
    ));
    let refused = third.clone();
    app.services.trash = Some(Box::new(move |path: &str| if path == refused { Err("synthetic refusal".to_string()) } else { Ok(()) }));
    for path in [&first, &second, &third] {
        open_read(&mut app, path, &dng);
    }
    filmstrip::open_held(&mut app, &ctx, 1).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"show": 2}}})).unwrap().unwrap();
    for _ in 0..3 {
        frame(&mut app);
    }
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
    assert!(done(&mut app, &ctx).is_err());
    let said = app.ui.status.clone();
    assert!(said.contains("could not be saved") && said.contains("Moved IMG_0101.cr2 to the trash"), "{said}");
    for _ in 0..3 {
        frame(&mut app);
    }
    let shown = app.raw.as_ref().and_then(|session| session.raw_open.as_ref()).map(|raw| (raw.name.clone(), raw.original_from_sidecar));
    assert_eq!(shown, Some(("IMG_0100.cr2".to_string(), true)), "the review is back, with a raw that has a sidecar");
    assert_eq!((app.ui.status.as_str(), app.ui.status_error), (said.as_str(), true));
    let _ = std::fs::remove_dir_all(&dir);
}

/// With sidecars ignored neither Done nor Open can keep a rating or label, so Done must not drop it.
#[test]
fn ignored_sidecars_keep_a_changed_rating_or_label_open_at_done() {
    for (tag, set, undo) in [("rating", json!({"rating": 4}), json!({"rating": 0})), ("label", json!({"label": "approved"}), json!({"label": null}))] {
        let (mut app, dng, dir, raw_path, written) = raw_with_sidecar(&format!("ignore-{tag}"), None);
        let ctx = app.ctx().clone();
        app.run("prefs.set", json!({"values": {"rawDefaults.ignoreXmpSidecars": true, "rawDefaults.applyAutoTone": false}})).unwrap();
        open_dialog_at(&mut app, &ctx, &dng, &raw_path);
        let unmarked = describe(&app)["photos"][0].clone();
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": set}})).unwrap().unwrap();
        let marked = describe(&app)["photos"][0].clone();
        assert_ne!(marked, unmarked, "{tag}");
        let result = done(&mut app, &ctx);
        assert!(result.is_err() && app.ui.status_error, "{tag}: {result:?}: {}", app.ui.status);
        assert!(app.raw.is_some(), "{tag}");
        assert_eq!(describe(&app)["photos"][0], marked, "{tag}");
        assert!(written.lock().unwrap().is_empty());

        // Undoing the mark leaves nothing to lose.
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": undo}})).unwrap().unwrap();
        done(&mut app, &ctx).unwrap();
        assert!(written.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A raw queued with a rating keeps it on its tile when sidecars are ignored afterwards. That is not the user's change,
/// so Done closes; a real change still keeps the dialog.
#[test]
fn a_rating_read_before_sidecars_were_ignored_is_not_a_change() {
    for change in [false, true] {
        let (mut app, dng, dir, raw_path, written) = raw_with_sidecar(&format!("ignored-later-{change}"), Some(LIGHTROOM_SIDECAR));
        let ctx = app.ctx().clone();
        open_read(&mut app, &raw_path, &dng);
        assert_eq!(app.raw_shelf[0].raw.read_marks.rating, 4);
        app.run("prefs.set", json!({"values": {"rawDefaults.ignoreXmpSidecars": true, "rawDefaults.applyAutoTone": false}})).unwrap();
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        if change {
            menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 2}}})).unwrap().unwrap();
        }
        let result = done(&mut app, &ctx);
        assert_eq!((result.is_err(), app.raw.is_some()), (change, change), "{change}: {result:?}: {}", app.ui.status);
        assert!(written.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The raw being shown is the one that stays when another goes to the trash: the review comes back
/// with the settings it had at Done, not the ones it held when it was last left, and the next Done
/// saves those.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_shown_raw_that_stays_keeps_its_latest_settings_when_another_is_trashed() {
    for foreign in [false, true] {
        let (mut app, dng, dir, first, _) = raw_with_sidecar(&format!("shown-stays-{foreign}"), None);
        let ctx = app.ctx().clone();
        app.run("prefs.set", json!({"values": {"rawDefaults.applyAutoTone": false}})).unwrap();
        let second = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
        std::fs::write(&second, &dng).unwrap();
        let mut writable = None;
        if foreign {
            std::fs::write(sidecar_path(&second), LIGHTROOM_SIDECAR).unwrap();
            writable = Some(read_only(&sidecar_path(&second)));
        } else {
            app.services.write_new = Some(Box::new(|_: &str, _: &[u8]| Err("synthetic full disk".to_string())));
        }
        let calls: Arc<std::sync::Mutex<Vec<String>>> = Default::default();
        let (sink, refused) = (calls.clone(), second.clone());
        app.services.trash = Some(Box::new(move |path: &str| {
            sink.lock().unwrap().push(path.to_string());
            if path == refused { Err("synthetic refusal".to_string()) } else { Ok(()) }
        }));
        open_read(&mut app, &first, &dng);
        open_read(&mut app, &second, &dng);
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        let docs = app.session.documents().len();
        let set = |app: &mut PhotocraftApp, set: Value| {
            menu(app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": set}})).unwrap().unwrap();
            for _ in 0..3 {
                frame(app);
            }
        };
        set(&mut app, json!({"markedForDeletion": true}));
        // Settings the second raw keeps from being left once, then changed again while shown.
        set(&mut app, json!({"show": 1}));
        set(&mut app, json!({"exposure": 0.5}));
        set(&mut app, json!({"show": 0}));
        set(&mut app, json!({"show": 1}));
        set(&mut app, json!({"exposure": -0.5, "contrast": 25, "rating": 2, "label": "approved", "markedForDeletion": true}));
        let latest = shown(&app);
        assert_eq!((latest.exposure, latest.contrast), (-0.5, 25.0), "{foreign}");

        // The edit of a marked raw can't be saved: nothing moves, and both stay as they are.
        let result = done(&mut app, &ctx);
        assert!(result.is_err() && app.ui.status_error, "{foreign}: {result:?}: {}", app.ui.status);
        for _ in 0..3 {
            frame(&mut app);
        }
        assert!(calls.lock().unwrap().is_empty(), "{foreign}");
        assert_eq!(app.session.documents().len(), docs, "{foreign}");
        assert_eq!(app.raw.as_ref().and_then(|s| s.raw_open.as_ref()).map(|r| r.name.as_str()), Some("IMG_0101.cr2"), "{foreign}");
        assert_eq!(shown(&app), latest, "{foreign}");
        let photos = describe(&app)["photos"].clone();
        assert_eq!(photos.as_array().map(Vec::len), Some(2), "{foreign}: {photos}");
        assert_eq!((photos[1]["rating"].clone(), photos[1]["label"].clone()), (json!(2), json!("approved")), "{foreign}: {photos}");
        assert!(app.raw_shelf.iter().all(|held| held.raw.trash), "{foreign}: still marked for deletion");

        // The next Done works from the same settings.
        let written: Written = Default::default();
        let sink = written.clone();
        app.services.write_new = Some(Box::new(move |p: &str, b: &[u8]| {
            sink.lock().unwrap().push((p.to_string(), b.to_vec()));
            std::fs::write(p, b).map_err(|e| e.to_string())
        }));
        let again = done(&mut app, &ctx);
        let asked = if foreign { Vec::new() } else { vec![second.clone(), first.clone()] };
        assert_eq!(*calls.lock().unwrap(), asked, "{foreign}");
        if foreign {
            assert!(again.is_err(), "{again:?}");
            assert_eq!(shown(&app), latest);
            assert!(written.lock().unwrap().is_empty());
            assert_eq!(std::fs::read_to_string(sidecar_path(&second)).unwrap(), LIGHTROOM_SIDECAR);
        } else {
            again.unwrap();
            let bytes = written.lock().unwrap().last().map(|(_, b)| b.clone()).expect("the kept raw's sidecar was written");
            let mut back = CameraRaw::default();
            let marks = photocraft_io::camera_raw_xmp::load(&mut back, &bytes).unwrap().marks;
            assert_eq!((back.exposure, back.contrast), (-0.5, 25.0));
            assert_eq!((marks.rating, marks.label.as_deref()), (2, Some("Approved")));
        }
        assert_eq!(std::fs::read(&second).unwrap(), dng);
        if let Some(writable) = writable {
            std::fs::set_permissions(sidecar_path(&second), writable).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_file_replaced_since_it_was_opened_is_not_moved() {
    // Another photograph of another size, and one of the same size and times put there by renaming.
    for same_size in [false, true] {
        let (mut app, dng, dir, raw_path, _) = raw_with_sidecar(&format!("replaced-{same_size}"), None);
        let ctx = app.ctx().clone();
        let moved = recording_trash(&mut app);
        open_dialog_at(&mut app, &ctx, &dng, &raw_path);
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
        let other = if same_size { vec![7; dng.len()] } else { b"another photograph".to_vec() };
        let put = dir.join("other.tmp");
        std::fs::write(&put, &other).unwrap();
        let modified = std::fs::metadata(&raw_path).unwrap().modified().unwrap();
        std::fs::OpenOptions::new().write(true).open(&put).unwrap().set_modified(modified).unwrap();
        std::fs::rename(&put, &raw_path).unwrap();
        let r = done(&mut app, &ctx).unwrap();
        assert_eq!(r["notTrashed"], json!(["IMG_0100.cr2"]), "{r}");
        assert!(moved.lock().unwrap().is_empty());
        assert_eq!(std::fs::read(&raw_path).unwrap(), other);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_refused_move_without_original_identity_cannot_publish_a_rating() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("unknown-rated", None);
    let ctx = app.ctx().clone();
    let moved = recording_trash(&mut app);
    app.open_bytes("IMG_0100.cr2", &dng).unwrap();
    let mut raw = take_queued(&mut app).unwrap();
    raw.path = Some(raw_path.clone());
    assert!(raw.file.is_none());
    open_raw(&mut app, &ctx, raw).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 3, "markedForDeletion": true}}})).unwrap().unwrap();
    assert_eq!(describe(&app)["photos"][0]["rating"], json!(3));
    std::fs::write(&raw_path, b"another photograph").unwrap();
    let result = done(&mut app, &ctx);
    assert!(moved.lock().unwrap().is_empty());
    assert!(written.lock().unwrap().is_empty(), "unidentified photo reached the fallback writer");
    assert!(result.is_err() && app.raw.is_some(), "{result:?}");
    assert_eq!(describe(&app)["photos"][0]["rating"], json!(3));
    assert_eq!(std::fs::read(&raw_path).unwrap(), b"another photograph");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_not_seen_when_it_was_opened_is_not_moved() {
    let (mut app, dng, dir, raw_path, _) = raw_with_sidecar("unseen", None);
    let ctx = app.ctx().clone();
    let moved = recording_trash(&mut app);
    app.open_bytes("IMG_0100.cr2", &dng).unwrap();
    let mut raw = take_queued(&mut app).unwrap();
    raw.path = Some(raw_path.clone());
    open_raw(&mut app, &ctx, raw).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
    let r = done(&mut app, &ctx).unwrap();
    assert_eq!(r["notTrashed"], json!(["IMG_0100.cr2"]), "{r}");
    assert!(moved.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The settings and marks of the photo that was opened are not written beside the one that took its place, and stay in
/// the dialog.
#[test]
fn no_sidecar_is_written_beside_a_file_that_replaced_the_marked_one() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("replaced-rated", None);
    let ctx = app.ctx().clone();
    let moved = recording_trash(&mut app);
    open_read(&mut app, &raw_path, &dng);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 3, "markedForDeletion": true}}})).unwrap().unwrap();
    let put = dir.join("other.tmp");
    std::fs::write(&put, b"another photograph").unwrap();
    std::fs::rename(&put, &raw_path).unwrap();
    let result = done(&mut app, &ctx);
    assert!(result.is_err() && app.raw.is_some(), "{result:?}");
    assert_eq!(describe(&app)["photos"][0]["rating"], json!(3));
    assert!(moved.lock().unwrap().is_empty() && written.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A second name for the marked file changes its change time (Unix), not the photo: when it stays, its rating is saved.
#[test]
fn a_marked_file_that_got_a_second_name_keeps_its_rating() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("linked-rated", None);
    let ctx = app.ctx().clone();
    app.services.trash = Some(Box::new(|_: &str| Err("synthetic refusal".to_string())));
    std::fs::write(&raw_path, &dng).unwrap();
    open_read(&mut app, &raw_path, &dng);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 3, "markedForDeletion": true}}})).unwrap().unwrap();
    std::fs::hard_link(&raw_path, dir.join("second name.cr2")).unwrap();
    let result = done(&mut app, &ctx).unwrap();
    assert_eq!(result["notTrashed"], json!(["IMG_0100.cr2"]), "{result}");
    assert_eq!(written.lock().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A photo that could not be moved is saved instead: the status says both, as an error.
#[test]
fn done_says_what_was_saved_and_why_a_file_stayed() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("stayed", None);
    let ctx = app.ctx().clone();
    app.services.trash = Some(Box::new(|_: &str| Err("synthetic refusal".to_string())));
    open_read(&mut app, &raw_path, &dng);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 3, "markedForDeletion": true}}})).unwrap().unwrap();
    done(&mut app, &ctx).unwrap();
    assert_eq!(written.lock().unwrap().len(), 1);
    assert!(app.ui.status_error && app.ui.status.contains("IMG_0100.xmp") && app.ui.status.contains("synthetic refusal"), "{}", app.ui.status);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The photo is the file that was read, whatever is put at its path before the dialog has it: the file the worker read
/// is known from the handle it read, not from the path.
#[test]
fn a_file_put_there_while_the_raw_was_opening_is_not_moved() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("while-opening", None);
    let ctx = app.ctx().clone();
    let moved = recording_trash(&mut app);
    open_read(&mut app, &raw_path, &dng);
    // Not what was opened: read before, or put there since.
    let other = [&dng[..], b"another photograph"].concat();
    std::fs::write(&raw_path, &other).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 2, "markedForDeletion": true}}})).unwrap().unwrap();
    assert!(done(&mut app, &ctx).is_err(), "its rating is kept in the dialog");
    assert!(moved.lock().unwrap().is_empty() && written.lock().unwrap().is_empty());
    assert_eq!(std::fs::read(&raw_path).unwrap(), other);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A raw read by a worker: its file is the one the worker had open, so an untouched one can be moved, and one rewritten
/// before the document arrives is another.
#[test]
fn a_raw_opened_in_the_background_is_the_file_its_worker_read() {
    for rewritten in [false, true] {
        let (mut app, dng, dir, raw_path, _) = raw_with_sidecar(&format!("worker-{rewritten}"), None);
        let ctx = app.ctx().clone();
        let moved = recording_trash(&mut app);
        app.background_jobs = true;
        app.open_path(&raw_path).unwrap();
        let other = [&dng[..], b"another photograph"].concat();
        for _ in 0..3000 {
            crate::jobs_ui::tick(&mut app, &ctx);
            if !app.session.has_jobs() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        app.background_jobs = false;
        if rewritten {
            std::fs::write(&raw_path, &other).unwrap();
        }
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
        let r = done(&mut app, &ctx).unwrap();
        assert_eq!(moved.lock().unwrap().is_empty(), rewritten, "{r}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Bytes read from a file and developed by a worker stand for the file that read had open: its rating is saved beside it
/// and it can be moved. Another file at its path by then, even one with the same bytes, is not it, and bytes that don't
/// come with their file stand for none.
#[test]
fn bytes_opened_in_the_background_are_the_file_they_were_read_from() {
    for (case, marked) in ["same", "replaced", "copy", "unknown"].into_iter().flat_map(|case| [(case, false), (case, true)]) {
        let (mut app, dng, dir, raw_path, written) = raw_with_sidecar(&format!("read-bytes-{case}-{marked}"), None);
        let ctx = app.ctx().clone();
        let moved = recording_trash(&mut app);
        let (sink, sidecars) = (moved.clone(), written.clone());
        app.services.trash = Some(Box::new(move |path: &str| {
            let rating = sidecars.lock().unwrap().first().map(|(_, bytes)| marks_of(bytes).rating);
            assert_eq!(rating, Some(3), "the rating is saved before the photo is moved");
            sink.lock().unwrap().push(path.to_string());
            Ok(())
        }));
        let (bytes, file) = photocraft_io::OpenedFile::read(std::path::Path::new(&raw_path)).unwrap();
        let file = file.filter(|_| case != "unknown");
        assert!(file.is_some() || case == "unknown");
        app.background_jobs = true;
        app.open_file_placed(&raw_path, &bytes, file, None, None).unwrap();
        // The file is left to itself until the document arrives, or another takes its place meanwhile.
        if matches!(case, "replaced" | "copy") {
            let put = dir.join("other.tmp");
            std::fs::write(&put, if case == "copy" { &dng[..] } else { b"another photograph" }).unwrap();
            std::fs::rename(&put, &raw_path).unwrap();
        }
        finish_background_opens(&mut app, &ctx);
        app.background_jobs = false;
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 3, "markedForDeletion": marked}}})).unwrap().unwrap();
        let result = done(&mut app, &ctx);
        if case == "same" {
            result.unwrap();
            assert_eq!(written.lock().unwrap().len(), 1, "its rating is saved, marked: {marked}");
            assert_eq!(moved.lock().unwrap().first(), marked.then_some(&raw_path));
        } else {
            assert!(result.is_err() && app.raw.is_some(), "{case}, marked: {marked}: {result:?}");
            assert_eq!(describe(&app)["photos"][0]["rating"], json!(3), "{case}, marked: {marked}: kept in the dialog");
            assert!(moved.lock().unwrap().is_empty() && written.lock().unwrap().is_empty(), "{case}, marked: {marked}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Bytes read before another photograph took the path are not that photograph's: its file is not moved for them, and
/// nothing is written beside it.
#[test]
fn bytes_that_are_not_the_files_do_not_stand_for_it() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("read-before", None);
    let ctx = app.ctx().clone();
    let moved = recording_trash(&mut app);
    let other = [&dng[..], b"another photograph"].concat();
    std::fs::write(&raw_path, &other).unwrap();
    app.open_file(&raw_path, &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 2, "markedForDeletion": true}}})).unwrap().unwrap();
    assert!(done(&mut app, &ctx).is_err(), "its rating is kept in the dialog");
    assert!(moved.lock().unwrap().is_empty() && written.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// An open that failed says nothing about the file a later one reads, also while other photos are still opening.
#[test]
fn a_file_replaced_after_a_failed_open_of_it_is_the_one_opened_next() {
    let (mut app, dng, dir, raw_path, _) = raw_with_sidecar("failed-open", None);
    let ctx = app.ctx().clone();
    let moved = recording_trash(&mut app);
    let other = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
    std::fs::write(&other, &dng).unwrap();
    app.background_jobs = true;
    app.open_path(&other).unwrap();
    app.background_jobs = false;
    std::fs::write(&raw_path, b"not a photograph").unwrap();
    assert!(app.open_path(&raw_path).is_err());
    std::fs::write(&raw_path, &dng).unwrap();
    app.open_path(&raw_path).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
    let r = done(&mut app, &ctx).unwrap();
    assert_eq!(r["trashed"], json!(["IMG_0100.cr2"]), "{r}");
    assert_eq!(*moved.lock().unwrap(), [raw_path]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The same for a photo that is not marked: its settings and marks are not another photograph's.
#[test]
fn no_sidecar_is_written_beside_a_file_that_replaced_an_unmarked_one() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("replaced-unmarked", None);
    let ctx = app.ctx().clone();
    open_read(&mut app, &raw_path, &dng);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 3, "contrast": 20}}})).unwrap().unwrap();
    let put = dir.join("other.tmp");
    std::fs::write(&put, b"another photograph").unwrap();
    std::fs::rename(&put, &raw_path).unwrap();
    let result = done(&mut app, &ctx);
    assert!(result.is_err() && app.raw.is_some(), "{result:?}");
    assert_eq!(describe(&app)["photos"][0]["rating"], json!(3), "the changes are still in the dialog");
    assert!(app.ui.notices.iter().any(|n| n.title.contains("the file has changed since it was opened")));
    assert!(written.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A sidecar that already holds what Done would write is no reason to close a changed photo whose file is another one
/// now: the changes are not that photograph's. One nobody changed is not looked at.
#[test]
fn a_matching_sidecar_beside_a_replaced_file_does_not_close_a_changed_photo() {
    for changed in [true, false] {
        let (mut app, dng, dir, raw_path, written) = raw_with_sidecar(&format!("replaced-matching-{changed}"), None);
        let ctx = app.ctx().clone();
        let sidecar = sidecar::sidecar_path(&raw_path);
        if !changed {
            std::fs::write(&sidecar, own_sidecar(20.0, 3, None)).unwrap();
        }
        open_read(&mut app, &raw_path, &dng);
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        if changed {
            menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 3, "contrast": 20}}})).unwrap().unwrap();
            std::fs::write(&sidecar, own_sidecar(20.0, 3, None)).unwrap();
        }
        let put = dir.join("other.tmp");
        std::fs::write(&put, b"another photograph").unwrap();
        std::fs::rename(&put, &raw_path).unwrap();
        let result = done(&mut app, &ctx);
        assert_eq!((result.is_err(), app.raw.is_some()), (changed, changed), "{result:?}");
        assert_eq!(app.ui.notices.iter().any(|n| n.title.contains("the file has changed since it was opened")), changed);
        assert!(written.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Writes other bytes of the same length into the file at `path` and puts its modification time back.
#[cfg(not(target_arch = "wasm32"))]
fn rewrite_unseen(path: &str) {
    let before = std::fs::metadata(path).unwrap();
    std::fs::write(path, vec![7; before.len() as usize]).unwrap();
    std::fs::OpenOptions::new().write(true).open(path).unwrap().set_modified(before.modified().unwrap()).unwrap();
}

/// A rewrite of the same length with the modification time put back differs in the change time alone on Unix, as a second
/// name does, and in nothing the system tells on Windows: the content is compared before a sidecar is written and before
/// the file is moved.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_rewrite_with_the_old_modification_time_is_another_photograph() {
    for marked in [false, true] {
        let (mut app, dng, dir, raw_path, written) = raw_with_sidecar(&format!("rewritten-{marked}"), None);
        let ctx = app.ctx().clone();
        let moved = recording_trash(&mut app);
        open_read(&mut app, &raw_path, &dng);
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 3, "markedForDeletion": marked}}})).unwrap().unwrap();
        rewrite_unseen(&raw_path);
        assert!(done(&mut app, &ctx).is_err() && app.raw.is_some(), "marked: {marked}");
        assert!(moved.lock().unwrap().is_empty() && written.lock().unwrap().is_empty(), "marked: {marked}");
        assert_eq!(describe(&app)["photos"][0]["rating"], json!(3), "marked: {marked}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A marked photo without changes is not moved after such a rewrite either.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_marked_file_rewritten_with_its_old_modification_time_is_not_moved() {
    let (mut app, dng, dir, raw_path, _) = raw_with_sidecar("rewritten-plain", None);
    let ctx = app.ctx().clone();
    let moved = recording_trash(&mut app);
    open_read(&mut app, &raw_path, &dng);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
    rewrite_unseen(&raw_path);
    let r = done(&mut app, &ctx).unwrap();
    assert_eq!(r["notTrashed"], json!(["IMG_0100.cr2"]), "{r}");
    assert!(moved.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Nothing is written beside a name that leads to no file: the photo is not known to be the next one put there.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_photo_whose_file_is_gone_keeps_its_changes_in_the_dialog() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("gone", None);
    let ctx = app.ctx().clone();
    open_read(&mut app, &raw_path, &dng);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 3}}})).unwrap().unwrap();
    let away = dir.join("away.cr2");
    std::fs::rename(&raw_path, &away).unwrap();
    assert!(done(&mut app, &ctx).is_err() && app.raw.is_some());
    assert!(written.lock().unwrap().is_empty());
    // Back at its place, it is saved.
    std::fs::rename(&away, &raw_path).unwrap();
    done(&mut app, &ctx).unwrap();
    assert_eq!(written.lock().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// With Open in Camera Raw off too, Auto's settings are saved beside the file that was opened, and beside no other.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn auto_of_a_raw_opened_without_the_dialog_is_saved_beside_that_raw_only() {
    for (background, replaced) in [(false, false), (true, false), (false, true)] {
        let case = format!("background: {background}, replaced: {replaced}");
        let (mut app, _, dir, raw_path, written) = raw_with_sidecar(&format!("no-dialog-auto-{background}-{replaced}"), None);
        let ctx = app.ctx().clone();
        app.run(
            "prefs.set",
            json!({"values": {"rawDefaults.openInCameraRaw": false, "rawDefaults.applyAutoTone": true, "rawDefaults.writeXmpSidecars": true}}),
        )
        .unwrap();
        if background {
            app.background_jobs = true;
            app.open_path(&raw_path).unwrap();
            finish_background_opens(&mut app, &ctx);
            let started = std::time::Instant::now();
            while !app.raw_redevelop.is_empty() && started.elapsed().as_secs() < 30 {
                crate::jobs_ui::tick(&mut app, &ctx);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        } else {
            let (bytes, file) = photocraft_io::OpenedFile::read(std::path::Path::new(&raw_path)).unwrap();
            if replaced {
                std::fs::write(&raw_path, b"another photograph").unwrap();
            }
            app.open_file_placed(&raw_path, &bytes, file, None, None).unwrap();
        }
        assert!(app.raw_shelf.is_empty() && app.session.documents().len() == 1, "{case}");
        assert_eq!(written.lock().unwrap().len(), usize::from(!replaced), "{case}: {}", app.ui.status);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Done keeps the Auto settings of a raw nobody touched in a new sidecar, but not beside another photograph, whether the
/// raw is shown or waits. Nothing of the user's is lost, so the dialog closes, and a notice says why.
#[test]
fn auto_of_an_untouched_raw_is_not_saved_beside_a_file_that_replaced_it() {
    for replaced in [None, Some(0), Some(1)] {
        let (mut app, dng, dir, raw_path, written) = raw_with_sidecar(&format!("untouched-auto-{replaced:?}"), None);
        let ctx = app.ctx().clone();
        app.run("prefs.set", json!({"values": {"rawDefaults.applyAutoTone": true}})).unwrap();
        let second = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
        std::fs::write(&second, &dng).unwrap();
        let paths = [raw_path, second];
        for path in &paths {
            open_read(&mut app, path, &dng);
        }
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        if let Some(at) = replaced {
            let put = dir.join("other.tmp");
            std::fs::write(&put, b"another photograph").unwrap();
            std::fs::rename(&put, &paths[at]).unwrap();
        }
        let r = done(&mut app, &ctx).unwrap();
        assert!(app.raw.is_none(), "{replaced:?}: {r}");
        for (at, path) in paths.iter().enumerate() {
            assert_eq!(std::path::Path::new(&sidecar_path(path)).exists(), replaced != Some(at), "{replaced:?}: raw {at}");
        }
        assert_eq!(written.lock().unwrap().len(), if replaced.is_some() { 1 } else { 2 }, "{replaced:?}");
        assert_eq!(app.ui.notices.iter().any(|n| n.title.contains("the file has changed since it was opened")), replaced.is_some(), "{replaced:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The same after a rewrite in place that the system does not tell (Windows) or tells by the change time alone (Unix).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn auto_of_an_untouched_raw_is_not_saved_beside_its_rewritten_file() {
    for shown in [true, false] {
        let (mut app, dng, dir, raw_path, written) = raw_with_sidecar(&format!("untouched-auto-rewritten-{shown}"), None);
        let ctx = app.ctx().clone();
        app.run("prefs.set", json!({"values": {"rawDefaults.applyAutoTone": true}})).unwrap();
        open_read(&mut app, &raw_path, &dng);
        let second = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
        std::fs::write(&second, &dng).unwrap();
        open_read(&mut app, &second, &dng);
        filmstrip::open_held(&mut app, &ctx, usize::from(!shown)).unwrap();
        rewrite_unseen(&raw_path);
        done(&mut app, &ctx).unwrap();
        assert!(!std::path::Path::new(&sidecar_path(&raw_path)).exists(), "shown: {shown}");
        assert_eq!(written.lock().unwrap().len(), 1, "shown: {shown}: the other photo's");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A photo opened through a link is saved beside the link while it leads to that photo, and not once it leads to
/// another. The link itself is never moved to the trash.
#[cfg(unix)]
#[test]
fn a_link_that_leads_to_another_photograph_gets_no_sidecar_of_the_first() {
    for retargeted in [false, true] {
        let (mut app, dng, dir, raw_path, written) = raw_with_sidecar(&format!("linked-{retargeted}"), None);
        let ctx = app.ctx().clone();
        let moved = recording_trash(&mut app);
        let link = dir.join("LINK.cr2").to_string_lossy().into_owned();
        std::os::unix::fs::symlink(&raw_path, &link).unwrap();
        open_read(&mut app, &link, &dng);
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 3, "markedForDeletion": true}}})).unwrap().unwrap();
        if retargeted {
            let other = dir.join("other.cr2");
            std::fs::write(&other, b"another photograph").unwrap();
            std::fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink(&other, &link).unwrap();
        }
        assert_eq!(done(&mut app, &ctx).is_err(), retargeted);
        assert!(moved.lock().unwrap().is_empty());
        assert_eq!(written.lock().unwrap().len(), usize::from(!retargeted));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
