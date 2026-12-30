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

/// Puts another file, with `bytes`, at `path`.
fn replace_with(dir: &std::path::Path, path: &str, bytes: &[u8]) {
    let other = dir.join("other.tmp");
    std::fs::write(&other, bytes).unwrap();
    std::fs::rename(&other, path).unwrap();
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
fn done_keeps_a_rejected_raw_rejected_until_it_is_taken_back() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("rejected", None);
    let ctx = app.ctx().clone();
    let mut review = |set: serde_json::Value| {
        open_dialog_at(&mut app, &ctx, &dng, &raw_path);
        let before = describe(&app)["photos"][0].clone();
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": set}})).unwrap().unwrap();
        let r = done(&mut app, &ctx).unwrap();
        // The window closes on the frame after its answer.
        frame(&mut app);
        assert_eq!(r["saved"], json!(["IMG_0100.xmp"]), "{r}");
        let bytes = written.lock().unwrap().last().map(|(_, b)| b.clone()).expect("the sidecar was written");
        std::fs::write(sidecar_path(&raw_path), &bytes).unwrap();
        (before, bytes)
    };
    // Rejecting alone is worth a sidecar; the file has one number for the stars and the rejection.
    let (_, bytes) = review(json!({"rejected": true, "rating": 3}));
    let marks = marks_of(&bytes);
    assert_eq!((marks.rejected, marks.rating), (true, 0));
    assert!(String::from_utf8_lossy(&bytes).contains("xmp:Rating=\"-1\""), "as other applications write it");
    let (before, bytes) = review(json!({"rejected": false}));
    assert_eq!(before["rejected"], json!(true), "the next open shows it: {before}");
    assert!(!marks_of(&bytes).rejected);
    let (before, _) = review(json!({"rating": 1}));
    assert_eq!(before["rejected"], json!(false), "{before}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn done_moves_a_raw_marked_for_deletion_to_the_trash_and_keeps_no_sidecar_for_it() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("trash", None);
    let ctx = app.ctx().clone();
    let moved = recording_trash(&mut app);
    open_dialog_at(&mut app, &ctx, &dng, &raw_path);
    let docs = app.session.documents().len();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 20, "markedForDeletion": true}}})).unwrap().unwrap();
    let r = done(&mut app, &ctx).unwrap();
    assert_eq!(r["trashed"], json!(["IMG_0100.cr2"]), "{r}");
    assert_eq!(moved.lock().unwrap().clone(), vec![raw_path.clone()], "the raw file goes to the trash");
    assert!(written.lock().unwrap().is_empty(), "no sidecar for a file that goes to the trash");
    assert!(app.raw.is_none() && app.session.documents().len() < docs, "Done closes it");
    assert!(app.ui.status.contains("trash"), "the status says where it went: {}", app.ui.status);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Another photo put at the marked one's path, here one of the same size and date, is not the file the person marked.
#[test]
fn a_file_put_in_place_of_the_marked_one_is_not_moved() {
    let (mut app, dng, dir, raw_path, _) = raw_with_sidecar("replaced", None);
    let ctx = app.ctx().clone();
    let moved = recording_trash(&mut app);
    app.open_file(&raw_path, &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
    let (other, bytes) = (dir.join("other.tmp"), vec![7; dng.len()]);
    std::fs::write(&other, &bytes).unwrap();
    let date = std::fs::metadata(&raw_path).unwrap().modified().unwrap();
    std::fs::File::options().write(true).open(&other).unwrap().set_modified(date).unwrap();
    std::fs::rename(&other, &raw_path).unwrap();
    let r = done(&mut app, &ctx).unwrap();
    assert_eq!((r["trashed"].clone(), r["notTrashed"].clone()), (json!([]), json!(["IMG_0100.cr2"])), "{r}");
    assert!(moved.lock().unwrap().is_empty());
    assert_eq!(std::fs::read(&raw_path).unwrap(), bytes);
    assert!(app.ui.notices.iter().any(|n| n.title.contains("not the file that was opened")), "a notice says why it was kept");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The edits of a marked photo are not written beside the other photo that took its place: that sidecar belongs to it.
#[test]
fn a_file_put_in_place_of_the_marked_one_keeps_its_own_sidecar() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("replaced-sidecar", None);
    let ctx = app.ctx().clone();
    let moved = recording_trash(&mut app);
    app.open_file(&raw_path, &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 25, "markedForDeletion": true}}})).unwrap().unwrap();
    replace_with(&dir, &raw_path, &[7; 9]);
    std::fs::write(sidecar_path(&raw_path), own_sidecar(40.0, 5, None)).unwrap();
    let result = done(&mut app, &ctx);
    assert!(moved.lock().unwrap().is_empty() && written.lock().unwrap().is_empty(), "the other photo and its sidecar stay");
    assert!(result.is_err() && app.ui.status_error, "{result:?}");
    assert_eq!(shown(&app).contrast, 25.0, "the edits are still in the dialog");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A background open reads the file long before its photo joins the dialog: the file it read is the one that was opened,
/// not the one at the path when it is done.
#[test]
fn a_file_replaced_while_the_photo_opened_is_not_moved() {
    for replaced in [false, true] {
        let (mut app, _, dir, raw_path, _) = raw_with_sidecar(&format!("replaced-open-{replaced}"), None);
        let ctx = app.ctx().clone();
        let moved = recording_trash(&mut app);
        app.background_jobs = true;
        app.open_path(&raw_path).unwrap();
        let read = |app: &PhotocraftApp| app.session.jobs().iter().all(|job| job.progress >= 0.95);
        for _ in 0..3000 {
            if read(&app) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(read(&app));
        if replaced {
            replace_with(&dir, &raw_path, &[7; 9]);
        }
        for _ in 0..3000 {
            crate::jobs_ui::tick(&mut app, &ctx);
            if !app.raw_shelf.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        app.background_jobs = false;
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
        done(&mut app, &ctx).unwrap();
        assert_eq!(moved.lock().unwrap().len(), usize::from(!replaced), "replaced: {replaced}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A photo behind another file's prompt is still the file its open read, also when an exact copy took its place before the
/// prompt was answered.
#[test]
fn a_file_replaced_by_its_copy_behind_a_prompt_is_not_moved() {
    for (background, replaced) in [(true, false), (true, true), (false, false), (false, true)] {
        let (mut app, dng, dir, raw_path, _) = raw_with_sidecar(&format!("replaced-prompt-{background}-{replaced}"), None);
        let ctx = app.ctx().clone();
        let moved = recording_trash(&mut app);
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        crate::open_prompt::arrive(
            &mut app,
            crate::open_prompt::Held {
                doc: (*session.active().unwrap().doc).clone(),
                read_only: false,
                damage_pending: true,
                name: "Earlier damaged file".into(),
                path: None,
                warnings: Vec::new(),
                raw: None,
                slot: None,
                order: None,
                question: None,
                policy_applied: false,
                smart_object: false,
                smart_origins: Vec::new(),
            },
        );
        app.background_jobs = background;
        if background {
            app.open_path(&raw_path).unwrap();
            finish_background_opens(&mut app, &ctx);
        } else {
            app.open_file(&raw_path, &dng).unwrap();
        }
        app.background_jobs = false;
        assert_eq!((app.held_opens.len(), app.raw_shelf.len()), (2, 0), "the photo waits");
        if replaced {
            replace_with(&dir, &raw_path, &dng);
        }
        let prompt = crate::dialogs::alerts::prompt_tagged::<crate::open_prompt::DamageTag>(&app).unwrap();
        assert!(app.framework.dialogs.cancel_by_id(&ctx, prompt));
        crate::open_prompt::answer_damage(&mut app, false).unwrap();
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
        done(&mut app, &ctx).unwrap();
        assert_eq!(moved.lock().unwrap().len(), usize::from(!replaced), "background: {background}, replaced: {replaced}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// An open that saw its file change while it read it doesn't know which file is at the path now, whatever that one holds.
#[test]
fn a_file_that_changed_while_it_was_read_is_not_moved() {
    let (mut app, dng, dir, raw_path, _) = raw_with_sidecar("changed-read", None);
    let ctx = app.ctx().clone();
    let moved = recording_trash(&mut app);
    let imported = photocraft_io::import("IMG_0100.cr2", &dng).unwrap();
    let index = app.session.add_document(imported.document, None);
    let state = app.session.active_mut().unwrap();
    // What the import reports for such a file.
    state.opening_raw_source = Some(photocraft_engine::OpeningRaw { bytes: Arc::new(dng), file: None });
    let document = app.session.documents()[index].doc.id;
    crate::jobs_ui::after_open(&mut app, document, "IMG_0100.cr2", Some(&raw_path), &imported.warnings, None).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
    let r = done(&mut app, &ctx).unwrap();
    assert_eq!(r["notTrashed"], json!(["IMG_0100.cr2"]), "{r}");
    assert!(moved.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Where the sidecar can't be looked for, a photo nobody changed has nothing to lose: Done closes.
#[test]
fn done_closes_when_the_sidecar_of_an_untouched_raw_cannot_be_looked_for() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("untouched-lookup", None);
    let ctx = app.ctx().clone();
    open_dialog_at(&mut app, &ctx, &dng, &format!("{raw_path}\0.cr2"));
    let r = done(&mut app, &ctx).unwrap();
    assert_eq!(r["done"], json!(true), "{r}");
    assert!(written.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// More photos than can develop at once: the ones the queue refused and the ones that were not selected are in the
/// dialog again, with their settings.
#[test]
fn an_open_past_the_job_limit_keeps_what_was_refused_and_what_was_not_selected() {
    let (mut app, dng, dir, first, _) = raw_with_sidecar("job-limit", None);
    let ctx = app.ctx().clone();
    app.open_file(&first, &dng).unwrap();
    for i in 1..19 {
        let path = dir.join(format!("IMG_02{i:02}.cr2")).to_string_lossy().into_owned();
        std::fs::write(&path, &dng).unwrap();
        app.open_file(&path, &dng).unwrap();
    }
    let ids: Vec<_> = app.raw_shelf.iter().map(|held| held.raw.document).collect();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    let ui = |app: &mut PhotocraftApp, ui: serde_json::Value| menu(app, &ctx, "filter.cameraRaw", &json!({"ui": ui})).unwrap();
    ui(&mut app, json!({"set": {"selectAll": true}})).unwrap();
    ui(&mut app, json!({"set": {"exposure": 0.5}})).unwrap();
    ui(&mut app, json!({"set": {"select": (0..18).collect::<Vec<_>>()}})).unwrap();
    app.background_jobs = true;
    // No worker's end is collected before the last one is asked for.
    let r = ui(&mut app, json!({"commit": true})).unwrap();
    assert_eq!(r["opened"].as_array().map(Vec::len), Some(16), "{r}");
    let back: Vec<_> = app.raw_shelf.iter().map(|held| held.raw.document).collect();
    assert_eq!(back, ids[16..], "two refused, one not selected");
    assert!(app.raw_shelf.iter().all(|held| held.kept.as_ref().is_some_and(|(settings, _)| settings.exposure == 0.5)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A marked photo whose develop failed after another dialog was up joins it without a tile: nobody sees its mark there,
/// so Done doesn't move its file.
#[test]
fn a_marked_photo_the_dialog_does_not_show_is_not_moved() {
    let (mut app, dng, dir, first, _) = raw_with_sidecar("unseen-mark", None);
    let ctx = app.ctx().clone();
    let moved = recording_trash(&mut app);
    let second = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
    std::fs::write(&second, &dng).unwrap();
    app.open_file(&first, &dng).unwrap();
    app.raw_shelf[0].raw.bytes = Some(Arc::new(b"not a raw file".to_vec()));
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    app.background_jobs = true;
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": 1, "markedForDeletion": true}, "commit": true}})).unwrap().unwrap();
    app.background_jobs = false;
    app.open_file(&second, &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    for _ in 0..3000 {
        if app.raw_shelf.len() == 2 {
            break;
        }
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(app.raw_shelf[1].raw.trash, "the first photo is back, still marked");
    let r = done(&mut app, &ctx).unwrap();
    assert_eq!((r["done"].clone(), r["trashed"].clone()), (json!(true), json!([])), "{r}");
    assert!(moved.lock().unwrap().is_empty());
    assert!(app.ui.notices.iter().any(|n| n.title.contains("RAW Develop did not show it")));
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

/// Another application's sidecar can't take a rating, so Done must not close the dialog and lose it: neither on its own
/// nor after the trash refused the marked photo.
#[test]
fn done_keeps_the_dialog_open_for_a_rating_it_cannot_save() {
    for marked in [false, true] {
        let (mut app, dng, dir, raw_path, written) = raw_with_sidecar(&format!("unsaved-rating-{marked}"), Some(LIGHTROOM_SIDECAR));
        let ctx = app.ctx().clone();
        app.services.trash = Some(Box::new(|_: &str| Err("refused".to_string())));
        app.open_file(&raw_path, &dng).unwrap();
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 2, "markedForDeletion": marked}}})).unwrap().unwrap();
        let tile = describe(&app)["photos"][0].clone();
        let result = done(&mut app, &ctx);
        assert!(result.is_err() && app.ui.status_error, "{marked}: {result:?}: {}", app.ui.status);
        assert!(app.raw.is_some(), "{marked}: the dialog stays");
        assert_eq!(describe(&app)["photos"][0], tile, "{marked}: with the marks");
        assert!(written.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// One photo went to the trash and another can't be moved or saved: the dialog comes back with the second one, its
/// settings and its marks, and the first is not offered to the trash again.
#[test]
fn done_brings_back_only_the_photos_that_are_still_there() {
    let (mut app, dng, dir, first, _) = raw_with_sidecar("part-trash", None);
    let ctx = app.ctx().clone();
    let second = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
    std::fs::write(&second, &dng).unwrap();
    app.services.write = Some(Box::new(|_: &str, _: &[u8]| Err("full disk".to_string())));
    let calls: Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let (sink, refused) = (calls.clone(), second.clone());
    app.services.trash = Some(Box::new(move |path: &str| {
        sink.lock().unwrap().push(path.to_string());
        if path == refused { Err("refused".to_string()) } else { Ok(()) }
    }));
    app.open_file(&first, &dng).unwrap();
    app.open_file(&second, &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
    filmstrip::show_raw(&mut app, &ctx, 1).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 25, "rating": 2, "markedForDeletion": true}}})).unwrap().unwrap();
    for _ in 0..2 {
        assert!(done(&mut app, &ctx).is_err());
        frame(&mut app);
        let photos = describe(&app)["photos"].clone();
        assert_eq!(photos.as_array().map(Vec::len), Some(1), "{photos}");
        assert_eq!((photos[0]["rating"].clone(), photos[0]["markedForDeletion"].clone()), (json!(2), json!(true)), "{photos}");
        assert_eq!(shown(&app).contrast, 25.0);
    }
    let offered: Vec<_> = calls.lock().unwrap().iter().filter(|path| **path == first).cloned().collect();
    assert_eq!(offered, [first], "moved once");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The dialog that comes back can show a photo nobody had looked at yet, whose sidecar has something to say of its own:
/// the status line still names what failed.
#[test]
fn the_dialog_that_comes_back_still_says_what_was_not_saved() {
    let (mut app, dng, dir, first, _) = raw_with_sidecar("back-status", Some(&own_sidecar(10.0, 0, None)));
    let ctx = app.ctx().clone();
    let [second, third] = ["IMG_0101.cr2", "IMG_0102.cr2"].map(|name| dir.join(name).to_string_lossy().into_owned());
    let refused = third.clone();
    app.services.trash = Some(Box::new(move |path: &str| if path == refused { Err("refused".to_string()) } else { Ok(()) }));
    std::fs::write(&second, &dng).unwrap();
    std::fs::write(&third, &dng).unwrap();
    for path in [&first, &second, &third] {
        app.open_file(path, &dng).unwrap();
    }
    filmstrip::open_held(&mut app, &ctx, 1).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
    filmstrip::show_raw(&mut app, &ctx, 2).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 2, "markedForDeletion": true}}})).unwrap().unwrap();
    let own = sidecar_path(&first);
    app.services.write = Some(Box::new(move |path: &str, _: &[u8]| if path == own { Ok(()) } else { Err("full disk".to_string()) }));
    let failed = done(&mut app, &ctx).unwrap_err();
    frame(&mut app);
    let photos = describe(&app)["photos"].clone();
    assert_eq!(photos.as_array().map(Vec::len), Some(2), "{photos}");
    assert_eq!(shown(&app).contrast, 10.0, "the first one shows, with its sidecar's settings");
    assert!(app.ui.status_error && app.ui.status == failed, "{}", app.ui.status);
    let _ = std::fs::remove_dir_all(&dir);
}

/// With sidecars ignored nothing can keep a new rating: Done says so. The rating a sidecar gave before Ignore was chosen
/// is not a new one.
#[test]
fn done_refuses_a_new_rating_while_sidecars_are_ignored() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("ignored-rating", Some(&own_sidecar(0.0, 3, None)));
    let ctx = app.ctx().clone();
    app.open_file(&raw_path, &dng).unwrap();
    app.run("prefs.set", json!({"path": "rawDefaults.ignoreXmpSidecars", "value": true})).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 4}}})).unwrap().unwrap();
    assert!(done(&mut app, &ctx).is_err() && app.raw.is_some() && app.ui.status_error, "{}", app.ui.status);
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 3}}})).unwrap().unwrap();
    done(&mut app, &ctx).unwrap();
    assert!(written.lock().unwrap().is_empty());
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
    photocraft_io::camera_raw_xmp::save_sidecar(
        &settings,
        None,
        &photocraft_io::camera_raw_xmp::Marks { rating, label: label.map(str::to_owned), ..Default::default() },
    )
}

#[test]
fn open_without_changes_keeps_a_label_the_dialog_has_no_colour_for() {
    let text = own_sidecar(10.0, 2, Some("custom"));
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("open-custom-label", Some(&text));
    let ctx = app.ctx().clone();
    open_dialog_at(&mut app, &ctx, &dng, &raw_path);
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    assert!(written.lock().unwrap().is_empty(), "nothing changed: the sidecar and its label stay as they are");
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
    assert!(written.lock().unwrap().is_empty(), "nothing changed in this dialog: the newer sidecar is not overwritten");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn open_without_changes_keeps_a_sidecar_saved_before_a_queued_raw_is_shown() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("open-saved-while-queued", Some(&own_sidecar(10.0, 2, None)));
    let ctx = app.ctx().clone();
    app.open_bytes("IMG_0100.cr2", &dng).unwrap();
    let raw = take_queued(&mut app).unwrap();
    // Queued with the sidecar's rating 2: its filmstrip tile shows that.
    super::super::open::queue_open_dialog(&mut app, raw.document, &raw.name, Some(&raw_path), (raw.bytes.as_ref(), None), &[]).unwrap();
    // Another PhotoCraft saves rating 4 before the raw is shown.
    std::fs::write(sidecar_path(&raw_path), own_sidecar(10.0, 4, None)).unwrap();
    super::super::filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    assert!(written.lock().unwrap().is_empty(), "nothing changed in this dialog: the newer sidecar is not overwritten");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Done writes the sidecar of the photo that was edited and leaves the others beside it, one of them saved again by
/// another window meanwhile, as they are on disk.
#[test]
fn done_leaves_the_sidecars_of_untouched_raws_alone() {
    let (mut app, dng, dir, first, written) = raw_with_sidecar("untouched", Some(&own_sidecar(10.0, 2, None)));
    let ctx = app.ctx().clone();
    let second = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
    std::fs::write(&second, &dng).unwrap();
    std::fs::write(sidecar_path(&second), own_sidecar(15.0, 3, None)).unwrap();
    let open_both = |app: &mut PhotocraftApp| {
        app.open_file(&first, &dng).unwrap();
        app.open_file(&second, &dng).unwrap();
        filmstrip::open_held(app, &ctx, 0).unwrap();
    };
    open_both(&mut app);
    std::fs::write(sidecar_path(&first), own_sidecar(40.0, 5, None)).unwrap();
    let r = done(&mut app, &ctx).unwrap();
    assert_eq!((r["done"].clone(), r["saved"].clone()), (json!(true), json!([])), "{r}");
    assert!(written.lock().unwrap().is_empty(), "nothing changed: nothing is written");
    assert!(!app.ui.status_error, "{}", app.ui.status);
    frame(&mut app);

    open_both(&mut app);
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 1}}})).unwrap().unwrap();
    done(&mut app, &ctx).unwrap();
    let writes = written.lock().unwrap();
    let [(path, bytes)] = writes.as_slice() else { panic!("only the rated photo's sidecar is written: {}", writes.len()) };
    assert_eq!((path, marks_of(bytes).rating), (&sidecar_path(&first), 1));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A Done that could not save one photo stays open, with the other's sidecar already written: an edit taken back after
/// that is taken back in the sidecar too.
#[test]
fn an_edit_undone_after_a_done_that_stayed_open_leaves_the_sidecar() {
    let (mut app, dng, dir, first, written) = raw_with_sidecar("undone", Some(&own_sidecar(10.0, 2, None)));
    let ctx = app.ctx().clone();
    let second = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
    std::fs::write(&second, &dng).unwrap();
    let (sink, refused) = (written.clone(), sidecar_path(&second));
    app.services.write = Some(Box::new(move |path: &str, bytes: &[u8]| {
        if path == refused {
            return Err("in use".to_string());
        }
        sink.lock().unwrap().push((path.to_string(), bytes.to_vec()));
        Ok(())
    }));
    app.open_file(&first, &dng).unwrap();
    app.open_file(&second, &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    let rate = |app: &mut PhotocraftApp, place: usize, rating: u8| {
        filmstrip::show_raw(app, &ctx, place).unwrap();
        menu(app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": rating}}})).unwrap().unwrap();
    };
    rate(&mut app, 1, 3);
    rate(&mut app, 0, 5);
    assert!(done(&mut app, &ctx).is_err(), "the second sidecar can't be written");
    rate(&mut app, 0, 2);
    rate(&mut app, 1, 0);
    done(&mut app, &ctx).unwrap();
    let ratings: Vec<u8> = written.lock().unwrap().iter().map(|(_, bytes)| marks_of(bytes).rating).collect();
    assert_eq!(ratings, [5, 2]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Open writes the sidecar before it develops the raw. When the develop fails, the raw is back in the dialog: an edit
/// taken back there is taken back in the sidecar too, by Done and by another Open.
#[test]
fn an_edit_undone_after_a_failed_open_leaves_the_sidecar() {
    let exposure_of = |path: &str| {
        let mut settings = CameraRaw::default();
        photocraft_io::camera_raw_xmp::load(&mut settings, &std::fs::read(path).unwrap()).unwrap();
        settings.exposure
    };
    let mut start = CameraRaw::default();
    start.exposure = 1.0;
    for (background, open_again) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("undone-open-{background}-{open_again}");
        let (mut app, dng, dir, raw_path, _) = raw_with_sidecar(&case, Some(&photocraft_io::camera_raw_xmp::save(&start)));
        let ctx = app.ctx().clone();
        app.services.write = Some(Box::new(|path: &str, bytes: &[u8]| std::fs::write(path, bytes).map_err(|e| e.to_string())));
        app.open_file(&raw_path, &dng).unwrap();
        app.raw_shelf[0].raw.bytes = Some(Arc::new(b"not a raw file".to_vec()));
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        app.background_jobs = background;
        let open = |app: &mut PhotocraftApp, exposure: f32| {
            let _ = menu(app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": exposure}, "commit": true}})).unwrap();
            for _ in 0..3000 {
                crate::jobs_ui::tick(app, &ctx);
                if app.raw_redevelop.is_empty() && !app.session.has_jobs() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            frame(app);
            assert!(app.raw.is_some(), "{case}: the raw could not be opened, the dialog has it");
        };
        open(&mut app, 2.0);
        assert_eq!(exposure_of(&sidecar_path(&raw_path)), 2.0, "{case}");
        if open_again {
            open(&mut app, 1.0);
        } else {
            menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": 1.0}}})).unwrap().unwrap();
            done(&mut app, &ctx).unwrap();
        }
        assert_eq!(exposure_of(&sidecar_path(&raw_path)), 1.0, "{case}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_new_rating_keeps_a_label_the_dialog_has_no_colour_for() {
    let (mut app, dng, dir, raw_path, written) = raw_with_sidecar("open-rate-custom-label", Some(&own_sidecar(10.0, 2, Some("custom"))));
    let ctx = app.ctx().clone();
    open_dialog_at(&mut app, &ctx, &dng, &raw_path);
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 3}}})).unwrap().unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    let marks = marks_of(&written.lock().unwrap().last().expect("Open writes the new rating").1);
    assert_eq!((marks.rating, marks.label.as_deref()), (3, Some("custom")));
    let _ = std::fs::remove_dir_all(&dir);
}
