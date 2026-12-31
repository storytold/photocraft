//! #30119: the Document page explains Units, Depth and Fill (also while Fill is greyed) in tooltips, and the orientation
//! buttons say that a click changes the canvas. Accessible names stay as they were.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use super::properties;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Document page of an 800 × 600 px document, with or without a Background layer.
fn harness(background: bool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let bg = if background { "white" } else { "transparent" };
    app.run("file.new", json!({"width": 800, "height": 600, "resolution": 72, "background": bg})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(320.0, 700.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(64)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| properties(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

const AWAY: egui::Pos2 = egui::pos2(5.0, 695.0);

fn tips(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::Tooltip).filter_map(|n| n.accesskit_node().label()).filter(|l| !l.is_empty()).collect()
}

fn advance_clock(h: &mut H, seconds: f64) {
    let now = h.ctx.input(|i| i.time);
    h.input_mut().time = Some(now + seconds);
    h.step();
    h.input_mut().time = None;
}

/// Rests the pointer on the control past the tooltip delay and returns the tooltips shown.
fn hover(h: &mut H, role: Role, label: &str) -> Vec<String> {
    h.hover_at(AWAY);
    h.step();
    advance_clock(h, 0.25);
    assert!(tips(h).is_empty(), "{label}: no tooltip away from the controls: {:?}", tips(h));
    let center = h.get_by_role_and_label(role, label).rect().center();
    h.hover_at(center);
    h.step();
    advance_clock(h, 0.75);
    h.step();
    tips(h)
}

#[test]
fn units_depth_and_fill_explain_what_they_set() {
    let mut h = harness(false);
    for (label, words) in [("Units", ["rulers", "Units"]), ("Depth", ["depth", "Channel"]), ("Fill", ["Background", "Color"])] {
        let shown = hover(&mut h, Role::ComboBox, label);
        assert_eq!(shown.len(), 1, "{label} shows one tooltip: {shown:?}");
        for w in words {
            assert!(shown[0].contains(w), "{label}: {:?} says {w}", shown[0]);
        }
    }
}

#[test]
fn the_fill_tooltip_also_shows_while_fill_is_greyed() {
    let mut h = harness(true);
    // Since #30104 Fill is greyed once something was painted on the Background.
    h.state_mut().run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    h.state_mut().run("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
    h.run_steps(4);
    assert!(h.get_by_role_and_label(Role::ComboBox, "Fill").accesskit_node().is_disabled(), "Fill is greyed with a painted Background layer");
    let shown = hover(&mut h, Role::ComboBox, "Fill");
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(shown[0].contains("Background layer"), "{:?}", shown[0]);
}

#[test]
fn the_orientation_tooltips_say_the_canvas_changes() {
    let mut h = harness(true);
    for (label, word) in [("Portrait", "portrait"), ("Landscape", "landscape")] {
        let shown = hover(&mut h, Role::Button, label);
        assert_eq!(shown.len(), 1, "{label}: {shown:?}");
        assert!(shown[0].contains("canvas") && shown[0].contains(word), "{label}: {:?}", shown[0]);
        assert_ne!(shown[0], label, "{label}: more than the bare name");
    }
}

#[test]
fn accessible_names_and_the_untouched_mode_dropdown_stay_as_they_were() {
    let mut h = harness(true);
    for label in ["Color Mode", "Depth", "Fill", "Units"] {
        assert!(h.query_by_role_and_label(Role::ComboBox, label).is_some(), "{label} keeps its accessible name");
    }
    // Not measured: the Mode dropdown keeps showing no tooltip of its own.
    let shown = hover(&mut h, Role::ComboBox, "Color Mode");
    assert!(shown.is_empty(), "Color Mode shows no tooltip today: {shown:?}");
    for label in ["Portrait", "Landscape"] {
        assert!(h.query_by_role_and_label(Role::Button, label).is_some(), "{label} keeps its accessible name");
    }
}
