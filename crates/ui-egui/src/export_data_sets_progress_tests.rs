//! #13768: File › Export › Data Sets as Files runs as a background job, with a progress line
//! per data set ("Exporting Data Set 2 of 2: two"), instead of freezing the window for the whole
//! export. Tests, the CLI and scripts still run it inline with the same result.

use serde_json::json;

/// A 40 × 30 document with a `Badge` layer whose visibility two data sets, `one` and `two`, set.
fn session() -> photocraft_engine::Session {
    session_with(photocraft_engine::Session::new())
}

/// `s` with a new document (now the active one) that has a Badge layer, its visibility variable and two data sets.
fn session_with(mut s: photocraft_engine::Session) -> photocraft_engine::Session {
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    let badge = s.execute("layer.new.layer", json!({"name": "Badge"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("image.variables.define", json!({"defs": [{"name": "showBadge", "layer": badge, "type": "visibility"}]})).unwrap();
    s.execute(
        "image.variables.dataSets",
        json!({"dataSets": [
            {"name": "one", "values": [{"variable": "showBadge", "kind": "visibility", "value": true}]},
            {"name": "two", "values": [{"variable": "showBadge", "kind": "visibility", "value": false}]},
        ]}),
    )
    .unwrap();
    s
}

#[test]
fn data_sets_export_on_a_worker_with_a_progress_line_per_set() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_string_lossy().into_owned();
    let mut s = session();
    let photocraft_engine::jobs::Started::Job(job) = s.start("file.export.dataSetsAsFiles", json!({"dir": path, "format": "png"})).unwrap() else {
        panic!("the export runs on a worker");
    };
    let out = s.wait_job(job).unwrap();
    assert_eq!(out["count"], 2, "{out}");
    assert!(dir.path().join("one.png").exists() && dir.path().join("two.png").exists());
    let info = s.jobs_with_recent().into_iter().find(|j| j.id == job).expect("the job is listed");
    assert_eq!(info.message, "Exporting Data Set 2 of 2: two", "the set's number, the total and its name");
}

/// #22217 review: a cancelled export stops at its next set, as Batch does, and until then stays the running job with its
/// document held, so a newer export to the same folder can't start while the old one can still write.
#[test]
fn a_cancelled_export_stays_running_until_its_worker_stops() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_string_lossy().into_owned();
    let mut s = session();
    let sets: Vec<serde_json::Value> =
        (0..400).map(|i| json!({"name": format!("set{i}"), "values": [{"variable": "showBadge", "kind": "visibility", "value": i % 2 == 0}]})).collect();
    s.execute("image.variables.dataSets", json!({"dataSets": sets})).unwrap();
    let photocraft_engine::jobs::Started::Job(job) = s.start("file.export.dataSetsAsFiles", json!({"dir": path, "format": "png"})).unwrap() else {
        panic!("the export runs on a worker");
    };
    assert!(s.cancel_job(job), "Cancel is taken while sets remain");
    assert_eq!(s.active_job().map(|j| j.id), Some(job), "still the active job until its worker stops");
    assert!(s.start("file.export.dataSetsAsFiles", json!({"dir": path, "format": "png"})).is_err(), "no second export meanwhile");
    assert!(matches!(s.wait_job(job), Err(photocraft_engine::EngineError::Cancelled)), "it ends cancelled");
    let written = std::fs::read_dir(dir.path()).unwrap().count();
    assert!(written < 400, "it stopped early: {written} files");
}

/// #22217 review: Data Sets as Files runs one at a time across documents, so a run's end finds its own journal step: a
/// second export on another document waits for the first.
#[test]
fn a_second_export_on_another_document_waits_for_the_first() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_string_lossy().into_owned();
    let mut s = session();
    let sets: Vec<serde_json::Value> =
        (0..400).map(|i| json!({"name": format!("set{i}"), "values": [{"variable": "showBadge", "kind": "visibility", "value": i % 2 == 0}]})).collect();
    s.execute("image.variables.dataSets", json!({"dataSets": sets})).unwrap();
    let photocraft_engine::jobs::Started::Job(job) = s.start("file.export.dataSetsAsFiles", json!({"dir": path, "format": "png"})).unwrap() else {
        panic!("the export runs on a worker");
    };
    // A second document with data sets of its own, now the active one.
    let mut s = session_with(s);
    let second = tempfile::tempdir().unwrap();
    let err = s.start("file.export.dataSetsAsFiles", json!({"dir": second.path().to_string_lossy(), "format": "png"}));
    assert!(err.is_err(), "the second export waits for the first");
    // The first may have finished while the second document was made (Cancel is refused then): cancelled or not, it
    // ends before the second can start.
    let cancelled = s.cancel_job(job);
    assert_eq!(s.wait_job(job).is_err(), cancelled, "the first ends cancelled if Cancel was taken, else with its files");
    let photocraft_engine::jobs::Started::Job(next) =
        s.start("file.export.dataSetsAsFiles", json!({"dir": second.path().to_string_lossy(), "format": "png"})).unwrap()
    else {
        panic!("the export runs on a worker");
    };
    assert_eq!(s.wait_job(next).unwrap()["count"], 2, "then it runs");
}

#[test]
fn data_sets_export_inline_gives_the_same_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_string_lossy().into_owned();
    let mut s = session();
    let out = s.execute("file.export.dataSetsAsFiles", json!({"dir": path, "format": "png"})).unwrap();
    assert_eq!(out["count"], 2, "{out}");
    assert!(dir.path().join("one.png").exists() && dir.path().join("two.png").exists());
}

#[test]
fn a_batch_whose_names_collide_fails_before_the_job_starts() {
    let dir = tempfile::tempdir().unwrap();
    let never = dir.path().join("never");
    let mut s = session();
    assert!(s.start("file.export.dataSetsAsFiles", json!({"dir": never.to_string_lossy(), "naming": "same"})).is_err());
    assert!(!never.exists(), "nothing is written and no folder made");
}

/// #13768 review: run from the form in the background, the export still asks about a missing replacement image when its
/// job ends (it asked at once when the export ran inline), and its recorded step leaves the question's `missingImage` and
/// `start` out.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_form_in_the_background_asks_about_a_missing_image_when_the_job_ends() {
    const EXPORT: &str = "file.export.dataSetsAsFiles";
    let dir = tempfile::tempdir().unwrap();
    let ok = dir.path().join("ok.png");
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    std::fs::write(&ok, photocraft_io::export(&s.active().unwrap().doc, "png", &Default::default()).unwrap().bytes).unwrap();
    let out = dir.path().join("out");

    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("layer.new.layer", json!({"name": "photo"})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("image.variables.define", json!({"defs": [{"name": "photo", "layer": layer, "type": "pixelReplacement"}]})).unwrap();
    let sets: Vec<serde_json::Value> = [Some(&ok), None, Some(&ok)]
        .iter()
        .enumerate()
        .map(|(i, file)| {
            let file = file.cloned().unwrap_or_else(|| dir.path().join("missing.png"));
            json!({"name": format!("Data Set {}", i + 1), "values": [{"variable": "photo", "kind": "pixels", "value": file}]})
        })
        .collect();
    app.run("image.variables.dataSets", json!({"dataSets": sets})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    app.background_jobs = true;

    let reply = crate::menus::invoke(&mut app, &ctx, EXPORT, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let dialog = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    app.framework.dialogs.set_json_field(&ctx, dialog, "dir", json!(out)).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap();

    let started = std::time::Instant::now();
    while !app.session.jobs().is_empty() {
        crate::jobs_ui::tick(&mut app, &ctx);
        assert!(started.elapsed() < std::time::Duration::from_secs(60), "the export did not end");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    crate::jobs_ui::tick(&mut app, &ctx);
    assert!(
        crate::dialogs::alerts::prompt_tagged::<crate::view_cmds::dialogs::DataSetsMissingImage>(&app).is_some(),
        "Data Set 2's missing image asks whether to go on; status: {}",
        app.ui.status
    );
    let (_, step) = app.session.journal.iter().rev().find(|(id, _)| id == EXPORT).expect("the export's step is recorded");
    assert!(step.get("missingImage").is_none() && step.get("start").is_none(), "the question's parameters stay out: {step}");
}

/// #22217 review: a resumed export in the background removes only its own step. Another export that ended after the
/// resumed one started journaled its step after the resumed run's mark; that step stays, as does an earlier one's.
#[test]
fn a_resumed_export_removes_only_its_own_step() {
    const EXPORT: &str = "file.export.dataSetsAsFiles";
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.journal.push((EXPORT.into(), json!({"dir": "/before"})));
    let from = app.session.journal.len();
    // Another export (the form's run, already cleaned as it ended) and another resumed export still running.
    app.session.journal.push((EXPORT.into(), json!({"dir": "/other"})));
    app.session.journal.push((EXPORT.into(), json!({"dir": "/third", "missingImage": "stop", "start": 4})));
    app.session.journal.push((EXPORT.into(), json!({"dir": "/mine", "missingImage": "stop", "start": 2})));
    crate::view_cmds::dialogs::keep_prompt_params_out_of_the_journal(&mut app, from, Some(2));
    let dirs: Vec<&str> = app.session.journal.iter().map(|(_, params)| params["dir"].as_str().unwrap()).collect();
    assert_eq!(dirs, ["/before", "/other", "/third"], "only the resumed run's own step goes");
    // The form's run cleans only its own step too: the other resumed export's parameters stay for its own end.
    app.session.journal.push((EXPORT.into(), json!({"dir": "/form", "missingImage": "stop"})));
    crate::view_cmds::dialogs::keep_prompt_params_out_of_the_journal(&mut app, from, None);
    assert_eq!(app.session.journal[2].1["start"], 4, "{:?}", app.session.journal);
    assert!(app.session.journal[3].1.get("missingImage").is_none(), "{:?}", app.session.journal);
}
