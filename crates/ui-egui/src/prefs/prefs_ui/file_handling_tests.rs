//! #25906: Preferences › File Handling ties its three recovery rows together. Save in Background off unticks and greys
//! recovery, recovery off greys its interval, and the interval keeps its value.

use super::notifications_page_tests::{app_on, app_with_json, config_path, draft, prefs_harness};
use crate::PhotocraftApp;
use craft::settings::SettingsFiles as _;
use craft::settings::testing::MemoryFiles;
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

/// Runs the upkeep that writes a pending change.
fn upkeep(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    for _ in 0..3 {
        crate::prefs_ui::tick(app, &ctx, web_time::Instant::now());
    }
}

/// (background saving, recovery) in the settings file.
fn stored(files: &MemoryFiles) -> (Option<bool>, Option<bool>) {
    let file: toml::Table = toml::from_str(&files.read(&config_path()).unwrap().expect("the settings file")).unwrap();
    let page = &file["fileHandling"];
    (page["saveInBackground"].as_bool(), page["autosave"].as_bool())
}

/// A settings file from before the rule can hold recovery on with background saving off.
#[test]
fn a_launch_stores_recovery_off_over_an_older_file() {
    let (mut app, files) = app_with_json(&json!({"fileHandling": {"saveInBackground": false, "autosave": true}}));
    upkeep(&mut app);
    assert_eq!(stored(&files), (Some(false), Some(false)));
}

/// One running instance turns background saving off while another turns recovery on: the merged file holds both until
/// the instance that merged them writes the value it uses, in its upkeep or in the one save at exit.
#[test]
fn a_merge_of_two_instances_stores_recovery_off() {
    for at_exit in [false, true] {
        let (mut first, files) = app_with_json(&json!({"fileHandling": {"autosave": false}}));
        upkeep(&mut first);
        let mut second = app_on(&files);
        upkeep(&mut second);
        first.run("prefs.set", json!({"path": "fileHandling.saveInBackground", "value": false})).unwrap();
        upkeep(&mut first);
        second.run("prefs.set", json!({"path": "fileHandling.autosave", "value": true})).unwrap();
        if at_exit {
            crate::prefs_ui::save_preferences(&mut second).unwrap();
        } else {
            upkeep(&mut second);
        }
        assert!(!second.session.prefs().file_handling.autosave, "at exit: {at_exit}");
        assert_eq!(stored(&files), (Some(false), Some(false)), "at exit: {at_exit}");
    }
}
