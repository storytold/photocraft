//! Where a command's script events fire (#26531): a job applied later, the inks of one filter, a redirected command, a
//! command a hook completed and a job whose binding closes its document.

use serde_json::{Value, json};

use crate::jobs::Started;

const CMD: &str = "file.scripts.scriptEventsManager";
const BLUR: &str = "filter.blur.gaussianBlur";
const BOX_BLUR: &str = "filter.blur.boxBlur";
const ROTATE: &str = "image.imageRotation.90cw";

fn add_event(s: &mut crate::Session, label: &str) {
    s.execute(CMD, json!({"addEvent": {"name": label, "label": label}})).unwrap();
}

fn bind(s: &mut crate::Session, event: &str, steps: Value) {
    s.execute(CMD, json!({"add": {"event": event, "steps": steps}})).unwrap();
}

fn size(s: &crate::Session) -> (u32, u32) {
    let d = s.active().unwrap().doc.size;
    (d.width, d.height)
}

fn a_job(started: Started) -> crate::jobs::JobId {
    match started {
        Started::Job(id) => id,
        Started::Done(v) => panic!("expected a background job, ran inline: {v}"),
    }
}

/// A 300 × 200 document with a custom event on Gaussian Blur whose binding rotates the document, so a run shows.
fn blur_session() -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    add_event(&mut s, BLUR);
    bind(&mut s, BLUR, json!([[ROTATE, {}]]));
    s
}

/// An automation request runs with Script Events off and a job it starts is applied later, by whoever polls it, with
/// the session's own setting: the job keeps the suppression of the request that started it.
#[test]
fn a_job_started_with_script_events_off_runs_no_script_when_it_is_applied() {
    let mut s = blur_session();
    let set = |s: &mut crate::Session, on: bool| s.edit_prefs(|p| p.script_events.enabled = on);
    set(&mut s, false);
    let job = a_job(s.start(BLUR, json!({"radius": 4})).unwrap());
    set(&mut s, true);
    s.wait_job(job).unwrap();
    assert_eq!(size(&s), (300, 200), "the binding ran for a job started with events off: {:?}", s.file_menu.event_log);
    assert!(s.file_menu.event_log.is_empty());
    assert!(!s.file_menu.events_held, "the hold ends with the apply step");

    // A job started with them on (a desktop job) still fires its binding, once.
    let job = a_job(s.start(BLUR, json!({"radius": 4})).unwrap());
    s.wait_job(job).unwrap();
    assert_eq!(size(&s), (200, 300), "{:?}", s.file_menu.event_log);
    assert_eq!(s.file_menu.event_log.len(), 1);
}

/// The events a job fires from its own apply step (Print does) are held back too.
#[test]
fn a_job_started_with_script_events_off_fires_no_event_from_its_apply_step() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 10})).unwrap();
    bind(&mut s, "print", json!([[ROTATE, {}]]));
    let start = |s: &mut crate::Session, events_on: bool| {
        s.edit_prefs(|p| p.script_events.enabled = events_on);
        let started = s.start_job(
            "file.print",
            json!({}),
            "Working",
            false,
            |_| Ok(()),
            |s, ()| {
                crate::automate_cmds::fire_event(s, "print");
                Ok(Value::Null)
            },
        );
        s.edit_prefs(|p| p.script_events.enabled = true);
        a_job(started.unwrap())
    };
    let job = start(&mut s, false);
    s.wait_job(job).unwrap();
    assert_eq!(size(&s), (40, 10), "the apply step fired the event: {:?}", s.file_menu.event_log);
    let job = start(&mut s, true);
    s.wait_job(job).unwrap();
    assert_eq!(size(&s), (10, 40), "{:?}", s.file_menu.event_log);
}

/// Every ink of a Multichannel document is a plate of one command: the command fires its events once, not once per
/// plate, an Everything binding included.
#[test]
fn a_filter_on_every_ink_fires_its_events_once() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert!(s.active().unwrap().channel_view.all_inks);
    add_event(&mut s, BOX_BLUR);
    bind(&mut s, BOX_BLUR, json!([]));
    bind(&mut s, "everything", json!([]));
    s.execute(BOX_BLUR, json!({"radius": 3})).unwrap();
    // One entry for each of the two bindings.
    assert_eq!(s.file_menu.event_log.len(), 2, "{:?}", s.file_menu.event_log);
    assert!(s.active().unwrap().channel_view.all_inks);
    assert!(!s.file_menu.events_held);
}

/// Last Filter runs as the filter it repeats, and its own custom event fires with that filter's, once.
#[test]
fn a_custom_event_on_last_filter_fires_when_it_repeats_a_filter() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    add_event(&mut s, "filter.lastFilter");
    add_event(&mut s, BLUR);
    bind(&mut s, "filter.lastFilter", json!([[ROTATE, {}]]));
    bind(&mut s, "everything", json!([]));
    s.execute(BLUR, json!({"radius": 2})).unwrap();
    assert_eq!(size(&s), (300, 200), "the filter itself has no binding on its own event");
    s.file_menu.event_log.clear();
    s.execute("filter.lastFilter", json!({})).unwrap();
    assert_eq!(size(&s), (200, 300), "{:?}", s.file_menu.event_log);
    // Each binding once, though the command is two events: Last Filter's and the filter's.
    assert_eq!(s.file_menu.event_log.len(), 2, "{:?}", s.file_menu.event_log);

    // As a background job too.
    let job = a_job(s.start("filter.lastFilter", json!({})).unwrap());
    s.wait_job(job).unwrap();
    assert_eq!(size(&s), (300, 200), "{:?}", s.file_menu.event_log);
    assert_eq!(s.file_menu.event_log.len(), 4, "{:?}", s.file_menu.event_log);
    assert!(s.file_menu.requested.is_empty());
}

/// A Last Filter with no filter to repeat is refused, and fires nothing.
#[test]
fn a_custom_event_on_last_filter_does_not_fire_when_there_is_no_filter_to_repeat() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 10})).unwrap();
    add_event(&mut s, "filter.lastFilter");
    bind(&mut s, "filter.lastFilter", json!([[ROTATE, {}]]));
    assert!(s.execute("filter.lastFilter", json!({})).is_err());
    assert_eq!(size(&s), (40, 10));
    assert!(s.file_menu.event_log.is_empty());
    assert!(s.file_menu.requested.is_empty());
}

/// Undo and Step Backward over a floating selection put the piece back and are done by the before-command hook: a
/// command that ran, so its events fire, and it makes no history step.
#[test]
fn undo_and_step_backward_of_a_floating_piece_fire_their_events() {
    for command in ["edit.undo", "history.stepBackward"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 80, "height": 60, "background": "transparent"})).unwrap();
        let layer = s.active().unwrap().active_layer.unwrap();
        s.edit("paint", |doc, _| {
            doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(10, 10, 30, 30), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
        add_event(&mut s, command);
        bind(&mut s, command, json!([]));
        bind(&mut s, "everything", json!([]));
        s.execute("select.float", json!({"dx": 20, "dy": 0})).unwrap();
        let (steps, journal) = (s.active().unwrap().history.past_len(), s.journal.len());
        assert_eq!(s.execute(command, json!({})).unwrap()["floating"], json!("returned"), "{command}");
        assert_eq!(s.file_menu.event_log.len(), 2, "{command}: {:?}", s.file_menu.event_log);
        assert_eq!((s.active().unwrap().history.past_len(), s.journal.len()), (steps, journal), "{command}: no step of its own");

        // Without a piece floating it is an ordinary command, and fires the same events.
        s.execute("select.rect", json!({"x": 1, "y": 1, "width": 5, "height": 5})).unwrap();
        s.file_menu.event_log.clear();
        s.execute(command, json!({})).unwrap();
        assert_eq!(s.file_menu.event_log.len(), 2, "{command}: {:?}", s.file_menu.event_log);
    }
}

/// A binding of a job's event that closes the job's document leaves the user on the document they were viewing.
#[test]
fn a_background_jobs_binding_that_closes_its_document_leaves_the_viewed_tab_alone() {
    const FLIP: &str = "image.imageRotation.flipCanvasHorizontal";
    let mut s = crate::session();
    let mut ids = Vec::new();
    for width in [30, 40, 50] {
        s.execute("file.new", json!({"width": width, "height": 10})).unwrap();
        ids.push(s.active().unwrap().doc.id);
    }
    add_event(&mut s, FLIP);
    bind(&mut s, FLIP, json!([["file.close", {"force": true}]]));
    // A job on the first tab, while the second is viewed.
    s.set_active(0);
    let Started::Job(job) = s.start_job(FLIP, json!({}), "Working", true, |_| Ok(()), |_, ()| Ok(Value::Null)).unwrap() else {
        panic!("a job");
    };
    s.set_active(1);
    s.wait_job(job).unwrap();
    let open: Vec<_> = s.documents().iter().map(|st| st.doc.id).collect();
    assert_eq!(open, [ids[1], ids[2]], "the binding closed the job's document: {:?}", s.file_menu.event_log);
    assert_eq!(s.active().unwrap().doc.id, ids[1], "the viewed tab is still the one shown");
}
