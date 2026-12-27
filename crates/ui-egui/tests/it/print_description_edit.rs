//! #26039: Printing Marks › Edit... opens the Edit Description dialog over the Print dialog; its OK writes the document's
//! File Info description, which a print with Description on carries.
use craft::ui::dialog::StackDialog as _;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::super::custom_paper_tests::{app_with_document_in_en_us, click, harness};
use super::DescriptionDialog;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Print dialog over a small document whose File Info description is `description`.
fn print_dialog_describing(description: &str) -> H {
    let (mut app, _) = app_with_document_in_en_us(json!({"width": 300, "height": 200, "name": "Described"}), None);
    app.run("file.fileInfo", json!({ "description": description })).expect("File Info takes a description");
    harness(app)
}

/// The active document's File Info description.
fn description(h: &H) -> String {
    let state = h.state().session.active().expect("a document");
    photocraft_engine::file_cmds::read_file_info(state.doc.metadata.xmp.as_deref())["description"].as_str().unwrap_or_default().to_string()
}

/// The open Edit Description dialog's values, `None` while it is closed.
fn dialog_values(h: &H) -> Option<Value> {
    h.state().framework.dialogs.get::<DescriptionDialog>().and_then(|dialog| dialog.json_fields())
}

/// Presses Edit... and returns the Edit Description dialog's values.
fn press_edit(h: &mut H) -> Value {
    h.get_by_role_and_label(Role::Button, "Edit...").click();
    h.run_steps(3);
    dialog_values(h).expect("Edit... opens the Edit Description dialog")
}

/// Replaces the focused field's text with `text`, by keyboard only.
fn type_over(h: &mut H, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(text.into()));
    h.run_steps(3);
}

#[test]
fn edit_opens_on_the_documents_description_with_the_field_focused() {
    let mut h = print_dialog_describing("Harbour at dawn");
    let values = press_edit(&mut h);
    assert_eq!(values["description"], json!("Harbour at dawn"), "{values}");
    let field = h.query_all_by_label("Description").find(|node| node.accesskit_node().role() == Role::MultilineTextInput);
    let field = field.expect("a multi-line Description field");
    assert!(field.is_focused(), "focus lands in the Description field");
    // The Print dialog under it has a Cancel of its own.
    let buttons = |label: &str| h.query_all_by_label(label).filter(|node| node.accesskit_node().role() == Role::Button).count();
    assert!(buttons("OK") >= 1 && buttons("Cancel") >= 2, "the dialog names its OK and Cancel");
}

#[test]
fn ok_keeps_the_text_for_the_print_dialog_and_done_writes_it_as_one_undoable_change() {
    let mut h = print_dialog_describing("Harbour at dawn");
    press_edit(&mut h);
    type_over(&mut h, "Pier at dusk");
    click(&mut h, "OK");
    assert!(dialog_values(&h).is_none(), "OK closes the Edit Description dialog");
    assert!(h.state().framework.dialogs.get::<craft::print::ui::HostedPrint>().is_some(), "the Print dialog stays open");
    assert_eq!(description(&h), "Harbour at dawn", "nothing is written until the Print dialog is answered");
    click(&mut h, "Done");
    assert_eq!(description(&h), "Pier at dusk", "Done writes the File Info description");
    h.state_mut().run("edit.undo", json!({})).expect("the change can be undone");
    assert_eq!(description(&h), "Harbour at dawn", "one undo restores the description");
}

/// The issue leaves OK-then-Cancel unmeasured and says to let Cancel of the Print dialog leave the description
/// unchanged (CodeRabbit and the review bot on #26337).
#[test]
fn cancelling_the_print_dialog_after_ok_leaves_the_description_unchanged() {
    let mut h = print_dialog_describing("Harbour at dawn");
    let revision = h.state().session.active().expect("a document").revision;
    press_edit(&mut h);
    type_over(&mut h, "Pier at dusk");
    click(&mut h, "OK");
    click(&mut h, "Cancel");
    assert!(h.state().framework.dialogs.get::<craft::print::ui::HostedPrint>().is_none(), "Cancel closes the Print dialog");
    assert_eq!(description(&h), "Harbour at dawn");
    assert_eq!(h.state().session.active().expect("a document").revision, revision, "the document is as it was");
}

#[test]
fn edit_shows_the_text_typed_before_while_the_print_dialog_is_open() {
    let mut h = print_dialog_describing("Harbour at dawn");
    press_edit(&mut h);
    type_over(&mut h, "Pier at dusk");
    click(&mut h, "OK");
    let values = press_edit(&mut h);
    assert_eq!(values["description"], json!("Pier at dusk"), "{values}");
}

#[test]
fn escape_cancels_and_changes_nothing() {
    let mut h = print_dialog_describing("Harbour at dawn");
    let revision = h.state().session.active().expect("a document").revision;
    press_edit(&mut h);
    type_over(&mut h, "Pier at dusk");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(dialog_values(&h).is_none(), "Escape closes the Edit Description dialog");
    assert_eq!(description(&h), "Harbour at dawn");
    assert_eq!(h.state().session.active().expect("a document").revision, revision, "Cancel leaves the document as it was");
}

#[test]
fn ok_with_the_text_unchanged_adds_no_history_step() {
    let mut h = print_dialog_describing("Harbour at dawn");
    let revision = h.state().session.active().expect("a document").revision;
    press_edit(&mut h);
    click(&mut h, "OK");
    assert!(dialog_values(&h).is_none(), "OK closes the Edit Description dialog");
    click(&mut h, "Done");
    assert_eq!(h.state().session.active().expect("a document").revision, revision, "an unchanged description is no edit");
}

/// File Info trims what it stores, so text that differs only by surrounding whitespace is no change (the review bot on
/// #26337).
#[test]
fn text_that_differs_only_by_surrounding_whitespace_adds_no_history_step() {
    let mut h = print_dialog_describing("Harbour at dawn");
    let revision = h.state().session.active().expect("a document").revision;
    press_edit(&mut h);
    type_over(&mut h, "Harbour at dawn \n");
    click(&mut h, "OK");
    click(&mut h, "Done");
    assert_eq!(h.state().session.active().expect("a document").revision, revision, "trailing whitespace is no edit");
}

/// The text goes to the document Edit... was pressed on, even if another document became active while the editor was
/// open (an automation client's `document.activate`): it is never written to the other one (CodeRabbit on #26337).
#[test]
fn text_typed_for_one_document_is_not_written_to_another_that_became_active() {
    let mut h = print_dialog_describing("Harbour at dawn");
    let first = h.state().session.active().expect("a document").doc.id;
    press_edit(&mut h);
    type_over(&mut h, "Pier at dusk");
    h.state_mut().run("file.new", json!({"width": 50, "height": 50, "name": "Other"})).expect("a second document");
    h.state_mut().run("file.fileInfo", json!({ "description": "Other's own" })).expect("File Info on the second");
    assert_ne!(h.state().session.active().expect("a document").doc.id, first);
    click(&mut h, "OK");
    click(&mut h, "Done");
    assert_eq!(description(&h), "Other's own", "the active document is not written to");
    let state = h.state().session.tracked(first).expect("the first document is still open");
    assert_eq!(photocraft_engine::file_cmds::read_file_info(state.doc.metadata.xmp.as_deref())["description"], json!("Harbour at dawn"));
}

/// A document other than the one Edit... was pressed on is active at Print: nothing is written there, and the write
/// does not count as done, so a Print is not sent without the confirmed text (CodeRabbit on #26337).
#[test]
fn a_refused_handoff_is_not_reported_as_written() {
    let mut h = print_dialog_describing("Harbour at dawn");
    press_edit(&mut h);
    type_over(&mut h, "Pier at dusk");
    click(&mut h, "OK");
    let fields = h.state().framework.dialogs.get::<super::HostedPrint>().expect("the Print dialog").fields().clone();
    h.state_mut().run("file.new", json!({"width": 50, "height": 50, "name": "Other"})).expect("a second document");
    assert!(!super::write_pending_description(h.state_mut(), &fields), "the text was not written");
    assert_eq!(description(&h), "", "the other document is not written to");
}

/// Text an automation client confirmed in Edit Description is judged as that client's own File Info edit even when the
/// local user presses Done: a client not allowed to edit File Info cannot get its text written that way (CodeRabbit on
/// #26337).
#[test]
fn text_confirmed_by_an_automation_client_is_written_only_if_it_may_edit_file_info() {
    let mut h = print_dialog_describing("Harbour at dawn");
    h.state_mut().services.automation_command = Some(Box::new(|id, _| {
        if id == "file.fileInfo" {
            Err(photocraft_engine::EngineError::Automation {
                code: photocraft_engine::error::AutomationErrorCode::PathNotAuthorized,
                message: "command denied".into(),
            })
        } else {
            Ok(())
        }
    }));
    press_edit(&mut h);
    type_over(&mut h, "Pier at dusk");
    h.state_mut().automation_input = true;
    click(&mut h, "OK");
    h.state_mut().automation_input = false;
    click(&mut h, "Done");
    assert_eq!(description(&h), "Harbour at dawn", "the local Done does not launder the client's text");
    assert!(!h.state().automation_input, "the write leaves the input origin as it found it");
}

/// An untouched OK on a second document leaves the first document's staged text where it was, so it still reaches the
/// first document at Done (CodeRabbit on #26337).
#[test]
fn an_untouched_ok_on_another_document_keeps_the_first_documents_staged_text() {
    let mut h = print_dialog_describing("Harbour at dawn");
    let first = h.state().session.active().expect("a document").doc.id;
    press_edit(&mut h);
    type_over(&mut h, "Pier at dusk");
    click(&mut h, "OK");
    h.state_mut().run("file.new", json!({"width": 50, "height": 50, "name": "Other"})).expect("a second document");
    press_edit(&mut h);
    click(&mut h, "OK");
    let staged =
        h.state().framework.dialogs.get::<super::HostedPrint>().expect("the Print dialog").fields().text(super::DESCRIPTION_PENDING).map(str::to_owned);
    assert_eq!(staged.as_deref(), Some("Pier at dusk"), "the first document's text is still staged");
    let index = h.state().session.documents().iter().position(|state| state.doc.id == first).expect("the first document is open");
    assert!(h.state_mut().session.set_active(index));
    h.run_steps(3);
    click(&mut h, "Done");
    assert_eq!(description(&h), "Pier at dusk", "and it is written to the first document");
}

/// Reopening Edit Description over text an automation client confirmed and pressing OK without a change keeps that
/// text under the client's authority: a local OK is not an edit, so Done still cannot write it for a client that may
/// not edit File Info (CodeRabbit on #26337).
#[test]
fn a_local_ok_on_an_unchanged_automation_draft_keeps_the_clients_authority() {
    let mut h = print_dialog_describing("Harbour at dawn");
    h.state_mut().services.automation_command = Some(Box::new(|id, _| {
        if id == "file.fileInfo" {
            Err(photocraft_engine::EngineError::Automation {
                code: photocraft_engine::error::AutomationErrorCode::PathNotAuthorized,
                message: "command denied".into(),
            })
        } else {
            Ok(())
        }
    }));
    press_edit(&mut h);
    type_over(&mut h, "Pier at dusk");
    h.state_mut().automation_input = true;
    click(&mut h, "OK");
    h.state_mut().automation_input = false;
    let reopened = press_edit(&mut h);
    assert_eq!(reopened["description"], json!("Pier at dusk"), "Edit... shows the staged text: {reopened}");
    click(&mut h, "OK");
    click(&mut h, "Done");
    assert_eq!(description(&h), "Harbour at dawn", "the local OK on the untouched draft does not launder it");
}

/// A policy that lets File Info through and refuses `denied`.
fn deny(h: &mut H, denied: &'static str) {
    h.state_mut().services.automation_command = Some(Box::new(move |id, _| {
        if id == denied {
            Err(photocraft_engine::EngineError::Automation {
                code: photocraft_engine::error::AutomationErrorCode::PathNotAuthorized,
                message: "command denied".into(),
            })
        } else {
            Ok(())
        }
    }));
}

/// A client that sets the Description field (no OK of its own) and a person who then presses OK: the text is the
/// client's, so Done writes it only if the client may edit File Info (CodeRabbit on #26337).
#[test]
fn text_a_client_set_in_the_field_keeps_the_clients_authority_when_a_person_presses_ok() {
    let mut h = print_dialog_describing("Harbour at dawn");
    deny(&mut h, "file.fileInfo");
    press_edit(&mut h);
    let id = h.state().framework.dialogs.get::<super::DescriptionDialog>().map(craft::ui::dialog::StackDialog::id).expect("the dialog");
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "description", json!("Pier at dusk")).expect("the field takes the text");
    h.run_steps(3);
    click(&mut h, "OK");
    click(&mut h, "Done");
    assert_eq!(description(&h), "Harbour at dawn", "a person's OK does not give the client's text the local user's authority");
}

/// A Print an automation client answers is judged as `file.print` before the staged description is written: a client
/// allowed to edit File Info but not to print leaves no File Info change behind (CodeRabbit on #26337).
#[test]
fn a_print_the_policy_refuses_leaves_the_description_unwritten() {
    let mut h = print_dialog_describing("Harbour at dawn");
    deny(&mut h, "file.print");
    press_edit(&mut h);
    type_over(&mut h, "Pier at dusk");
    click(&mut h, "OK");
    h.state_mut().automation_input = true;
    click(&mut h, "Print");
    h.state_mut().automation_input = false;
    assert_eq!(description(&h), "Harbour at dawn", "the refused print wrote nothing");
}

/// File Info's description changes while Edit Description is open, and the field is accepted as it was shown: that is no
/// edit, so Done does not write the old text over the newer description (CodeRabbit on #26337).
#[test]
fn an_untouched_ok_after_the_description_changed_meanwhile_does_not_overwrite_it() {
    let mut h = print_dialog_describing("Harbour at dawn");
    press_edit(&mut h);
    h.state_mut().run("file.fileInfo", json!({ "description": "Newer text" })).expect("File Info on the same document");
    click(&mut h, "OK");
    click(&mut h, "Done");
    assert_eq!(description(&h), "Newer text", "the field's untouched text is not staged");
}

/// The same, when the field differs from what it opened on only by surrounding whitespace (CodeRabbit on #26337).
#[test]
fn a_whitespace_only_edit_after_the_description_changed_meanwhile_does_not_overwrite_it() {
    let mut h = print_dialog_describing("Harbour at dawn");
    press_edit(&mut h);
    type_over(&mut h, "Harbour at dawn \n");
    h.state_mut().run("file.fileInfo", json!({ "description": "Newer text" })).expect("File Info on the same document");
    click(&mut h, "OK");
    click(&mut h, "Done");
    assert_eq!(description(&h), "Newer text", "a whitespace-only edit is not staged");
}
