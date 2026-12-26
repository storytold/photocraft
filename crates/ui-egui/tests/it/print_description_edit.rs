//! #26039: Printing Marks › Edit... opens the Edit Description dialog over the Print dialog; its OK writes the document's
//! File Info description, which a print with Description on carries.
use craft::ui::dialog::StackDialog as _;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::super::custom_paper_tests::{app_with_document_in_en_us, assert_no_system_listing, click, harness, set_fields};
use super::{DescriptionDialog, HostedPrint};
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

/// Opens the Print dialog again after it was answered.
fn reopen_print(h: &mut H) {
    assert!(h.state().framework.dialogs.get::<HostedPrint>().is_none(), "the Print dialog was answered");
    let app = h.state_mut();
    let id = photocraft_engine::print_cmds::with_spooler(|| super::open_print(app));
    assert_no_system_listing();
    // Never a job, as the fixtures set it.
    set_fields(h.state_mut(), id, json!({"dryRun": true}));
    // A new dialog draws its first pass hidden while it sizes itself, as at the harness start.
    h.run_steps(4);
}

/// The active document's revision, which every edit raises.
fn revision(h: &H) -> u64 {
    h.state().session.active().expect("a document").revision
}

/// Edit... opens on the description, Escape drops what was typed, OK stages it (a second Edit... shows it) and Done
/// writes it as one undoable change.
#[test]
fn ok_keeps_the_text_for_the_print_dialog_and_done_writes_it_as_one_undoable_change() {
    let mut h = print_dialog_describing("Harbour at dawn");
    let before = revision(&h);
    let values = press_edit(&mut h);
    assert_eq!(values["description"], json!("Harbour at dawn"), "{values}");
    let field = h.query_all_by_label("Description").find(|node| node.accesskit_node().role() == Role::MultilineTextInput);
    let field = field.expect("a multi-line Description field");
    assert!(field.is_focused(), "focus lands in the Description field");
    // The Print dialog under it has a Cancel of its own.
    let buttons = |label: &str| h.query_all_by_label(label).filter(|node| node.accesskit_node().role() == Role::Button).count();
    assert!(buttons("OK") >= 1 && buttons("Cancel") >= 2, "the dialog names its OK and Cancel");

    type_over(&mut h, "Typed and dropped");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(dialog_values(&h).is_none(), "Escape closes the Edit Description dialog");
    assert_eq!(revision(&h), before, "Escape leaves the document as it was");
    let values = press_edit(&mut h);
    assert_eq!(values["description"], json!("Harbour at dawn"), "Escape stages nothing: {values}");

    type_over(&mut h, "Pier at dusk");
    click(&mut h, "OK");
    assert!(dialog_values(&h).is_none(), "OK closes the Edit Description dialog");
    assert!(h.state().framework.dialogs.get::<HostedPrint>().is_some(), "the Print dialog stays open");
    assert_eq!(description(&h), "Harbour at dawn", "nothing is written until the Print dialog is answered");
    let values = press_edit(&mut h);
    assert_eq!(values["description"], json!("Pier at dusk"), "Edit... shows the text typed before: {values}");
    click(&mut h, "OK");
    click(&mut h, "Done");
    assert_eq!(description(&h), "Pier at dusk", "Done writes the File Info description");
    h.state_mut().run("edit.undo", json!({})).expect("the change can be undone");
    assert_eq!(description(&h), "Harbour at dawn", "one undo restores the description");
}

/// Answers that are no edit leave the document as it was (the review bots on #26337): Cancel of the Print dialog after
/// OK, and text that differs from what the field opened on only by surrounding whitespace (File Info trims what it
/// stores), also when the description changed while the editor was open.
#[test]
fn cancel_and_a_whitespace_only_edit_write_nothing() {
    let mut h = print_dialog_describing("Harbour at dawn");
    let before = revision(&h);
    press_edit(&mut h);
    type_over(&mut h, "Pier at dusk");
    click(&mut h, "OK");
    click(&mut h, "Cancel");
    assert_eq!(description(&h), "Harbour at dawn", "Cancel of the Print dialog drops the staged text");
    assert_eq!(revision(&h), before, "the document is as it was");

    reopen_print(&mut h);
    press_edit(&mut h);
    type_over(&mut h, "Harbour at dawn \n");
    click(&mut h, "OK");
    click(&mut h, "Done");
    assert_eq!(revision(&h), before, "trailing whitespace is no edit");

    reopen_print(&mut h);
    press_edit(&mut h);
    type_over(&mut h, "Harbour at dawn \n");
    h.state_mut().run("file.fileInfo", json!({ "description": "Newer text" })).expect("File Info on the same document");
    click(&mut h, "OK");
    click(&mut h, "Done");
    assert_eq!(description(&h), "Newer text", "a whitespace-only edit is not staged over the newer description");
}

/// The text belongs to the document Edit... was pressed on, even if another one became active meanwhile (an automation
/// client's `document.activate`): an untouched OK on the other one leaves it staged, and Done writes it once its own
/// document is active again. A Print answered while the other one is active writes to neither and is not sent, so no
/// job goes out without the confirmed text (CodeRabbit on #26337).
#[test]
fn text_typed_for_one_document_is_written_to_that_document_only() {
    let mut h = print_dialog_describing("Harbour at dawn");
    let first = h.state().session.active().expect("a document").doc.id;
    press_edit(&mut h);
    type_over(&mut h, "Pier at dusk");
    h.state_mut().run("file.new", json!({"width": 50, "height": 50, "name": "Other"})).expect("a second document");
    h.state_mut().run("file.fileInfo", json!({ "description": "Other's own" })).expect("File Info on the second");
    let other = h.state().session.active().expect("a document").doc.id;
    assert_ne!(other, first);
    click(&mut h, "OK");
    let values = press_edit(&mut h);
    assert_eq!(values["description"], json!("Other's own"), "Edit... shows the active document's description: {values}");
    click(&mut h, "OK");
    assert_eq!(staged(&h).as_deref(), Some("Pier at dusk"), "the first document's text is still staged");
    activate(&mut h, first);
    click(&mut h, "Done");
    assert_eq!(description(&h), "Pier at dusk", "it is written to the first document");

    reopen_print(&mut h);
    press_edit(&mut h);
    type_over(&mut h, "Lamps at night");
    click(&mut h, "OK");
    activate(&mut h, other);
    let last_print = h.state().session.file_menu.last_print.clone();
    h.state_mut().session.file_menu.last_print = None;
    click(&mut h, "Print");
    assert!(last_print.is_some() && h.state().session.file_menu.last_print.is_none(), "Done remembered its settings, the refused print none");
    assert!(h.state().framework.dialogs.get::<HostedPrint>().is_none(), "Print answers the dialog");
    assert!(h.state().ui.status_error && h.state().ui.status.contains("nothing was printed"), "the print is not sent: {}", h.state().ui.status);
    assert_eq!(description(&h), "Other's own", "the active document is not written to");
    activate(&mut h, first);
    assert_eq!(description(&h), "Pier at dusk", "nor is the first one");
}

/// The text the open Print dialog holds for its answer.
fn staged(h: &H) -> Option<String> {
    h.state().framework.dialogs.get::<HostedPrint>().expect("the Print dialog").fields().text(super::DESCRIPTION_PENDING).map(str::to_owned)
}

/// Makes the open document `id` the active one.
fn activate(h: &mut H, id: photocraft_doc::DocId) {
    let index = h.state().session.documents().iter().position(|state| state.doc.id == id).expect("the document is open");
    assert!(h.state_mut().session.set_active(index));
    h.run_steps(3);
}

/// A policy that refuses the command `denied` and lets the others through.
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

/// Text an automation client confirmed or set in the field is judged as that client's own File Info edit even when the
/// local user presses OK on it unchanged, and Done: a client not allowed to edit File Info cannot get its text written
/// that way (CodeRabbit on #26337).
#[test]
fn a_clients_text_keeps_the_clients_authority_when_a_person_presses_ok_and_done() {
    let mut h = print_dialog_describing("Harbour at dawn");
    deny(&mut h, "file.fileInfo");
    press_edit(&mut h);
    type_over(&mut h, "Pier at dusk");
    h.state_mut().automation_input = true;
    click(&mut h, "OK");
    h.state_mut().automation_input = false;
    let reopened = press_edit(&mut h);
    assert_eq!(reopened["description"], json!("Pier at dusk"), "Edit... shows the staged text: {reopened}");
    click(&mut h, "OK");
    click(&mut h, "Done");
    assert_eq!(description(&h), "Harbour at dawn", "the local OK and Done do not launder the client's text");
    assert!(!h.state().automation_input, "the write leaves the input origin as it found it");
}

/// The same when the client only set the field and a person pressed OK; and a Print a client answers is judged as
/// `file.print` before the staged description is written, so a client allowed to edit File Info but not to print leaves
/// no File Info change behind (CodeRabbit on #26337).
#[test]
fn a_clients_field_edit_and_a_refused_print_leave_the_description_unwritten() {
    let mut h = print_dialog_describing("Harbour at dawn");
    deny(&mut h, "file.print");
    press_edit(&mut h);
    type_over(&mut h, "Pier at dusk");
    click(&mut h, "OK");
    assert_eq!(staged(&h).as_deref(), Some("Pier at dusk"));
    h.state_mut().automation_input = true;
    click(&mut h, "Print");
    h.state_mut().automation_input = false;
    assert!(h.state().ui.status.contains("command denied"), "the policy refused the print: {}", h.state().ui.status);
    assert_eq!(description(&h), "Harbour at dawn", "the refused print wrote nothing");

    reopen_print(&mut h);
    deny(&mut h, "file.fileInfo");
    press_edit(&mut h);
    let id = h.state().framework.dialogs.get::<DescriptionDialog>().map(craft::ui::dialog::StackDialog::id).expect("the dialog");
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "description", json!("Set by the client")).expect("the field takes the text");
    h.run_steps(3);
    click(&mut h, "OK");
    assert_eq!(staged(&h).as_deref(), Some("Set by the client"), "OK takes the client's text");
    h.state_mut().ui.status.clear();
    click(&mut h, "Done");
    assert!(h.state().ui.status.contains("command denied"), "the policy refused the write: {}", h.state().ui.status);
    assert_eq!(description(&h), "Harbour at dawn", "a person's OK does not give the client's text the local user's authority");
}
