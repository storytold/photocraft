//! The filmstrip raws that keep their default develop: a bounded few, whatever the filmstrip holds, and a raw that let
//! its develop go shows and opens as if it had kept it.

use std::path::PathBuf;

use serde_json::json;

use super::resident::{DEVELOPED, developed, released};
use super::sync_tests::{kept, shown, ui};
use super::tests::{open_read, raw_app};
use super::{CameraRaw, PhotocraftApp, filmstrip};

/// A second raw of the size of [`raw_app`]'s, darker.
fn darker_dng() -> Vec<u8> {
    use photocraft_raw::testgen::{DngSpec, mosaic, scene};
    let (w, h) = (48, 32);
    let dim: Vec<[f32; 3]> = scene(w, h).iter().map(|p| p.map(|v| v * 0.4)).collect();
    let mut spec = DngSpec::cfa(w, h, mosaic(&dim, w, [0, 1, 1, 2], 0, 30000));
    spec.as_shot_neutral = Some([0.5, 1.0, 0.7]);
    spec.build()
}

/// Raw files in a folder of their own, removed with this.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Folder {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("photocraft-resident-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> String {
        let path = self.0.join(name).to_string_lossy().into_owned();
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

/// `count` raws opened from files, the last one the darker raw; the dialog is not shown yet. They are DNG data named
/// `.nef`, as a `.dng` gets no sidecar here.
fn queued(tag: &str, count: usize) -> (Box<PhotocraftApp>, egui::Context, Folder, Vec<String>) {
    queued_after(tag, count, |_| {})
}

/// [`queued`], in an app that `prepare` set up before any raw opened.
fn queued_after(tag: &str, count: usize, prepare: impl Fn(&mut PhotocraftApp)) -> (Box<PhotocraftApp>, egui::Context, Folder, Vec<String>) {
    queued_beside(tag, count, prepare, &[])
}

/// [`queued_after`], the raws at `sidecars` each beside a sidecar that was there before: Contrast +10.
fn queued_beside(
    tag: &str,
    count: usize,
    prepare: impl Fn(&mut PhotocraftApp),
    sidecars: &[usize],
) -> (Box<PhotocraftApp>, egui::Context, Folder, Vec<String>) {
    let (mut app, dng) = raw_app();
    prepare(&mut app);
    // The desktop app's writer: Open saves the sidecars of edited raws.
    app.services.write_new =
        Some(Box::new(|path: &str, bytes: &[u8]| photocraft_format::atomic_write(std::path::Path::new(path), bytes).map_err(|e| e.to_string())));
    let ctx = app.ctx().clone();
    let folder = Folder::new(tag);
    let dark = darker_dng();
    let mut paths = Vec::new();
    for i in 0..count {
        let bytes = if i + 1 == count { &dark } else { &dng };
        if sidecars.contains(&i) {
            let settings = cr!(contrast: 10.0);
            let sidecar = photocraft_io::camera_raw_xmp::save_sidecar(&settings, None, &Default::default());
            folder.write(&format!("IMG_{i:04}.xmp"), sidecar.as_bytes());
        }
        let path = folder.write(&format!("IMG_{i:04}.nef"), bytes);
        open_read(&mut app, &path, bytes);
        paths.push(path);
    }
    assert_eq!(app.raw_shelf.len(), count, "every raw waits in the filmstrip");
    (app, ctx, folder, paths)
}

/// Every pixel of the document opened from `path`.
fn pixels(app: &PhotocraftApp, path: &str) -> Vec<[f32; 4]> {
    let st = app.session.documents().iter().find(|st| st.path.as_deref() == Some(path)).expect("the document is open");
    let surface = st.doc.layers.iter().find_map(|l| l.surface()).expect("a pixel layer");
    (0..32).flat_map(|y| (0..48).map(move |x| (x, y))).map(|(x, y)| surface.rgba(x, y)).collect()
}

/// The darker raw as a plain open develops it, alone in a dialog.
fn dark_alone(tag: &str) -> (Box<PhotocraftApp>, egui::Context, Folder, String) {
    dark_alone_after(tag, |_| {})
}

/// [`dark_alone`], in an app that `prepare` set up before the raw opened.
fn dark_alone_after(tag: &str, prepare: impl Fn(&mut PhotocraftApp)) -> (Box<PhotocraftApp>, egui::Context, Folder, String) {
    let (mut app, _) = raw_app();
    prepare(&mut app);
    let ctx = app.ctx().clone();
    let folder = Folder::new(tag);
    let path = folder.write("IMG_dark.nef", &darker_dng());
    open_read(&mut app, &path, &darker_dng());
    (app, ctx, folder, path)
}

#[test]
fn the_raws_kept_developed_are_bounded_whatever_the_filmstrip_holds() {
    for count in [2, DEVELOPED, 9, 40] {
        let (mut app, ctx, _folder, paths) = queued(&format!("bound{count}"), count);
        let bound = count.min(DEVELOPED);
        assert_eq!(app.session.documents().len(), count, "each raw has its document");
        // The raw that joined last still has its pixels: it lets go when the dialog shows.
        assert_eq!(developed(&app), count.min(DEVELOPED + 1), "{count} raws loaded");
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        assert_eq!(developed(&app), bound, "{count} raws, the first shown");
        for place in [count - 1, count / 2, 1, count - 1, 0] {
            ui(&mut app, &ctx, json!({"set": {"show": place}})).unwrap();
            assert_eq!(developed(&app), bound, "{count} raws, raw {place} shown");
            let document = app.raw.as_ref().and_then(|s| s.raw_open.as_ref()).map(|raw| raw.document).unwrap();
            assert_eq!(app.session.documents().iter().find(|st| st.doc.id == document).and_then(|st| st.path.clone()).as_ref(), Some(&paths[place]));
            assert!(!released(&app, document), "the shown raw holds its develop");
        }
        // An edit that reaches every raw develops none of them.
        ui(&mut app, &ctx, json!({"set": {"select": (1..count).collect::<Vec<_>>()}})).unwrap();
        ui(&mut app, &ctx, json!({"set": {"contrast": 25.0}})).unwrap();
        assert_eq!(developed(&app), bound, "{count} raws, all edited");
        assert_eq!(app.raw_shelf.iter().filter(|held| held.thumbnail().is_some()).count(), count, "every raw keeps its thumbnail");
        ui(&mut app, &ctx, json!({"cancel": true})).unwrap();
        assert!(app.session.documents().is_empty() && app.raw_shelf.is_empty(), "Cancel closes every raw");
    }
}

#[test]
fn a_raw_shown_after_letting_go_has_the_pixels_its_open_developed() {
    let (alone, _, _alone_folder, alone_path) = dark_alone("shown-alone");
    let as_opened = pixels(&alone, &alone_path);
    assert!(as_opened.iter().any(|p| p[0] > 0.0), "the open developed pixels");

    let (mut app, ctx, _folder, paths) = queued("shown", 8);
    let last = app.raw_shelf[7].raw.document;
    assert!(!released(&app, last) && released(&app, app.raw_shelf[6].raw.document), "the raw that joined last waits for the dialog");
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    assert!(released(&app, last), "the eighth raw let its develop go");
    assert!(pixels(&app, &paths[7]).iter().all(|p| *p == [0.0; 4]), "and holds no pixels");
    let st = app.session.tracked(last).unwrap();
    assert!(!st.is_dirty(), "letting go does not modify the document");
    assert_eq!((st.doc.size.width, st.doc.size.height), (48, 32), "it keeps its size");

    ui(&mut app, &ctx, json!({"set": {"show": 7}})).unwrap();
    assert!(!released(&app, last));
    assert_eq!(pixels(&app, &paths[7]), as_opened, "shown again, it is developed as its open developed it");
    let st = app.session.tracked(last).unwrap();
    assert!(!st.is_dirty(), "developing again does not modify the document");
    assert!(st.snapshots().iter().all(|snapshot| std::sync::Arc::ptr_eq(&snapshot.doc, st.doc())), "its opening snapshot has the pixels too");
    assert_eq!(pixels(&app, &paths[0]), pixels(&app, &paths[1]), "the raws shown before keep theirs");
}

#[test]
fn open_develops_a_raw_never_shown_as_one_that_kept_its_pixels() {
    for contrast in [None, Some(25.0)] {
        // Two raws: both keep their develop.
        let (mut few, few_ctx, _few_folder, few_paths) = queued("open-few", 2);
        filmstrip::open_held(&mut few, &few_ctx, 0).unwrap();
        // Nine raws: the last one let its develop go.
        let (mut many, many_ctx, _many_folder, many_paths) = queued("open-many", 9);
        filmstrip::open_held(&mut many, &many_ctx, 0).unwrap();
        assert!(released(&many, many.raw_shelf[8].raw.document));
        for (app, ctx, place) in [(&mut few, &few_ctx, 1), (&mut many, &many_ctx, 8)] {
            ui(app, ctx, json!({"set": {"select": [place]}})).unwrap();
            if let Some(contrast) = contrast {
                ui(app, ctx, json!({"set": {"contrast": contrast}})).unwrap();
            }
            let reply = ui(app, ctx, json!({"commit": true})).unwrap();
            assert_eq!(reply["opened"].as_array().map(Vec::len), Some(2), "{reply}");
            assert_eq!(app.session.documents().len(), 2, "exactly the selected raws are open");
            assert!(app.session.documents().iter().all(|st| !st.is_dirty()), "and unmodified");
            assert!(app.raw.is_none() && app.raw_shelf.is_empty(), "the dialog closed");
        }
        let (kept, let_go) = (pixels(&few, &few_paths[1]), pixels(&many, &many_paths[8]));
        assert!(kept.iter().any(|p| p[0] > 0.0));
        assert_eq!(let_go, kept, "contrast {contrast:?}: the same photograph opens");
        assert_eq!(pixels(&many, &many_paths[0]), pixels(&few, &few_paths[0]), "contrast {contrast:?}: and the shown one");
    }
}

#[test]
fn auto_gives_a_raw_that_let_go_what_it_gives_one_that_kept_its_pixels() {
    let (mut alone, alone_ctx, _alone_folder, _) = dark_alone("auto-alone");
    alone.run("prefs.set", json!({"path": "rawDefaults.applyAutoTone", "value": true})).unwrap();
    filmstrip::open_held(&mut alone, &alone_ctx, 0).unwrap();
    let auto = shown(&alone);
    assert!(!auto.is_identity(), "Auto changes the darker raw");

    let (mut app, ctx, _folder, _) = queued("auto", 8);
    // Turned on after the raws let go: what Auto gives them was asked while they had their pixels.
    app.run("prefs.set", json!({"path": "rawDefaults.applyAutoTone", "value": true})).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    let held = &app.raw_shelf[7];
    assert!(released(&app, held.raw.document));
    assert_eq!(filmstrip::default_settings(&app, &held.raw), auto, "asked without showing it");
    ui(&mut app, &ctx, json!({"set": {"show": 7}})).unwrap();
    assert_eq!(shown(&app), auto, "and shown");
}

#[test]
fn a_raw_changed_since_its_open_keeps_its_pixels() {
    let (mut app, ctx, _folder, paths) = queued("changed", 6);
    let last = app.raw_shelf[5].raw.document;
    // What a script event bound to Open Document may have done by the time the dialog shows.
    app.session.document_mut(last).unwrap().revision += 1;
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    assert!(!released(&app, last), "a modified document is left as it is");
    assert!(pixels(&app, &paths[5]).iter().any(|p| p[0] > 0.0));
    assert!(released(&app, app.raw_shelf[4].raw.document), "the others let go as usual");
}

#[test]
fn a_raw_whose_file_is_gone_is_not_shown_and_keeps_its_place() {
    let (mut app, ctx, _folder, paths) = queued("gone", 8);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    let first = app.raw_shelf[0].raw.document;
    std::fs::remove_file(&paths[6]).unwrap();
    // The request is taken; the raw is shown, or not, on the next pass.
    ui(&mut app, &ctx, json!({"set": {"show": 6}})).unwrap();
    assert!(app.ui.status_error && app.ui.status.contains("IMG_0006"), "the failure names the file: {}", app.ui.status);
    assert_eq!(app.raw.as_ref().and_then(|s| s.raw_open.as_ref()).map(|raw| raw.document), Some(first), "the dialog stays on the raw it showed");
    assert_eq!(app.session.active().map(|st| st.doc.id), Some(first));
    assert_eq!(app.raw_shelf.len(), 8, "the raw keeps its place");
    assert!(released(&app, app.raw_shelf[6].raw.document));
    // Back on the shelf after a failed Open, it still has its thumbnail.
    assert!(filmstrip::HeldRaw::new(&app, app.raw_shelf[6].raw.clone()).thumbnail().is_some());
    // Open with it selected opens the shown raw; the dialog returns with the others, the one that could not be
    // developed among them.
    let gone = app.raw_shelf[6].raw.document;
    ui(&mut app, &ctx, json!({"set": {"select": [6]}})).unwrap();
    let _ = ui(&mut app, &ctx, json!({"commit": true}));
    assert_eq!(app.session.documents().len(), 8, "no raw is closed by an Open that could not develop one");
    assert!(app.session.tracked(first).is_some_and(|st| st.path.as_deref() == Some(paths[0].as_str())), "the shown raw opened");
    assert!(app.raw_shelf.iter().all(|held| held.raw.document != first) && app.raw_shelf.len() == 7, "and left the filmstrip");
    assert!(app.raw_shelf.iter().any(|held| held.raw.document == gone) && released(&app, gone), "the other waits as it was");
    assert!(app.raw.is_some(), "the dialog is back");
    ui(&mut app, &ctx, json!({"set": {"show": 6}})).unwrap();
    assert!(developed(&app) <= DEVELOPED);
    ui(&mut app, &ctx, json!({"cancel": true})).unwrap();
    assert_eq!(app.session.documents().len(), 1, "Cancel closes the waiting raws, the one without pixels too");
}

#[test]
fn a_dialog_that_cannot_open_on_a_raw_that_let_go_closes_its_empty_document() {
    let (mut app, ctx, _folder, paths) = queued("first-gone", 6);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    for place in [3, 4, 5] {
        ui(&mut app, &ctx, json!({"set": {"show": place}})).unwrap();
    }
    let first = app.raw_shelf[0].raw.document;
    assert!(released(&app, first), "the first raw let go once three others were shown");
    // The dialog closes with every raw still waiting, and the first one's file goes.
    super::dismiss(&mut app, &ctx);
    std::fs::remove_file(&paths[0]).unwrap();
    assert!(super::take_with(&mut app, &ctx).is_none());
    assert!(app.ui.status_error, "the failure is reported: {}", app.ui.status);
    assert!(app.session.tracked(first).is_none(), "the empty document is closed");
    assert_eq!(app.raw_shelf.len(), 5);
    assert!(super::take_with(&mut app, &ctx).is_none());
    assert_eq!(
        app.raw.as_ref().and_then(|s| s.raw_open.as_ref()).map(|raw| raw.name.clone()).as_deref(),
        Some("IMG_0001.nef"),
        "the dialog opens on the next raw"
    );
    assert!(app.session.documents().iter().all(|st| developed(&app) <= DEVELOPED && st.path.as_deref() != Some(paths[0].as_str())));
}

#[test]
fn a_raw_changed_while_it_waited_without_its_pixels_is_not_developed_over() {
    let (mut app, ctx, _folder, paths) = queued("changed-waiting", 6);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    for place in [3, 4, 5] {
        ui(&mut app, &ctx, json!({"set": {"show": place}})).unwrap();
    }
    let (first, second) = (app.raw_shelf[0].raw.document, app.raw_shelf[1].raw.document);
    assert!(released(&app, first) && released(&app, second));
    // What a command run on the waiting, empty document leaves: it is modified.
    app.session.document_mut(second).unwrap().revision += 1;
    ui(&mut app, &ctx, json!({"set": {"show": 1}})).unwrap();
    assert!(app.ui.status_error && app.ui.status.contains("IMG_0001") && app.ui.status.contains("changed"), "{}", app.ui.status);
    assert_eq!(app.raw.as_ref().and_then(|s| s.raw_open.as_ref()).map(|raw| raw.document), Some(app.raw_shelf[5].raw.document));
    assert!(app.session.tracked(second).is_some_and(|st| st.is_dirty()), "the document is left as it was changed");
    assert!(pixels(&app, &paths[1]).iter().all(|p| *p == [0.0; 4]));
    // The dialog closes with every raw waiting; it cannot open on the changed one, whose document stays open.
    app.session.document_mut(first).unwrap().revision += 1;
    super::dismiss(&mut app, &ctx);
    assert!(super::take_with(&mut app, &ctx).is_none());
    assert!(app.ui.status_error, "{}", app.ui.status);
    assert!(app.session.tracked(first).is_some_and(|st| st.is_dirty()), "a changed document is not closed unasked");
    assert!(app.raw_shelf.iter().all(|held| held.raw.document != first), "it left the filmstrip");
}

/// Shows the raws at `places` one after another.
fn show(app: &mut PhotocraftApp, ctx: &egui::Context, places: &[usize]) {
    for place in places {
        ui(app, ctx, json!({"set": {"show": place}})).unwrap();
    }
}

/// The document the dialog shows.
fn showing(app: &PhotocraftApp) -> photocraft_doc::DocId {
    app.raw.as_ref().and_then(|s| s.raw_open.as_ref()).map(|raw| raw.document).expect("RAW Develop shows a raw")
}

/// Done, answered on a later frame.
fn done(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<serde_json::Value, String> {
    super::menu(app, ctx, "filter.cameraRaw", &json!({"ui": {"done": true}})).unwrap()?;
    for _ in 0..50 {
        crate::canvas::testing::frame(app);
        if let Some(reply) = app.raw_reply.take() {
            for _ in 0..3 {
                crate::canvas::testing::frame(app);
            }
            return reply;
        }
    }
    panic!("Done was never answered")
}

/// Records the paths asked of the trash, and moves nothing.
fn recording_trash(app: &mut PhotocraftApp) -> std::sync::Arc<std::sync::Mutex<Vec<String>>> {
    let trashed: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let log = trashed.clone();
    app.services.trash = Some(Box::new(move |path: &str| {
        log.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(path.to_string());
        Ok(())
    }));
    trashed
}

#[test]
fn a_raw_the_colour_policy_converted_at_its_open_is_shown_as_its_open_made_it() {
    // Color Settings › Convert to Working RGB: the open converts what it developed (ProPhoto) to sRGB.
    let convert = |app: &mut PhotocraftApp| {
        app.run("edit.colorSettings", json!({"policyRgb": "convert", "askOnMismatch": false})).unwrap();
    };
    let (plain, _, _plain_folder, plain_path) = dark_alone("policy-plain");
    let (alone, _, _alone_folder, alone_path) = dark_alone_after("policy-alone", convert);
    let as_opened = pixels(&alone, &alone_path);
    assert_ne!(as_opened, pixels(&plain, &plain_path), "the policy converted the open's pixels");

    let (mut app, ctx, _folder, paths) = queued_after("policy", 8, convert);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    let last = app.raw_shelf[7].raw.document;
    assert!(released(&app, last));
    show(&mut app, &ctx, &[7]);
    assert_eq!(showing(&app), last);
    assert_eq!(pixels(&app, &paths[7]), as_opened, "developed again, it went through the policy as its open did");

    // The policy changes while the raw waits without its pixels: it is not shown with pixels its profile does not
    // describe.
    show(&mut app, &ctx, &[1, 2, 3]);
    assert!(released(&app, last));
    app.run("edit.colorSettings", json!({"policyRgb": "preserve"})).unwrap();
    show(&mut app, &ctx, &[7]);
    assert!(app.ui.status_error && app.ui.status.contains("IMG_0007") && app.ui.status.contains("Color Settings"), "{}", app.ui.status);
    assert_eq!(showing(&app), app.raw_shelf[3].raw.document, "the dialog stays on the raw it showed");
    assert!(released(&app, last) && pixels(&app, &paths[7]).iter().all(|p| *p == [0.0; 4]), "and the raw waits as it was");
}

#[test]
fn a_raw_whose_file_was_replaced_is_not_shown_or_opened_as_the_photograph_it_was() {
    let (mut app, ctx, folder, paths) = queued("replaced", 8);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    let (first, sixth) = (app.raw_shelf[0].raw.document, app.raw_shelf[6].raw.document);
    assert!(released(&app, sixth) && app.raw_shelf[6].raw.file.is_some(), "the raw let go, and its file is known");
    // Another photograph of the same size takes its name.
    let other = folder.write("other.tmp", &darker_dng());
    std::fs::remove_file(&paths[6]).unwrap();
    std::fs::rename(&other, &paths[6]).unwrap();

    show(&mut app, &ctx, &[6]);
    assert!(app.ui.status_error && app.ui.status.contains("IMG_0006") && app.ui.status.contains("changed"), "{}", app.ui.status);
    assert_eq!(showing(&app), first, "the dialog stays on the raw it showed");
    assert!(released(&app, sixth) && pixels(&app, &paths[6]).iter().all(|p| *p == [0.0; 4]), "the other photograph was not developed into it");

    // Open with it selected: the shown raw opens, the replaced one stays in the returning dialog.
    ui(&mut app, &ctx, json!({"set": {"select": [6]}})).unwrap();
    let _ = ui(&mut app, &ctx, json!({"commit": true}));
    assert!(app.raw_shelf.iter().all(|held| held.raw.document != first) && app.raw_shelf.len() == 7, "the shown raw opened");
    assert!(app.raw_shelf.iter().any(|held| held.raw.document == sixth) && released(&app, sixth), "the replaced one waits, undeveloped");
    assert!(pixels(&app, &paths[6]).iter().all(|p| *p == [0.0; 4]));
    assert!(!std::path::Path::new(&paths[6]).with_extension("xmp").exists(), "and nothing was saved beside the other photograph");
}

#[test]
fn an_edit_and_a_delete_mark_outlive_letting_go_and_done_acts_on_them() {
    let (mut app, ctx, _folder, paths) = queued("kept", 8);
    let trashed = recording_trash(&mut app);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    let first = app.raw_shelf[0].raw.document;
    ui(&mut app, &ctx, json!({"set": {"contrast": 25.0}})).unwrap();
    // The sixth raw let go at once: shown, it is marked, and lets go again.
    show(&mut app, &ctx, &[5]);
    ui(&mut app, &ctx, json!({"set": {"markedForDeletion": true}})).unwrap();
    show(&mut app, &ctx, &[2, 3, 4]);
    assert!(released(&app, first) && released(&app, app.raw_shelf[5].raw.document), "the edited and the marked raw let go");
    assert_eq!(app.raw_shelf[0].kept.as_ref().map(|(settings, _)| settings.contrast), Some(25.0), "the edit stays with its raw");
    show(&mut app, &ctx, &[0]);
    assert_eq!(shown(&app).contrast, 25.0, "shown again, the raw has its edit");
    assert!(pixels(&app, &paths[0]).iter().any(|p| p[0] > 0.0), "and its pixels");
    show(&mut app, &ctx, &[1, 2, 3]);
    assert!(released(&app, first));

    let reply = done(&mut app, &ctx).unwrap();
    assert_eq!(reply["done"], json!(true), "{reply}");
    let sidecar = std::path::Path::new(&paths[0]).with_extension("xmp");
    let saved = std::fs::read_to_string(&sidecar).expect("Done saved the edit of the raw that let go");
    assert!(saved.contains("Contrast2012") && saved.contains("+25"), "{saved}");
    for (place, path) in paths.iter().enumerate().filter(|(place, _)| *place != 0) {
        assert!(!std::path::Path::new(path).with_extension("xmp").exists(), "raw {place} was not edited: no sidecar");
    }
    assert_eq!(*trashed.lock().unwrap(), vec![paths[5].clone()], "only the marked photograph goes to the trash");
    assert!(app.session.documents().is_empty() && app.raw_shelf.is_empty() && app.raw.is_none(), "Done closes every raw");
}

#[test]
fn open_moves_the_marked_raws_that_let_go_and_opens_the_selected_one_with_its_pixels() {
    let (mut app, ctx, _folder, paths) = queued("marked-open", 9);
    let trashed = recording_trash(&mut app);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    // Raw 8 (the darker one) will be opened, marked; raw 6 is marked and left out of the Open.
    for place in [8, 6] {
        show(&mut app, &ctx, &[place]);
        ui(&mut app, &ctx, json!({"set": {"markedForDeletion": true}})).unwrap();
    }
    show(&mut app, &ctx, &[1, 2, 0]);
    assert!(released(&app, app.raw_shelf[8].raw.document) && released(&app, app.raw_shelf[6].raw.document));
    ui(&mut app, &ctx, json!({"set": {"select": [8]}})).unwrap();
    let reply = ui(&mut app, &ctx, json!({"commit": true})).unwrap();
    assert_eq!(reply["opened"].as_array().map(Vec::len), Some(2), "{reply}");
    let open: Vec<Option<String>> = app.session.documents().iter().map(|st| st.path.clone()).collect();
    assert_eq!(open.len(), 2, "exactly the selected raws are open: {open:?}");
    assert!(open.contains(&Some(paths[0].clone())) && open.contains(&Some(paths[8].clone())), "{open:?}");
    let (bright, dark) = (pixels(&app, &paths[0]), pixels(&app, &paths[8]));
    assert!(dark.iter().any(|p| p[0] > 0.0) && dark != bright, "the raw that let go opened with its own photograph's pixels");
    let mut moved = trashed.lock().unwrap().clone();
    moved.sort();
    assert_eq!(moved, vec![paths[6].clone(), paths[8].clone()], "the marked photographs, and no other, go to the trash");
}

/// Other bytes written into the file at `path`, as a program that saves in place leaves it: the same file, changed.
fn rewrite(path: &str, bytes: &[u8]) {
    use std::io::Write;
    let modified = std::fs::metadata(path).unwrap().modified().unwrap();
    let mut file = std::fs::File::options().write(true).truncate(true).open(path).unwrap();
    file.write_all(bytes).unwrap();
    file.set_modified(modified + std::time::Duration::from_secs(5)).unwrap();
}

/// Another file of the same pixel size put at `path`.
fn replace(folder: &Folder, path: &str) {
    let other = folder.write("other.tmp", &darker_dng());
    std::fs::remove_file(path).unwrap();
    std::fs::rename(&other, path).unwrap();
}

#[test]
fn a_raw_the_system_could_not_identify_keeps_its_develop() {
    let (mut app, ctx, _folder, _paths) = queued("unidentified", 8);
    // The raw that joined last still holds its pixels. Nothing would tell its file from another put at its path.
    let last = app.raw_shelf[7].raw.document;
    app.raw_shelf[7].raw.file = None;
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    show(&mut app, &ctx, &[1, 2, 3]);
    assert!(!released(&app, last), "it is never read again from its path");
    assert_eq!(developed(&app), DEVELOPED + 1, "the others let go as usual");
}

#[test]
fn a_raw_is_read_again_only_from_the_file_that_joined() {
    let content = Some(photocraft_io::content_digest(b"the photograph that joined"));
    let read_joined = |name: &str, path: &str, joined: Option<&super::sidecar::FileMark>| super::resident::read_joined(name, path, joined, content);
    let folder = Folder::new("read-joined");
    let path = folder.write("IMG_0000.nef", b"the photograph that joined");
    let joined = super::sidecar::file_mark(&path);
    assert!(joined.is_some(), "the file is identified");
    assert_eq!(read_joined("IMG_0000.nef", &path, joined.as_ref()).unwrap(), b"the photograph that joined");
    let refused = read_joined("IMG_0000.nef", &path, None).unwrap_err();
    assert!(refused.contains("identified"), "a raw that was never identified is not read from its path: {refused}");
    // The same file with other bytes of the same length.
    rewrite(&path, b"another photograph, as long");
    let refused = read_joined("IMG_0000.nef", &path, joined.as_ref()).unwrap_err();
    assert!(refused.contains("changed"), "{refused}");
    // Another file under its name, with the bytes, length and time of the first.
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    std::fs::remove_file(&path).unwrap();
    let other = folder.write("other.tmp", b"the photograph that joined");
    std::fs::File::options().write(true).open(&other).unwrap().set_modified(modified).unwrap();
    std::fs::rename(&other, &path).unwrap();
    let refused = read_joined("IMG_0000.nef", &path, joined.as_ref()).unwrap_err();
    assert!(refused.contains("changed"), "{refused}");
    // Other bytes of the same length with the modification time put back: Windows does not tell that rewrite.
    let path = folder.write("IMG_0001.nef", b"the photograph that joined");
    let joined = super::sidecar::file_mark(&path);
    assert!(read_joined("IMG_0001.nef", &path, joined.as_ref()).is_ok());
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    std::fs::write(&path, b"another photograph as long").unwrap();
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(modified).unwrap();
    let refused = read_joined("IMG_0001.nef", &path, joined.as_ref()).unwrap_err();
    assert!(refused.contains("changed"), "{refused}");
}

#[test]
fn nothing_is_saved_beside_a_file_replaced_or_rewritten_since_its_raw_let_go() {
    let (mut app, ctx, folder, paths) = queued_beside("beside", 8, |_| {}, &[5]);
    let trashed = recording_trash(&mut app);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    // Raw 6 is edited and has no sidecar; raw 5 is edited from the sidecar it came with. Both then let go.
    show(&mut app, &ctx, &[6]);
    ui(&mut app, &ctx, json!({"set": {"contrast": 25.0}})).unwrap();
    show(&mut app, &ctx, &[5]);
    assert_eq!(shown(&app).contrast, 10.0, "raw 5 starts from its sidecar");
    ui(&mut app, &ctx, json!({"set": {"contrast": 30.0}})).unwrap();
    show(&mut app, &ctx, &[1, 2, 3]);
    assert!(released(&app, app.raw_shelf[5].raw.document) && released(&app, app.raw_shelf[6].raw.document));
    let sidecar = |place: usize| std::path::Path::new(&paths[place]).with_extension("xmp");
    let before = std::fs::read(sidecar(5)).unwrap();
    // Another photograph takes raw 6's name; raw 5's file is written over in place.
    replace(&folder, &paths[6]);
    rewrite(&paths[5], &darker_dng());

    let as_it_was = |app: &PhotocraftApp, what: &str| {
        assert!(!sidecar(6).exists(), "{what}: no sidecar is made beside the other photograph");
        assert_eq!(std::fs::read(sidecar(5)).unwrap(), before, "{what}: the sidecar beside the rewritten file is as it was");
        assert!(app.raw.is_some() && app.raw_shelf.len() == 8 && app.session.documents().len() == 8, "{what}: the review stays, with every raw");
        assert_eq!(kept(app, 6).map(|settings| settings.contrast), Some(25.0), "{what}: raw 6 keeps its edit");
        assert_eq!(kept(app, 5).map(|settings| settings.contrast), Some(30.0), "{what}: raw 5 keeps its edit");
        assert!(trashed.lock().unwrap().is_empty(), "{what}: nothing is moved");
    };
    let reply = done(&mut app, &ctx);
    assert!(!matches!(&reply, Ok(reply) if reply["done"] == json!(true)), "Done is refused: {reply:?}");
    as_it_was(&app, "Done");
    // Open of the shown raw alone: the edited ones are not selected, and would be saved first.
    ui(&mut app, &ctx, json!({"set": {"select": []}})).unwrap();
    assert!(ui(&mut app, &ctx, json!({"commit": true})).is_err(), "Open is refused");
    as_it_was(&app, "Open of another raw");
    ui(&mut app, &ctx, json!({"set": {"select": [5, 6]}})).unwrap();
    assert!(ui(&mut app, &ctx, json!({"commit": true})).is_err(), "Open is refused");
    as_it_was(&app, "Open of the two");
    // The rewritten file is not shown as the photograph it was, like the replaced one.
    show(&mut app, &ctx, &[5]);
    assert!(app.ui.status_error && app.ui.status.contains("IMG_0005") && app.ui.status.contains("changed"), "{}", app.ui.status);
    assert_eq!(showing(&app), app.raw_shelf[3].raw.document, "the dialog stays on the raw it showed");
    as_it_was(&app, "shown");
}

#[test]
fn a_review_that_returns_on_a_raw_whose_file_is_away_keeps_it_and_shows_another() {
    let (mut app, ctx, folder, paths) = queued("returns", 8);
    let trashed = recording_trash(&mut app);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    // Raw 0 is edited, raw 1 marked, and raw 3, shown at Open, is marked too.
    ui(&mut app, &ctx, json!({"set": {"contrast": 25.0}})).unwrap();
    show(&mut app, &ctx, &[1]);
    ui(&mut app, &ctx, json!({"set": {"markedForDeletion": true}})).unwrap();
    show(&mut app, &ctx, &[5, 4, 3]);
    ui(&mut app, &ctx, json!({"set": {"markedForDeletion": true}})).unwrap();
    let (first, second) = (app.raw_shelf[0].raw.document, app.raw_shelf[1].raw.document);
    // Raw 6 is selected and can't be developed: the Open fails in part, and the review returns on raw 0.
    let away = |place: usize| folder.0.join(format!("away-{place}")).to_string_lossy().into_owned();
    std::fs::rename(&paths[6], away(6)).unwrap();
    ui(&mut app, &ctx, json!({"set": {"select": [6]}})).unwrap();
    let _ = ui(&mut app, &ctx, json!({"commit": true}));
    assert_eq!(showing(&app), first, "the review is back");
    // Raw 0 lets go again while others are looked at. The dialog closes with every raw waiting, and returns when raw
    // 0's file is away too.
    show(&mut app, &ctx, &[2, 3, 4]);
    assert!(released(&app, first) && released(&app, second));
    super::dismiss(&mut app, &ctx);
    std::fs::rename(&paths[0], away(0)).unwrap();
    assert!(super::take_with(&mut app, &ctx).is_none());

    assert!(trashed.lock().unwrap().is_empty(), "a failed Open moves nothing");
    assert_eq!(app.session.documents().iter().filter(|st| st.path.as_deref() == Some(paths[3].as_str())).count(), 1, "the shown raw opened");
    assert!(filmstrip::carried(&app).iter().any(|mark| mark.path.as_deref() == Some(paths[3].as_str())), "and its mark waits with the review");
    assert_eq!(app.raw_shelf.first().map(|held| held.raw.document), Some(first), "the raw that can't be developed keeps its place");
    assert_eq!(kept(&app, 0).map(|settings| settings.contrast), Some(25.0), "and its edit");
    assert!(app.session.tracked(first).is_some() && released(&app, first), "its document is not closed");
    assert_eq!(showing(&app), second, "the review returns on the next raw");
    assert!(app.raw_shelf[1].raw.trash, "which keeps its mark");
    assert_eq!(app.session.documents().len(), 8, "no raw is closed");
    let said = crate::notices::shown(&app, &ctx).iter().any(|(title, lines, _)| format!("{title} {}", lines.join(" ")).contains("IMG_0000.nef"));
    assert!(said, "the raw that was passed over is named");

    // The files come back: the first raw shows with its edit, and Open opens it.
    std::fs::rename(away(0), &paths[0]).unwrap();
    std::fs::rename(away(6), &paths[6]).unwrap();
    show(&mut app, &ctx, &[0]);
    assert_eq!(showing(&app), first);
    assert_eq!(shown(&app).contrast, 25.0);
    ui(&mut app, &ctx, json!({"set": {"select": []}})).unwrap();
    let reply = ui(&mut app, &ctx, json!({"commit": true}));
    assert!(reply.is_ok(), "{reply:?}");
    let mut open: Vec<Option<String>> = app.session.documents().iter().map(|st| st.path.clone()).collect();
    open.sort();
    assert_eq!(open, vec![Some(paths[0].clone()), Some(paths[3].clone())], "each opened raw is open once, and no other");
    assert!(app.raw.is_none() && app.raw_shelf.is_empty(), "the review is closed");
    let mut moved = trashed.lock().unwrap().clone();
    moved.sort();
    assert_eq!(moved, vec![paths[1].clone(), paths[3].clone()], "the two marked photographs move, once each");
    let mut beside: Vec<String> = std::fs::read_dir(&folder.0)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("IMG_0000"))
        .collect();
    beside.sort();
    assert_eq!(beside, ["IMG_0000.nef", "IMG_0000.xmp"], "one sidecar beside the raw, no second copy of either");
    let saved = std::fs::read_to_string(std::path::Path::new(&paths[0]).with_extension("xmp")).unwrap();
    assert!(saved.contains("Contrast2012") && saved.contains("+25"), "{saved}");
}

#[test]
fn an_edited_raw_no_dialog_can_open_on_waits_for_its_file() {
    let (mut app, ctx, folder, paths) = queued("waits", 5);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    ui(&mut app, &ctx, json!({"set": {"contrast": 25.0}})).unwrap();
    show(&mut app, &ctx, &[2, 3, 4]);
    let first = app.raw_shelf[0].raw.document;
    assert!(released(&app, first));
    // The dialog closes with every raw waiting. The others are closed as documents, and the first one's file is away.
    super::dismiss(&mut app, &ctx);
    let others: Vec<photocraft_doc::DocId> = app.raw_shelf.iter().skip(1).map(|held| held.raw.document).collect();
    for document in others {
        let index = super::open::document_index(&app, document).unwrap();
        app.session.close(index);
    }
    app.sync_views();
    let away = folder.0.join("away").to_string_lossy().into_owned();
    std::fs::rename(&paths[0], &away).unwrap();
    for _ in 0..6 {
        assert!(super::take_with(&mut app, &ctx).is_none());
    }
    assert!(app.raw.is_none() && app.ui.status_error, "no raw can be shown: {}", app.ui.status);
    let said = crate::notices::shown(&app, &ctx).iter().any(|(title, lines, _)| format!("{title} {}", lines.join(" ")).contains("IMG_0000.nef"));
    assert!(said, "the failure names the raw");
    assert_eq!(app.raw_shelf.iter().map(|held| held.raw.document).collect::<Vec<_>>(), [first], "the edited raw waits; the closed ones left");
    assert_eq!(kept(&app, 0).map(|settings| settings.contrast), Some(25.0), "with its edit");
    assert!(app.session.tracked(first).is_some(), "and its document");
    // Nothing changed at its path: it is not tried again on every pass.
    app.ui.status = "later".to_string();
    assert!(super::take_with(&mut app, &ctx).is_none());
    assert_eq!(app.ui.status, "later");
    // Its file is back: the dialog opens on it, as it was left.
    std::fs::rename(&away, &paths[0]).unwrap();
    assert!(super::take_with(&mut app, &ctx).is_none());
    assert_eq!(showing(&app), first);
    assert_eq!(shown(&app).contrast, 25.0);
    assert!(pixels(&app, &paths[0]).iter().any(|p| p[0] > 0.0), "developed again from its file");
}

/// A photograph moved away and back is the one that joined, whatever the move did to its file's identity: the dialog
/// takes the identity it has now, so its edit is saved beside it.
#[test]
fn a_file_moved_away_and_back_is_shown_and_saved_beside() {
    let (mut app, ctx, folder, paths) = queued("moved-back", 6);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    show(&mut app, &ctx, &[1, 2, 3]);
    assert!(released(&app, app.raw_shelf[0].raw.document));
    let away = folder.0.join("away").to_string_lossy().into_owned();
    std::fs::rename(&paths[0], &away).unwrap();
    std::fs::rename(&away, &paths[0]).unwrap();
    show(&mut app, &ctx, &[0]);
    assert_eq!(showing(&app), app.raw_shelf[0].raw.document, "{}", app.ui.status);
    let now = super::sidecar::file_mark(&paths[0]);
    assert!(now.is_some() && app.raw_shelf[0].raw.file == now);
    assert_eq!(app.raw.as_ref().and_then(|session| session.raw_open.as_ref()).and_then(|raw| raw.file.clone()), now);
    ui(&mut app, &ctx, json!({"set": {"contrast": 25.0}})).unwrap();
    show(&mut app, &ctx, &[1, 2, 3]);
    let reply = done(&mut app, &ctx).unwrap();
    assert_eq!(reply["done"], json!(true), "{reply}");
    assert!(std::path::Path::new(&paths[0]).with_extension("xmp").exists());
}

/// Another photograph written into the same file, with the size and the modification time put back: on Unix only the
/// change time tells, as after a move. It is not taken for the one that joined.
#[cfg(unix)]
#[test]
fn a_rewrite_with_its_time_put_back_is_not_a_move() {
    use std::io::Write;
    let (mut app, ctx, _folder, paths) = queued("time-back", 6);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    show(&mut app, &ctx, &[1, 2, 3]);
    let modified = std::fs::metadata(&paths[0]).unwrap().modified().unwrap();
    assert_eq!(std::fs::metadata(&paths[0]).unwrap().len(), darker_dng().len() as u64);
    let mut file = std::fs::File::options().write(true).truncate(true).open(&paths[0]).unwrap();
    file.write_all(&darker_dng()).unwrap();
    file.set_modified(modified).unwrap();
    drop(file);
    show(&mut app, &ctx, &[0]);
    assert!(app.ui.status_error && app.ui.status.contains("changed"), "{}", app.ui.status);
    assert!(released(&app, app.raw_shelf[0].raw.document));
}

/// The same, where the other content develops to the same picture: the thumbnail does not tell them apart.
#[cfg(unix)]
#[test]
fn a_rewrite_that_looks_the_same_is_not_a_move() {
    use std::io::Write;
    let (mut app, dng) = raw_app();
    let ctx = app.ctx().clone();
    let folder = Folder::new("same-look");
    let take = |n: u8| [dng.as_slice(), &[n; 16]].concat();
    let paths: Vec<String> = (0..6).map(|i| folder.write(&format!("IMG_{i:04}.nef"), &take(1))).collect();
    for path in &paths {
        open_read(&mut app, path, &take(1));
    }
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    show(&mut app, &ctx, &[1, 2, 3]);
    let modified = std::fs::metadata(&paths[0]).unwrap().modified().unwrap();
    let mut file = std::fs::File::options().write(true).truncate(true).open(&paths[0]).unwrap();
    file.write_all(&take(2)).unwrap();
    file.set_modified(modified).unwrap();
    drop(file);
    show(&mut app, &ctx, &[0]);
    assert!(app.ui.status_error && app.ui.status.contains("changed"), "{}", app.ui.status);
    assert!(released(&app, app.raw_shelf[0].raw.document));
}

/// Open develops over nothing done to a raw's document while it waited without its pixels, and saves nothing first.
#[test]
fn open_refuses_a_raw_whose_document_was_changed_while_it_waited() {
    let (mut app, ctx, _folder, paths) = queued("changed-waiting", 8);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    let sixth = app.raw_shelf[6].raw.document;
    assert!(released(&app, sixth));
    ui(&mut app, &ctx, json!({"set": {"select": [6]}})).unwrap();
    app.session.document_mut(sixth).unwrap().revision += 1;
    assert!(app.session.tracked(sixth).unwrap().is_dirty());
    let refused = ui(&mut app, &ctx, json!({"commit": true})).unwrap_err();
    assert!(refused.contains("IMG_0006"), "{refused}");
    assert!(app.raw.is_some() && app.raw_shelf.len() == 8 && released(&app, sixth), "the review stays, undeveloped");
    assert!(crate::notices::shown(&app, &ctx).iter().any(|(title, lines, _)| format!("{title} {}", lines.join(" ")).contains("while it waited")));
    assert!(!std::path::Path::new(&paths[6]).with_extension("xmp").exists());
}

/// A profile does not say which rendering intent converted to it.
#[test]
fn a_raw_converted_with_another_rendering_intent_is_not_developed_again() {
    let (mut app, ctx, _folder, _paths) = queued_after("intent", 8, |app| {
        app.run("edit.colorSettings", json!({"policyRgb": "convert", "askOnMismatch": false, "bpc": true})).unwrap();
    });
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    let first = showing(&app);
    app.run("edit.colorSettings", json!({"bpc": false})).unwrap();
    show(&mut app, &ctx, &[6]);
    assert!(app.ui.status_error && app.ui.status.contains("Color Settings"), "{}", app.ui.status);
    assert_eq!(showing(&app), first);
    app.run("edit.colorSettings", json!({"bpc": true})).unwrap();
    show(&mut app, &ctx, &[6]);
    assert_eq!(showing(&app), app.raw_shelf[6].raw.document, "{}", app.ui.status);
}

/// What is at a raw's path is asked before it is opened: a folder (a pipe, on Unix) is not read.
#[test]
fn only_a_plain_file_is_opened_as_the_one_that_joined() {
    let folder = Folder::new("plain");
    let path = folder.write("IMG_0000.nef", b"the photograph that joined");
    let joined = super::sidecar::file_mark(&path);
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let refused = super::resident::read_joined("IMG_0000.nef", &path, joined.as_ref(), None).unwrap_err();
    assert!(refused.contains("changed"), "{refused}");
}
