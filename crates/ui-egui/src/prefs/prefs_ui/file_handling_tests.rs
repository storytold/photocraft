use super::notifications_page_tests::{app_with_json, draft, prefs_harness};
use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

#[test]
fn background_saving_clears_autosave_but_keeps_the_interval() {
    let (app, files) = app_with_json(&json!({"fileHandling": {"autosaveMinutes": 30}}));
    drop(app);
    let mut h = prefs_harness(&files, "fileHandling");
    h.get_by_role_and_label(Role::CheckBox, "Automatically Save Recovery Information Every").click();
    h.run_steps(3);
    assert!(h.get_by_role_and_label(Role::ComboBox, "Recovery Interval").accesskit_node().is_disabled());
    h.get_by_role_and_label(Role::CheckBox, "Automatically Save Recovery Information Every").click();
    h.run_steps(3);
    assert!(!h.get_by_role_and_label(Role::ComboBox, "Recovery Interval").accesskit_node().is_disabled());

    for disabled in [true, false] {
        h.get_by_role_and_label(Role::CheckBox, "Save in Background").click();
        h.run_steps(3);
        let recovery = h.get_by_role_and_label(Role::CheckBox, "Automatically Save Recovery Information Every");
        assert_eq!(recovery.accesskit_node().is_disabled(), disabled);
        assert_eq!(recovery.accesskit_node().toggled(), Some(Toggled::False));
        assert!(h.get_by_role_and_label(Role::ComboBox, "Recovery Interval").accesskit_node().is_disabled());
        assert_eq!(draft(h.state(), "fileHandling.autosaveMinutes"), Some(json!(30)));
    }
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert!(!h.state().session.prefs().file_handling.autosave);
}
