//! #26763: in the Actions panel, Delete on a set (the menu row, the trash button, a drag to it, or a range of sets)
//! asks first, then deletes the set and its actions; Cancel keeps them. Set Options… renames the set.

use super::*;
use craft::automation::ui::actions::ActionSelection;
use craft::ui::dialog::{DialogId, StackDialog, StandardPrompt};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_engine::actions_cmds::ActionsExt;

/// Actions A and B in set "Watermark", C in set "Other".
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    for (name, set) in [("A", "Watermark"), ("B", "Watermark"), ("C", "Other")] {
        let action = Action { name: name.into(), steps: vec![craft::automation::actions::ActionStep::new("view.zoomIn", json!({}))], ..Default::default() };
        app.session.actions_mut().list.push(action).unwrap();
        app.run("actions.assignSet", json!({"action": name, "set": set})).unwrap();
    }
    app
}

fn names(app: &PhotocraftApp) -> Vec<String> {
    app.session.actions().list.actions().iter().map(|a| a.name.clone()).collect()
}

fn sets(app: &PhotocraftApp) -> Vec<String> {
    photocraft_engine::actions_edit_cmds::set_names(&app.session)
}

fn question(app: &PhotocraftApp) -> DialogId {
    app.framework.dialogs.get::<StandardPrompt>().map(StackDialog::id).expect("the question is open")
}

fn answer(app: &mut PhotocraftApp, ok: bool) {
    let (id, ctx) = (question(app), app.ctx().clone());
    if ok { crate::dialogs::confirm(app, &ctx, id).unwrap() } else { crate::dialogs::cancel(app, &ctx, id).unwrap() }
}

#[test]
fn delete_on_a_set_asks_then_deletes_it_and_its_actions() {
    let mut app = app();
    apply_actions_events(&mut app, vec![ActionsEvent::Delete(ActionSelection::Set("Watermark".into()))]);
    assert_eq!(names(&app), ["A", "B", "C"], "nothing goes before the answer");
    answer(&mut app, true);
    assert_eq!(names(&app), ["C"]);
    assert_eq!(sets(&app), ["Other"]);
}

#[test]
fn cancel_keeps_the_set() {
    let mut app = app();
    apply_actions_events(&mut app, vec![ActionsEvent::Delete(ActionSelection::Set("Watermark".into()))]);
    answer(&mut app, false);
    assert_eq!(names(&app), ["A", "B", "C"]);
    assert_eq!(sets(&app), ["Watermark", "Other"]);
}

#[test]
fn a_range_of_sets_is_one_question() {
    let mut app = app();
    apply_actions_events(&mut app, vec![ActionsEvent::DeleteSets(vec!["Watermark".into(), "Other".into()])]);
    answer(&mut app, true);
    assert!(names(&app).is_empty());
    assert!(sets(&app).is_empty());
}

#[test]
fn set_options_renames_the_set() {
    let mut app = app();
    apply_actions_events(&mut app, vec![ActionsEvent::SetOptions("Watermark".into())]);
    let id = app.framework.dialogs.get::<HostedParamDialog>().map(StackDialog::id).expect("Set Options is open");
    let ctx = app.ctx().clone();
    app.framework.dialogs.get_mut::<HostedParamDialog>().unwrap().set_json_field(&ctx, "name", json!("Stamps")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(sets(&app), ["Stamps", "Other"]);
    assert_eq!(app.ui.actions.panel.selected, Some(ActionSelection::Set("Stamps".into())));
}

#[test]
fn a_closed_set_stays_closed_when_renamed_and_is_forgotten_when_deleted() {
    let mut app = app();
    app.ui.actions.panel.settings.collapsed_sets = vec!["Watermark".into(), "Other".into()];
    apply_actions_events(&mut app, vec![ActionsEvent::SetOptions("Watermark".into())]);
    let id = app.framework.dialogs.get::<HostedParamDialog>().map(StackDialog::id).expect("Set Options is open");
    let ctx = app.ctx().clone();
    app.framework.dialogs.get_mut::<HostedParamDialog>().unwrap().set_json_field(&ctx, "name", json!("Stamps")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(app.ui.actions.panel.settings.collapsed_sets, ["Stamps", "Other"]);

    apply_actions_events(&mut app, vec![ActionsEvent::Delete(ActionSelection::Set("Stamps".into()))]);
    answer(&mut app, true);
    assert_eq!(app.ui.actions.panel.settings.collapsed_sets, ["Other"]);
}
