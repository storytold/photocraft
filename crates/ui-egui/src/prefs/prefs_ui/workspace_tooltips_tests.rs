//! #26015: the Workspace page's controls explain themselves, and Tooltips governs their hover text.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn page() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        crate::prefs_ui::open_preferences(&mut app, "workspace");
        app
    });
    h.run_steps(5);
    h
}

fn tips(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::Tooltip).filter_map(|node| node.accesskit_node().label()).filter(|label| !label.is_empty()).collect()
}

fn advance_clock(h: &mut H, seconds: f64) {
    let now = h.ctx.input(|input| input.time);
    h.input_mut().time = Some(now + seconds);
    h.step();
    h.input_mut().time = None;
}

/// A description or tooltip without the window's restart note and its last full stop.
fn plain(text: &str) -> &str {
    text.strip_suffix("Applies at next launch.").unwrap_or(text).trim_end().trim_end_matches('.')
}

/// The tooltips shown once the pointer has rested on `label`'s check box past the tooltip delay.
fn hover(h: &mut H, label: &str) -> Vec<String> {
    h.hover_at(egui::pos2(5.0, 995.0));
    h.step();
    advance_clock(h, 0.25);
    assert!(tips(h).is_empty(), "no tooltip away from {label}");
    let center = h.get_by_role_and_label(Role::CheckBox, label).rect().center();
    h.hover_at(center);
    h.step();
    advance_clock(h, 0.75);
    h.step();
    tips(h)
}

#[test]
fn every_workspace_checkbox_has_its_own_tooltip_respecting_the_preference() {
    let mut h = page();
    // A check box's tip is its accessible description, so the tree names them all without a hover.
    let controls: Vec<(String, String)> = h
        .query_all_by_role(Role::CheckBox)
        .filter_map(|node| Some((node.accesskit_node().label()?, plain(&node.accesskit_node().description().unwrap_or_default()).to_string())))
        .collect();
    assert!(controls.len() >= 6, "the Workspace checkboxes: {controls:?}");
    assert!(controls.iter().any(|(label, _)| label.eq_ignore_ascii_case("Remember workspace changes")), "the PhotoCraft setting is present");
    for (at, (label, tip)) in controls.iter().enumerate() {
        assert!(!tip.is_empty(), "{label} has an explanation");
        assert!(!controls[..at].iter().any(|(_, other)| other == tip), "{label} has its own explanation");
    }
    let (label, tip) = &controls[0];
    let shown = hover(&mut h, label);
    assert_eq!(shown.len(), 1, "{label}: {shown:?}");
    assert_eq!(plain(&shown[0]), tip, "{label}: the accessible description explains the setting too");
    h.state_mut().run("prefs.set", json!({"path": "notifications.showTooltips", "value": false})).unwrap();
    h.run_steps(3);
    let shown = hover(&mut h, label);
    assert!(shown.is_empty(), "{label}: Tooltips is off, but got {shown:?}");
}
