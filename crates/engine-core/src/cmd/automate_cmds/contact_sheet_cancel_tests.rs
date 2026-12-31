//! #30910: Contact Sheet II runs as a job, and a cancel stops it before the next image with the sheets made so far open.

use super::tests::tmp;
use super::*;
use crate::jobs::{JobCtx, JobOutcome, Started};

const CMD: &str = "file.automate.contactSheetII";

/// A folder of `a.png`, which cannot be read, and four images `b.png` to `e.png`.
fn folder(name: &str) -> String {
    let dir = tmp(name);
    std::fs::write(format!("{dir}/a.png"), "not an image").unwrap();
    for stem in ["b", "c", "d", "e"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 24, "height": 24, "background": "#808080"})).unwrap();
        crate::file_cmds::save_doc(&s.active().unwrap().doc, &format!("{dir}/{stem}.png"), None).unwrap();
    }
    dir
}

/// Two images per sheet, with captions, layers kept.
fn params(dir: &str) -> Value {
    json!({"input": dir, "units": "pixels", "width": 400, "height": 200, "resolution": 72, "columns": 2, "rows": 1, "flatten": false})
}

/// The sheets `reply` names, each with its layers' names, kinds and places.
fn sheets(s: &Session, reply: &Value) -> Vec<Vec<(String, bool, [i32; 4])>> {
    let layer = |l: &Layer| {
        let b = l.surface().map(|surface| surface.content_bounds()).unwrap_or_default();
        (l.name.clone(), matches!(l.content, LayerContent::Text(_)), [b.x0, b.y0, b.x1, b.y1])
    };
    let documents = reply["documents"].as_array().unwrap().iter().map(|i| &s.documents()[i.as_u64().unwrap() as usize]);
    documents.map(|st| st.doc.layers.iter().filter(|l| !st.doc.is_background(l.id)).map(layer).collect()).collect()
}

/// How many images and captions are on `sheet`.
fn count(sheet: &[(String, bool, [i32; 4])]) -> (usize, usize) {
    (sheet.iter().filter(|(_, caption, _)| !caption).count(), sheet.iter().filter(|(_, caption, _)| *caption).count())
}

#[test]
fn a_cancel_keeps_the_sheets_with_complete_images() {
    let dir = folder("contact_sheet_cancel");
    let mut s = crate::session();
    let ctx = JobCtx::new();
    // One check for the folder, then one before each file: the sixth is before `e.png`.
    ctx.cancel_at_check(6);
    s.set_inline_job_ctx(Some(ctx));
    let reply = s.execute(CMD, params(&dir)).unwrap();
    s.set_inline_job_ctx(None);
    assert_eq!((&reply["cancelled"], &reply["images"]), (&json!(true), &json!(3)), "{reply}");
    assert!(crate::actions_cmds::nested_failure(CMD, &reply).is_some(), "a script stops at it");
    assert!(s.documents().iter().all(|st| st.is_dirty()), "unsaved");
    assert!(reply["errors"][0]["file"].as_str().is_some_and(|file| file.ends_with("a.png")), "{reply}");
    let made = sheets(&s, &reply);
    assert_eq!(made.iter().map(|sheet| count(sheet)).collect::<Vec<_>>(), [(2, 2), (1, 1)]);
    // The sheets are the documents a run in the session itself makes: Undo takes the last caption back.
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(count(&sheets(&s, &reply)[1]), (1, 0));
}

#[test]
fn a_cancelled_job_reports_what_it_placed() {
    let dir = folder("contact_sheet_job_cancel");
    let mut s = crate::session();
    // The first caption waits for the fonts, so the worker cannot end before the cancel.
    let fonts = photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Started::Job(job) = s.start(CMD, params(&dir)).unwrap() else { panic!("a job") };
    assert!(s.cancel_job(job));
    drop(fonts);
    let event = loop {
        if let Some(event) = s.poll_jobs().into_iter().find(|event| event.id == job) {
            break event;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let JobOutcome::Done(reply) = event.outcome else { panic!("{:?}", event.outcome) };
    assert_eq!(reply["cancelled"], json!(true));
    let placed: usize = sheets(&s, &reply).iter().map(|sheet| count(sheet).0).sum();
    assert_eq!(reply["images"], json!(placed));
}

/// A script bound to New Document runs for each sheet as before, so those sheets are made in the session itself.
#[test]
fn a_job_a_plain_run_and_a_run_with_a_script_make_the_same_sheets() {
    let dir = folder("contact_sheet_same_sheets");
    let mut plain = crate::session();
    let reply = plain.execute(CMD, params(&dir)).unwrap();
    let want = sheets(&plain, &reply);
    assert_eq!(want.iter().map(|sheet| count(sheet)).collect::<Vec<_>>(), [(2, 2), (2, 2)]);
    assert!(reply.get("cancelled").is_none());

    let mut background = crate::session();
    let Started::Job(job) = background.start(CMD, params(&dir)).unwrap() else { panic!("a job") };
    let reply = background.wait_job(job).unwrap();
    assert_eq!(sheets(&background, &reply), want);
    assert_eq!(background.active_index(), Some(1), "the last sheet is in front");

    let mut scripted = crate::session();
    let binding = json!({"enabled": true, "add": {"event": "newDocument", "steps": [["select.all", {}]]}});
    scripted.execute("file.scripts.scriptEventsManager", binding).unwrap();
    let reply = scripted.execute(CMD, params(&dir)).unwrap();
    assert_eq!(sheets(&scripted, &reply), want);
    assert!(scripted.documents().iter().all(|st| st.doc.selection.is_some()), "the script saw each sheet");
}

/// An action that makes one history state joins the steps of the sheets it makes.
#[test]
fn an_action_with_one_history_state_takes_its_sheet_back_in_one_undo() {
    let dir = folder("contact_sheet_action_history");
    let mut s = crate::session();
    s.execute("actions.record", json!({"name": "Sheet"})).unwrap();
    s.execute(CMD, params(&dir)).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    s.execute("actions.play", json!({"action": "Sheet"})).unwrap();
    let last = s.active().unwrap();
    assert!(last.doc.layers.len() > 2);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.layers.len(), 1, "the white sheet");
}
