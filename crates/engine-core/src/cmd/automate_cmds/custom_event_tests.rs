//! "Add an Event..." in the Script Events Manager (#26531): a custom event kept in preferences.

use serde_json::{Value, json};

use super::{ADD_EVENT_ENTRY, EVENT_LABEL_TAKEN, EVENTS, MAX_SCRIPT_STEPS, NO_EVENT_LABEL, NO_EVENT_NAME, ScriptEvents};

#[path = "custom_event_tests/dispatch.rs"]
mod dispatch;

const CMD: &str = "file.scripts.scriptEventsManager";
/// A command that leaves the canvas size alone, so a binding that rotates shows it ran.
const FLIP: &str = "image.imageRotation.flipCanvasHorizontal";

fn add_event(s: &mut crate::Session, name: &str, label: &str) -> crate::Result<Value> {
    s.execute(CMD, json!({"addEvent": {"name": name, "label": label}}))
}

fn size(s: &crate::Session) -> (u32, u32) {
    let d = s.active().unwrap().doc.size;
    (d.width, d.height)
}

#[test]
fn an_empty_name_or_label_is_refused_and_nothing_is_kept() {
    let mut s = crate::session();
    let no_name = add_event(&mut s, "", "Flip").unwrap_err().to_string();
    assert!(no_name.contains(NO_EVENT_NAME), "{no_name}");
    // The name is asked for first, as the reference application asks.
    let neither = add_event(&mut s, "", "").unwrap_err().to_string();
    assert!(neither.contains(NO_EVENT_NAME), "{neither}");
    let no_label = add_event(&mut s, "Flip", "").unwrap_err().to_string();
    assert!(no_label.contains(NO_EVENT_LABEL), "{no_label}");
    assert!(s.prefs().script_events.custom.is_empty());
}

#[test]
fn a_custom_event_is_listed_after_everything_and_survives_remove_all() {
    let mut s = crate::session();
    let r = add_event(&mut s, "Flip Name", FLIP).unwrap();
    let events = r["events"].as_array().unwrap();
    assert!(events.len() > EVENTS.len());
    let everything = events.iter().position(|e| e["id"] == "everything").unwrap();
    // The list shows the Event Name and stores the Descriptive Label.
    assert_eq!(events[everything + 1], json!({"id": FLIP, "label": "Flip Name"}));

    s.execute(CMD, json!({"add": {"event": FLIP, "steps": [["image.imageRotation.90cw", {}]]}})).unwrap();
    assert_eq!(s.prefs().script_events.bindings[0].event, FLIP);
    let r = s.execute(CMD, json!({"removeAll": true})).unwrap();
    assert!(r["bindings"].as_array().unwrap().is_empty());
    assert!(r["events"].as_array().unwrap().iter().any(|e| e["id"] == FLIP));
    assert_eq!(s.prefs().script_events.custom.len(), 1);
}

#[test]
fn custom_events_are_kept_with_the_preferences() {
    let mut s = crate::session();
    add_event(&mut s, "Flip Name", FLIP).unwrap();
    let saved = serde_json::to_value(&s.prefs().script_events).unwrap();
    let loaded: ScriptEvents = serde_json::from_value(saved).unwrap();
    assert_eq!(loaded, s.prefs().script_events);
    // Settings written before custom events load with none.
    let old: ScriptEvents = serde_json::from_value(json!({"enabled": true, "bindings": []})).unwrap();
    assert!(old.custom.is_empty());
}

#[test]
fn an_unknown_event_is_still_refused_with_custom_events_present() {
    let mut s = crate::session();
    add_event(&mut s, "Flip Name", FLIP).unwrap();
    // The shown name is not the stored event.
    assert!(s.execute(CMD, json!({"add": {"event": "Flip Name", "steps": []}})).is_err());
    assert!(s.execute(CMD, json!({"add": {"event": "nope", "steps": []}})).is_err());
}

#[test]
fn a_custom_event_fires_when_its_command_runs() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 10})).unwrap();
    // Without the custom event, a binding cannot name the command.
    assert!(s.execute(CMD, json!({"add": {"event": FLIP, "steps": [["image.imageRotation.90cw", {}]]}})).is_err());
    add_event(&mut s, "Flip Name", FLIP).unwrap();
    s.execute(CMD, json!({"add": {"event": FLIP, "steps": [["image.imageRotation.90cw", {}]]}})).unwrap();
    s.execute(FLIP, json!({})).unwrap();
    assert_eq!(size(&s), (10, 40), "the custom event's binding rotated the document");
    assert_eq!(s.file_menu.event_log.len(), 1);
    // Other commands do not fire it.
    s.execute("image.imageRotation.flipCanvasVertical", json!({})).unwrap();
    assert_eq!(size(&s), (10, 40));
    assert_eq!(s.file_menu.event_log.len(), 1);
}

#[test]
fn a_label_the_event_list_already_stores_is_refused() {
    let mut s = crate::session();
    add_event(&mut s, "Flip Name", FLIP).unwrap();
    // A built-in event, Everything, the "Add an Event..." entry and a custom event added before.
    for label in ["print", "everything", ADD_EVENT_ENTRY, FLIP] {
        let taken = add_event(&mut s, "Other", label).unwrap_err().to_string();
        assert!(taken.contains(EVENT_LABEL_TAKEN), "{label}: {taken}");
    }
    assert_eq!(s.prefs().script_events.custom.len(), 1);
}

#[test]
fn a_custom_event_on_a_built_in_events_command_fires_with_it() {
    let rotate = json!([["image.imageRotation.90cw", {}]]);
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 10})).unwrap();
    s.execute("file.new", json!({"width": 40, "height": 10})).unwrap();
    add_event(&mut s, "Close Name", "file.close").unwrap();
    s.execute(CMD, json!({"add": {"event": "file.close", "steps": rotate}})).unwrap();
    // One Everything binding: it runs once for the command, not once per event.
    s.execute(CMD, json!({"add": {"event": "everything", "steps": []}})).unwrap();
    s.execute("file.close", json!({"force": true})).unwrap();
    assert_eq!(size(&s), (10, 40), "the custom event's binding rotated the document left open");
    assert_eq!(s.file_menu.event_log.len(), 2, "{:?}", s.file_menu.event_log);

    // A document a script makes is still no New Document, and the custom event on the command still fires.
    let mut s = crate::session();
    add_event(&mut s, "New Name", "file.new").unwrap();
    s.execute(CMD, json!({"add": {"event": "file.new", "steps": rotate}})).unwrap();
    s.execute(CMD, json!({"add": {"event": "newDocument", "steps": rotate}})).unwrap();
    s.execute("file.scripts.browse", json!({"steps": [["file.new", {"width": 40, "height": 10}]]})).unwrap();
    assert_eq!(size(&s), (10, 40), "only the custom event's binding ran");
    s.execute("file.new", json!({"width": 40, "height": 10})).unwrap();
    assert_eq!(size(&s), (40, 10), "both bindings ran: two quarter turns");
}

#[test]
fn an_event_outside_a_script_does_not_run_out_of_steps_spent_by_earlier_events() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 10})).unwrap();
    add_event(&mut s, "Flip Name", FLIP).unwrap();
    s.execute(CMD, json!({"add": {"event": FLIP, "steps": [["image.imageRotation.90cw", {}]]}})).unwrap();
    // As many steps as one script may run were spent by earlier events.
    s.recording.script_steps = MAX_SCRIPT_STEPS;
    s.execute(FLIP, json!({})).unwrap();
    assert_eq!(size(&s), (10, 40), "{:?}", s.file_menu.event_log);
}

#[test]
fn a_custom_event_on_a_command_that_fires_its_own_event_runs_everything_once() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().to_string_lossy().into_owned();
    // Print and the exports fire their built-in event themselves, and the custom event of the command with it.
    let commands = [
        ("file.print", json!({"output": format!("{dir}/out.pdf")})),
        ("file.export.quickExport", json!({"path": format!("{dir}/quick.png")})),
        ("file.export.saveForWebLegacy", json!({"format": "png24", "path": format!("{dir}/web.png")})),
    ];
    for (command, params) in commands {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 10})).unwrap();
        s.active_mut().unwrap().path = Some(format!("{dir}/doc.psd"));
        add_event(&mut s, "Own Name", command).unwrap();
        s.execute(CMD, json!({"add": {"event": "everything", "steps": [["image.imageRotation.90cw", {}]]}})).unwrap();
        s.execute(CMD, json!({"add": {"event": command, "steps": []}})).unwrap();
        s.execute(command, params).unwrap();
        assert_eq!(size(&s), (10, 40), "{command}: Everything rotated once: {:?}", s.file_menu.event_log);
        // The custom event's own binding still ran.
        let last = s.file_menu.event_log.last().unwrap();
        assert_eq!(last["event"], command, "{:?}", s.file_menu.event_log);
        // The next command is a new one: Everything runs with its custom event again.
        add_event(&mut s, "Flip Name", FLIP).unwrap();
        s.execute(FLIP, json!({})).unwrap();
        assert_eq!(size(&s), (40, 10), "{command}: Everything ran for the next command");
    }
}

#[test]
fn an_export_outside_a_command_leaves_the_next_commands_events_alone() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 10})).unwrap();
    s.execute(CMD, json!({"add": {"event": "everything", "steps": [["image.imageRotation.90cw", {}]]}})).unwrap();
    // The browser's download: the writer is called with no command around it.
    crate::web_cmds::save_for_web_with_writer(&mut s, &json!({"format": "png24", "path": "web.png"}), &mut |_, _| Ok(())).unwrap();
    assert_eq!(size(&s), (10, 40), "Everything ran for the export");
    // The next command that fires an event still runs Everything.
    s.execute("file.new", json!({"width": 40, "height": 10})).unwrap();
    assert_eq!(size(&s), (10, 40), "Everything rotated the new document: {:?}", s.file_menu.event_log);
}

/// The desktop app runs every open and save (Save As, Save a Copy and an automation save too) as a job named
/// `file.open` or `file.save` and reports the finished one itself. The job is not the command the user ran.
#[test]
fn the_apps_open_and_save_jobs_fire_no_custom_event_and_leave_everything_to_the_apps_own_event() {
    for (command, builtin) in [("file.save", "saveDocument"), ("file.open", "openDocument")] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 10})).unwrap();
        let doc = s.active().unwrap().doc.id;
        add_event(&mut s, "Own Name", command).unwrap();
        s.execute(CMD, json!({"add": {"event": "everything", "steps": [["image.imageRotation.90cw", {}]]}})).unwrap();
        s.execute(CMD, json!({"add": {"event": command, "steps": [["image.imageRotation.90cw", {}]]}})).unwrap();
        let crate::jobs::Started::Job(job) = s.start_job(command, json!({}), "Working", false, |_| Ok(()), |_, ()| Ok(Value::Null)).unwrap() else {
            panic!("{command}: a job");
        };
        s.wait_job(job).unwrap();
        assert_eq!(size(&s), (40, 10), "{command}: the job ran no binding: {:?}", s.file_menu.event_log);
        if command == "file.save" {
            super::document_saved(&mut s, doc);
        } else {
            super::document_opened(&mut s);
        }
        assert_eq!(size(&s), (10, 40), "{command}: Everything rotated once: {:?}", s.file_menu.event_log);
        let events: Vec<&str> = s.file_menu.event_log.iter().filter_map(|e| e["event"].as_str()).collect();
        assert_eq!(events, [builtin], "{command}");
    }
}

/// A job past its commit is applied also after its document was closed, to no document.
#[test]
fn a_custom_event_does_not_run_on_another_document_when_the_commands_document_closed() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 10})).unwrap();
    add_event(&mut s, "Flip Name", FLIP).unwrap();
    s.execute(CMD, json!({"add": {"event": FLIP, "steps": [["image.imageRotation.90cw", {}]]}})).unwrap();
    let (committed_tx, committed) = std::sync::mpsc::channel::<()>();
    let (finish, finish_rx) = std::sync::mpsc::channel::<()>();
    let work = move |ctx: &crate::jobs::JobCtx| {
        ctx.commit()?;
        committed_tx.send(()).ok();
        finish_rx.recv().ok();
        Ok(())
    };
    let crate::jobs::Started::Job(job) = s.start_job(FLIP, json!({}), "Working", true, work, |_, ()| Ok(Value::Null)).unwrap() else {
        panic!("a job");
    };
    committed.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    s.execute("file.close", json!({"force": true})).unwrap();
    s.execute("file.new", json!({"width": 40, "height": 10})).unwrap();
    finish.send(()).unwrap();
    s.wait_job(job).unwrap();
    assert_eq!(size(&s), (40, 10), "the document left open is not the command's: {:?}", s.file_menu.event_log);
    // With its document still open, the same job fires the event on it.
    let crate::jobs::Started::Job(job) = s.start_job(FLIP, json!({}), "Working", true, |_| Ok(()), |_, ()| Ok(Value::Null)).unwrap() else {
        panic!("a job");
    };
    s.wait_job(job).unwrap();
    assert_eq!(size(&s), (10, 40), "{:?}", s.file_menu.event_log);
}
