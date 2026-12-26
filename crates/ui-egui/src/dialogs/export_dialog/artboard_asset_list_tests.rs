//! #18695: File > Export As on a document with several artboards lists the boards, each with a tick
//! box, its name and its own size, and writes each ticked board as a file of its own at its own size
//! and proportions, instead of one picture of all of them together. The preview shows the first
//! ticked board at its own proportions.

use super::*;

use craft::ui::patterns::form_dialogs::ScaleSize;
use egui_kittest::Harness;
use photocraft_engine::actions_cmds::ActionsExt;
use std::{cell::RefCell, rc::Rc};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// What the mocked exporter was asked to encode, as (path, width, height), in order.
type Sent = Rc<RefCell<Vec<(String, u32, u32)>>>;

/// A transparent 400 x 300 document holding a wide board `Banner` (200 x 50, at the top left) and,
/// above it in the Layers panel, a tall board `Poster` (60 x 120). Returns the app, what its
/// exporter is asked to encode, and the board ids, top row first.
fn two_boards() -> (Box<PhotocraftApp>, Sent, [LayerId; 2]) {
    two_boards_failing(|_| false)
}

/// As [`two_boards`], with an exporter that refuses every path `fails` picks.
fn two_boards_failing(fails: fn(&str) -> bool) -> (Box<PhotocraftApp>, Sent, [LayerId; 2]) {
    let sent: Sent = Rc::default();
    let log = sent.clone();
    let services = crate::Services {
        export: Some(Box::new(move |doc, path, _| {
            if fails(path) {
                return Err("refused".into());
            }
            log.borrow_mut().push((path.to_string(), doc.size.width, doc.size.height));
            Ok((Vec::new(), Vec::new()))
        })),
        write: Some(Box::new(|_, _| Ok(()))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    let banner = add_board(&mut app, [0, 0, 200, 50], "Banner");
    let poster = add_board(&mut app, [250, 0, 60, 120], "Poster");
    (app, sent, [poster, banner])
}

/// A white board at `rect` named `name`, above the others in the Layers panel.
fn add_board(app: &mut PhotocraftApp, rect: [i32; 4], name: &str) -> LayerId {
    let id = app.run("layer.new.artboard", json!({"rect": rect, "background": "white"})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.setProps", json!({"layer": id, "name": name})).unwrap();
    LayerId(id)
}

/// A folder of the test's own and a path in it: several boards are written into the folder, and a
/// link at a target is removed first, so no test writes or removes anything at a fixed path.
fn out_dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn folder(dir: &tempfile::TempDir) -> String {
    dir.path().to_string_lossy().into_owned()
}

fn path_in(dir: &tempfile::TempDir, name: &str) -> String {
    dir.path().join(name).to_string_lossy().into_owned()
}

/// Sets the path and presses Export through the host, then runs frames, leaving the status as the export left it.
fn try_export_to_path(h: &mut AppHarness, id: DialogId, path: &str) {
    set(h, id, "path", json!(path));
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).expect("Export is enabled");
    h.run_steps(3);
}

fn harness(app: Box<PhotocraftApp>) -> AppHarness {
    let mut h = Harness::builder()
        .with_size(egui::vec2(1000.0, 760.0))
        .with_step_dt(1.0 / 60.0)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(2);
    h
}

fn open_and_settle(h: &mut AppHarness) -> DialogId {
    let id = open(h.state_mut()).unwrap();
    h.run_steps(3);
    id
}

fn set(h: &mut AppHarness, id: DialogId, field: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, value).unwrap();
}

/// Sets the path and presses Export through the host, then runs frames.
fn export_to_path(h: &mut AppHarness, id: DialogId, path: &str) {
    try_export_to_path(h, id, path);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
}

fn exported(sent: &Sent) -> Vec<(String, u32, u32)> {
    sent.borrow().clone()
}

#[test]
fn every_board_is_listed_by_name_at_its_own_size_and_ticked() {
    let (app, _sent, [poster, banner]) = two_boards();
    let mut h = harness(app);
    open_and_settle(&mut h);
    let dialog = h.state().framework.dialogs.get::<HostedExportAs>().expect("Export As is open");
    let listed: Vec<(String, String, PixelSize, bool)> =
        dialog.asset_list().iter().map(|asset| (asset.id.clone(), asset.name.clone(), asset.size, asset.export)).collect();
    assert_eq!(
        listed,
        vec![
            (poster.0.to_string(), "Poster".to_string(), PixelSize::new(60, 120), true),
            (banner.0.to_string(), "Banner".to_string(), PixelSize::new(200, 50), true),
        ],
        "Layers panel order, top row first, each board at its own size"
    );
}

#[test]
fn each_ticked_board_is_its_own_file_at_its_own_size() {
    let (app, sent, _) = two_boards();
    let mut h = harness(app);
    let id = open_and_settle(&mut h);
    sent.borrow_mut().clear();
    let dir = out_dir();
    export_to_path(&mut h, id, &folder(&dir));
    let files = exported(&sent);
    assert_eq!(
        files,
        vec![(path_in(&dir, "Poster.png"), 60, 120), (path_in(&dir, "Banner.png"), 200, 50)],
        "one file per board in the folder, named after the board, neither squeezed into the other's shape"
    );
}

#[test]
fn an_unticked_board_is_not_written() {
    let (app, sent, [_poster, banner]) = two_boards();
    let mut h = harness(app);
    let id = open_and_settle(&mut h);
    set(&mut h, id, "assets", json!([banner.0.to_string()]));
    sent.borrow_mut().clear();
    let dir = out_dir();
    export_to_path(&mut h, id, &path_in(&dir, "banner.png"));
    assert_eq!(exported(&sent), vec![(path_in(&dir, "banner.png"), 200, 50)], "only the ticked board, at the chosen file");
}

#[test]
fn a_pixel_size_scales_each_board_by_the_same_factor() {
    let (app, sent, _) = two_boards();
    let mut h = harness(app);
    let id = open_and_settle(&mut h);
    let source = h.state().export_open.as_ref().unwrap().source;
    set(&mut h, id, "size", json!({"Pixels": {"width": source.width / 2, "height": source.height / 2}}));
    sent.borrow_mut().clear();
    let dir = out_dir();
    export_to_path(&mut h, id, &folder(&dir));
    let sizes: Vec<(u32, u32)> = exported(&sent).into_iter().map(|(_, w, h)| (w, h)).collect();
    assert_eq!(sizes, vec![(30, 60), (100, 25)], "half of each board, each keeping its own proportions");
}

#[test]
fn the_preview_shows_the_first_ticked_board_at_its_own_proportions() {
    let (app, _sent, [_poster, banner]) = two_boards();
    let mut h = harness(app);
    let id = open_and_settle(&mut h);
    let preview_of = |h: &AppHarness| {
        let app = h.state();
        let open = app.export_open.as_ref().unwrap();
        let options = app.framework.dialogs.get::<HostedExportAs>().unwrap().options().clone();
        let work = start_preview(app, open, PreviewRequest::new(1, options)).expect("a preview to make");
        (work.settings["__area"].clone(), work.settings["width"].as_u64(), work.settings["height"].as_u64())
    };
    let (area, w, h_px) = preview_of(&h);
    assert_eq!(area, json!([250, 0, 60, 120]), "the top board");
    assert!(h_px > w, "tall as the board, not square: {w:?} x {h_px:?}");
    set(&mut h, id, "assets", json!([banner.0.to_string()]));
    h.run_steps(2);
    let (area, w, h_px) = preview_of(&h);
    assert_eq!(area, json!([0, 0, 200, 50]), "the board left ticked");
    assert!(w > h_px, "wide as the board: {w:?} x {h_px:?}");
    let ticked = &h.state().export_open.as_ref().unwrap().last.as_ref().expect("a preview was asked for").4;
    assert_eq!(ticked, &vec![banner.0.to_string()], "ticking asked for a new preview");
}

/// Guard: a document with one board has no list; the board is the whole export already (#15291).
#[test]
fn a_document_with_one_board_lists_none() {
    let (mut app, _sent, [poster, _]) = two_boards();
    app.run("layer.delete", json!({"layer": poster.0})).unwrap();
    let mut h = harness(app);
    open_and_settle(&mut h);
    assert!(h.state().framework.dialogs.get::<HostedExportAs>().unwrap().asset_list().is_empty());
}

/// Guard: a board wholly off the canvas (after Canvas Size cut it away) is not listed, and one board
/// left on the canvas is the whole export already, so there is no list.
#[test]
fn a_board_wholly_off_the_canvas_does_not_count_toward_the_list() {
    let (mut app, _sent, _) = two_boards();
    app.run("image.canvasSize", json!({"width": 220, "height": 300, "anchor": "topLeft"})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.size.width, 220, "the canvas no longer reaches the poster");
    let mut h = harness(app);
    open_and_settle(&mut h);
    assert!(h.state().framework.dialogs.get::<HostedExportAs>().unwrap().asset_list().is_empty(), "only the banner is on the canvas");
}

/// A board name longer than a file name may be is cut, so the folder export writes every board; two names that only
/// differ past the cut are still told apart by the numbering.
#[test]
fn long_board_names_are_cut_to_a_file_name_and_still_numbered_apart() {
    let (mut app, sent, [poster, banner]) = two_boards();
    let long = "\u{754c}".repeat(90);
    app.run("layer.setProps", json!({"layer": poster.0, "name": format!("{long}1")})).unwrap();
    app.run("layer.setProps", json!({"layer": banner.0, "name": format!("{long}2")})).unwrap();
    let mut h = harness(app);
    let id = open_and_settle(&mut h);
    sent.borrow_mut().clear();
    let dir = out_dir();
    export_to_path(&mut h, id, &folder(&dir));
    let names: Vec<String> =
        exported(&sent).into_iter().map(|(path, _, _)| std::path::Path::new(&path).file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names.len(), 2, "both boards written: {names:?}");
    assert!(names.iter().all(|name| name.len() <= MAX_GENERATED_EXPORT_NAME_BYTES), "each name fits: {names:?}");
    assert_ne!(names[0].to_lowercase(), names[1].to_lowercase(), "two files, not one written twice");
    assert!(names.iter().all(|name| name.starts_with("\u{754c}") && name.ends_with(".png")), "{names:?}");
}

/// A board that fails after another was written says so: the status names the failure and that one file was
/// written before it.
#[test]
fn a_failure_partway_says_how_many_files_were_written() {
    let (app, sent, _) = two_boards_failing(|path| path.ends_with("Banner.png"));
    let mut h = harness(app);
    let id = open_and_settle(&mut h);
    sent.borrow_mut().clear();
    let dir = out_dir();
    try_export_to_path(&mut h, id, &folder(&dir));
    assert_eq!(exported(&sent), vec![(path_in(&dir, "Poster.png"), 60, 120)], "the poster above it was written");
    let status = h.state().ui.status.clone();
    assert!(h.state().ui.status_error, "{status}");
    assert!(status.contains("refused") && status.contains('1'), "the failure and the one file written: {status}");
}

/// An Export As of ticked boards is recorded in an action, one step per file naming its board, and played back
/// without the dialog: each board written again at its file and size (#7207).
#[test]
fn ticked_boards_are_recorded_and_replayed() {
    let (mut app, sent, _) = two_boards();
    app.run("actions.record", json!({})).unwrap();
    let mut h = harness(app);
    let id = open_and_settle(&mut h);
    sent.borrow_mut().clear();
    let dir = out_dir();
    export_to_path(&mut h, id, &folder(&dir));
    let written = exported(&sent);
    let app = h.state_mut();
    app.run("actions.stop", json!({})).unwrap();
    let steps = app.session.actions().list.actions()[0].steps.clone();
    let recorded: Vec<(String, Value, Value)> = steps
        .iter()
        .filter(|step| step.command == COMMAND)
        .map(|step| (step.params["path"].as_str().unwrap_or_default().to_string(), step.params["artboard"].clone(), step.params["width"].clone()))
        .collect();
    assert_eq!(
        recorded,
        vec![(path_in(&dir, "Poster.png"), json!("Poster"), json!(60)), (path_in(&dir, "Banner.png"), json!("Banner"), json!(200))],
        "one step per file, each naming its board"
    );
    sent.borrow_mut().clear();
    let played = app.run("actions.play", json!({"action": 0})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(exported(&sent), written, "playback writes the same files at the same sizes");
}

/// Guard: a recorded step naming an artboard the played document has not is an error, not the union.
#[test]
fn a_replayed_step_for_a_missing_board_is_an_error() {
    let (mut app, sent, _) = two_boards();
    let dir = out_dir();
    let err = replay(app.as_mut(), &json!({"path": path_in(&dir, "x.png"), "format": "png", "artboard": "Flyer"})).unwrap_err();
    assert!(err.contains("Flyer"), "{err}");
    assert!(exported(&sent).is_empty(), "nothing written");
    replay(app.as_mut(), &json!({"path": path_in(&dir, "x.png"), "format": "png", "artboard": "Banner"})).unwrap();
    assert_eq!(exported(&sent), vec![(path_in(&dir, "x.png"), 200, 50)], "the named board, at its own size");
}

/// Two boards of one name are recorded apart: the lower one's step says how many boards of that name are above it, and
/// playback writes each board again into its own file at its own size, not the upper board twice.
#[test]
fn boards_that_share_a_name_are_replayed_as_themselves() {
    let (mut app, sent, [poster, banner]) = two_boards();
    for id in [poster, banner] {
        app.run("layer.setProps", json!({"layer": id.0, "name": "Same"})).unwrap();
    }
    app.run("actions.record", json!({})).unwrap();
    let mut h = harness(app);
    let id = open_and_settle(&mut h);
    sent.borrow_mut().clear();
    let dir = out_dir();
    export_to_path(&mut h, id, &folder(&dir));
    let written = exported(&sent);
    assert_eq!(written, vec![(path_in(&dir, "Same.png"), 60, 120), (path_in(&dir, "Same-1.png"), 200, 50)], "each board its own file");
    let app = h.state_mut();
    app.run("actions.stop", json!({})).unwrap();
    let steps = app.session.actions().list.actions()[0].steps.clone();
    let indexes: Vec<Value> = steps.iter().filter(|step| step.command == COMMAND).map(|step| step.params["artboardIndex"].clone()).collect();
    assert_eq!(indexes, vec![Value::Null, json!(1)], "the lower board's step says one board of its name is above it");
    sent.borrow_mut().clear();
    let played = app.run("actions.play", json!({"action": 0})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(exported(&sent), written, "playback writes each board into its own file at its own size");
}

/// Guard: a recorded `artboardIndex` past the boards of that name is an error, and one that is not a whole number too.
#[test]
fn a_replayed_step_for_a_missing_occurrence_is_an_error() {
    let (mut app, sent, _) = two_boards();
    let dir = out_dir();
    let step = |index: Value| json!({"path": path_in(&dir, "x.png"), "format": "png", "artboard": "Banner", "artboardIndex": index});
    assert!(replay(app.as_mut(), &step(json!(1))).unwrap_err().contains("Banner"));
    assert!(replay(app.as_mut(), &step(json!(-1))).unwrap_err().contains("artboardIndex"));
    assert!(exported(&sent).is_empty(), "nothing written");
    replay(app.as_mut(), &step(json!(0))).unwrap();
    assert_eq!(exported(&sent), vec![(path_in(&dir, "x.png"), 200, 50)], "the topmost board of that name");
}

/// A Scale All suffix so long that no part of a board's name fits beside it is refused before any file is written,
/// instead of a name past the file name limit failing after earlier files were written.
#[test]
fn a_suffix_too_long_for_a_file_name_is_refused_before_writing() {
    let (app, sent, _) = two_boards();
    let mut h = harness(app);
    let id = open_and_settle(&mut h);
    let long = "\u{1F600}".repeat(ScaleRow::MAX_SUFFIX);
    let rows = vec![ScaleRow::new(ScaleSize::X1, ""), ScaleRow::new(ScaleSize::X2, long.as_str())];
    set(&mut h, id, "scale_all", serde_json::to_value(rows).unwrap());
    h.run_steps(3);
    sent.borrow_mut().clear();
    let dir = out_dir();
    try_export_to_path(&mut h, id, &folder(&dir));
    let status = h.state().ui.status.clone();
    assert!(h.state().ui.status_error, "{status}");
    assert!(status.contains("too long"), "{status}");
    assert!(exported(&sent).is_empty(), "nothing written: {:?}", exported(&sent));
}

/// A board name that only turns into a Windows device name when it is cut (`CON`, spaces, then a character past the
/// cut) is escaped after the cut, and still fits.
#[test]
fn a_board_name_cut_to_a_device_name_is_escaped() {
    let name = format!("CON{}x", " ".repeat(193));
    let reserve = ".png".len();
    let stems = asset_file_stems(std::iter::once(name.as_str()), reserve);
    let file = format!("{}.png", stems[0]);
    assert!(file.len() <= MAX_GENERATED_EXPORT_NAME_BYTES, "{} bytes", file.len());
    assert!(file.starts_with("CON") && !file.contains('x'), "the name was cut: {file:?}");
    assert_eq!(photocraft_engine::file_cmds::portable_device_name(file.clone()), file, "not a device name: {file:?}");
}

/// A Scale All suffix that completes a Windows device name (board `N`, suffix `UL`) is escaped in the whole file
/// name, as a board named `NUL` is, so the file is usable on Windows.
#[test]
fn a_suffix_that_completes_a_device_name_is_escaped() {
    let (mut app, sent, _) = two_boards();
    add_board(&mut app, [0, 100, 40, 40], "N");
    let mut h = harness(app);
    let id = open_and_settle(&mut h);
    let rows = vec![ScaleRow::new(ScaleSize::X1, ""), ScaleRow::new(ScaleSize::X2, "UL")];
    set(&mut h, id, "scale_all", serde_json::to_value(rows).unwrap());
    h.run_steps(3);
    sent.borrow_mut().clear();
    let dir = out_dir();
    export_to_path(&mut h, id, &folder(&dir));
    let names: Vec<String> = exported(&sent).iter().map(|(path, ..)| crate::file_open::display_name(path)).collect();
    assert_eq!(names.len(), 6, "three boards at two sizes: {names:?}");
    assert!(names.iter().any(|name| name.starts_with("NUL")), "the board and suffix under test: {names:?}");
    for name in &names {
        assert_eq!(&photocraft_engine::file_cmds::portable_device_name(name.clone()), name, "a device name: {names:?}");
    }
}

/// Files generated into a chosen folder are published as that folder's entries, by the writer that replaces a link
/// instead of writing through it; the one file of a single ticked board goes to the path the user picked, by the
/// ordinary writer.
#[test]
fn files_in_a_chosen_folder_are_published_as_its_entries() {
    let (mut app, _, [poster, _]) = two_boards();
    let written: Rc<RefCell<Vec<(&'static str, String)>>> = Rc::default();
    let (picked, entries) = (written.clone(), written.clone());
    app.services.write = Some(Box::new(move |path, _| {
        picked.borrow_mut().push(("picked path", path.to_string()));
        Ok(())
    }));
    app.services.write_entry = Some(Box::new(move |path, _| {
        entries.borrow_mut().push(("folder entry", path.to_string()));
        Ok(())
    }));
    let mut h = harness(app);
    let id = open_and_settle(&mut h);
    let dir = out_dir();
    export_to_path(&mut h, id, &folder(&dir));
    assert_eq!(*written.borrow(), vec![("folder entry", path_in(&dir, "Poster.png")), ("folder entry", path_in(&dir, "Banner.png"))]);

    written.borrow_mut().clear();
    let id = open_and_settle(&mut h);
    set(&mut h, id, "assets", json!([poster.0.to_string()]));
    h.run_steps(3);
    export_to_path(&mut h, id, &path_in(&dir, "one.png"));
    assert_eq!(*written.borrow(), vec![("picked path", path_in(&dir, "one.png"))]);
}

/// A link where a board's file goes is still there when the board can't be encoded: it is replaced when the file is
/// published, not before, so a failed export removes nothing.
#[cfg(unix)]
#[test]
fn a_link_at_a_board_file_outlives_a_failed_export_and_not_a_written_one() {
    let (mut app, _, _) = two_boards_failing(|path| path.ends_with("Poster.png"));
    let published: Rc<RefCell<Vec<String>>> = Rc::default();
    let log = published.clone();
    app.services.write = Some(Box::new(move |path, _| {
        log.borrow_mut().push(path.to_string());
        Ok(())
    }));
    let mut h = harness(app);
    let id = open_and_settle(&mut h);
    let dir = out_dir();
    let (poster, banner) = (dir.path().join("Poster.png"), dir.path().join("Banner.png"));
    for link in [&poster, &banner] {
        std::os::unix::fs::symlink(dir.path().join("elsewhere"), link).unwrap();
    }
    try_export_to_path(&mut h, id, &folder(&dir));
    assert!(h.state().ui.status_error, "{}", h.state().ui.status);
    assert!(poster.symlink_metadata().is_ok(), "the link of the board that was not encoded is left alone");

    let id = open_and_settle(&mut h);
    let banner_id = h.state().session.active().unwrap().doc.artboards().into_iter().find(|(_, name, _)| *name == "Banner").unwrap().0;
    set(&mut h, id, "assets", json!([banner_id.0.to_string()]));
    set(&mut h, id, "scale_all", serde_json::to_value(vec![ScaleRow::new(ScaleSize::X1, ""), ScaleRow::new(ScaleSize::X2, "@2x")]).unwrap());
    h.run_steps(3);
    export_to_path(&mut h, id, &folder(&dir));
    assert!(banner.symlink_metadata().is_err(), "a written board's file is not written through the link");
    assert!(published.borrow().iter().any(|path| path.ends_with("Banner.png")), "the board's file is written once its link is gone: {:?}", published.borrow());
}

/// The step of a file generated into a chosen folder is played back as that folder's entry, by the writer that
/// replaces a link; the step of the one file at a picked path, and a step recorded before this, by the ordinary one.
#[test]
fn a_folder_file_is_replayed_as_its_folders_entry() {
    let (mut app, _, [poster, _]) = two_boards();
    let written: Rc<RefCell<Vec<(&'static str, String)>>> = Rc::default();
    let (picked, entries) = (written.clone(), written.clone());
    app.services.write = Some(Box::new(move |path, _| {
        picked.borrow_mut().push(("picked path", path.to_string()));
        Ok(())
    }));
    app.services.write_entry = Some(Box::new(move |path, _| {
        entries.borrow_mut().push(("folder entry", path.to_string()));
        Ok(())
    }));
    app.run("actions.record", json!({})).unwrap();
    let mut h = harness(app);
    let dir = out_dir();
    let id = open_and_settle(&mut h);
    export_to_path(&mut h, id, &folder(&dir));
    let id = open_and_settle(&mut h);
    set(&mut h, id, "assets", json!([poster.0.to_string()]));
    h.run_steps(3);
    export_to_path(&mut h, id, &path_in(&dir, "one.png"));
    let recorded = written.borrow().clone();
    assert!(recorded.iter().any(|(how, _)| *how == "folder entry") && recorded.iter().any(|(how, _)| *how == "picked path"), "{recorded:?}");

    let app = h.state_mut();
    app.run("actions.stop", json!({})).unwrap();
    written.borrow_mut().clear();
    let played = app.run("actions.play", json!({"action": 0})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(*written.borrow(), recorded, "each file is published on playback as it was when recorded");

    written.borrow_mut().clear();
    replay(app, &json!({"path": path_in(&dir, "old.png"), "format": "png", "artboard": "Banner"})).unwrap();
    assert_eq!(*written.borrow(), vec![("picked path", path_in(&dir, "old.png"))], "a step without the mark");
}
