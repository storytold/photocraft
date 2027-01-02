//! #31293: the Content Credentials panel menu opens the History & Content Credentials preferences, the public verify
//! site and PhotoCraft's issue tracker.

use std::sync::{Arc, Mutex};

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::CommandState;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::content_credentials::PANEL;
use super::content_credentials_panel_tests::{COMMAND, DISABLE, H, VERIFY, app, commands, compare, entries, harness, open_menu, pick};
use super::registry;
use crate::{PhotocraftApp, Services};

/// The app with `documents`, and the addresses it opens in the browser.
fn recording(documents: &[&str]) -> (Box<PhotocraftApp>, Arc<Mutex<Vec<String>>>) {
    let opened: Arc<Mutex<Vec<String>>> = Arc::default();
    let record = opened.clone();
    let services = Services {
        open_url: Some(Box::new(move |url: &str| {
            record.lock().unwrap().push(url.to_owned());
            Ok(())
        })),
        ..Default::default()
    };
    (app(services, documents), opened)
}

#[test]
fn the_menu_rows_are_preferences_then_the_links_enabled_with_and_without_a_document() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for documents in [&[][..], &["doc"][..]] {
        let app = app(Services::default(), documents);
        let entry = registry::entry(PANEL).expect("the panel is registered");
        let rows = (entry.rows)(&app);
        let shape: Vec<&str> = rows
            .iter()
            .map(|row| match row {
                PanelRow::Command(_) => "command",
                PanelRow::Separator => "separator",
                _ => "other",
            })
            .collect();
        assert_eq!(shape, ["command", "command", "separator", "command", "command"], "Disable, Preferences, then the links");
        let states = (entry.states)(&app, entry.id);
        for command in &commands(&app)[1..] {
            let state = states.iter().find(|(of, _)| of == command).map(|(_, state)| state).expect("a state");
            assert_eq!(*state, CommandState::new(), "{command:?} is enabled, unchecked and keeps its label");
        }
    }
    for documents in [&[][..], &["doc"][..]] {
        let mut h = harness(documents);
        open_menu(&mut h);
        let shown = entries(&h);
        let own: Vec<(&str, bool)> = shown[1..shown.len() - 2].iter().map(|(label, enabled)| (label.as_str(), *enabled)).collect();
        assert_eq!(own, [(DISABLE, false), ("Preferences", true), (VERIFY, true), ("Provide Feedback", true)]);
    }
}

#[test]
fn preferences_opens_the_history_and_content_credentials_page() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    // The page's group is headed History Log; no other page has that heading.
    let page = |h: &H| h.query_all_by_role(Role::Heading).any(|node| node.accesskit_node().label().is_some_and(|label| label.trim() == "History Log"));
    let mut h = harness(&[]);
    assert!(!crate::prefs_ui::window_open(h.state()));
    pick(&mut h, "Preferences");
    assert!(crate::prefs_ui::window_open(h.state()), "the row opens Preferences");
    assert!(page(&h), "on the page of edit.preferences.historyLog");

    // The same page as the Edit › Preferences row.
    let mut menu = harness(&[]);
    let ctx = menu.ctx.clone();
    crate::menus::invoke(menu.state_mut(), &ctx, "edit.preferences.historyLog", json!({})).unwrap();
    menu.run_steps(12);
    assert!(page(&menu));
    let mut other = harness(&[]);
    crate::menus::invoke(other.state_mut(), &ctx, "edit.preferences.general", json!({})).unwrap();
    other.run_steps(12);
    assert!(crate::prefs_ui::window_open(other.state()) && !page(&other), "another page does not have that heading");
}

#[test]
fn go_to_verify_opens_the_public_site_without_document_data() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let url = crate::links::CONTENT_CREDENTIALS_VERIFY;
    assert_eq!(url, "https://verify.contentauthenticity.org");
    for documents in [&[][..], &["secret.psd"][..]] {
        let (mut app, opened) = recording(documents);
        let ctx = app.ctx().clone();
        if !documents.is_empty() {
            app.run(COMMAND, json!({"enabled": true})).unwrap();
        }
        let verify = commands(&app).remove(2);
        assert!(registry::run_fired(&mut app, &ctx, &verify));
        // The address alone: no query, no fragment, nothing of the document.
        assert_eq!(*opened.lock().unwrap(), [url]);
        assert!(app.ui.status.contains(url) && !app.ui.status_error);
    }

    // The menu's row fires that command.
    let (app, opened) = recording(&["secret.psd"]);
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
    pick(&mut h, VERIFY);
    assert_eq!(*opened.lock().unwrap(), [url]);
}

#[test]
fn provide_feedback_opens_the_issue_tracker() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (app, opened) = recording(&[]);
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
    pick(&mut h, "Provide Feedback");
    assert_eq!(*opened.lock().unwrap(), [crate::links::ISSUES]);
    assert_eq!(crate::links::ISSUES, "https://github.com/storytold/photocraft/issues");
}

#[test]
fn no_learn_more_identity_or_show_on_enable_rows() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(&["doc"]);
    h.state_mut().run(COMMAND, json!({"enabled": true})).unwrap();
    h.run_steps(8);
    open_menu(&mut h);
    let shown = entries(&h);
    assert_eq!(shown.len(), 7, "Tab Group, the four rows, Close and Close Tab Group: {shown:?}");
    for word in ["Learn More", "Show on", "Identit", "Connect", "Sign", "Account"] {
        assert!(!shown.iter().any(|(label, _)| label.contains(word)), "{word}: {shown:?}");
    }
}

/// Preferences opens through `edit.preferences.historyLog`, which Compare with Original holds: the row is greyed then
/// and works again afterwards, instead of reporting an error when it is picked.
#[test]
fn the_preferences_row_is_greyed_while_comparing_with_the_original() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(&["doc"]);
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    let preferences = |h: &mut H| {
        open_menu(h);
        let enabled = entries(h).into_iter().find(|(label, _)| label == "Preferences").map(|(_, enabled)| enabled);
        h.key_press(egui::Key::Escape);
        h.run_steps(6);
        enabled
    };
    assert_eq!(preferences(&mut h), Some(true));
    compare(&mut h, true);
    h.run_steps(6);
    assert_eq!(preferences(&mut h), Some(false), "held while comparing");
    compare(&mut h, false);
    h.run_steps(6);
    assert_eq!(preferences(&mut h), Some(true), "back afterwards");
}
