//! #27676: raws opened together stand in the filmstrip in the order they were opened, whatever order they load in.

use serde_json::json;

use super::{PhotocraftApp, filmstrip};
use crate::jobs_ui::{self, OpenOrder, OpenTab};
use photocraft_engine::jobs::JobId;

/// Raws `names` opened together, which finish loading in the order `finish`, and the queued raws' names.
fn loaded(app: &mut PhotocraftApp, dng: &[u8], names: &[&str], finish: &[usize]) -> Vec<String> {
    let batch = jobs_ui::begin_batch(app);
    let tab = |seq: usize, name: &str| OpenTab {
        job: JobId(500 + seq as u64),
        name: name.to_string(),
        path: None,
        error_source: None,
        slot: None,
        order: Some(OpenOrder { batch, seq }),
    };
    app.jobs.opens.extend(names.iter().enumerate().map(|(seq, name)| tab(seq, name)));
    for &seq in finish {
        let at = app.jobs.opens.iter().position(|open| open.order.is_some_and(|order| order.seq == seq)).unwrap();
        let tab = app.jobs.opens.remove(at);
        let raw = photocraft_io::import_with_options(&tab.name, dng, &Default::default()).unwrap();
        let index = app.session.add_document(raw.document, None);
        let id = app.session.documents()[index].doc.id;
        jobs_ui::finish_open_tab(app, &tab, &json!({"document": index, "docId": id.0, "warnings": raw.warnings})).unwrap();
    }
    // The others failed to open.
    app.jobs.opens.clear();
    jobs_ui::end_batch(app);
    app.raw_shelf.iter().map(|held| held.raw.name.clone()).collect()
}

#[test]
fn raws_stand_in_the_order_opened_and_a_failed_one_leaves_no_gap() {
    let (mut app, dng) = super::tests::raw_app();
    // The first one loads last, the third one not at all.
    let names = loaded(&mut app, &dng, &["img01.dng", "img02.dng", "img03.dng", "img04.dng"], &[1, 3, 0]);
    assert_eq!(names, ["img01.dng", "img02.dng", "img04.dng"]);
    // Raws opened after them follow them.
    let names = loaded(&mut app, &dng, &["a.dng", "b.dng"], &[1, 0]);
    assert_eq!(names, ["img01.dng", "img02.dng", "img04.dng", "a.dng", "b.dng"]);
    let ctx = app.ctx().clone();
    super::take(&mut app, &ctx);
    assert_eq!(app.raw.as_ref().and_then(|s| s.raw_open.as_ref()).map(|r| r.name.as_str()), Some("img01.dng"), "the first one is shown");
}

#[test]
fn a_raw_that_loads_while_the_dialog_shows_goes_to_the_end() {
    let (mut app, dng) = super::tests::raw_app();
    let ctx = app.ctx().clone();
    app.open_bytes("one.dng", &dng).unwrap();
    app.open_bytes("two.dng", &dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    // Dropped on the tabs before the others: the dialog's tiles are the raws by their places, so those stay.
    let raw = photocraft_io::import_with_options("late.dng", &dng, &Default::default()).unwrap();
    let index = app.session.add_document(raw.document, None);
    let id = app.session.documents()[index].doc.id;
    let tab = OpenTab { job: JobId(600), name: "late.dng".into(), path: None, error_source: None, slot: Some(0), order: None };
    jobs_ui::finish_open_tab(&mut app, &tab, &json!({"document": index, "docId": id.0, "warnings": raw.warnings})).unwrap();
    assert_eq!(app.raw_shelf.last().map(|held| (held.raw.document, held.raw.slot)), Some((id, Some(0))), "Open still puts it at that place in the tabs");
    let names: Vec<&str> = app.raw_shelf.iter().map(|held| held.raw.name.as_str()).collect();
    assert_eq!(names, ["one.dng", "two.dng", "late.dng"]);
}

/// Files dropped on the tab strip are a set too: the filmstrip follows its order.
#[test]
fn raws_dropped_on_the_tabs_stand_in_the_order_of_their_places() {
    let (mut app, dng) = super::tests::raw_app();
    let batch = jobs_ui::begin_batch_at(&mut app, 0);
    for (job, name, seq) in [(700, "two.dng", 1), (701, "three.dng", 2), (702, "one.dng", 0)] {
        let raw = photocraft_io::import_with_options(name, &dng, &Default::default()).unwrap();
        let index = app.session.add_document(raw.document, None);
        let id = app.session.documents()[index].doc.id;
        let tab = OpenTab { job: JobId(job), name: name.into(), path: None, error_source: None, slot: Some(seq), order: Some(OpenOrder { batch, seq }) };
        jobs_ui::finish_open_tab(&mut app, &tab, &json!({"document": index, "docId": id.0, "warnings": raw.warnings})).unwrap();
    }
    let names: Vec<&str> = app.raw_shelf.iter().map(|held| held.raw.name.as_str()).collect();
    assert_eq!(names, ["one.dng", "two.dng", "three.dng"]);
}

/// A raw of the set that waits for a free background job is still opening: the dialog waits for it too.
#[test]
fn the_dialog_waits_for_a_raw_queued_behind_the_job_limit() {
    let (mut app, dng) = super::tests::raw_app();
    let ctx = app.ctx().clone();
    app.open_bytes("one.dng", &dng).unwrap();
    app.jobs.pending_opens.push_back(jobs_ui::PendingOpen { path: "/raws/two.dng".into(), order: None });
    super::take(&mut app, &ctx);
    assert!(app.raw.is_none(), "one filmstrip for both");
    app.jobs.pending_opens.clear();
    super::take(&mut app, &ctx);
    assert!(app.raw.is_some());
}

/// The raws of a set get its tabs when Open opens them: in its order, with its last file active, and the set ends.
#[test]
fn open_ends_the_set_with_its_last_raw_active() {
    let (mut app, dng) = super::tests::raw_app();
    app.run("file.new", json!({"width": 10, "height": 10, "name": "before"})).unwrap();
    loaded(&mut app, &dng, &["a.dng", "b.dng", "c.dng"], &[2, 0, 1]);
    assert_eq!(app.jobs.batches.len(), 1, "the set waits for the dialog");
    let ctx = app.ctx().clone();
    // The last one can not be developed: it comes back, and opens after the others the next time.
    let bytes = app.raw_shelf[2].raw.bytes.replace(std::sync::Arc::new(b"not a raw file".to_vec()));
    let mut edited = super::CameraRaw::default();
    edited.exposure = 0.5;
    app.raw_shelf[2].kept = Some((edited, Default::default()));
    super::take(&mut app, &ctx);
    let open = json!({"ui": {"set": {"selectAll": true}, "commit": true}});
    super::menu(&mut app, &ctx, "filter.cameraRaw", &open).unwrap().unwrap();
    assert_eq!((app.raw_shelf.len(), app.jobs.batches.len()), (1, 1), "the set still waits for it");
    super::dismiss(&mut app, &ctx);
    app.raw_shelf[0].raw.bytes = bytes.or_else(|| Some(std::sync::Arc::new(dng.clone())));
    // The user goes on elsewhere meanwhile.
    app.run("file.new", json!({"width": 10, "height": 10, "name": "after"})).unwrap();
    super::take(&mut app, &ctx);
    super::menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    super::take(&mut app, &ctx);
    let names: Vec<&str> = app.session.documents().iter().map(|st| st.doc.name.as_str()).collect();
    assert_eq!(names, ["before", "a.dng", "b.dng", "c.dng", "after"]);
    assert_eq!(app.session.active().map(|st| st.doc.name.as_str()), Some("c.dng"));
    assert!(app.jobs.batches.is_empty(), "the set is done");
}

#[test]
fn separate_batches_keep_the_tabs_of_earlier_held_raws_ahead_of_later_ones() {
    let (mut app, dng) = super::tests::raw_app();
    app.run("file.new", json!({"width": 10, "height": 10, "name": "before"})).unwrap();
    loaded(&mut app, &dng, &["a.dng", "b.dng"], &[1, 0]);
    loaded(&mut app, &dng, &["c.dng"], &[0]);
    loaded(&mut app, &dng, &["d.dng"], &[0]);
    let ctx = app.ctx().clone();
    super::take(&mut app, &ctx);
    super::menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": {"selectAll": true}, "commit": true}})).unwrap().unwrap();
    let names: Vec<_> = app.session.documents().iter().map(|st| st.doc.name.as_str()).collect();
    assert_eq!(names, ["before", "a.dng", "b.dng", "c.dng", "d.dng"]);
}
