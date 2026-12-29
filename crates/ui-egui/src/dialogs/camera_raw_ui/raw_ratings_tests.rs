//! #21759: RAW Develop's ratings, labels and deletion marks reach the raw's sidecar on Done and come back on the next
//! open; Done moves a raw marked for deletion to the system's trash, and never deletes it for good.

use super::*;
use serde_json::json;

/// The rating and label of the sidecar bytes `bytes`.
fn marks_of(bytes: &[u8]) -> photocraft_io::camera_raw_xmp::Marks {
    let mut settings = CameraRaw::default();
    photocraft_io::camera_raw_xmp::load(&mut settings, bytes).expect("a sidecar PhotoCraft reads").marks
}

/// The paths a recording trash was asked to move.
type Moved = Arc<std::sync::Mutex<Vec<String>>>;

/// The trash calls the app made, and the app with a trash that records them.
fn recording_trash(app: &mut PhotocraftApp) -> Moved {
    let moved: Moved = Default::default();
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

/// Two raws selected, both marked for deletion and with an exposure that develops them again; `broken` makes the
/// second one's develop fail.
fn open_two_marked(tag: &str, broken: bool) -> (Box<PhotocraftApp>, egui::Context, std::path::PathBuf, [String; 2], Written) {
    let (mut app, dng, dir, first, written) = raw_with_sidecar(tag, None);
    let ctx = app.ctx().clone();
    let second = dir.join("IMG_0101.cr2").to_string_lossy().into_owned();
    std::fs::write(&second, &dng).unwrap();
    app.open_file(&first, &dng).unwrap();
    app.open_file(&second, &dng).unwrap();
    if broken {
        app.raw_shelf[1].raw.bytes = Some(Arc::new(b"not a raw file".to_vec()));
    }
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"selectAll": true}}})).unwrap().unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": 1.0, "markedForDeletion": true}}})).unwrap().unwrap();
    (app, ctx, dir, [first, second], written)
}

/// Runs the frames and background jobs until every raw has opened.
fn finish_opens(app: &mut PhotocraftApp, ctx: &egui::Context) {
    for _ in 0..3000 {
        crate::jobs_ui::tick(app, ctx);
        if app.raw_redevelop.is_empty() && !app.session.has_jobs() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(app.raw_redevelop.is_empty(), "the raws opened");
    app.background_jobs = false;
    frame(app);
}

#[test]
fn open_moves_the_marked_raws_once_all_of_them_have_opened() {
    let (mut app, ctx, dir, [first, second], written) = open_two_marked("open-trash", false);
    let moved = recording_trash(&mut app);
    app.background_jobs = true;
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    assert!(!app.raw_redevelop.is_empty() && moved.lock().unwrap().is_empty(), "nothing moves while they develop");
    finish_opens(&mut app, &ctx);
    assert_eq!(*moved.lock().unwrap(), [first, second]);
    assert_eq!(app.session.documents().len(), 2, "both are open");
    assert!(written.lock().unwrap().is_empty(), "no sidecar for a file that goes to the trash");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_open_moves_nothing_and_keeps_the_mark_or_the_settings() {
    for background in [false, true] {
        let (mut app, ctx, dir, [first, _], written) = open_two_marked(&format!("open-trash-fails-{background}"), true);
        let moved = recording_trash(&mut app);
        app.background_jobs = background;
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
        finish_opens(&mut app, &ctx);
        assert!(moved.lock().unwrap().is_empty(), "{background}");
        assert_eq!(app.raw_shelf.iter().map(|held| held.raw.trash).collect::<Vec<_>>(), [true], "{background}: the failed raw is back, still marked");
        let written: Vec<String> = written.lock().unwrap().iter().map(|(path, _)| path.clone()).collect();
        assert_eq!(written, [sidecar_path(&first)], "{background}: the opened one's settings are kept");
        assert!(app.ui.notices.iter().any(|n| n.title.contains("Kept IMG_0100.cr2")), "{background}: and the person is told");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_raw_that_joined_later_and_fails_keeps_the_marked_files() {
    let (mut app, ctx, dir, [first, second], written) = open_two_marked("open-trash-late", false);
    let moved = recording_trash(&mut app);
    // It has no tile in the dialog, so it is not one of the selected ones: Open opens it all the same.
    let (late, bytes) = (dir.join("IMG_0102.cr2").to_string_lossy().into_owned(), app.raw_shelf[0].raw.bytes.clone().unwrap());
    std::fs::write(&late, bytes.as_slice()).unwrap();
    app.open_file(&late, &bytes).unwrap();
    app.raw_shelf[2].raw.bytes = Some(Arc::new(b"not a raw file".to_vec()));
    app.raw_shelf[2].kept = Some((cr!(exposure: 1.0), CameraRaw::default()));
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    assert_eq!(app.raw_shelf.iter().map(|held| held.raw.path.clone()).collect::<Vec<_>>(), [Some(late)], "the late one failed");
    assert!(moved.lock().unwrap().is_empty(), "nothing moves: {:?}", moved.lock().unwrap());
    let written: Vec<String> = written.lock().unwrap().iter().map(|(path, _)| path.clone()).collect();
    assert!([&first, &second].iter().all(|path| written.contains(&sidecar_path(path))), "the settings of the files that stay are kept: {written:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_marked_raw_opened_again_before_it_moved_comes_back_with_its_settings_and_mark() {
    let (mut app, ctx, dir, [first, second], written) = open_two_marked("open-trash-again", false);
    let moved = recording_trash(&mut app);
    app.background_jobs = true;
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    assert!(!app.raw_redevelop.is_empty(), "still developing");
    app.background_jobs = false;
    let bytes = std::fs::read(&first).unwrap();
    app.open_file(&first, &bytes).unwrap();
    app.background_jobs = true;
    finish_opens(&mut app, &ctx);
    assert_eq!(*moved.lock().unwrap(), [second], "the file in the dialog again stays");
    assert_eq!(shown(&app).exposure, 1.0, "with the settings of the first dialog");
    assert_eq!(describe(&app)["photos"][0]["markedForDeletion"], json!(true), "and its mark");
    let written: Vec<String> = written.lock().unwrap().iter().map(|(path, _)| path.clone()).collect();
    assert_eq!(written, [sidecar_path(&first)], "which Cancel does not lose either");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn open_does_not_move_a_file_put_in_place_of_a_marked_one() {
    let (mut app, ctx, dir, [first, second], _) = open_two_marked("open-trash-replaced", false);
    let moved = recording_trash(&mut app);
    app.background_jobs = true;
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    let other = dir.join("other.tmp");
    std::fs::write(&other, b"another photo").unwrap();
    std::fs::rename(&other, &first).unwrap();
    finish_opens(&mut app, &ctx);
    assert_eq!(*moved.lock().unwrap(), [second]);
    assert_eq!(std::fs::read(&first).unwrap(), b"another photo");
    assert!(app.ui.notices.iter().any(|n| n.title.contains("Kept IMG_0100.cr2")), "a notice says it was kept");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Runs the frames and jobs until no file is being opened and at most `left` raws develop.
fn wait_for_opens(app: &mut PhotocraftApp, ctx: &egui::Context, left: usize) {
    for _ in 0..3000 {
        crate::jobs_ui::tick(app, ctx);
        if app.raw_redevelop.len() <= left && !app.session.has_jobs() && app.jobs.opens.is_empty() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the jobs end");
}

fn close_document(app: &mut PhotocraftApp, path: &str) {
    let at = app.session.documents().iter().position(|st| st.path.as_deref() == Some(path)).expect("it is open");
    app.session.close(at);
    app.sync_views();
}

/// The exposure and rating in the sidecar beside `path`.
fn on_disk(path: &str) -> Option<(f32, u8)> {
    let mut settings = CameraRaw::default();
    let marks = photocraft_io::camera_raw_xmp::load(&mut settings, &std::fs::read(sidecar_path(path)).ok()?).unwrap().marks;
    Some((settings.exposure, marks.rating))
}

fn write_to_disk(app: &mut PhotocraftApp) {
    app.services.write = Some(Box::new(|path: &str, bytes: &[u8]| std::fs::write(path, bytes).map_err(|e| e.to_string())));
}

/// Two marked raws, rated and opened, one with a develop that goes on (`raw_redevelop` keeps it); the first is closed
/// again, and every sidecar is written to disk.
fn one_closed_while_another_develops(tag: &str) -> (Box<PhotocraftApp>, egui::Context, std::path::PathBuf, [String; 2], Moved) {
    let (mut app, ctx, dir, paths, _) = open_two_marked(tag, false);
    write_to_disk(&mut app);
    let moved = recording_trash(&mut app);
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"rating": 3}}})).unwrap().unwrap();
    app.background_jobs = true;
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    let mut slow = app.raw_redevelop[0].clone();
    slow.job = photocraft_engine::jobs::JobId(u64::MAX);
    app.raw_redevelop.push(slow);
    wait_for_opens(&mut app, &ctx, 1);
    close_document(&mut app, &paths[0]);
    (app, ctx, dir, paths, moved)
}

/// The last develop ends, and a frame runs.
fn end_develop(app: &mut PhotocraftApp) {
    app.raw_redevelop.clear();
    app.background_jobs = false;
    frame(app);
}

#[test]
fn an_edit_taken_back_in_the_dialog_of_a_reopened_raw_is_taken_back_on_disk() {
    let (mut app, ctx, dir, [first, _], moved) = one_closed_while_another_develops("again-undone");
    app.open_path(&first).unwrap();
    wait_for_opens(&mut app, &ctx, 1);
    take(&mut app, &ctx);
    end_develop(&mut app);
    assert_eq!((shown(&app).exposure, describe(&app)["photos"][0]["rating"].clone(), on_disk(&first)), (1.0, json!(3), Some((1.0, 3))));
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": 0.0, "rating": 0, "markedForDeletion": false}}})).unwrap().unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    frame(&mut app);
    assert_eq!(on_disk(&first), Some((0.0, 0)));
    assert!(!moved.lock().unwrap().contains(&first), "its mark was taken off");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A raw that joined behind the dialog of another one has no tile there, so nobody sees its mark: Open and Done leave the
/// file, whether it was opened again or came back from an open that failed.
#[test]
fn a_dialog_does_not_move_a_marked_raw_it_has_no_tile_for() {
    for (finish, failed) in [("open", false), ("done", false), ("open", true), ("done", true)] {
        let (mut app, ctx, dir, [first, _], moved) = one_closed_while_another_develops(&format!("again-behind-{finish}-{failed}"));
        let third = dir.join("IMG_0103.cr2").to_string_lossy().into_owned();
        std::fs::copy(&first, &third).unwrap();
        app.open_path(&third).unwrap();
        wait_for_opens(&mut app, &ctx, 1);
        take(&mut app, &ctx);
        assert!(app.raw.is_some(), "the third one's dialog");
        app.open_path(&first).unwrap();
        wait_for_opens(&mut app, &ctx, 1);
        take(&mut app, &ctx);
        if failed {
            app.raw_shelf[1].raw.trash = true;
        }
        end_develop(&mut app);
        assert_eq!(describe(&app)["photos"].as_array().map(Vec::len), Some(1), "no tile for the reopened one");
        if finish == "open" {
            menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
        } else {
            done(&mut app, &ctx).unwrap();
        }
        frame(&mut app);
        assert!(!moved.lock().unwrap().contains(&first), "{finish} {failed}");
        assert_eq!(on_disk(&first), Some((1.0, 3)), "{finish} {failed}: its settings are kept");
        assert!(app.ui.notices.iter().any(|n| n.title.contains("Kept IMG_0100.cr2")), "{finish} {failed}: the person is told");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_marked_raw_opened_again_without_the_dialog_is_not_moved() {
    let (mut app, ctx, dir, [first, second], moved) = one_closed_while_another_develops("again-no-dialog");
    app.run("prefs.set", json!({"path": "rawDefaults.openInCameraRaw", "value": false})).unwrap();
    app.open_path(&first).unwrap();
    wait_for_opens(&mut app, &ctx, 1);
    end_develop(&mut app);
    assert_eq!(*moved.lock().unwrap(), [second]);
    assert_eq!(on_disk(&first), Some((1.0, 3)), "the settings are kept");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_marked_raw_is_not_moved_while_it_is_read_again() {
    let (mut app, ctx, dir, [first, second], moved) = one_closed_while_another_develops("again-reading");
    app.open_path(&first).unwrap();
    assert!(!app.jobs.opens.is_empty(), "still being read");
    // The last develop ends first.
    app.raw_redevelop.clear();
    take(&mut app, &ctx);
    assert_eq!(*moved.lock().unwrap(), std::slice::from_ref(&second));
    wait_for_opens(&mut app, &ctx, 0);
    end_develop(&mut app);
    assert_eq!(*moved.lock().unwrap(), [second]);
    assert_eq!((shown(&app).exposure, describe(&app)["photos"][0]["markedForDeletion"].clone()), (1.0, json!(true)), "it comes back as it was");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_reopened_raw_whose_sidecar_can_not_be_written_keeps_its_edit() {
    let (mut app, ctx, dir, [first, _], _) = one_closed_while_another_develops("again-unwritable");
    app.services.write = Some(Box::new(|_: &str, _: &[u8]| Err("read-only".to_string())));
    app.open_path(&first).unwrap();
    wait_for_opens(&mut app, &ctx, 1);
    take(&mut app, &ctx);
    end_develop(&mut app);
    assert_eq!(shown(&app).exposure, 1.0);
    write_to_disk(&mut app);
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": false}}})).unwrap().unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    assert_eq!(on_disk(&first), Some((1.0, 3)), "Open writes what was not on disk yet");
    let _ = std::fs::remove_dir_all(&dir);
}

/// One file open twice in the dialog: the one that fails comes back as it was, without the other's settings and mark.
#[test]
fn a_failed_raw_does_not_take_the_mark_of_the_same_file() {
    let (mut app, dng, dir, first, _) = raw_with_sidecar("same-file-twice", None);
    let ctx = app.ctx().clone();
    let moved = recording_trash(&mut app);
    app.open_file(&first, &dng).unwrap();
    app.open_file(&first, &dng).unwrap();
    app.raw_shelf[1].raw.bytes = Some(Arc::new(b"not a raw file".to_vec()));
    filmstrip::open_held(&mut app, &ctx, 1).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": 2.0}}})).unwrap().unwrap();
    filmstrip::show_raw(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": 1.0, "markedForDeletion": true}}})).unwrap().unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"selectAll": true}}})).unwrap().unwrap();
    app.background_jobs = true;
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    finish_opens(&mut app, &ctx);
    assert!(moved.lock().unwrap().is_empty());
    assert_eq!((shown(&app).exposure, describe(&app)["photos"][0]["markedForDeletion"].clone()), (2.0, json!(false)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The file is another one before its raw joins the dialog: with the bytes given, and read by the open's own job.
#[test]
fn a_file_replaced_since_it_was_read_is_not_moved() {
    use photocraft_engine::jobs::{OpenSource, Started};
    for job in [false, true] {
        let (mut app, dng, dir, first, _) = raw_with_sidecar(&format!("replaced-while-read-{job}"), None);
        let ctx = app.ctx().clone();
        let moved = recording_trash(&mut app);
        if job {
            let Started::Job(id) = app.session.start_open_for_user("IMG_0100.cr2", OpenSource::Path(first.clone())).unwrap() else { panic!("a job") };
            let opened = app.session.wait_job(id).unwrap();
            std::fs::write(&first, b"another photo").unwrap();
            let warnings: Vec<String> = serde_json::from_value(opened["warnings"].clone()).unwrap();
            let document = app.session.active().unwrap().doc.id;
            crate::jobs_ui::after_open(&mut app, document, "IMG_0100.cr2", Some(&first), &warnings, None).unwrap();
        } else {
            std::fs::write(&first, b"another photo").unwrap();
            app.open_file(&first, &dng).unwrap();
        }
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
        let r = done(&mut app, &ctx).unwrap();
        assert_eq!((r["trashed"].clone(), moved.lock().unwrap().len()), (json!([]), 0), "{job}: {r}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn done_moves_a_marked_raw_that_a_job_read() {
    let (mut app, _, dir, first, _) = raw_with_sidecar("read-by-job", None);
    let ctx = app.ctx().clone();
    let moved = recording_trash(&mut app);
    app.background_jobs = true;
    app.open_path(&first).unwrap();
    wait_for_opens(&mut app, &ctx, 0);
    take(&mut app, &ctx);
    app.background_jobs = false;
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
    done(&mut app, &ctx).unwrap();
    assert_eq!(*moved.lock().unwrap(), [first]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A trash that moves the files into a folder of the test, as a real one takes them away.
fn moving_trash(app: &mut PhotocraftApp, dir: &std::path::Path) -> Moved {
    let moved: Moved = Default::default();
    let (sink, bin) = (moved.clone(), dir.join("bin"));
    std::fs::create_dir_all(&bin).unwrap();
    app.services.trash = Some(Box::new(move |path: &str| {
        let file = std::path::Path::new(path);
        std::fs::rename(file, bin.join(file.file_name().unwrap())).map_err(|e| e.to_string())?;
        sink.lock().unwrap().push(path.to_string());
        Ok(())
    }));
    moved
}

/// Writes PhotoCraft's sidecar with exposure -2 for another photo that takes the place of the one at `path`.
fn put_another_photo_at(path: &str) {
    let other = format!("{path}.tmp");
    std::fs::copy(path, &other).unwrap();
    std::fs::rename(&other, path).unwrap();
    let own = photocraft_io::camera_raw_xmp::save_sidecar(&cr!(exposure: -2.0), None, &Default::default());
    std::fs::write(sidecar_path(path), own).unwrap();
}

fn told(app: &PhotocraftApp, text: &str) -> bool {
    app.ui.notices.iter().any(|n| n.title.contains(text))
}

/// The person edits a raw whose open failed, and presses Done, while another one still develops.
#[test]
fn done_on_a_raw_that_failed_keeps_the_edit_made_since() {
    let (mut app, ctx, dir, [first, second], _) = open_two_marked("failed-then-done", true);
    write_to_disk(&mut app);
    let moved = moving_trash(&mut app, &dir);
    app.background_jobs = true;
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    let mut slow = app.raw_redevelop[0].clone();
    slow.job = photocraft_engine::jobs::JobId(u64::MAX);
    app.raw_redevelop.push(slow);
    wait_for_opens(&mut app, &ctx, 1);
    app.background_jobs = false;
    frame(&mut app);
    assert_eq!(shown(&app).exposure, 1.0, "the failed one is back");
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": 2.0, "rating": 4, "markedForDeletion": false}}})).unwrap().unwrap();
    done(&mut app, &ctx).unwrap();
    end_develop(&mut app);
    assert_eq!(on_disk(&second), Some((2.0, 4)), "the older settings do not come back");
    assert!(moved.lock().unwrap().is_empty() && told(&app, "Kept IMG_0100.cr2") && !told(&app, "Kept IMG_0101.cr2"));
    assert_eq!(on_disk(&first), Some((1.0, 0)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// More raws than may develop at once: the rest are back in the dialog, edited and Done before the first ones end.
#[test]
fn done_on_a_raw_the_job_limit_sent_back_keeps_the_edit_made_since() {
    let (mut app, dng, dir, first, _) = raw_with_sidecar("job-limit", None);
    let ctx = app.ctx().clone();
    write_to_disk(&mut app);
    let moved = moving_trash(&mut app, &dir);
    app.open_file(&first, &dng).unwrap();
    for i in 1..20 {
        let path = dir.join(format!("IMG_{:04}.cr2", 100 + i)).to_string_lossy().into_owned();
        std::fs::write(&path, &dng).unwrap();
        app.open_file(&path, &dng).unwrap();
    }
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"selectAll": true}}})).unwrap().unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": 1.0, "markedForDeletion": true}}})).unwrap().unwrap();
    app.background_jobs = true;
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    take(&mut app, &ctx);
    let back = app.raw.as_ref().unwrap().raw_open.as_ref().unwrap().path.clone().unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"selectAll": true}}})).unwrap().unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": 2.0, "markedForDeletion": false}}})).unwrap().unwrap();
    // Frames alone, which collect no develop.
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"done": true}})).unwrap().unwrap();
    for _ in 0..50 {
        if app.raw.is_none() {
            break;
        }
        frame(&mut app);
    }
    assert!(!app.raw_redevelop.is_empty(), "the first ones still develop");
    assert_eq!(on_disk(&back).map(|kept| kept.0), Some(2.0), "Done wrote it");
    finish_opens(&mut app, &ctx);
    assert_eq!(on_disk(&back).map(|kept| kept.0), Some(2.0), "the older settings do not come back");
    assert!(moved.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// An automation request between the reopen and the next frame: the raw still comes back as it was marked.
#[test]
fn a_raw_opened_again_during_an_automation_request_comes_back_with_its_settings() {
    let (mut app, ctx, dir, [first, second], moved) = one_closed_while_another_develops("again-automation");
    app.open_path(&first).unwrap();
    wait_for_opens(&mut app, &ctx, 1);
    app.automation_input = true;
    take(&mut app, &ctx);
    app.automation_input = false;
    end_develop(&mut app);
    assert_eq!((shown(&app).exposure, describe(&app)["photos"][0]["markedForDeletion"].clone()), (1.0, json!(true)));
    assert_eq!(on_disk(&first), Some((1.0, 3)));
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"contrast": 20, "markedForDeletion": false}}})).unwrap().unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    frame(&mut app);
    assert_eq!(on_disk(&first), Some((1.0, 3)), "the first edit stays under the next one");
    assert_eq!(*moved.lock().unwrap(), [second]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_marked_twice_is_moved_once_without_a_notice() {
    for finish in ["open", "done"] {
        let (mut app, dng, dir, first, written) = raw_with_sidecar(&format!("marked-twice-{finish}"), None);
        let ctx = app.ctx().clone();
        let moved = moving_trash(&mut app, &dir);
        app.open_file(&first, &dng).unwrap();
        app.open_file(&first, &dng).unwrap();
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"selectAll": true}}})).unwrap().unwrap();
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": 1.0, "markedForDeletion": true}}})).unwrap().unwrap();
        if finish == "open" {
            menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
            frame(&mut app);
        } else {
            let r = done(&mut app, &ctx).unwrap();
            assert_eq!((r["trashed"].clone(), r["notTrashed"].clone()), (json!(["IMG_0100.cr2"]), json!([])), "{r}");
        }
        assert_eq!(*moved.lock().unwrap(), [first], "{finish}");
        assert!(!told(&app, "Kept") && written.lock().unwrap().is_empty(), "{finish}: nothing stayed");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Another photo, edited before, is at the path of the marked one: its sidecar is not the marked one's to write.
#[test]
fn another_photo_at_the_marked_path_keeps_its_own_edit() {
    for case in ["opened again", "not opened", "a failed open", "done"] {
        let (mut app, ctx, dir, [first, _], moved) = if case == "done" {
            let (mut app, ctx, dir, paths, _) = open_two_marked("another-done", false);
            write_to_disk(&mut app);
            let moved = recording_trash(&mut app);
            (app, ctx, dir, paths, moved)
        } else {
            one_closed_while_another_develops(&format!("another-{}", case.replace(' ', "-")))
        };
        put_another_photo_at(&first);
        match case {
            "opened again" => {
                app.open_path(&first).unwrap();
                wait_for_opens(&mut app, &ctx, 1);
                take(&mut app, &ctx);
                assert_eq!((shown(&app).exposure, describe(&app)["photos"][0]["markedForDeletion"].clone()), (-2.0, json!(false)));
            }
            "a failed open" => super::super::trash_after_open::open_failed(&mut app),
            "done" => {
                let r = done(&mut app, &ctx).unwrap();
                assert_eq!(r["notTrashed"], json!(["IMG_0100.cr2"]), "{r}");
                assert_eq!(app.session.documents().len(), 1, "the marked photo has no file any more: it stays open");
            }
            _ => {}
        }
        end_develop(&mut app);
        assert_eq!(on_disk(&first), Some((-2.0, 0)), "{case}");
        assert!(!moved.lock().unwrap().contains(&first) && told(&app, "Kept IMG_0100.cr2"), "{case}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// After Open, something else writes a newer edit to the sidecar of a marked raw whose file then stays.
#[test]
fn a_sidecar_changed_since_open_keeps_its_newer_edit() {
    for case in ["opened again", "a failed open"] {
        let (mut app, ctx, dir, [first, _], moved) = one_closed_while_another_develops(&format!("newer-{}", case.replace(' ', "-")));
        std::fs::write(sidecar_path(&first), own_sidecar(30.0, 5, None)).unwrap();
        if case == "a failed open" {
            super::super::trash_after_open::open_failed(&mut app);
        } else {
            app.open_path(&first).unwrap();
            wait_for_opens(&mut app, &ctx, 1);
            take(&mut app, &ctx);
            assert_eq!((shown(&app).exposure, shown(&app).contrast), (0.0, 30.0), "the dialog shows the newer edit");
            assert_eq!(describe(&app)["photos"][0]["markedForDeletion"], json!(true));
            menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": false}}})).unwrap().unwrap();
            done(&mut app, &ctx).unwrap();
        }
        end_develop(&mut app);
        assert_eq!(on_disk(&first), Some((0.0, 5)), "{case}");
        assert!(told(&app, "Kept IMG_0100.xmp"), "{case}: the person is told of the edit that was not written");
        assert!(!moved.lock().unwrap().contains(&first), "{case}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Open as Smart Object began reading a marked file before Open: the file moves only once it was read.
#[test]
fn a_marked_raw_is_not_moved_while_an_earlier_open_reads_it() {
    let (mut app, ctx, dir, [first, second], _) = open_two_marked("read-before", false);
    let moved = moving_trash(&mut app, &dir);
    let name = "IMG_0100.cr2".to_string();
    let job = photocraft_engine::jobs::JobId(u64::MAX);
    app.jobs.opens.push(crate::jobs_ui::OpenTab { job, name, path: None, error_source: Some(first.clone()), slot: None, order: None });
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    take(&mut app, &ctx);
    assert_eq!(*moved.lock().unwrap(), std::slice::from_ref(&second), "the other one moves");
    app.jobs.opens.clear();
    take(&mut app, &ctx);
    assert_eq!(*moved.lock().unwrap(), [second, first]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The same, for a marked raw nobody edited: there is no edit to tell of.
#[test]
fn a_marked_raw_without_an_edit_leaves_a_changed_sidecar_alone() {
    let (mut app, dng, dir, first, _) = raw_with_sidecar("newer-unedited", None);
    let ctx = app.ctx().clone();
    write_to_disk(&mut app);
    let moved = moving_trash(&mut app, &dir);
    app.open_file(&first, &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
    let job = photocraft_engine::jobs::JobId(u64::MAX);
    app.jobs.opens.push(crate::jobs_ui::OpenTab { job, name: "IMG_0100.cr2".into(), path: None, error_source: Some(first.clone()), slot: None, order: None });
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    std::fs::write(sidecar_path(&first), own_sidecar(30.0, 5, None)).unwrap();
    super::super::trash_after_open::open_failed(&mut app);
    app.jobs.opens.clear();
    take(&mut app, &ctx);
    assert_eq!(on_disk(&first), Some((0.0, 5)));
    assert!(moved.lock().unwrap().is_empty() && told(&app, "Kept IMG_0100.cr2") && !told(&app, "Kept IMG_0100.xmp"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// While sidecars are ignored, one changed meanwhile does not take the place of the edit of a raw opened again.
#[test]
fn an_ignored_sidecar_does_not_replace_the_edit_of_a_reopened_raw() {
    let (mut app, ctx, dir, [first, _], _) = one_closed_while_another_develops("newer-ignored");
    app.run("prefs.set", json!({"path": "rawDefaults.ignoreXmpSidecars", "value": true})).unwrap();
    std::fs::write(sidecar_path(&first), own_sidecar(30.0, 5, None)).unwrap();
    app.open_path(&first).unwrap();
    wait_for_opens(&mut app, &ctx, 1);
    take(&mut app, &ctx);
    assert_eq!((shown(&app).exposure, shown(&app).contrast), (1.0, 0.0));
    assert_eq!(on_disk(&first), Some((0.0, 5)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// How a photo can't be reached for a while: its folder is away, or (Windows) another program holds the file.
enum Unreachable {
    Away(std::path::PathBuf, std::path::PathBuf),
    #[cfg(windows)]
    Locked(#[allow(dead_code)] std::fs::File),
}

const UNREACHABLE: &[&str] = if cfg!(windows) { &["away", "locked"] } else { &["away"] };

impl Unreachable {
    fn new(how: &str, dir: &std::path::Path, _path: &str) -> Self {
        #[cfg(windows)]
        if how == "locked" {
            use std::os::windows::fs::OpenOptionsExt;
            return Self::Locked(std::fs::File::options().read(true).share_mode(0).open(_path).unwrap());
        }
        assert_eq!(how, "away");
        let away = dir.with_extension("away");
        let _ = std::fs::remove_dir_all(&away);
        std::fs::rename(dir, &away).unwrap();
        Self::Away(away, dir.to_path_buf())
    }

    fn end(self) {
        if let Self::Away(away, dir) = self {
            std::fs::rename(away, dir).unwrap();
        }
    }
}

/// A writer that keeps what it is asked to write, also where the disk would refuse it.
fn recording_writer(app: &mut PhotocraftApp) -> Written {
    let written: Written = Default::default();
    let sink = written.clone();
    app.services.write = Some(Box::new(move |path: &str, bytes: &[u8]| {
        sink.lock().unwrap().push((path.to_string(), bytes.to_vec()));
        Ok(())
    }));
    written
}

/// A raw with PhotoCraft's own sidecar (exposure 0, rating 2), given exposure 1 and the deletion mark in the dialog.
fn edited_and_marked(tag: &str) -> (Box<PhotocraftApp>, egui::Context, std::path::PathBuf, String, Written) {
    let (mut app, dng, dir, path, written) = raw_with_sidecar(tag, Some(&own_sidecar(0.0, 2, None)));
    let ctx = app.ctx().clone();
    app.open_file(&path, &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": 1.0, "markedForDeletion": true}}})).unwrap().unwrap();
    (app, ctx, dir, path, written)
}

/// The marked photo was removed before Done, its sidecar was not: nothing tells whose sidecar that is.
#[test]
fn done_keeps_the_edit_in_the_dialog_when_the_marked_photo_was_removed() {
    let (mut app, ctx, dir, path, written) = edited_and_marked("removed-before-done");
    let moved = recording_trash(&mut app);
    std::fs::remove_file(&path).unwrap();
    let r = done(&mut app, &ctx).unwrap();
    assert_eq!((r["saved"].clone(), r["notTrashed"].clone()), (json!([]), json!(["IMG_0100.cr2"])), "{r}");
    assert!(written.lock().unwrap().is_empty() && moved.lock().unwrap().is_empty());
    assert_eq!(on_disk(&path), Some((0.0, 2)), "the sidecar is as it was");
    assert!(told(&app, "Settings of IMG_0100.cr2 not saved") && app.ui.status_error, "{}", app.ui.status);
    frame(&mut app);
    assert_eq!((shown(&app).exposure, describe(&app)["photos"][0]["markedForDeletion"].clone()), (1.0, json!(true)), "the dialog is back with it");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn done_again_succeeds_once_the_marked_photo_is_back() {
    for how in UNREACHABLE {
        for marked in [true, false] {
            let (mut app, ctx, dir, path, written) = edited_and_marked(&format!("back-for-done-{how}-{marked}"));
            let moved = recording_trash(&mut app);
            let gone = Unreachable::new(how, &dir, &path);
            done(&mut app, &ctx).unwrap();
            assert!(written.lock().unwrap().is_empty() && moved.lock().unwrap().is_empty(), "{how}");
            frame(&mut app);
            gone.end();
            menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": marked}}})).unwrap().unwrap();
            let r = done(&mut app, &ctx).unwrap();
            frame(&mut app);
            if marked {
                assert_eq!(*moved.lock().unwrap(), [path], "{how}: {r}");
            } else {
                assert_eq!(r["saved"], json!(["IMG_0100.xmp"]), "{how}: {r}");
            }
            assert_eq!(written.lock().unwrap().len(), usize::from(!marked), "{how}");
            assert!(app.raw.is_none() && app.session.documents().is_empty(), "{how}: Done closed it");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// A marked photo nobody edited, removed before Done: there is nothing to keep the dialog open for.
#[test]
fn done_closes_a_removed_photo_without_an_edit() {
    let (mut app, dng, dir, path, written) = raw_with_sidecar("removed-unedited", None);
    let ctx = app.ctx().clone();
    recording_trash(&mut app);
    app.open_file(&path, &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"markedForDeletion": true}}})).unwrap().unwrap();
    std::fs::remove_file(&path).unwrap();
    done(&mut app, &ctx).unwrap();
    frame(&mut app);
    assert!(app.raw.is_none() && app.session.documents().is_empty() && written.lock().unwrap().is_empty());
    assert!(told(&app, "Kept IMG_0100.cr2") && !told(&app, "not saved"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The marked photo can't be reached as the last raw opens. Its edit waits until the photo is opened again.
#[test]
fn a_marked_photo_out_of_reach_as_the_last_raw_opens_gets_its_edit_once_it_is_back() {
    for how in UNREACHABLE {
        for dialog in [true, false] {
            let (mut app, ctx, dir, [first, _], moved) = one_closed_while_another_develops(&format!("back-for-open-{how}-{dialog}"));
            let written = recording_writer(&mut app);
            let gone = Unreachable::new(how, &dir, &first);
            end_develop(&mut app);
            frame(&mut app);
            assert!(written.lock().unwrap().iter().all(|(path, _)| *path != sidecar_path(&first)), "{how}: no sidecar");
            let notices = app.ui.notices.iter().filter(|n| n.title.contains("Settings of IMG_0100.cr2 not saved")).count();
            assert_eq!(notices, 1, "{how}: the person is told, once");
            gone.end();
            frame(&mut app);
            assert!(!moved.lock().unwrap().contains(&first), "{how}: it was said to be kept");
            write_to_disk(&mut app);
            app.run("prefs.set", json!({"path": "rawDefaults.openInCameraRaw", "value": dialog})).unwrap();
            app.open_path(&first).unwrap();
            wait_for_opens(&mut app, &ctx, 0);
            frame(&mut app);
            if dialog {
                assert_eq!((shown(&app).exposure, describe(&app)["photos"][0]["markedForDeletion"].clone()), (1.0, json!(true)), "{how}");
            }
            assert_eq!(on_disk(&first), Some((1.0, 3)), "{how} {dialog}: written now");
            assert!(app.raw_trash.iter().all(|marked| !marked.is_of(&first)), "{how} {dialog}: nothing waits any more");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// Another photo came back in place of the one out of reach: it keeps its own sidecar.
#[test]
fn another_photo_that_comes_back_does_not_get_the_waiting_edit() {
    let (mut app, ctx, dir, [first, _], _) = one_closed_while_another_develops("another-back");
    std::fs::remove_file(&first).unwrap();
    end_develop(&mut app);
    std::fs::copy(dir.join("IMG_0101.cr2"), &first).unwrap();
    std::fs::write(sidecar_path(&first), own_sidecar(30.0, 5, None)).unwrap();
    app.open_path(&first).unwrap();
    wait_for_opens(&mut app, &ctx, 0);
    frame(&mut app);
    assert_eq!((shown(&app).exposure, on_disk(&first)), (0.0, Some((0.0, 5))));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A system that can't tell files apart at all still saves; one that could, and can't now, does not.
#[test]
fn only_a_system_without_file_identity_saves_unidentified() {
    use super::super::trash_after_open::{AtPath, judge};
    let dir = std::env::temp_dir().join(format!("photocraft-judge-{}", std::process::id()));
    std::fs::write(&dir, b"photo").unwrap();
    let file = photocraft_io::FileIdentity::of_path(&dir).unwrap();
    let _ = std::fs::remove_file(&dir);
    let error = |kind: std::io::ErrorKind| Err(std::io::Error::from(kind));
    use std::io::ErrorKind::{NotFound, PermissionDenied, Unsupported};
    assert!(matches!(judge(None, error(Unsupported)), AtPath::Same));
    assert!(matches!(judge(Some(&file), Ok(file.clone())), AtPath::Same));
    assert!(matches!(judge(None, Ok(file.clone())), AtPath::Another));
    for kind in [NotFound, PermissionDenied, Unsupported] {
        assert!(matches!(judge(Some(&file), error(kind)), AtPath::Unknown(_)), "{kind:?}");
    }
    assert!(matches!(judge(None, error(PermissionDenied)), AtPath::Unknown(_)));
}

/// The folder was away already as the person pressed Open: the sidecar that is there again is not a newer edit.
#[test]
fn an_edit_opened_while_the_photo_was_away_is_back_with_the_photo() {
    let (mut app, ctx, dir, path, _) = edited_and_marked("away-at-open");
    write_to_disk(&mut app);
    let moved = recording_trash(&mut app);
    let gone = Unreachable::new("away", &dir, &path);
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    frame(&mut app);
    assert!(told(&app, "Settings of IMG_0100.cr2 not saved"));
    gone.end();
    close_document(&mut app, &path);
    app.open_path(&path).unwrap();
    frame(&mut app);
    assert_eq!((shown(&app).exposure, on_disk(&path)), (1.0, Some((1.0, 2))));
    assert!(moved.lock().unwrap().is_empty() && !told(&app, "Kept IMG_0100.xmp"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The same, but something else saved a newer edit there meanwhile: it stays.
#[test]
fn a_newer_sidecar_that_comes_back_with_the_photo_stays() {
    let (mut app, ctx, dir, path, _) = edited_and_marked("away-newer");
    write_to_disk(&mut app);
    recording_trash(&mut app);
    let gone = Unreachable::new("away", &dir, &path);
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    frame(&mut app);
    gone.end();
    std::fs::write(sidecar_path(&path), own_sidecar(30.0, 5, None)).unwrap();
    close_document(&mut app, &path);
    app.open_path(&path).unwrap();
    frame(&mut app);
    assert_eq!((shown(&app).contrast, on_disk(&path)), (30.0, Some((0.0, 5))));
    assert!(told(&app, "Kept IMG_0100.xmp"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Another program holds the sidecar as a marked photo that stays gets its settings written: they wait too.
#[cfg(windows)]
#[test]
fn an_edit_waits_for_a_sidecar_that_can_not_be_read() {
    let (mut app, ctx, dir, path, _) = edited_and_marked("sidecar-locked");
    write_to_disk(&mut app);
    app.services.trash = Some(Box::new(|_: &str| Err("no trash here".to_string())));
    let held = Unreachable::new("locked", &dir, &sidecar_path(&path));
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    frame(&mut app);
    assert!(told(&app, "Settings of IMG_0100.cr2 not saved"));
    held.end();
    close_document(&mut app, &path);
    app.open_path(&path).unwrap();
    frame(&mut app);
    assert_eq!((shown(&app).exposure, on_disk(&path)), (1.0, Some((1.0, 2))));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The file of a marked photo stays and its edit can't go to a sidecar: Done brings both back in the dialog.
#[test]
fn done_keeps_an_edit_it_could_not_save_beside_a_marked_photo_that_stays() {
    for case in ["unwritable", "another program's sidecar", "replaced"] {
        let (mut app, ctx, dir, path, _) = edited_and_marked(&format!("done-{}", case.replace([' ', '\''], "-")));
        write_to_disk(&mut app);
        app.services.trash = Some(Box::new(|_: &str| Err("a network drive has no trash".to_string())));
        let before = match case {
            "unwritable" => {
                app.services.write = Some(Box::new(|_: &str, _: &[u8]| Err("read-only".to_string())));
                own_sidecar(0.0, 2, None).into_bytes()
            }
            "replaced" => {
                put_another_photo_at(&path);
                std::fs::read(sidecar_path(&path)).unwrap()
            }
            _ => b"<x:xmpmeta xmlns:x='adobe:ns:meta/'/>".to_vec(),
        };
        std::fs::write(sidecar_path(&path), &before).unwrap();
        done(&mut app, &ctx).unwrap();
        assert!(app.ui.status_error, "{case}: {}", app.ui.status);
        frame(&mut app);
        assert_eq!((shown(&app).exposure, describe(&app)["photos"][0]["markedForDeletion"].clone()), (1.0, json!(true)), "{case}");
        assert_eq!(std::fs::read(sidecar_path(&path)).unwrap(), before, "{case}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A long folder path with letters outside ASCII: a marked photo is moved, and one that stays is saved.
#[test]
fn a_long_path_with_other_letters_is_moved_or_saved() {
    for trash in [true, false] {
        let (mut app, dng, dir, _, _) = raw_with_sidecar(&format!("long-{trash}"), None);
        let ctx = app.ctx().clone();
        write_to_disk(&mut app);
        let moved = recording_trash(&mut app);
        if !trash {
            app.services.trash = Some(Box::new(|_: &str| Err("a network drive has no trash".to_string())));
        }
        let folder = (0..5).fold(dir.clone(), |at, n| at.join(format!("Фото 写真 été {n} {}", "x".repeat(50))));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("Снимок 写真.cr2").to_string_lossy().into_owned();
        assert!(path.chars().count() > 300);
        std::fs::write(&path, &dng).unwrap();
        app.open_path(&path).unwrap();
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"exposure": 1.0, "markedForDeletion": true}}})).unwrap().unwrap();
        let r = done(&mut app, &ctx).unwrap();
        assert_eq!(moved.lock().unwrap().len(), usize::from(trash), "{r}");
        assert_eq!(on_disk(&path), (!trash).then_some((1.0, 0)), "{r}");
        assert!(app.session.documents().is_empty(), "{r}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
