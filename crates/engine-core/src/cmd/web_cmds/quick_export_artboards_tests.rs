//! Quick Export of a document with artboards writes one file per artboard (#12902).

use photocraft_doc::{Layer, LayerId};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

/// A 100 x 80 document with two artboards of different sizes, each filled by one square:
/// "Red Board" (40 x 30) and, above it, "Blue Board" (60 x 50 at x = 200).
fn two_boards() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 80})).unwrap();
    square(&mut s, Rect::new(0, 0, 40, 30), [1.0, 0.0, 0.0, 1.0]);
    s.execute("layer.new.artboardFromLayers", json!({"name": "Red Board"})).unwrap();
    square(&mut s, Rect::new(200, 0, 260, 50), [0.0, 0.0, 1.0, 1.0]);
    s.execute("layer.new.artboardFromLayers", json!({"name": "Blue Board"})).unwrap();
    let boards: Vec<(String, Rect)> = s.active().unwrap().doc.artboards().into_iter().map(|b| (b.1.to_string(), b.2.rect)).collect();
    assert_eq!(boards, [("Red Board".into(), Rect::new(0, 0, 40, 30)), ("Blue Board".into(), Rect::new(200, 0, 260, 50))]);
    s
}

/// A new top-level raster layer filled with `rgba` over `r`, made the active layer.
fn square(s: &mut Session, r: Rect, rgba: [f32; 4]) {
    s.edit("square", |doc, active| {
        let fmt = doc.pixel_format();
        let mut layer = Layer::raster(doc.next_layer_name("Layer"), fmt);
        layer.surface_mut().unwrap().fill_rect(r, &photocraft_raster::from_rgba(&fmt, rgba));
        *active = Some(doc.insert_above(None, layer));
        Ok(())
    })
    .unwrap();
}

fn files(r: &Value) -> Vec<String> {
    r["files"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect()
}

fn names(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

/// (width, height, 8-bit RGBA pixels) of the image file at `path`.
fn image(path: &str) -> (u32, u32, Vec<[u8; 4]>) {
    let doc = photocraft_io::import(path, &std::fs::read(path).unwrap()).unwrap().document;
    let px = photocraft_compose::flatten(&doc).px.iter().map(|p| p.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)).collect();
    (doc.size.width, doc.size.height, px)
}

#[test]
fn quick_export_as_png_writes_one_file_per_artboard() {
    let mut s = two_boards();
    let tmp = tempfile::tempdir().unwrap();
    // The save dialog's answer: the folder is kept, the board names replace the file name.
    let path = tmp.path().join("boards.png");
    let r = s.execute("file.export.quickExport", json!({"path": path.to_str().unwrap()})).unwrap();
    assert_eq!(names(tmp.path()), ["Blue Board.png", "Red Board.png"]);
    let files = files(&r);
    assert_eq!(files.len(), 2, "{r}");
    assert!(files[0].ends_with("/Blue Board.png"), "top board first: {files:?}");
    assert_eq!(r["path"], json!(files[0]));
    assert_eq!(r["format"], "png");
    // Each file is its board's size and holds that board only.
    let (w, h, blue) = image(&files[0]);
    assert_eq!((w, h), (60, 50));
    assert!(blue.iter().all(|p| *p == [0, 0, 255, 255]));
    let (w, h, red) = image(&files[1]);
    assert_eq!((w, h), (40, 30));
    assert!(red.iter().all(|p| *p == [255, 0, 0, 255]));
}

#[test]
fn a_dir_and_export_preferences_choose_the_folder_and_format() {
    let mut s = two_boards();
    let tmp = tempfile::tempdir().unwrap();
    s.execute("file.export.exportPreferences", json!({"quickExportFormat": "jpg"})).unwrap();
    let r = s.execute("file.export.quickExport", json!({"dir": tmp.path().to_str().unwrap()})).unwrap();
    assert_eq!(r["format"], "jpg");
    assert_eq!(names(tmp.path()), ["Blue Board.jpg", "Red Board.jpg"]);
    assert_eq!(image(&files(&r)[1]).0, 40);
    // Location: the assets folder next to the saved document (`site-assets`, #13794), without a dialog.
    let saved = tempfile::tempdir().unwrap();
    s.execute("file.export.exportPreferences", json!({"quickExportFormat": "png", "quickExportLocation": "sameFolder"})).unwrap();
    s.active_mut().unwrap().path = Some(saved.path().join("site.psd").to_string_lossy().into_owned());
    s.execute("file.export.quickExport", json!({})).unwrap();
    assert_eq!(names(&saved.path().join("site-assets")), ["Blue Board.png", "Red Board.png"]);
    s.execute("prefs.reset", json!({"path": "export"})).unwrap();
}

#[test]
fn boards_with_the_same_name_get_files_of_their_own() {
    let mut s = two_boards();
    s.edit("rename", |doc, _| {
        let ids: Vec<LayerId> = doc.artboards().into_iter().map(|b| b.0).collect();
        doc.layer_mut(ids[0]).unwrap().name = "Board/1".into();
        doc.layer_mut(ids[1]).unwrap().name = "board/1".into();
        Ok(())
    })
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    s.execute("file.export.quickExport", json!({"dir": tmp.path().to_str().unwrap()})).unwrap();
    // The top board keeps the plain name; the case-insensitive twin below it gets "-2".
    assert_eq!(names(tmp.path()), ["Board_1-2.png", "board_1.png"]);
}

/// A board's file never replaces the document's own file (#6599): a `dir` that would is refused
/// before anything is written, and the assets-folder location (#13794) writes beside it instead.
#[test]
fn a_board_named_like_the_documents_file_is_not_written_over_it_unasked() {
    let mut s = two_boards();
    let tmp = tempfile::tempdir().unwrap();
    let own = tmp.path().join("Red Board.png");
    std::fs::write(&own, b"original").unwrap();
    s.execute("file.export.exportPreferences", json!({"quickExportFormat": "png", "quickExportLocation": "sameFolder"})).unwrap();
    s.active_mut().unwrap().path = Some(own.to_string_lossy().into_owned());
    let e = s.execute("file.export.quickExport", json!({"dir": tmp.path().to_str().unwrap()})).unwrap_err().to_string();
    assert!(e.contains("own file"), "{e}");
    assert_eq!(std::fs::read(&own).unwrap(), b"original");
    assert_eq!(names(tmp.path()), ["Red Board.png"], "nothing written");
    // The assets folder holds the boards' files, so the document's own file is not among them.
    assert!(!crate::web_cmds::quick_export_target_is_own_file(&s));
    s.execute("file.export.quickExport", json!({})).unwrap();
    assert_eq!(std::fs::read(&own).unwrap(), b"original");
    assert_eq!(names(&tmp.path().join("Red Board-assets")), ["Blue Board.png", "Red Board.png"]);
    s.execute("prefs.reset", json!({"path": "export"})).unwrap();
}

#[test]
fn a_document_without_artboards_still_writes_one_file() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 30, "height": 20})).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("flat.png");
    let r = s.execute("file.export.quickExport", json!({"path": path.to_str().unwrap()})).unwrap();
    assert!(r.get("files").is_none());
    assert_eq!(names(tmp.path()), ["flat.png"]);
    assert_eq!(image(path.to_str().unwrap()).0, 30);
    // `dir` names the file after the document.
    let other = tempfile::tempdir().unwrap();
    let r = s.execute("file.export.quickExport", json!({"dir": other.path().to_str().unwrap()})).unwrap();
    assert!(r["path"].as_str().unwrap().ends_with(".png"));
    assert_eq!(names(other.path()).len(), 1);
}

#[test]
fn bad_params_are_errors() {
    let mut s = two_boards();
    let tmp = tempfile::tempdir().unwrap();
    for p in [json!({"dir": 3}), json!({"path": [1]}), json!({"path": tmp.path().join("a.bmp").to_str().unwrap()}), json!({})] {
        assert!(s.execute("file.export.quickExport", p.clone()).is_err(), "{p}");
    }
    assert!(names(tmp.path()).is_empty());
}

/// A board's file never replaces the document's own file, in a chosen folder too: the board
/// names are not names the user typed (#6599). Without artboards, `dir` alone likewise.
#[test]
fn a_chosen_folder_never_gets_the_documents_own_file_replaced() {
    let mut s = two_boards();
    let tmp = tempfile::tempdir().unwrap();
    let own = tmp.path().join("Blue Board.png");
    std::fs::write(&own, b"original").unwrap();
    s.active_mut().unwrap().path = Some(own.to_string_lossy().into_owned());
    assert!(s.execute("file.export.quickExport", json!({"dir": tmp.path().to_str().unwrap()})).is_err());
    assert_eq!(std::fs::read(&own).unwrap(), b"original");
    assert_eq!(names(tmp.path()), ["Blue Board.png"], "nothing written");

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "name": "photo"})).unwrap();
    let own = tmp.path().join("photo.png");
    std::fs::write(&own, b"original").unwrap();
    s.active_mut().unwrap().path = Some(own.to_string_lossy().into_owned());
    let e = s.execute("file.export.quickExport", json!({"dir": tmp.path().to_str().unwrap()})).unwrap_err().to_string();
    assert!(e.contains("own file"), "{e}");
    assert_eq!(std::fs::read(&own).unwrap(), b"original");
}

/// A link planted where a board's file goes is replaced, never written through.
#[cfg(unix)]
#[test]
fn a_planted_link_is_replaced_not_followed() {
    let mut s = two_boards();
    let tmp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let victim = outside.path().join("victim.png");
    std::fs::write(&victim, b"victim").unwrap();
    let link = tmp.path().join("Red Board.png");
    std::os::unix::fs::symlink(&victim, &link).unwrap();
    s.execute("file.export.quickExport", json!({"dir": tmp.path().to_str().unwrap()})).unwrap();
    assert_eq!(std::fs::read(&victim).unwrap(), b"victim");
    assert!(!link.symlink_metadata().unwrap().file_type().is_symlink());
    assert_eq!(image(link.to_str().unwrap()).0, 40);
}

/// A link planted at the file name derived from the document's name (no artboards, `dir` given) is
/// replaced, never written through.
#[cfg(unix)]
#[test]
fn a_planted_link_at_a_derived_name_is_replaced_not_followed() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "name": "photo"})).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let victim = outside.path().join("victim.png");
    std::fs::write(&victim, b"victim").unwrap();
    let link = tmp.path().join("photo.png");
    std::os::unix::fs::symlink(&victim, &link).unwrap();
    s.execute("file.export.quickExport", json!({"dir": tmp.path().to_str().unwrap()})).unwrap();
    assert_eq!(std::fs::read(&victim).unwrap(), b"victim");
    assert!(!link.symlink_metadata().unwrap().file_type().is_symlink());
    assert_eq!(image(link.to_str().unwrap()).0, 8);
}

/// A link at a derived name stays when the export fails: the export is encoded before anything
/// replaces it (here a JPEG wider than the format holds), and a failed write leaves it as it was.
#[cfg(unix)]
#[test]
fn a_failed_export_keeps_a_planted_link() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 70000, "height": 1, "name": "photo"})).unwrap();
    s.execute("file.export.exportPreferences", json!({"quickExportFormat": "jpg"})).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let victim = outside.path().join("victim.jpg");
    std::fs::write(&victim, b"victim").unwrap();
    let link = tmp.path().join("photo.jpg");
    std::os::unix::fs::symlink(&victim, &link).unwrap();
    let r = s.execute("file.export.quickExport", json!({"dir": tmp.path().to_str().unwrap()}));
    s.execute("prefs.reset", json!({"path": "export"})).unwrap();
    assert!(r.is_err(), "a JPEG 70000 px wide can't be written: {r:?}");
    assert!(link.symlink_metadata().unwrap().file_type().is_symlink(), "the link is still there");
    assert_eq!(std::fs::read(&victim).unwrap(), b"victim");
}

/// A link where a WebP board's file goes is replaced, not written through: the WebP writer
/// doesn't follow it either.
#[cfg(unix)]
#[test]
fn a_planted_link_is_replaced_for_webp_too() {
    let mut s = two_boards();
    s.execute("file.export.exportPreferences", json!({"quickExportFormat": "webp"})).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let victim = outside.path().join("victim.webp");
    std::fs::write(&victim, b"victim").unwrap();
    let link = tmp.path().join("Red Board.webp");
    std::os::unix::fs::symlink(&victim, &link).unwrap();
    let r = s.execute("file.export.quickExport", json!({"dir": tmp.path().to_str().unwrap()}));
    s.execute("prefs.reset", json!({"path": "export"})).unwrap();
    r.unwrap();
    assert_eq!(std::fs::read(&victim).unwrap(), b"victim");
    assert!(!link.symlink_metadata().unwrap().file_type().is_symlink());
}

/// The byte total counts every file, WebP included.
#[test]
fn webp_boards_count_in_the_byte_total() {
    let mut s = two_boards();
    let tmp = tempfile::tempdir().unwrap();
    s.execute("file.export.exportPreferences", json!({"quickExportFormat": "webp"})).unwrap();
    let r = s.execute("file.export.quickExport", json!({"dir": tmp.path().to_str().unwrap()})).unwrap();
    let on_disk: u64 = files(&r).iter().map(|f| std::fs::metadata(f).unwrap().len()).sum();
    assert!(on_disk > 0);
    assert_eq!(r["bytes"], json!(on_disk));
    s.execute("prefs.reset", json!({"path": "export"})).unwrap();
}

/// A board name too long for a file name fails the export before any board is written, as
/// Layers to Files does.
#[test]
fn an_over_long_board_name_fails_before_any_file_is_written() {
    let mut s = two_boards();
    s.edit("rename", |doc, _| {
        let id = doc.artboards()[0].0;
        doc.layer_mut(id).unwrap().name = "a".repeat(300);
        Ok(())
    })
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let e = s.execute("file.export.quickExport", json!({"dir": tmp.path().to_str().unwrap()})).unwrap_err().to_string();
    assert!(e.contains("304 bytes") && e.contains("255"), "{e}");
    assert!(names(tmp.path()).is_empty(), "nothing written");
}

/// When a later board can't be written, the error names the files already written.
#[test]
fn a_failed_board_reports_the_files_already_written() {
    let mut s = two_boards();
    let tmp = tempfile::tempdir().unwrap();
    // A folder where the lower board's file goes: the top board is written, the lower one fails.
    std::fs::create_dir(tmp.path().join("Red Board.png")).unwrap();
    let e = s.execute("file.export.quickExport", json!({"dir": tmp.path().to_str().unwrap()})).unwrap_err().to_string();
    assert!(e.contains("Red Board.png"), "{e}");
    assert!(e.contains("already written") && e.contains("/Blue Board.png"), "{e}");
    assert!(tmp.path().join("Blue Board.png").is_file());
}

/// A second export into the same folder replaces the first one's files, with no numbered copies
/// beside them, and leaves other files alone.
#[test]
fn a_second_export_replaces_the_first_ones_files() {
    let mut s = two_boards();
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("Red Board.png"), b"earlier export").unwrap();
    std::fs::write(tmp.path().join("notes.txt"), b"keep").unwrap();
    for _ in 0..2 {
        s.execute("file.export.quickExport", json!({"dir": tmp.path().to_str().unwrap()})).unwrap();
    }
    assert_eq!(names(tmp.path()), ["Blue Board.png", "Red Board.png", "notes.txt"]);
    assert_eq!(image(tmp.path().join("Red Board.png").to_str().unwrap()).0, 40);
    assert_eq!(std::fs::read(tmp.path().join("notes.txt")).unwrap(), b"keep");
}
