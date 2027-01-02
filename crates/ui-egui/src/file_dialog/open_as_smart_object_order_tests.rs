//! #28779: files picked together in File › Open as Smart Object open as documents in the order the dialog hands
//! them over, with and without background jobs, the last one active, as File › Open does (#14056). A file that
//! cannot be opened does not stop the others.

use std::path::PathBuf;
use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};

use crate::{PhotocraftApp, Services};

/// An app whose file dialog stays open until the test answers it.
fn app_with(background: bool) -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let services = Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.background_jobs = background;
    (app, files)
}

/// A small white PNG.
fn png_bytes() -> Vec<u8> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", serde_json::json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    photocraft_io::export(&s.active().unwrap().doc, "p.png", &Default::default()).unwrap().bytes
}

/// Files named `names` in a fresh private directory for `tag`: PNGs, except `bad.png`, which is no image. The
/// directory goes when the guard drops, also after a failed assertion.
fn files(tag: &str, names: &[&str]) -> (tempfile::TempDir, Vec<String>) {
    let dir = tempfile::Builder::new().prefix(&format!("photocraft-open-as-so-order-{tag}-")).tempdir().unwrap();
    let paths = names
        .iter()
        .map(|name| {
            let path = dir.path().join(name);
            let bytes = if *name == "bad.png" { b"not an image".to_vec() } else { png_bytes() };
            std::fs::write(&path, bytes).unwrap();
            path.to_string_lossy().into_owned()
        })
        .collect();
    (dir, paths)
}

fn doc_names(app: &PhotocraftApp) -> Vec<String> {
    app.session.documents().iter().map(|d| d.doc.name.clone()).collect()
}

fn active_name(app: &PhotocraftApp) -> Option<String> {
    app.session.active().map(|s| s.doc.name.clone())
}

/// Member `seq` of set `batch` opened as `document`: put in place and made active, as the open's completion does.
fn member_opened(app: &mut PhotocraftApp, batch: u64, seq: usize, document: photocraft_doc::DocId) {
    let order = crate::jobs_ui::OpenOrder { batch, seq };
    crate::jobs_ui::opened_in_order(app, order, document);
    let index = app.session.documents().iter().position(|d| d.doc.id == document).unwrap();
    app.session.set_active(index);
    crate::jobs_ui::note_open_focus(app);
    crate::jobs_ui::keep_last_active(app, Some(order));
}

/// Member `seq` of set `batch` has been started but has not finished: it is queued behind the background job limit.
fn queue_member(app: &mut PhotocraftApp, batch: u64, seq: usize) {
    let order = Some(crate::jobs_ui::OpenOrder { batch, seq });
    app.jobs.pending_opens.push_back(crate::jobs_ui::PendingOpen { path: format!("member-{seq}.png"), order, may_be_raw: crate::jobs_ui::RawGuess::not_raw() });
}

/// Member `seq` of set `batch` is running as a background open.
fn run_member(app: &mut PhotocraftApp, batch: u64, seq: usize) {
    let order = Some(crate::jobs_ui::OpenOrder { batch, seq });
    app.jobs.pending_opens.clear();
    let tab = crate::jobs_ui::OpenTab {
        job: photocraft_engine::jobs::JobId(u64::MAX),
        name: format!("member-{seq}.png"),
        path: None,
        error_source: None,
        slot: None,
        order,
        may_be_raw: crate::jobs_ui::RawGuess::not_raw(),
    };
    app.jobs.opens.push(tab);
}

/// File › Open as Smart Object, answered with `paths` in the order given, run until every open is done.
fn pick(app: &mut PhotocraftApp, files: &ScriptedFiles, paths: &[String]) {
    let ctx = egui::Context::default();
    app.open_dialog_as_smart_object().unwrap();
    files.answer(Picked::Paths(paths.iter().map(PathBuf::from).collect())).expect("a dialog is open");
    app.poll_file_dialog();
    let t = std::time::Instant::now();
    while !app.jobs.opens.is_empty() {
        assert!(t.elapsed() < std::time::Duration::from_secs(30), "not done after 30 s");
        crate::jobs_ui::tick(app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn files_open_in_the_order_picked_and_the_last_is_active() {
    for background in [false, true] {
        let (_dir, paths) = files(if background { "bg" } else { "fg" }, &["trans.png", "layered.png"]);
        let (mut app, files) = app_with(background);
        pick(&mut app, &files, &paths);
        assert_eq!(doc_names(&app), ["trans-1", "layered-1"], "background jobs: {background}");
        assert_eq!(active_name(&app).as_deref(), Some("layered-1"), "background jobs: {background}");
    }
}

#[test]
fn an_unreadable_file_does_not_stop_the_others() {
    for background in [false, true] {
        let (_dir, paths) = files(if background { "bad-bg" } else { "bad-fg" }, &["zeta.png", "bad.png", "alpha.png"]);
        let (mut app, files) = app_with(background);
        pick(&mut app, &files, &paths);
        assert_eq!(doc_names(&app), ["zeta-1", "alpha-1"], "background jobs: {background}");
        assert_eq!(active_name(&app).as_deref(), Some("alpha-1"), "background jobs: {background}");
    }
}

/// A member that finishes after a later one does not take the active document from it, whichever order the opens
/// finish in. The set stays tracked, as every completion ends it ([`crate::jobs_ui::end_batch`]), while a member is
/// queued or opening, and goes once the last one is in. When the last pick's tab is closed before the first pick
/// finishes, the last one still open becomes active.
#[test]
fn a_member_finishing_late_leaves_the_last_picked_open_document_active() {
    for last_closed in [false, true] {
        let (mut app, _files) = app_with(true);
        for _ in 0..3 {
            app.session.execute("file.new", serde_json::json!({"width": 8, "height": 6, "background": "white"})).unwrap();
        }
        let ids: Vec<_> = app.session.documents().iter().map(|d| d.doc.id).collect();
        let batch = crate::jobs_ui::begin_batch(&mut app);
        let finish = |app: &mut PhotocraftApp, seq: usize| member_opened(app, batch, seq, ids[seq]);
        // The first pick is queued behind the job limit while the second and third finish.
        queue_member(&mut app, batch, 0);
        crate::jobs_ui::end_batch(&mut app);
        finish(&mut app, 2);
        crate::jobs_ui::end_batch(&mut app);
        finish(&mut app, 1);
        crate::jobs_ui::end_batch(&mut app);
        assert_eq!(app.jobs.batches.len(), 1, "the set is kept while a member is queued");
        // It starts, and is still opening when the others' completions end the set.
        run_member(&mut app, batch, 0);
        crate::jobs_ui::end_batch(&mut app);
        assert_eq!(app.jobs.batches.len(), 1, "the set is kept while a member is opening");
        if last_closed {
            // The last pick is closed while the first is still opening.
            app.session.close(2);
        }
        // The first pick finishes last and does not take over; its completion ends the set, as the open path does.
        app.jobs.opens.clear();
        finish(&mut app, 0);
        crate::jobs_ui::end_batch(&mut app);
        let expected = if last_closed { ids[1] } else { ids[2] };
        assert_eq!(app.session.active().map(|s| s.doc.id), Some(expected), "last pick closed: {last_closed}");
        assert!(app.jobs.batches.is_empty(), "the set is forgotten once every member is in");
    }
}

/// A script that closes the member that just opened and then goes to another member's tab keeps that tab; the focus a
/// closed tab leaves is corrected only when the script chose nothing.
#[test]
fn a_script_choosing_a_tab_after_closing_the_member_keeps_it() {
    let (mut app, _files) = app_with(true);
    for _ in 0..3 {
        app.session.execute("file.new", serde_json::json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    }
    let ids: Vec<_> = app.session.documents().iter().map(|d| d.doc.id).collect();
    let batch = crate::jobs_ui::begin_batch(&mut app);
    let second = crate::jobs_ui::OpenOrder { batch, seq: 1 };
    member_opened(&mut app, batch, 2, ids[2]);
    member_opened(&mut app, batch, 0, ids[0]);
    // The second pick opens last; its script closes it, and the tab next to it takes the focus.
    crate::jobs_ui::opened_in_order(&mut app, second, ids[1]);
    app.session.set_active(1);
    crate::jobs_ui::note_open_focus(&mut app);
    app.session.close(1);
    assert_eq!(app.session.active().map(|s| s.doc.id), Some(ids[2]));
    // The script then goes to the first pick.
    app.session.set_active(0);
    crate::jobs_ui::keep_last_active(&mut app, Some(second));
    assert_eq!(app.session.active().map(|s| s.doc.id), Some(ids[0]), "the script's tab stays");
}

/// A closed member whose document id comes back with another opening is not a member of the set.
#[test]
fn a_reopened_document_with_a_closed_members_id_is_not_taken_for_it() {
    let (mut app, _files) = app_with(true);
    for _ in 0..2 {
        app.session.execute("file.new", serde_json::json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    }
    let ids: Vec<_> = app.session.documents().iter().map(|d| d.doc.id).collect();
    let batch = crate::jobs_ui::begin_batch(&mut app);
    member_opened(&mut app, batch, 1, ids[1]);
    // Member 1 is closed and its document comes back, as a new opening, under the same id.
    let mut reopened =
        photocraft_doc::Document::new("again", photocraft_geom::Size::new(4, 4), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    reopened.id = ids[1];
    app.session.close(1);
    app.session.add_document(reopened, None);
    assert_eq!(app.session.documents().len(), 2);
    member_opened(&mut app, batch, 0, ids[0]);
    assert_eq!(app.session.active().map(|s| s.doc.id), Some(ids[0]), "the reopened document is not the member");
}

/// A member that finishes after a later one does not take the active document from it, whichever order the opens
/// finish in; a later member that has been closed no longer counts.
#[test]
fn a_member_finishing_late_leaves_the_last_picked_active() {
    let (mut app, _files) = app_with(true);
    for _ in 0..2 {
        app.session.execute("file.new", serde_json::json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    }
    let ids: Vec<_> = app.session.documents().iter().map(|d| d.doc.id).collect();
    let batch = crate::jobs_ui::begin_batch(&mut app);
    // The last pick finishes first; the first pick finishes after it and is made active, as `after_open` does.
    member_opened(&mut app, batch, 1, ids[1]);
    member_opened(&mut app, batch, 0, ids[0]);
    assert_eq!(app.session.active().map(|s| s.doc.id), Some(ids[1]));
    // With the last pick closed, a member finishing after it stays active.
    app.session.close(1);
    app.session.set_active(0);
    crate::jobs_ui::keep_last_active(&mut app, Some(crate::jobs_ui::OpenOrder { batch, seq: 0 }));
    assert_eq!(app.session.active().map(|s| s.doc.id), Some(ids[0]));
}

/// The Open Document scripts run before the set picks its active document: a tab they went to stays, and closing
/// the member that just opened still leaves the last one open active.
#[test]
fn a_script_keeps_the_tab_it_goes_to_and_closing_the_member_leaves_the_last_picked_active() {
    let (mut app, _files) = app_with(true);
    // A document that was open already, then the three picks.
    for _ in 0..4 {
        app.session.execute("file.new", serde_json::json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    }
    let ids: Vec<_> = app.session.documents().iter().map(|d| d.doc.id).collect();
    let batch = crate::jobs_ui::begin_batch(&mut app);
    let first = Some(crate::jobs_ui::OpenOrder { batch, seq: 0 });
    member_opened(&mut app, batch, 2, ids[3]);
    member_opened(&mut app, batch, 1, ids[2]);
    member_opened(&mut app, batch, 0, ids[1]);
    // The first pick's script goes to the document that was open already.
    app.session.set_active(0);
    crate::jobs_ui::keep_last_active(&mut app, first);
    assert_eq!(app.session.active().map(|s| s.doc.id), Some(ids[0]));
    // Its script closes it instead, in a window whose closes go back to the document used last: that is the last
    // pick, which stays active.
    let (mut app, ids, first) = three_picks_with_the_first_just_open(false);
    app.session.close(1);
    assert_eq!(app.session.active().map(|s| s.doc.id), Some(ids[3]));
    crate::jobs_ui::keep_last_active(&mut app, first);
    assert_eq!(app.session.active().map(|s| s.doc.id), Some(ids[3]));
    // In a window whose closes keep the neighbouring tab, the tab next to it is the second pick, and the last pick
    // takes over.
    let (mut app, ids, first) = three_picks_with_the_first_just_open(true);
    app.session.close(1);
    assert_eq!(app.session.active().map(|s| s.doc.id), Some(ids[2]));
    crate::jobs_ui::keep_last_active(&mut app, first);
    assert_eq!(app.session.active().map(|s| s.doc.id), Some(ids[3]));
}

/// A pick the user went to while the set was opening is where closing the member that just opened goes back to: the
/// last pick takes over from it, as from any member that closing alone leaves active.
#[test]
fn closing_the_member_back_to_a_pick_used_meanwhile_leaves_the_last_picked_active() {
    let (mut app, _files) = app_with(true);
    for _ in 0..5 {
        app.session.execute("file.new", serde_json::json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    }
    let ids: Vec<_> = app.session.documents().iter().map(|d| d.doc.id).collect();
    let batch = crate::jobs_ui::begin_batch(&mut app);
    let first = Some(crate::jobs_ui::OpenOrder { batch, seq: 0 });
    for (seq, document) in [(3, ids[4]), (2, ids[3]), (1, ids[2])] {
        member_opened(&mut app, batch, seq, document);
    }
    // The user goes to the third pick; then the first opens and its script closes it.
    app.session.set_active(3);
    crate::jobs_ui::opened_in_order(&mut app, crate::jobs_ui::OpenOrder { batch, seq: 0 }, ids[1]);
    app.session.set_active(1);
    crate::jobs_ui::note_open_focus(&mut app);
    app.session.close(1);
    assert_eq!(app.session.active().map(|s| s.doc.id), Some(ids[3]), "the close goes back to the pick used last");
    crate::jobs_ui::keep_last_active(&mut app, first);
    assert_eq!(app.session.active().map(|s| s.doc.id), Some(ids[4]), "the last pick takes over");
}

/// A document that was open already, then three picks of which the last two have opened (the last one active, as the
/// set leaves it) and the first has just opened and is active while its "Open Document" scripts run. `neighbour`: the
/// first pick is in a window whose close keeps the neighbouring tab.
fn three_picks_with_the_first_just_open(neighbour: bool) -> (Box<PhotocraftApp>, Vec<photocraft_doc::DocId>, Option<crate::jobs_ui::OpenOrder>) {
    let (mut app, _files) = app_with(true);
    for _ in 0..4 {
        app.session.execute("file.new", serde_json::json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    }
    let ids: Vec<_> = app.session.documents().iter().map(|d| d.doc.id).collect();
    let batch = crate::jobs_ui::begin_batch(&mut app);
    let first = Some(crate::jobs_ui::OpenOrder { batch, seq: 0 });
    member_opened(&mut app, batch, 2, ids[3]);
    member_opened(&mut app, batch, 1, ids[2]);
    assert_eq!(app.session.active().map(|s| s.doc.id), Some(ids[3]));
    crate::jobs_ui::opened_in_order(&mut app, crate::jobs_ui::OpenOrder { batch, seq: 0 }, ids[1]);
    if neighbour {
        app.session.set_neighbour_close_documents(vec![ids[1]]);
    }
    app.session.set_active(1);
    crate::jobs_ui::note_open_focus(&mut app);
    (app, ids, first)
}

/// A member Camera Raw re-develops into another document still counts while the earlier picks are opening.
#[test]
fn a_redeveloped_member_still_takes_over_from_an_earlier_pick() {
    let (mut app, _files) = app_with(true);
    for _ in 0..2 {
        app.session.execute("file.new", serde_json::json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    }
    let ids: Vec<_> = app.session.documents().iter().map(|d| d.doc.id).collect();
    let batch = crate::jobs_ui::begin_batch(&mut app);
    member_opened(&mut app, batch, 1, ids[1]);
    app.session.execute("file.new", serde_json::json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    let replacement = app.session.active().unwrap().doc.id;
    app.session.close(1);
    crate::jobs_ui::replaced_in_batch(&mut app, ids[1], replacement);
    member_opened(&mut app, batch, 0, ids[0]);
    assert_eq!(app.session.active().map(|s| s.doc.id), Some(replacement));
}

/// Member `seq` of set `batch` arrives as a new document at the end of the tabs and goes to its place in the set,
/// as a background open's completion does.
fn member_arrives(app: &mut PhotocraftApp, batch: u64, seq: usize) -> photocraft_doc::DocId {
    app.session.execute("file.new", serde_json::json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    let index = app.session.documents().len() - 1;
    let document = app.session.documents()[index].doc.id;
    let order = crate::jobs_ui::OpenOrder { batch, seq };
    if let Some(slot) = crate::jobs_ui::tab_slot(app, document, None, Some(order)) {
        app.run("document.move", serde_json::json!({"document": index, "to": slot})).unwrap();
    }
    document
}

fn tab_ids(app: &PhotocraftApp) -> Vec<photocraft_doc::DocId> {
    app.session.documents().iter().map(|d| d.doc.id).collect()
}

/// The document open before the set is closed between two completions: the members that opened move up with it, and
/// a member that finishes later still goes in its place among them, not after a position counted at the start.
#[test]
fn closing_a_document_open_before_the_set_keeps_the_picked_order() {
    for finishing_first in [1, 0] {
        let (mut app, _files) = app_with(true);
        app.session.execute("file.new", serde_json::json!({"width": 8, "height": 6, "background": "white"})).unwrap();
        let batch = crate::jobs_ui::begin_batch(&mut app);
        // The second pick finishes first (`finishing_first` 1) or the first does (0); the other one is slow.
        let slow = 1 - finishing_first;
        let early = member_arrives(&mut app, batch, finishing_first);
        app.session.close(0);
        let late = member_arrives(&mut app, batch, slow);
        let (first, second) = if finishing_first == 0 { (early, late) } else { (late, early) };
        assert_eq!(tab_ids(&app), [first, second], "the first member finishing: {finishing_first}");
    }
}

/// With no member open any more, the set's first tab position still holds for a member that arrives.
#[test]
fn a_member_arriving_with_no_member_open_goes_to_the_set_start() {
    let (mut app, _files) = app_with(true);
    app.session.execute("file.new", serde_json::json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    let existing = app.session.documents()[0].doc.id;
    let batch = crate::jobs_ui::begin_batch(&mut app);
    let early = member_arrives(&mut app, batch, 1);
    app.session.close(1);
    let late = member_arrives(&mut app, batch, 0);
    assert_eq!(tab_ids(&app), [existing, late]);
    assert_ne!(early, late);
}
