//! #17390: Preferences › Notifications › Enable quiet mode (off by default) unchecks and greys Rich Tooltips, which sits
//! indented under it, and gives it back its own value when it goes off, in one window session and across sessions.
//! Tooltips is not under it. What's new and Feature Onboarding are stored with their defaults; nothing shows their
//! content yet, so the page has no row for them.

use craft::i18n::{Folder, matcher::Matcher};
use craft::ui::patterns::preferences::{list_pages, row_matches};
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::prefs::SavedPrefsExt as _;
use serde_json::json;

use super::notifications_page_tests::{app_on, app_with_json, draft, prefs_harness, read_pages, visible_rows};
use super::*;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A check box of the page: (checked, enabled).
fn check_box(h: &H, label: &str) -> (bool, bool) {
    let node = h.get_by_role_and_label(Role::CheckBox, label);
    let node = node.accesskit_node();
    (node.toggled() == Some(Toggled::True), !node.is_disabled())
}

fn click(h: &mut H, label: &str) {
    h.get_by_role_and_label(Role::CheckBox, label).click();
    h.run_steps(3);
}

fn press(h: &mut H, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(4);
}

#[test]
fn quiet_mode_defaults_off_and_its_settings_default_on() {
    let (mut app, files) = app_with_json(&json!({}));
    let notifications = &app.session.prefs().notifications;
    assert!(!notifications.quiet_mode, "quiet mode starts off");
    assert!(notifications.rich_tooltips && notifications.whats_new && notifications.feature_onboarding, "the settings under it start on");
    assert!(notifications.rich_tooltips_on(), "the toolbar card is on by default");
    // Every key is stored and loads back.
    app.run("prefs.set", json!({"values": {"notifications.quietMode": true, "notifications.whatsNew": false}})).unwrap();
    let saved = app.session.prefs_to_json();
    let mut again = app_on(&files);
    again.session.load_prefs_json(&saved).expect("the written file loads back");
    let notifications = &again.session.prefs().notifications;
    assert!(notifications.quiet_mode && !notifications.whats_new && notifications.feature_onboarding && notifications.rich_tooltips, "round trip");
    open_preferences(&mut again, "notifications");
    let labels: Vec<String> = visible_rows(&again, "notifications").into_iter().map(|(label, _)| label).collect();
    assert!(!labels.iter().any(|label| label.contains("What") || label.contains("Onboarding")), "rows for settings nothing reads: {labels:?}");
}

/// Quiet mode on: Rich Tooltips reads unchecked and greyed, its own value stays in the draft; off: it is back, checked
/// and enabled. Tooltips is untouched both ways.
#[test]
fn quiet_mode_unchecks_and_greys_rich_tooltips_and_gives_it_back() {
    let (app, files) = app_with_json(&json!({}));
    drop(app);
    let mut h = prefs_harness(&files, "notifications");
    assert_eq!(check_box(&h, "Enable quiet mode"), (false, true));
    assert_eq!(check_box(&h, "Rich Tooltips"), (true, true), "Rich Tooltips starts checked and enabled");

    click(&mut h, "Enable quiet mode");
    assert_eq!(check_box(&h, "Rich Tooltips"), (false, false), "quiet mode unchecks and greys Rich Tooltips");
    assert_eq!(check_box(&h, "Tooltips"), (true, true), "Tooltips is not under quiet mode");
    assert_eq!(draft(h.state(), "notifications.richTooltips"), Some(json!(true)), "the draft keeps Rich Tooltips' own value");

    click(&mut h, "Enable quiet mode");
    assert_eq!(check_box(&h, "Rich Tooltips"), (true, true), "quiet mode off brings Rich Tooltips back");
}

/// Rich Tooltips unchecked by hand stays unchecked through quiet mode on and off: it comes back as it was, not on.
#[test]
fn quiet_mode_off_restores_an_unchecked_rich_tooltips() {
    let (app, files) = app_with_json(&json!({}));
    drop(app);
    let mut h = prefs_harness(&files, "notifications");
    click(&mut h, "Rich Tooltips");
    assert_eq!(check_box(&h, "Rich Tooltips"), (false, true));
    assert_eq!(check_box(&h, "Enable quiet mode"), (false, true), "unchecking Rich Tooltips does not turn quiet mode on");
    click(&mut h, "Enable quiet mode");
    click(&mut h, "Enable quiet mode");
    assert_eq!(check_box(&h, "Rich Tooltips"), (false, true), "Rich Tooltips comes back unchecked");
}

/// OK with quiet mode on keeps it on: the card is off, Rich Tooltips keeps its saved value, and the next session's
/// window shows quiet mode checked and Rich Tooltips greyed. Turning quiet mode off there brings the card back.
#[test]
fn quiet_mode_survives_ok_and_a_new_session() {
    let (app, files) = app_with_json(&json!({}));
    drop(app);
    let mut h = prefs_harness(&files, "notifications");
    click(&mut h, "Enable quiet mode");
    press(&mut h, "OK");
    let notifications = &h.state().session.prefs().notifications;
    assert!(notifications.quiet_mode, "quiet mode saved");
    assert!(notifications.rich_tooltips, "Rich Tooltips keeps its saved value");
    assert!(!notifications.rich_tooltips_on(), "the toolbar card is off");
    drop(h);

    let mut h = prefs_harness(&files, "notifications");
    assert_eq!(check_box(&h, "Enable quiet mode"), (true, true), "quiet mode is still checked in the next session");
    assert_eq!(check_box(&h, "Rich Tooltips"), (false, false));
    click(&mut h, "Enable quiet mode");
    assert_eq!(check_box(&h, "Rich Tooltips"), (true, true), "the saved value comes back");
    press(&mut h, "OK");
    assert!(h.state().session.prefs().notifications.rich_tooltips_on(), "the toolbar card is on again");
}

#[test]
fn cancel_discards_quiet_mode() {
    let (app, files) = app_with_json(&json!({}));
    drop(app);
    let mut h = prefs_harness(&files, "notifications");
    click(&mut h, "Enable quiet mode");
    press(&mut h, "Cancel");
    assert!(!window_open(h.state()), "the window closed");
    let notifications = &h.state().session.prefs().notifications;
    assert!(!notifications.quiet_mode && notifications.rich_tooltips_on(), "Cancel wrote nothing");
}

/// Searching the preferences for "quiet" lists Enable quiet mode on the Notifications page.
#[test]
fn searching_for_quiet_finds_enable_quiet_mode() {
    let (mut app, _) = app_with_json(&json!({}));
    open_preferences(&mut app, "general");
    let matcher = Matcher::new(&Folder::new("en"), "quiet");
    let found = read_pages(&app, |pages| {
        list_pages(pages, &matcher)
            .iter()
            .flat_map(|entry| {
                let page = &pages[entry.index];
                page.groups
                    .iter()
                    .flat_map(|group| group.rows.iter())
                    .filter(|row| row.visible && row_matches(&matcher, row))
                    .map(|row| format!("{}:{}", page.id, row.label))
            })
            .collect()
    });
    assert!(found.contains(&"notifications:Enable quiet mode".to_string()), "{found:?}");
}
