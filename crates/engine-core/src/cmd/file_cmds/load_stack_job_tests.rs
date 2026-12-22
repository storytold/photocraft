//! #27611: Load Files into Stack runs as a background job, so a long list of photographs doesn't
//! freeze the window, and can be cancelled while it loads.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::jobs::{JobCtx, Started};

const COMMAND: &str = "file.scripts.loadFilesIntoStack";

/// Three small files of different colours in `dir`.
fn files(dir: &std::path::Path) -> Vec<String> {
    ["a.png", "b.png", "c.png"]
        .iter()
        .zip(["#ff0000", "#00ff00", "#0000ff"])
        .map(|(name, color)| {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 12, "height": 8, "background": color})).unwrap();
            let path = dir.join(name).to_string_lossy().into_owned();
            save_doc(&s.active().unwrap().doc, &path, None).unwrap();
            path
        })
        .collect()
}

#[test]
fn the_stack_loads_in_a_background_job_beside_the_open_document() {
    let dir = tempfile::tempdir().unwrap();
    let paths = files(dir.path());
    for smart in [false, true] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
        let params = json!({"paths": paths, "createSmartObject": smart});
        let Started::Job(job) = s.start(COMMAND, params).unwrap() else { panic!("the files were loaded on the calling thread") };
        assert_eq!(s.documents().len(), 1, "nothing is added before the job is applied");
        // The open document isn't locked: work goes on in it while the files load.
        s.execute("layer.new.layer", json!({})).unwrap();
        // It takes the first free name when it is added, not when the job started.
        s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
        let taken: Vec<String> = s.documents().iter().map(|d| d.doc.name.clone()).collect();

        let result = s.wait_job(job).unwrap();
        assert_eq!(result["layers"], json!(3));
        assert_eq!(s.documents().len(), 3);
        let doc = &s.active().unwrap().doc;
        assert!(!taken.contains(&doc.name), "{} is taken", doc.name);
        assert_eq!(doc.layers.len(), if smart { 1 } else { 3 });
        let top = photocraft_compose::render(doc, Rect::new(1, 1, 2, 2)).px[0];
        assert!(top[0] > 0.9 && top[1] < 0.1 && top[2] < 0.1, "the first file is on top: {top:?}");
    }
}

#[test]
fn cancelling_while_the_files_load_adds_no_document() {
    let dir = tempfile::tempdir().unwrap();
    let paths = files(dir.path());
    // Checks 1 to 3 come before each file is read, the next ones before each is flattened.
    for check in [1, 3, 5] {
        let mut s = crate::session();
        let ctx = JobCtx::new();
        ctx.cancel_at_check(check);
        s.set_inline_job_ctx(Some(ctx));
        assert!(matches!(s.execute(COMMAND, json!({"paths": paths})), Err(EngineError::Cancelled)), "check {check}");
        assert!(s.documents().is_empty());
    }
}
