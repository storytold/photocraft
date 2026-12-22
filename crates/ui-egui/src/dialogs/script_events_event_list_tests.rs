//! #26524: Script Events Manager lists the event names but sends their command ids.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::*;

#[test]
fn event_list_shows_the_names_in_order_and_keeps_the_command_ids() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 1000.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let id = open_script_events(h.state_mut());
    let ctx = h.ctx.clone();
    let mut expected = vec![
        ("startApplication", "Start Application"),
        ("newDocument", "New Document"),
        ("openDocument", "Open Document"),
        ("saveDocument", "Save Document"),
        ("closeDocument", "Close Document"),
        ("print", "Print Document"),
        ("export", "Export Document"),
        ("everything", "Everything"),
    ];
    // #26525 adds one event independently. Check its exact name and position once registered.
    if photocraft_engine::automate_cmds::EVENTS.iter().any(|(id, _)| *id == "startSaveDocument") {
        expected.insert(3, ("startSaveDocument", "Start Save Document"));
    }
    for &(event, name) in &expected {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, "event", json!(event)).unwrap();
        h.run_steps(3);
        assert_eq!(h.get_by_role_and_label(Role::ComboBox, tl!("Event")).accesskit_node().value().as_deref(), Some(tl!(name)));
    }
    h.get_by_role_and_label(Role::ComboBox, tl!("Event")).click();
    h.run_steps(3);
    let shown: Vec<_> = h.query_all_by_role(Role::ListBoxOption).map(|n| n.accesskit_node().label().unwrap()).collect();
    // "Add an Event..." ends the list (#26531).
    let mut names: Vec<_> = expected.into_iter().map(|(_, name)| tl!(name)).collect();
    names.push(tl!("Add an Event..."));
    assert_eq!(shown, names);
}

#[test]
fn every_opening_starts_on_start_application_even_after_binding_another_event() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    let id = open_script_events(&mut app);
    let form = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    assert_eq!(form.fields().text("event"), Some("startApplication"));
    assert!(app.framework.dialogs.cancel_by_id(&ctx, id));

    app.session.execute(SCRIPT_EVENTS, json!({"add": {"event": "export", "script": "export.js"}})).unwrap();
    // A previous version could also have saved the selected event with the form.
    let mut saved = DialogFields::new();
    saved.set("event", FieldValue::Text("export".into()));
    set_saved_value(&ctx, &SaveKey::named(params::memory_scope(SCRIPT_EVENTS)), Some(saved));
    let id = open_script_events(&mut app);
    let form = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    assert_eq!(form.fields().text("event"), Some("startApplication"));
    assert_eq!(app.session.prefs().script_events.bindings[0].event, "export");
}
