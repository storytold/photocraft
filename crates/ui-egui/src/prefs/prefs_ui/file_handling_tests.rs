//! #25906: Preferences › File Handling ties its three recovery rows together. Save in Background off unticks and greys
//! recovery, recovery off greys its interval, and the interval keeps its value.

use super::notifications_page_tests::{app_on, app_with_json, config_path, draft, prefs_harness};
use crate::PhotocraftApp;
use craft::settings::SettingsFiles as _;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

const BACKGROUND: &str = "Save in Background";
const RECOVERY: &str = "Automatically Save Recovery Information Every";

type H = Harness<'static, Box<PhotocraftApp>>;

/// A check box of the page: (checked, enabled).
fn check_box(h: &H, label: &str) -> (bool, bool) {
    let node = h.get_by_role_and_label(Role::CheckBox, label);
    let node = node.accesskit_node();
    (node.toggled() == Some(Toggled::True), !node.is_disabled())
}

fn interval_enabled(h: &H) -> bool {
    let interval = h
        .get_all_by_role(Role::ComboBox)
        .find(|node| node.accesskit_node().label().is_some_and(|name| name.trim_end_matches(':') == "Recovery Interval"))
        .expect("the interval dropdown");
    !interval.accesskit_node().is_disabled()
}

fn click(h: &mut H, label: &str) {
    h.get_by_role_and_label(Role::CheckBox, label).click();
    h.run_steps(3);
}

#[test]
fn background_saving_off_unticks_and_greys_recovery_and_keeps_the_interval() {
    let (app, files) = app_with_json(&json!({"fileHandling": {"autosaveMinutes": 30}}));
    drop(app);
    let mut h = prefs_harness(&files, "fileHandling");
    assert_eq!((check_box(&h, RECOVERY), interval_enabled(&h)), ((true, true), true));
    click(&mut h, RECOVERY);
    assert!(!interval_enabled(&h), "recovery off greys the interval");
    click(&mut h, RECOVERY);
    assert!(interval_enabled(&h), "recovery on gives the interval back");

    click(&mut h, BACKGROUND);
    assert_eq!((check_box(&h, RECOVERY), interval_enabled(&h)), ((false, false), false), "background saving off");
    click(&mut h, BACKGROUND);
    assert_eq!((check_box(&h, RECOVERY), interval_enabled(&h)), ((false, true), false), "background saving on again");
    assert_eq!(draft(h.state(), "fileHandling.autosaveMinutes"), Some(json!(30)));

    h.get_by_label("OK").click();
    h.run_steps(4);
    let saved = &h.state().session.prefs().file_handling;
    assert_eq!((saved.save_in_background, saved.autosave, saved.autosave_minutes), (true, false, 30));
}

/// A settings file from before the rule can hold recovery on with background saving off: the launch writes the value
/// it uses, without waiting for another change.
#[test]
fn a_launch_stores_recovery_off_over_an_older_file() {
    let (app, files) = app_with_json(&json!({"fileHandling": {"saveInBackground": false, "autosave": true, "autosaveMinutes": 30}}));
    drop(app);
    let mut app = app_on(&files);
    let ctx = app.ctx().clone();
    crate::prefs_ui::tick(&mut app, &ctx, web_time::Instant::now());
    crate::prefs_ui::tick(&mut app, &ctx, web_time::Instant::now());
    let text = files.read(&config_path()).unwrap();
    let stored: toml::Value = toml::from_str(&text).unwrap();
    assert_eq!(stored["fileHandling"]["autosave"].as_bool(), Some(false));
    assert_eq!(stored["fileHandling"]["autosaveMinutes"].as_integer(), Some(30));
}
