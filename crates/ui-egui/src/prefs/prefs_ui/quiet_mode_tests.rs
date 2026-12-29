//! #17390: Preferences › Notifications › Enable quiet mode (off by default) unchecks and greys Rich Tooltips, which sits
//! indented under it, and gives it back its own value when it goes off, in one window session and across sessions.
//! Tooltips is not under it. Nothing shows the content of What's new and Feature Onboarding yet, so the page has no
//! row for them.

use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::notifications_page_tests::{app_with_json, draft, prefs_harness};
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

/// Quiet mode on: Rich Tooltips reads unchecked and greyed, its own value stays in the draft; off: it is back, checked
/// and enabled. Tooltips is untouched both ways. Unchecked by hand it stays unchecked through quiet mode on and off: it
/// comes back as it was, not on.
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
