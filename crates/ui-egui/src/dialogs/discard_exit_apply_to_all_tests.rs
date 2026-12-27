//! #29991: the unsaved-changes question on Exit has no Apply to All, as each document is asked about by itself.

use super::*;

const WINDOWS: craft::host::target::Os = craft::host::target::Os::Windows;

/// `command` over three documents with unsaved changes.
fn three(command: &str) -> Prompted {
    let mut app = app_with_docs(3);
    for i in 0..3 {
        make_dirty(&mut app, i);
    }
    prompt_for(app, command, WINDOWS)
}

/// Whether the question has the box, and the choices a control client reads for it.
fn offered(h: &mut Prompted) -> (bool, Vec<String>) {
    let listed = control(h, "ui.inspect", json!({}))["result"]["dialogs"].clone();
    let fields = listed.as_array().and_then(|dialogs| dialogs.last()).map(|d| d["fields"].clone()).expect("the question is listed");
    let choices = fields["choices"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect();
    (question_fields(h).get("applyToAll").is_some(), choices)
}

#[test]
fn exit_asks_about_each_document_without_apply_to_all() {
    let mut h = three(EXIT);
    for left in [3, 2, 1] {
        assert_eq!(offered(&mut h), (false, ["save", "dontSave", "cancel"].map(String::from).to_vec()), "{left} left");
        let id = listed_id(&mut h);
        for all in ["saveAll", "dontSaveAll"] {
            let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id, "choice": all}));
            assert_eq!(reply["ok"], false, "{all}: {reply}");
        }
        assert_eq!((docs_left(&h), h.state().session.documents().len()), (Some(left), left));
        answer(&mut h, "dontSave", false);
        h.run_steps(3);
    }
    assert!(h.state().allow_close, "all three are answered");

    let mut h = three(EXIT);
    answer(&mut h, "cancel", false);
    assert!(h.state().discard.is_none() && !h.state().allow_close);
}

#[test]
fn close_all_and_close_others_keep_it() {
    for command in ["file.closeAll", "file.closeOthers"] {
        let (offers, choices) = offered(&mut three(command));
        assert!(offers && choices.iter().any(|c| c == "dontSaveAll"), "{command}: {choices:?}");
    }
}
