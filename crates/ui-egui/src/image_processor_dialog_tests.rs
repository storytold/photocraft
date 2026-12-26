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

fn paints_badge_ring(shape: &egui::Shape, badge: egui::Rect) -> bool {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().any(|shape| paints_badge_ring(shape, badge)),
        egui::Shape::Circle(circle) => badge.contains(circle.center) && circle.radius > 0.0 && !circle.stroke.is_empty(),
        _ => false,
    }
}

#[test]
fn the_first_form_uses_a_folder_and_four_numbered_native_sections() -> Result<(), String> {
    let (h, id, _) = harness(true)?;
    assert_eq!(fields(&h, id)?.text("source"), Some("folder"));
    assert_eq!(fields(&h, id)?.text("input"), Some(""));
    assert!(checked(&h, "Use a folder"));
    assert!(!checked(&h, "Use Open Images"));
    assert!(h.query_all_by_role(Role::ComboBox).all(|n| n.accesskit_node().label().as_deref() != Some("Source")));
    let mut previous = f32::NEG_INFINITY;
    for (number, label) in [("1", "Select the images to process"), ("2", "Select location to save processed images"), ("3", "File Type"), ("4", "Preferences")]
    {
        let badge = h.get_by_role_and_label(Role::Image, number).rect();
        let heading = h.get_by_role_and_label(Role::Heading, label).rect();
        assert!(h.output().shapes.iter().any(|paint| paints_badge_ring(&paint.shape, badge)), "{number} is circled");
        assert!(badge.right() <= heading.left() && heading.y_range().contains(badge.center().y), "{number} precedes {label} on its line");
        assert!(heading.top() >= previous, "{label} follows the previous section");
        previous = heading.bottom();
    }
    let open = h.get_by_role_and_label(Role::RadioButton, "Use Open Images").rect();
    let check = h.get_by_role_and_label(Role::CheckBox, "Include All sub-folders").rect();
    let folder = h.get_by_role_and_label(Role::RadioButton, "Use a folder").rect();
    let pick = h.get_by_role_and_label(Role::Button, "Select Folder…").rect();
    let path = h.get_by_role_and_label(Role::Label, "No images have been selected").rect();
    assert!(open.bottom() <= check.top() && check.bottom() <= folder.top());
    assert!(folder.right() <= pick.left() && pick.right() <= path.left());
    assert!(pick.y_range().contains(folder.center().y) && pick.y_range().contains(path.center().y));
    assert!(fields(&h, id)?.iter().all(|(key, _)| !key.starts_with("section:")));
    Ok(())
}

#[test]
fn arrows_stay_on_source_radios_and_tab_reaches_the_folder_picker() -> Result<(), String> {
    use egui::Key;

    let (mut h, _, files) = harness(true)?;
    h.get_by_role_and_label(Role::RadioButton, "Use a folder").focus();
    h.run_steps(3);
    for (key, role, label) in [
        (Key::ArrowUp, Role::RadioButton, "Use Open Images"),
        (Key::ArrowDown, Role::RadioButton, "Use a folder"),
        (Key::ArrowDown, Role::RadioButton, "Use a folder"),
        (Key::Tab, Role::CheckBox, "Include All sub-folders"),
        (Key::Tab, Role::Button, "Select Folder…"),
    ] {
        h.key_press(key);
        h.run_steps(3);
        assert!(h.get_by_role_and_label(role, label).is_focused(), "{key:?} should focus {label}");
    }
    assert!(checked(&h, "Use a folder"));
    h.key_press(Key::Space);
    h.run_steps(4);
    assert_eq!(files.requests().pop().ok_or("missing keyboard folder request")?.kind, PickKind::Folder);
    Ok(())
}

#[test]
fn the_source_controls_explain_the_folder_and_subfolder_choices_on_hover() -> Result<(), String> {
    let (mut h, _, _) = harness(true)?;
    for (role, label, help) in [
        (Role::CheckBox, "Include All sub-folders", "Also process images in nested source folders"),
        (Role::Button, "Select Folder…", "Choose the folder containing source images"),
    ] {
        let center = h.get_by_role_and_label(role, label).rect().center();
        h.hover_at(center);
        h.run_steps(45);
        assert!(h.query_by_role_and_label(Role::Tooltip, help).is_some(), "hovering {label} shows {help}");
    }
    let badge = h.get_by_role_and_label(Role::Image, "1").rect().center();
    h.hover_at(badge);
    h.run_steps(45);
    assert!(h.query_all_by_role(Role::Tooltip).next().is_none(), "a number badge has no tooltip");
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
    assert!(set(&mut h, id, "includeSubfolders", json!(false)).is_err());
    assert!(set(&mut h, id, "input", json!("ignored")).is_err());
    assert!(h.query_by_label("synthetic/source").is_some());
    assert_eq!(fields(&h, id)?.text("input"), Some("synthetic/source"));
    assert_eq!(fields(&h, id)?.bool("includeSubfolders"), Some(true));
    assert!(files.requests().is_empty());
    click(&mut h, Role::RadioButton, "Use a folder");
    assert!(!disabled(&h, Role::Button, "Select Folder…"));
    assert!(!disabled(&h, Role::CheckBox, "Include All sub-folders"));
    assert_eq!(fields(&h, id)?.text("input"), Some("synthetic/source"));
    click(&mut h, Role::CheckBox, "Include All sub-folders");
    assert_eq!(fields(&h, id)?.bool("includeSubfolders"), Some(false));
    assert!(checked(&h, "Use a folder"));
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
