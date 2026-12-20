//! Original synthetic source-form regressions for #13908; no external samples.
use super::COMMAND;
use crate::{PhotocraftApp, Services};
use craft::host::{PickId, PickKind, Picked, ScriptedFiles};
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use egui::accesskit::{Role, Toggled};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness(document: bool) -> Result<(H, DialogId, Arc<ScriptedFiles>), String> {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services { files: Some(files.clone()), ..Default::default() });
    if document {
        app.run("file.new", json!({"width": 40, "height": 20}))?;
    }
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({}))?;
    let id = app.framework.dialogs.stack().top().ok_or("missing form")?;
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 1800.0)).with_context(ctx).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            app.poll_file_dialog();
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    Ok((h, id, files))
}

fn fields(h: &H, id: DialogId) -> Result<&DialogFields, String> {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|d| d.fields()).ok_or_else(|| "missing Image Processor form".into())
}
fn set(h: &mut H, id: DialogId, key: &str, value: Value) -> Result<(), String> {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value)?;
    h.run_steps(3);
    Ok(())
}
fn click(h: &mut H, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(4);
}
fn disabled(h: &H, role: Role, label: &str) -> bool {
    h.get_by_role_and_label(role, label).accesskit_node().is_disabled()
}
fn checked(h: &H, label: &str) -> bool {
    h.get_by_role_and_label(Role::RadioButton, label).accesskit_node().toggled() == Some(Toggled::True)
}

#[test]
fn the_first_form_uses_a_folder_and_four_numbered_native_sections() -> Result<(), String> {
    let (h, id, _) = harness(true)?;
    assert_eq!(fields(&h, id)?.text("source"), Some("folder"));
    assert_eq!(fields(&h, id)?.text("input"), Some(""));
    assert!(checked(&h, "Use a folder"));
    assert!(!checked(&h, "Use Open Images"));
    assert!(h.query_all_by_role(Role::ComboBox).all(|n| n.accesskit_node().label().as_deref() != Some("Source")));
    for label in ["1. Select the images to process", "2. Select location to save processed images", "3. File Type", "4. Preferences"] {
        assert!(h.query_by_role_and_label(Role::Heading, label).is_some(), "the rendered form includes heading {label}");
    }
    assert!(h.query_by_role_and_label(Role::Label, "No images have been selected").is_some());
    Ok(())
}

#[test]
fn no_document_disables_the_open_choice_and_refuses_a_forced_open_source() -> Result<(), String> {
    let (mut h, id, files) = harness(false)?;
    assert!(disabled(&h, Role::RadioButton, "Use Open Images"));
    assert!(!disabled(&h, Role::Button, "Select Folder…"));
    set(&mut h, id, "source", json!("open"))?;
    let ctx = h.ctx.clone();
    assert!(crate::dialogs::confirm(h.state_mut(), &ctx, id).is_err());
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some());
    assert!(h.state().session.documents().is_empty());
    assert!(files.requests().is_empty());
    Ok(())
}

#[test]
fn open_documents_disables_but_keeps_the_folder_controls_and_values() -> Result<(), String> {
    let (mut h, id, files) = harness(true)?;
    set(&mut h, id, "input", json!("synthetic/source"))?;
    set(&mut h, id, "includeSubfolders", json!(true))?;
    click(&mut h, Role::RadioButton, "Use Open Images");
    assert_eq!(fields(&h, id)?.text("source"), Some("open"));
    assert!(disabled(&h, Role::Button, "Select Folder…"));
    assert!(disabled(&h, Role::CheckBox, "Include All sub-folders"));
    assert!(h.query_by_label("synthetic/source").is_some());
    assert_eq!(fields(&h, id)?.text("input"), Some("synthetic/source"));
    assert_eq!(fields(&h, id)?.bool("includeSubfolders"), Some(true));
    assert!(files.requests().is_empty());
    click(&mut h, Role::RadioButton, "Use a folder");
    assert!(!disabled(&h, Role::Button, "Select Folder…"));
    assert!(!disabled(&h, Role::CheckBox, "Include All sub-folders"));
    assert_eq!(fields(&h, id)?.text("input"), Some("synthetic/source"));
    Ok(())
}

#[test]
fn the_real_folder_picker_applies_a_path_and_cancel_keeps_the_form_unchanged() -> Result<(), String> {
    let (mut h, id, files) = harness(true)?;
    click(&mut h, Role::Button, "Select Folder…");
    let request = files.requests().pop().ok_or("missing real folder request")?;
    assert_eq!(request.kind, PickKind::Folder);
    files.answer(Picked::Paths(vec![PathBuf::from("synthetic/source")])).ok_or("no pending folder picker")?;
    h.run_steps(4);
    assert_eq!(fields(&h, id)?.text("input"), Some("synthetic/source"));
    let before = fields(&h, id)?.clone();
    click(&mut h, Role::Button, "Select Folder…");
    files.answer(Picked::Cancelled).ok_or("no pending folder picker")?;
    h.run_steps(4);
    assert_eq!(fields(&h, id)?, &before);
    assert_eq!(h.state().framework.dialogs.stack().top(), Some(id));
    Ok(())
}

#[test]
fn legacy_current_xml_is_preserved_and_named_without_a_third_radio() -> Result<(), String> {
    let (mut h, id, files) = harness(true)?;
    let before = h.state().session.active().ok_or("missing document")?.doc.clone();
    let mut legacy = fields(&h, id)?.clone();
    legacy.set("source", "current");
    let bytes = super::settings::encode(&legacy)?;
    click(&mut h, Role::Button, "Load…");
    files.answer(Picked::Contents(vec![("legacy.xml".to_owned(), bytes)])).ok_or("no pending settings picker")?;
    h.run_steps(4);
    assert_eq!(fields(&h, id)?.text("source"), Some("current"));
    assert!(!checked(&h, "Use Open Images") && !checked(&h, "Use a folder"));
    assert_eq!(h.query_all_by_role(Role::RadioButton).count(), 2);
    assert!(h.query_by_label("Using the current document from loaded settings.").is_some());
    click(&mut h, Role::Button, "Cancel");
    assert!(Arc::ptr_eq(&h.state().session.active().ok_or("missing document")?.doc, &before));
    Ok(())
}

#[test]
fn an_old_folder_answer_cannot_change_a_reopened_form() -> Result<(), String> {
    let (mut h, _, files) = harness(true)?;
    click(&mut h, Role::Button, "Select Folder…");
    assert_eq!(files.requests().len(), 1);
    assert_eq!(files.open(), 1, "the first picker has not answered");
    click(&mut h, Role::Button, "Cancel");
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({}))?;
    h.run_steps(4);
    let next = h.state().framework.dialogs.stack().top().ok_or("missing replacement")?;
    click(&mut h, Role::Button, "Select Folder…");
    assert_eq!(files.requests().len(), 2, "the new form can pick before the closed form receives an answer");
    assert_eq!(files.open(), 1, "only the replacement pick waits");
    // This fresh ScriptedFiles allocates sequential tickets, starting at 1.
    assert!(!files.answer_to(PickId(1), Picked::Paths(vec![PathBuf::from("stale/source")])));
    h.run_steps(4);
    assert_eq!(fields(&h, next)?.text("input"), Some(""));
    assert_eq!(fields(&h, next)?.text("source"), Some("folder"));
    assert_eq!(files.open(), 1, "the old answer did not end the replacement pick");
    assert!(files.answer_to(PickId(2), Picked::Paths(vec![PathBuf::from("fresh/source")])));
    h.run_steps(4);
    assert_eq!(fields(&h, next)?.text("input"), Some("fresh/source"));
    Ok(())
}

#[test]
fn closing_the_form_does_not_forget_the_settings_picker() -> Result<(), String> {
    let (mut h, _, files) = harness(true)?;
    click(&mut h, Role::Button, "Load…");
    assert_eq!(files.open(), 1);
    click(&mut h, Role::Button, "Cancel");
    assert_eq!(files.open(), 1, "a settings picker is not a source-folder picker");
    assert!(files.answer(Picked::Cancelled).is_some());
    h.run_steps(4);
    assert!(!h.state().file_dialog_open());
    Ok(())
}

#[test]
fn confirming_without_a_source_folder_keeps_the_form_and_document() -> Result<(), String> {
    let (mut h, id, files) = harness(true)?;
    let before = fields(&h, id)?.clone();
    let doc = h.state().session.active().ok_or("missing document")?.doc.clone();
    let ctx = h.ctx.clone();
    assert!(crate::dialogs::confirm(h.state_mut(), &ctx, id).is_err());
    assert_eq!(fields(&h, id)?, &before);
    assert!(Arc::ptr_eq(&h.state().session.active().ok_or("missing document")?.doc, &doc));
    assert!(files.requests().is_empty());
    Ok(())
}

#[test]
fn open_source_availability_tracks_documents_without_remapping_the_chosen_source() -> Result<(), String> {
    let (mut h, id, _) = harness(false)?;
    assert!(disabled(&h, Role::RadioButton, "Use Open Images"));
    h.state_mut().run("file.new", json!({"width": 40, "height": 20}))?;
    h.run_steps(4);
    assert_eq!(h.state().framework.dialogs.stack().top(), Some(id));
    assert!(!disabled(&h, Role::RadioButton, "Use Open Images"));
    assert_eq!(fields(&h, id)?.text("source"), Some("folder"));
    click(&mut h, Role::RadioButton, "Use Open Images");
    assert_eq!(fields(&h, id)?.text("source"), Some("open"));
    h.state_mut().run("file.close", json!({}))?;
    h.run_steps(4);
    assert!(h.state().session.documents().is_empty());
    assert_eq!(h.state().framework.dialogs.stack().top(), Some(id));
    assert!(disabled(&h, Role::RadioButton, "Use Open Images"));
    assert_eq!(fields(&h, id)?.text("source"), Some("open"), "a disappearing mode is never silently remapped");
    let ctx = h.ctx.clone();
    assert!(crate::dialogs::confirm(h.state_mut(), &ctx, id).is_err());
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some());
    Ok(())
}
