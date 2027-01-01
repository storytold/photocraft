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

/// With a sheet per folder a stop can leave the last one blank. It stays open and unsaved like the others.
#[test]
fn a_blank_sheet_left_by_a_cancel_is_unsaved() {
    let dir = tmp("contact_sheet_blank_last");
    for folder in ["one", "two"] {
        std::fs::create_dir_all(format!("{dir}/{folder}")).unwrap();
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 24, "height": 24, "background": "#808080"})).unwrap();
        crate::file_cmds::save_doc(&s.active().unwrap().doc, &format!("{dir}/{folder}/a.png"), None).unwrap();
    }
    let mut params = params(&dir);
    params["groupByFolder"] = json!(true);
    let mut s = crate::session();
    let ctx = JobCtx::new();
    // A check for each folder and one before each file: the fourth is before the second folder's file.
    ctx.cancel_at_check(4);
    s.set_inline_job_ctx(Some(ctx));
    let reply = s.execute(CMD, params).unwrap();
    s.set_inline_job_ctx(None);
    assert_eq!(sheets(&s, &reply).iter().map(|sheet| count(sheet).0).collect::<Vec<_>>(), [1, 0], "{reply}");
    assert!(s.documents().iter().all(|st| st.is_dirty()));
}

/// A cancel that comes while the white sheet of a folder without readable files is being made still counts.
#[test]
fn a_cancel_during_the_last_sheet_is_reported() {
    let dir = tmp("contact_sheet_late_cancel");
    std::fs::write(format!("{dir}/a.png"), "not an image").unwrap();
    let mut s = crate::session();
    let ctx = JobCtx::new();
    // The folder, the file and the end of the run are three checks: the next is the one after the white sheet.
    ctx.cancel_at_check(4);
    s.set_inline_job_ctx(Some(ctx));
    let reply = s.execute(CMD, params(&dir)).unwrap();
    s.set_inline_job_ctx(None);
    assert_eq!((&reply["cancelled"], &reply["pages"]), (&json!(true), &json!(1)), "{reply}");
    assert!(s.documents().iter().all(|st| st.is_dirty()));
}

/// A document opened while the sheets are made can have the number of one of them. Undo still works on the sheet.
#[test]
fn a_sheet_whose_number_is_taken_keeps_its_history() {
    let dir = folder("contact_sheet_number_taken");
    let mut other = crate::session();
    let reply = other.execute(CMD, params(&dir)).unwrap();
    let last = reply["documents"].as_array().unwrap().last().unwrap().as_u64().unwrap() as usize;
    let sheet = other.documents()[last].doc.clone();

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.edit("Number", |doc, _| {
        doc.id = sheet.id;
        Ok(())
    })
    .unwrap();
    let made = std::mem::take(&mut other.docs).into_iter().nth(last).map(craft_tracked::Tracked::into_inner).unwrap();
    let index = contact_sheet_add(&mut s, made);
    let id = s.documents()[index].doc.id;
    assert_ne!(id, sheet.id);
    let layers = s.documents()[index].doc.layers.len();
    s.execute("edit.undo", json!({})).unwrap();
    let st = &s.documents()[index];
    assert!(st.doc.layers.len() < layers && st.doc.id == id, "the last caption is taken back");
}

/// A run that was stopped is no step of the action being recorded: played back, it would go through the whole folder.
#[test]
fn a_stopped_run_is_not_recorded() {
    let dir = folder("contact_sheet_stop_recorded");
    for stop in [false, true] {
        let mut s = crate::session();
        s.execute("actions.record", json!({"name": "Sheet"})).unwrap();
        let fonts = photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Started::Job(job) = s.start(CMD, params(&dir)).unwrap() else { panic!("a job") };
        assert!(!stop || s.cancel_job(job));
        drop(fonts);
        while s.has_jobs() {
            s.poll_jobs();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        s.execute("actions.stop", json!({})).unwrap();
        let steps = s.execute("actions.get", json!({"action": "Sheet"})).unwrap()["steps"].as_array().unwrap().len();
        assert_eq!(steps, usize::from(!stop));
    }
}
