//! #31291: the Content Credentials panel menu's Disable Content Credentials turns them off for the active document,
//! after the document tab menu's Yes/No question (#27779).

use craft::ui::runtime::commands::CommandState;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::content_credentials::PANEL;
use super::content_credentials_panel_tests::{COMMAND, DISABLE, H, app, commands, entries, flags, harness, history, open_menu, pick};
use super::registry;
use crate::{PhotocraftApp, Services};

/// Whether the Disable row's command is enabled.
fn enabled(app: &PhotocraftApp) -> bool {
    let entry = registry::entry(PANEL).expect("the panel is registered");
    let disable = commands(app).remove(0);
    let states = (entry.states)(app, entry.id);
    let state = states.iter().find(|(command, _)| *command == disable).map(|(_, state)| state.clone()).expect("the row has a state");
    assert!(state == CommandState::new() || state == CommandState::new().enabled(false), "{state:?}");
    state == CommandState::new()
}

fn asked(h: &H) -> bool {
    h.query_by_role_and_label(Role::Button, "Yes").is_some()
}

fn press(h: &mut H, button: &str) {
    h.get_by_role_and_label(Role::Button, button).click();
    h.run_steps(8);
}

#[test]
fn disable_is_enabled_only_while_the_active_document_has_content_credentials_on() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let none = app(Services::default(), &[]);
    assert!(!enabled(&none), "no document");

    let mut app = app(Services::default(), &["docA", "docB"]);
    let ctx = app.ctx().clone();
    assert!(!enabled(&app), "off");
    app.run(COMMAND, json!({"enabled": true})).unwrap();
    assert!(enabled(&app), "on");
    crate::menus::invoke(&mut app, &ctx, "window.document.0", json!({})).unwrap();
    assert!(!enabled(&app), "the other document has them off");
    crate::menus::invoke(&mut app, &ctx, "window.document.1", json!({})).unwrap();
    assert!(enabled(&app));
    app.run(COMMAND, json!({"document": 1, "enabled": false})).unwrap();
    assert!(!enabled(&app), "turned off from elsewhere");

    // The greyed row does nothing when its command is fired all the same.
    let disable = commands(&app).remove(0);
    assert!(registry::run_fired(&mut app, &ctx, &disable));
    assert_eq!(app.framework.dialogs.open_dialogs().len(), 0, "no question about a document that has them off");
}

#[test]
fn disable_asks_first_and_no_or_escape_leave_it_on() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(&["docA", "docB"]);
    for document in 0..2 {
        h.state_mut().run(COMMAND, json!({"document": document, "enabled": true})).unwrap();
    }
    h.run_steps(8);
    open_menu(&mut h);
    assert!(entries(&h).contains(&(DISABLE.to_owned(), true)));
    h.key_press(egui::Key::Escape);
    h.run_steps(6);

    pick(&mut h, DISABLE);
    assert!(asked(&h), "it asks first");
    assert!(h.query_by_role_and_label(Role::Button, "No").is_some());
    // The question is the document tab menu's (#27779), which names the document.
    assert!(h.query_by_label_contains("Turn off Content Credentials for “docB”?").is_some());
    assert_eq!(flags(h.state()), [true, true], "nothing changes before the answer");
    press(&mut h, "No");
    assert!(!asked(&h));
    assert_eq!(flags(h.state()), [true, true]);

    pick(&mut h, DISABLE);
    assert!(asked(&h));
    h.key_press(egui::Key::Escape);
    h.run_steps(8);
    assert!(!asked(&h));
    assert_eq!(flags(h.state()), [true, true], "Escape is No");
}

#[test]
fn yes_turns_them_off_for_that_document_only_without_a_history_state() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(&["docA", "docB"]);
    for document in 0..2 {
        h.state_mut().run(COMMAND, json!({"document": document, "enabled": true})).unwrap();
    }
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.run_steps(8);
    let before = history(h.state());

    pick(&mut h, DISABLE);
    // Yes is the default button: Enter answers it.
    h.key_press(egui::Key::Enter);
    h.run_steps(8);
    assert!(!asked(&h));
    assert_eq!(flags(h.state()), [true, false], "docB alone");
    assert_eq!(history(h.state()), before, "no history state");
    open_menu(&mut h);
    assert!(entries(&h).contains(&(DISABLE.to_owned(), false)), "the row is greyed again");
    h.key_press(egui::Key::Escape);
    h.run_steps(6);

    let layers = |h: &H| h.state().session.active().unwrap().doc.layers.len();
    let count = layers(&h);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert!(layers(&h) < count, "Undo takes the layer back");
    assert_eq!(flags(h.state()), [true, false], "and leaves them off");
}

#[test]
fn the_command_turns_them_off_without_a_question() {
    let mut app = app(Services::default(), &["doc"]);
    app.run(COMMAND, json!({"enabled": true})).unwrap();
    let reply = app.run(COMMAND, json!({"enabled": false})).unwrap();
    assert_eq!(reply["contentCredentials"], false);
    assert_eq!(flags(&app), [false]);
    assert_eq!(app.framework.dialogs.open_dialogs().len(), 0, "automation gets no question");
}

/// Nothing new on saving: a document whose Content Credentials the panel turned off saves as one that never had them.
#[test]
fn saving_after_disabling_keeps_todays_behaviour() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let services = || Services {
        export: Some(Box::new(|doc, path, settings| {
            photocraft_io::export(doc, path, &settings.io_options()).map(|r| (r.bytes, r.warnings)).map_err(|e| e.to_string())
        })),
        write: Some(Box::new(|_, _| Ok(()))),
        automation_write: Some(Box::new(|_, _| Ok(()))),
        ..Default::default()
    };
    let not_attached = |app: &mut PhotocraftApp| {
        let reply = app.save_automation(Some("credentials.png".into())).unwrap();
        reply["warnings"].as_array().unwrap().iter().any(|warning| warning == photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED)
    };
    let mut never = app(services(), &["doc"]);
    let unchanged = not_attached(&mut never);

    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app(services(), &["doc"]));
    h.state_mut().run(COMMAND, json!({"enabled": true})).unwrap();
    h.run_steps(8);
    pick(&mut h, DISABLE);
    press(&mut h, "Yes");
    assert_eq!(flags(h.state()), [false]);
    assert_eq!(not_attached(h.state_mut()), unchanged, "as a document that never had them on");
    assert!(!unchanged, "which says nothing about Content Credentials");
}
