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

/// Preferences open on Enhanced Controls, in an app with no haptics output (`Services::haptics` is `None`).
fn page() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"interface.language": "en"}})).unwrap();
        crate::prefs_ui::open_preferences(&mut app, "enhancedControls");
        app
    });
    h.run_steps(5);
    h
}

fn is_on(h: &H) -> bool {
    h.get_by_role_and_label(Role::CheckBox, ENABLE).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

#[test]
fn the_page_starts_with_the_haptic_response_box_and_photocraft_rows_follow() {
    let h = page();
    let group = h.get_by_role_and_label(Role::Group, "Haptic Response");
    let line = group.get_by_label(REQUIREMENTS).rect();
    let check = group.get_by_role_and_label(Role::CheckBox, ENABLE);
    assert!(line.bottom() <= check.rect().top(), "the requirement line stands above the check box");
    assert!(is_on(&h), "on by default");
    assert!(!check.accesskit_node().is_disabled(), "enabled without haptics output");
    assert_eq!(check.accesskit_node().description().as_deref(), Some("Enable haptic feedback for supported pointer devices"), "its tooltip");
    for name in ["Zoom with trackpad pinch", "Rotate view with trackpad"] {
        let own = h.get_by_role_and_label(Role::CheckBox, name).rect();
        assert!(own.top() >= group.rect().bottom(), "{name} sits below the box: {own:?} vs {:?}", group.rect());
    }
}

#[test]
fn off_is_stored_by_ok_and_dropped_by_cancel_and_the_other_rows_edit_their_own_settings() {
    let mut h = page();
    let before = h.state().session.prefs().enhanced_controls.clone();
    // Haptics alone first: the other boxes start on too, so changing them together would hide a mix-up.
    for (button, on) in [("Cancel", true), ("OK", false)] {
        h.get_by_role_and_label(Role::CheckBox, ENABLE).click();
        h.run_steps(2);
        assert!(!is_on(&h), "the click turned the box off");
        h.get_by_label(button).click();
        h.run_steps(4);
        assert_eq!(h.state().session.prefs().enhanced_controls, prefs::EnhancedControls { haptic_feedback: on, ..before.clone() }, "{button}");
        crate::prefs_ui::open_preferences(h.state_mut(), "enhancedControls");
        h.run_steps(4);
        assert_eq!(is_on(&h), on, "{button}: what the page shows on the next open");
    }
    let saved = h.state().session.prefs().to_json();
    assert!(saved["enhancedControls"].get("hapticRequirements").is_none(), "the requirement line is not a setting: {saved}");

    // Haptics back on first, so that saving the other rows' edits has to keep it on.
    for name in [ENABLE, "Zoom with trackpad pinch", "Rotate view with trackpad"] {
        h.get_by_role_and_label(Role::CheckBox, name).click();
        h.run_steps(2);
    }
    h.get_by_label("OK").click();
    h.run_steps(4);
    let expected = prefs::EnhancedControls {
        zoom_with_trackpad_pinch: !before.zoom_with_trackpad_pinch,
        rotate_view_with_trackpad: !before.rotate_view_with_trackpad,
        ..before
    };
    assert_eq!(h.state().session.prefs().enhanced_controls, expected);
}

#[test]
fn settings_saved_before_the_haptic_setting_load_with_it_on() {
    let old: prefs::EnhancedControls = serde_json::from_value(json!({"touchGestures": false, "zoomWithTrackpadPinch": false})).unwrap();
    assert!(old.haptic_feedback);
    assert!(!old.zoom_with_trackpad_pinch, "the saved values are kept");
}
