//! #25897: Preferences › Enhanced Controls starts with the reference application's Haptic Response box: the device
//! requirement line and the Enable Haptic Feedback check box over the one stored haptic setting. PhotoCraft's own rows
//! follow below it.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs;
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const REQUIREMENTS: &str = "A haptics-supporting device, Windows 11 build 28000 or later, and the Windows setting for Haptic Signals must all be present.";
const ENABLE: &str = "Enable Haptic Feedback";

/// Preferences open on `section`, in an app with no haptics output (`Services::haptics` is `None`).
fn page(section: &'static str) -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"interface.language": "en"}})).unwrap();
        crate::prefs_ui::open_preferences(&mut app, section);
        app
    });
    h.run_steps(5);
    h
}

fn is_on(h: &H) -> bool {
    h.get_by_role_and_label(Role::CheckBox, ENABLE).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

fn stored(h: &H) -> bool {
    h.state().session.prefs().enhanced_controls.haptic_feedback
}

/// Turns the box off, closes the window with `button` and opens the page again.
fn turn_off_then(button: &str) -> H {
    let mut h = page("enhancedControls");
    h.get_by_role_and_label(Role::CheckBox, ENABLE).click();
    h.run_steps(2);
    assert!(!is_on(&h), "the click turned the box off");
    h.get_by_label(button).click();
    h.run_steps(4);
    crate::prefs_ui::open_preferences(h.state_mut(), "enhancedControls");
    h.run_steps(4);
    h
}

#[test]
fn the_page_starts_with_the_haptic_response_box_and_photocraft_rows_follow() {
    let h = page("enhancedControls");
    let group = h.get_by_role_and_label(Role::Group, "Haptic Response");
    let line = group.get_by_label(REQUIREMENTS).rect();
    let check = group.get_by_role_and_label(Role::CheckBox, ENABLE);
    assert!(line.bottom() <= check.rect().top(), "the requirement line stands above the check box");
    assert!(is_on(&h), "on by default");
    assert!(!check.accesskit_node().is_disabled(), "enabled without haptics output");
    for name in ["Zoom with trackpad pinch", "Rotate view with trackpad"] {
        let own = h.get_by_role_and_label(Role::CheckBox, name).rect();
        assert!(own.top() >= group.rect().bottom(), "{name} sits below the box: {own:?} vs {:?}", group.rect());
    }
}

#[test]
fn the_check_box_shows_its_tooltip() {
    let mut h = page("enhancedControls");
    h.get_by_role_and_label(Role::CheckBox, ENABLE).hover();
    h.run_steps(90);
    assert!(h.query_all_by_label("Enable haptic feedback for supported pointer devices").next().is_some(), "the hover text shows");
}

#[test]
fn off_is_stored_by_ok_and_dropped_by_cancel() {
    let h = turn_off_then("OK");
    assert!(!stored(&h), "OK stores the one haptic setting");
    assert!(!is_on(&h), "the page shows it off on the next open");
    let saved = h.state().session.prefs().to_json();
    assert!(saved["enhancedControls"].get("hapticRequirements").is_none(), "the requirement line is not a setting: {saved}");

    let h = turn_off_then("Cancel");
    assert!(stored(&h), "Cancel changes nothing");
    assert!(is_on(&h), "the page shows it on again");
}

#[test]
fn photocraft_rows_still_edit_their_settings() {
    let mut h = page("enhancedControls");
    for name in ["Zoom with trackpad pinch", "Rotate view with trackpad"] {
        h.get_by_role_and_label(Role::CheckBox, name).click();
        h.run_steps(2);
    }
    let before = h.state().session.prefs().enhanced_controls.clone();
    h.get_by_label("OK").click();
    h.run_steps(4);
    let after = &h.state().session.prefs().enhanced_controls;
    assert_ne!(after.zoom_with_trackpad_pinch, before.zoom_with_trackpad_pinch);
    assert_ne!(after.rotate_view_with_trackpad, before.rotate_view_with_trackpad);
    assert_eq!(after.haptic_feedback, before.haptic_feedback, "the haptic setting is left alone");
}

#[test]
fn settings_saved_before_the_haptic_setting_load_with_it_on() {
    let old: prefs::EnhancedControls = serde_json::from_value(json!({"touchGestures": false, "zoomWithTrackpadPinch": false})).unwrap();
    assert!(old.haptic_feedback);
    assert!(!old.zoom_with_trackpad_pinch, "the saved values are kept");
}

#[test]
fn searching_for_haptic_offers_the_box_and_the_check_box() {
    let mut h = page("general");
    h.get_by_label("Search settings").click();
    h.run_steps(2);
    h.get_by_label("Search settings").type_text("haptic");
    h.run_steps(5);
    for name in ["haptic - see all results", "Haptic Response", ENABLE] {
        assert!(h.query_all_by_label(name).next().is_some(), "the search offers {name}");
    }
}
