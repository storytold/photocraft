//! When the unsaved-changes question offers Apply to All (#29990): Close All and Close Others offer it whenever they
//! close several documents, also when only one of them is changed or left to ask about.

use super::*;

/// Asks `command` over `docs` open documents, those at `dirty` changed. Close Others keeps the first one.
fn asked(docs: usize, dirty: &[usize], command: &str) -> Prompted {
    let mut app = app_with_docs(docs);
    dirty.iter().for_each(|&i| make_dirty(&mut app, i));
    let params = if command == "file.closeAll" { json!({}) } else { json!({"document": 0}) };
    prompt_for_params(app, command, &params, craft::host::target::Os::Windows)
}

/// The box's state, `None` while the question has none. `ui.inspect` lists `saveAll` and `dontSaveAll` with it only.
fn offered(h: &mut Prompted) -> Option<bool> {
    let listed = control(h, "ui.inspect", json!({}))["result"]["dialogs"].as_array().and_then(|dialogs| dialogs.last().cloned()).unwrap();
    let choices = listed["fields"]["choices"].as_array().unwrap();
    let ticked = question_fields(h).get("applyToAll").and_then(Value::as_bool);
    for all in ["saveAll", "dontSaveAll"] {
        assert_eq!(choices.contains(&json!(all)), ticked.is_some(), "{all} is listed exactly while the box shows: {choices:?}");
    }
    ticked
}

#[test]
fn a_command_that_closes_several_documents_offers_it_for_a_single_changed_one() {
    for (command, kept) in [("file.closeAll", 0), ("file.closeOthers", 1)] {
        let mut h = asked(3, &[1], command);
        assert_eq!(offered(&mut h), Some(false), "{command}: shown, unticked");
        let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": CONTROL_ID, "choice": "dontSaveAll"}));
        assert_eq!(reply["ok"], true, "{command}: {reply}");
        h.run_steps(4);
        assert!(h.state().discard.is_none(), "{command}");
        assert_eq!(h.state().session.documents().len(), kept, "{command}: as after Don't Save without the box");
    }
    // Of several changed documents the last one asked about has the box too.
    let mut h = asked(2, &[0, 1], "file.closeAll");
    answer(&mut h, "dontSave", false);
    assert_eq!((docs_left(&h), offered(&mut h)), (Some(1), Some(false)));
    // One document to close, and quitting with one changed document: no box.
    for (docs, dirty, command) in [(3, 0, "file.close"), (1, 0, "file.closeAll"), (2, 1, "file.closeOthers"), (3, 1, EXIT)] {
        assert_eq!(offered(&mut asked(docs, &[dirty], command)), None, "{command} with {docs} documents open");
    }
}
