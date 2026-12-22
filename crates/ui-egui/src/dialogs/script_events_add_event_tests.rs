//! #26531: Script Events Manager's "Add an Event..." opens a sub-dialog that adds a custom event, kept in preferences.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::automate_cmds::{EVENT_LABEL_TAKEN, EVENTS, NO_EVENT_LABEL, NO_EVENT_NAME};

use super::*;

/// A command a custom event can name.
const FLIP: &str = "image.imageRotation.flipCanvasHorizontal";

fn set(app: &mut PhotocraftApp, id: DialogId, field: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, field, value).unwrap_or_else(|e| panic!("{field}: {e}"));
}

/// The Event the open Script Events Manager `id` holds.
fn event(app: &PhotocraftApp, id: DialogId) -> Option<String> {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(|form| form.fields().text("event").map(str::to_owned))
}

/// The open "Add an Event" sub-dialog.
fn sub_dialog(app: &PhotocraftApp) -> Option<DialogId> {
    app.framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(ADD_EVENT)).map(|d| d.id)
}

/// The messages of the open alerts.
fn alerts(app: &PhotocraftApp) -> Vec<String> {
    app.framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .filter(|d| d.key.as_deref() == Some("alert"))
        .filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string))
        .collect()
}

/// Chooses "Add an Event..." in the form `id` after `before`, and answers the pass.
fn choose_add_an_event(app: &mut PhotocraftApp, id: DialogId, before: &str) -> DialogId {
    let ctx = app.ctx().clone();
    set(app, id, "event", json!(before));
    crate::dialogs::take_results(app, &ctx);
    set(app, id, "event", json!(ADD_AN_EVENT));
    crate::dialogs::take_results(app, &ctx);
    sub_dialog(app).expect("Add an Event... opens the sub-dialog")
}

#[test]
fn add_an_event_opens_the_sub_dialog_and_cancel_keeps_the_entry_chosen_before() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    let id = open_script_events(&mut app);
    let sub = choose_add_an_event(&mut app, id, "export");
    // The list is back on the entry chosen before, so the form never holds the "Add an Event..." entry itself.
    assert_eq!(event(&app, id).as_deref(), Some("export"));
    crate::dialogs::cancel(&mut app, &ctx, sub).unwrap();
    assert!(sub_dialog(&app).is_none());
    assert_eq!(event(&app, id).as_deref(), Some("export"));
    assert!(app.session.prefs().script_events.custom.is_empty());
}

#[test]
fn ok_asks_for_the_event_name_then_the_label_and_keeps_the_sub_dialog_open() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    let id = open_script_events(&mut app);
    let sub = choose_add_an_event(&mut app, id, "print");
    assert_eq!(crate::dialogs::confirm(&mut app, &ctx, sub), Err(tl!(NO_EVENT_NAME).to_string()));
    assert_eq!(alerts(&app), [tl!(NO_EVENT_NAME)]);
    assert_eq!(sub_dialog(&app), Some(sub));
    set(&mut app, sub, EVENT_NAME, json!("Flip Name"));
    assert_eq!(crate::dialogs::confirm(&mut app, &ctx, sub), Err(tl!(NO_EVENT_LABEL).to_string()));
    assert!(alerts(&app).iter().any(|message| message == tl!(NO_EVENT_LABEL)));
    assert_eq!(sub_dialog(&app), Some(sub));
    assert!(app.session.prefs().script_events.custom.is_empty());
}

#[test]
fn ok_keeps_the_event_and_chooses_it_by_its_descriptive_label() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    let id = open_script_events(&mut app);
    let sub = choose_add_an_event(&mut app, id, "print");
    set(&mut app, sub, EVENT_NAME, json!("Flip Name"));
    set(&mut app, sub, EVENT_LABEL, json!(FLIP));
    crate::dialogs::confirm(&mut app, &ctx, sub).unwrap();
    assert!(sub_dialog(&app).is_none());
    let custom = &app.session.prefs().script_events.custom;
    assert_eq!(custom.len(), 1);
    assert_eq!((custom[0].name.as_str(), custom[0].label.as_str()), ("Flip Name", FLIP));
    // The form now holds the new entry under its Descriptive Label, the event a binding stores.
    assert_eq!(event(&app, id).as_deref(), Some(FLIP));
}

/// The names the Event list shows, in order; the list is closed again afterwards.
fn shown_events(h: &mut Harness<'_, Box<PhotocraftApp>>) -> Vec<String> {
    h.get_by_role_and_label(Role::ComboBox, tl!("Event")).click();
    h.run_steps(3);
    let shown = h.query_all_by_role(Role::ListBoxOption).map(|n| n.accesskit_node().label().unwrap_or_default()).collect();
    // A second click closes the list again.
    h.get_by_role_and_label(Role::ComboBox, tl!("Event")).click();
    h.run_steps(3);
    shown
}

#[test]
fn a_new_entry_shows_its_name_below_add_an_event_then_after_everything_from_the_next_open() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 1000.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let ctx = h.ctx.clone();
    let id = open_script_events(h.state_mut());
    h.run_steps(3);
    let builtin = shown_events(&mut h);
    assert_eq!(builtin.len(), EVENTS.len() + 1);
    assert_eq!(builtin.last().map(String::as_str), Some(tl!("Add an Event...")));

    let sub = choose_add_an_event(h.state_mut(), id, "print");
    set(h.state_mut(), sub, EVENT_NAME, json!("Flip Name"));
    set(h.state_mut(), sub, EVENT_LABEL, json!(FLIP));
    crate::dialogs::confirm(h.state_mut(), &ctx, sub).unwrap();
    h.run_steps(3);
    // The list shows the Event Name, not the stored Descriptive Label.
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, tl!("Event")).accesskit_node().value().as_deref(), Some("Flip Name"));
    let mut after_adding = builtin.clone();
    after_adding.push("Flip Name".to_owned());
    assert_eq!(shown_events(&mut h), after_adding);

    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    open_script_events(h.state_mut());
    h.run_steps(3);
    let mut next_open = builtin.clone();
    next_open.insert(EVENTS.len(), "Flip Name".to_owned());
    assert_eq!(shown_events(&mut h), next_open);
}

#[test]
fn a_label_the_event_list_already_stores_is_refused_and_the_sub_dialog_stays_open() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    let id = open_script_events(&mut app);
    let sub = choose_add_an_event(&mut app, id, "print");
    set(&mut app, sub, EVENT_NAME, json!("Other"));
    // A built-in event, then the "Add an Event..." entry itself, which would open the sub-dialog on every pass.
    for label in ["everything", ADD_AN_EVENT] {
        set(&mut app, sub, EVENT_LABEL, json!(label));
        assert_eq!(crate::dialogs::confirm(&mut app, &ctx, sub), Err(tl!(EVENT_LABEL_TAKEN).to_string()), "{label}");
        assert_eq!(sub_dialog(&app), Some(sub));
    }
    assert!(alerts(&app).iter().any(|message| message == tl!(EVENT_LABEL_TAKEN)));
    assert!(app.session.prefs().script_events.custom.is_empty());
}

#[test]
fn cancelling_the_manager_closes_the_sub_dialog() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    let id = open_script_events(&mut app);
    let sub = choose_add_an_event(&mut app, id, "print");
    set(&mut app, sub, EVENT_NAME, json!("Flip Name"));
    set(&mut app, sub, EVENT_LABEL, json!(FLIP));
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    crate::dialogs::take_results(&mut app, &ctx);
    assert!(sub_dialog(&app).is_none(), "the sub-dialog cannot add an event after its manager closed");
    assert!(app.session.prefs().script_events.custom.is_empty());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn automation_confirming_the_sub_dialog_is_judged_as_the_manager_command() {
    use std::sync::{Arc, Mutex};

    let judged = Arc::new(Mutex::new(Vec::new()));
    let seen = judged.clone();
    let services = crate::Services {
        automation_command: Some(Box::new(move |id, params| {
            seen.lock().unwrap().push((id.to_owned(), params.clone()));
            Err(photocraft_engine::EngineError::Other("refused".into()))
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    let ctx = app.ctx().clone();
    let id = open_script_events(&mut app);
    let sub = choose_add_an_event(&mut app, id, "print");
    set(&mut app, sub, EVENT_NAME, json!("Flip Name"));
    set(&mut app, sub, EVENT_LABEL, json!(FLIP));
    app.automation_input = true;
    assert!(crate::dialogs::confirm(&mut app, &ctx, sub).is_err());
    assert_eq!(*judged.lock().unwrap(), [(SCRIPT_EVENTS.to_owned(), json!({"addEvent": {"name": "Flip Name", "label": FLIP}}))]);
    assert!(app.session.prefs().script_events.custom.is_empty(), "a refused confirm keeps no event");
}
